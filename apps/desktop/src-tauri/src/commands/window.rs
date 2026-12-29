//! Multi-window management, unsaved-changes summary, and startup file argument handling.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;
use stat_core::prelude::SerializedStatError;
use stat_io::ReadOptions;
use tauri::{AppHandle, State};

use crate::events::{
    emit_dataset_changed, emit_output_changed, emit_status_message, emit_syntax_changed,
    StatusLevel,
};
use crate::state::{AppState, UnsavedSummary, WindowInfo, WindowKind};
use crate::windows::{focus_window_by_label, list_open_windows, open_or_focus_window};

/// Managed queue of startup CLI file arguments (from Windows file associations / double-click).
pub struct StartupArgsState {
    pending: Mutex<Vec<PathBuf>>,
}

impl StartupArgsState {
    /// Scans `std::env::args()` after `args[0]`, ignoring `--*` flags and non-files.
    pub fn from_env() -> Self {
        let paths: Vec<PathBuf> = std::env::args_os()
            .skip(1)
            .filter_map(|arg| {
                let s = arg.to_string_lossy();
                if s.starts_with('-') {
                    return None;
                }
                let p = PathBuf::from(arg);
                if p.is_file() {
                    Some(p)
                } else {
                    None
                }
            })
            .collect();
        if !paths.is_empty() {
            tracing::info!(count = paths.len(), "Captured startup file arguments");
        }
        Self {
            pending: Mutex::new(paths),
        }
    }
}

/// Result returned when the frontend drains startup file arguments after mounting listeners.
#[derive(Debug, Clone, Default, Serialize)]
pub struct StartupConsumeReport {
    pub opened_paths: Vec<String>,
    pub production_job_path: Option<String>,
    pub errors: Vec<String>,
}

/// Opens a single startup file path by extension (data, `.snvo`, `.sps`, or `.spj`).
pub fn open_startup_path(
    app: &AppHandle,
    state: &AppState,
    path: &Path,
    report: &mut StartupConsumeReport,
) {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let path_str = path.to_string_lossy().into_owned();

    match ext.as_str() {
        "sav" | "zsav" | "por" | "snv" | "dta" | "sas7bdat" | "csv" | "tsv" | "xlsx" | "xls"
        | "ods" | "parquet" | "json" | "ndjson" => {
            match state.open_file(path, ReadOptions::default()) {
                Ok(summary) => {
                    tracing::info!(path = %path_str, rows = summary.row_count, "Opened startup dataset");
                    let _ = emit_dataset_changed(app, state);
                    let _ = open_or_focus_window(app, WindowKind::DataEditor);
                    report.opened_paths.push(path_str);
                }
                Err(e) => {
                    tracing::warn!(path = %path_str, error = %e.message, "Failed to open startup dataset");
                    report.errors.push(format!("{path_str}: {}", e.message));
                }
            }
        }
        "snvo" => match state.open_output_file(&path_str) {
            Ok(_) => {
                tracing::info!(path = %path_str, "Opened startup output document");
                let _ = emit_output_changed(app, state);
                let _ = open_or_focus_window(app, WindowKind::OutputViewer);
                report.opened_paths.push(path_str);
            }
            Err(e) => {
                tracing::warn!(path = %path_str, error = %e.message, "Failed to open startup output document");
                report.errors.push(format!("{path_str}: {}", e.message));
            }
        },
        "sps" => match state.open_syntax_file(&path_str) {
            Ok(doc) => {
                tracing::info!(path = %path_str, "Opened startup syntax file");
                let _ = emit_syntax_changed(app, &doc);
                let _ = open_or_focus_window(app, WindowKind::SyntaxEditor);
                report.opened_paths.push(path_str);
            }
            Err(e) => {
                tracing::warn!(path = %path_str, error = %e.message, "Failed to open startup syntax file");
                report.errors.push(format!("{path_str}: {}", e.message));
            }
        },
        "spj" => {
            tracing::info!(path = %path_str, "Queued startup production job");
            report.production_job_path = Some(path_str.clone());
            report.opened_paths.push(path_str);
        }
        _ => {
            tracing::warn!(path = %path_str, ext = %ext, "Unsupported startup file extension");
            report
                .errors
                .push(format!("Unsupported file type '.{ext}': {path_str}"));
        }
    }
}

/// Drains and opens any startup CLI file arguments once the frontend webview is ready.
#[tauri::command]
pub fn consume_startup_files(
    app: AppHandle,
    state: State<'_, AppState>,
    startup: State<'_, StartupArgsState>,
) -> StartupConsumeReport {
    let paths: Vec<PathBuf> = startup
        .pending
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default();
    let mut report = StartupConsumeReport::default();
    for p in paths {
        open_startup_path(&app, &state, &p, &mut report);
    }
    if !report.errors.is_empty() {
        let _ = emit_status_message(
            &app,
            format!("Startup file warning: {}", report.errors.join("; ")),
            StatusLevel::Warning,
        );
    }
    report
}

/// Returns all open datasets, output documents, and syntax documents with unsaved changes.
#[tauri::command]
pub fn get_unsaved_summary(
    state: State<'_, AppState>,
) -> Result<UnsavedSummary, SerializedStatError> {
    state.unsaved_summary()
}

/// Opens a window of `kind` or brings it into focus if already open.
#[tauri::command]
pub fn open_window(app: AppHandle, kind: WindowKind) -> Result<WindowInfo, SerializedStatError> {
    open_or_focus_window(&app, kind)
}

/// Focuses an existing window by its Tauri label.
#[tauri::command]
pub fn focus_window(app: AppHandle, label: String) -> Result<WindowInfo, SerializedStatError> {
    focus_window_by_label(&app, &label)
}

/// Lists all open desktop windows.
#[tauri::command]
pub fn list_windows(app: AppHandle) -> Vec<WindowInfo> {
    list_open_windows(&app)
}

/// Exits the desktop application cleanly.
#[tauri::command]
pub fn exit_app(app: AppHandle) {
    tracing::info!("StatNova Desktop exiting cleanly");
    app.exit(0);
}
