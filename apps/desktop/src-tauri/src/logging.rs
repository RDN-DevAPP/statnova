//! Persistent daily-rotating file logging (`tracing`) + GUI panic hook into AppData.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use serde::Serialize;
use stat_core::prelude::{SerializedStatError, StatError};
use tauri::{Manager, State};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::EnvFilter;

/// Managed Tauri state keeping the `tracing_appender` background writer alive until exit.
pub struct LogState {
    pub log_dir: PathBuf,
    _guard: WorkerGuard,
}

/// IPC DTO returned by [`get_log_info`].
#[derive(Debug, Clone, Serialize)]
pub struct LogInfo {
    pub log_dir: String,
    pub latest_log_file: Option<String>,
}

/// Initializes daily rotating file logging in `app_log_dir` and installs a global panic hook.
pub fn init_logging(app: &tauri::App) -> LogState {
    let log_dir = app
        .path()
        .app_log_dir()
        .unwrap_or_else(|_| std::env::temp_dir().join("statnova-logs"));
    let _ = fs::create_dir_all(&log_dir);
    cleanup_old_logs(&log_dir, 30);

    let file_appender = tracing_appender::rolling::daily(&log_dir, "statnova.log");
    let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);

    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .with_target(true)
        .with_writer(non_blocking)
        .try_init();

    install_panic_hook();

    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        log_dir = %log_dir.display(),
        "StatNova Desktop started"
    );

    LogState {
        log_dir,
        _guard: guard,
    }
}

fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "non-string panic payload".to_string()
        };
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown location".to_string());
        tracing::error!(panic_location = %location, panic_payload = %payload, "Unhandled panic captured");
        previous(info);
    }));
}

fn cleanup_old_logs(dir: &Path, max_age_days: u64) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let cutoff = Duration::from_secs(max_age_days.saturating_mul(86_400));
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if !name.starts_with("statnova.log") {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            if let Ok(modified) = meta.modified() {
                if let Ok(age) = now.duration_since(modified) {
                    if age > cutoff {
                        let _ = fs::remove_file(&path);
                    }
                }
            }
        }
    }
}

fn find_latest_log_file(dir: &Path) -> Option<String> {
    let entries = fs::read_dir(dir).ok()?;
    let mut best: Option<(SystemTime, PathBuf)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if !name.starts_with("statnova.log") {
            continue;
        }
        let modified = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        if best.as_ref().is_none_or(|(t, _)| modified > *t) {
            best = Some((modified, path));
        }
    }
    best.map(|(_, p)| p.to_string_lossy().into_owned())
}

/// Returns the log directory path and latest active log file path.
#[tauri::command]
pub fn get_log_info(state: State<'_, LogState>) -> LogInfo {
    LogInfo {
        log_dir: state.log_dir.to_string_lossy().into_owned(),
        latest_log_file: find_latest_log_file(&state.log_dir),
    }
}

/// Opens the persistent log directory in the native OS file manager.
#[tauri::command]
pub fn open_log_directory(state: State<'_, LogState>) -> Result<(), SerializedStatError> {
    let dir = &state.log_dir;
    let _ = fs::create_dir_all(dir);

    #[cfg(target_os = "windows")]
    let spawn_res = Command::new("explorer").arg(dir).spawn();

    #[cfg(target_os = "macos")]
    let spawn_res = Command::new("open").arg(dir).spawn();

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    let spawn_res = Command::new("xdg-open").arg(dir).spawn();

    spawn_res.map(|_| ()).map_err(|e| {
        SerializedStatError::from(StatError::ComputationError(format!(
            "Failed to open log directory: {e}"
        )))
    })
}
