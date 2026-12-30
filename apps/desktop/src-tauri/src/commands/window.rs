//! Multi-window management, unsaved-changes summary, and startup file argument handling.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use serde::Serialize;
use stat_core::prelude::SerializedStatError;
use stat_io::ReadOptions;
use tauri::{AppHandle, Manager, State, WebviewWindow};

use crate::events::{
    emit_dataset_changed, emit_output_changed, emit_status_message, emit_syntax_changed,
    StatusLevel,
};
use crate::state::{AppState, UnsavedItem, UnsavedSummary, WindowInfo, WindowKind};
use crate::windows::{focus_window_by_label, list_open_windows, open_or_focus_window};

/// Coordinates native Rust `WindowEvent::CloseRequested` handling with the frontend
/// unsaved-changes confirmation modal so clicking the native X button always works
/// reliably without hanging on WebView2 JS listeners.
#[derive(Default)]
pub struct CloseGuardState {
    is_exiting: AtomicBool,
    frontend_ready: Mutex<HashSet<String>>,
    force_closing: Mutex<HashSet<String>>,
    awaiting_confirm: Mutex<HashSet<String>>,
}

impl CloseGuardState {
    /// Returns `true` once full application shutdown has begun.
    pub fn is_exiting(&self) -> bool {
        self.is_exiting.load(Ordering::SeqCst)
    }

    /// Marks whether full application shutdown is in progress.
    pub fn set_exiting(&self, exiting: bool) {
        self.is_exiting.store(exiting, Ordering::SeqCst);
    }

    /// Marks a window's frontend unsaved-changes modal listener as ready.
    pub fn mark_frontend_ready(&self, label: &str) {
        if let Ok(mut set) = self.frontend_ready.lock() {
            set.insert(label.to_string());
        }
    }

    /// Unmarks a window's frontend unsaved-changes modal listener.
    pub fn unmark_frontend_ready(&self, label: &str) {
        if let Ok(mut set) = self.frontend_ready.lock() {
            set.remove(label);
        }
    }

    /// Returns `true` if the window's frontend modal listener is mounted.
    pub fn is_frontend_ready(&self, label: &str) -> bool {
        self.frontend_ready
            .lock()
            .map(|set| set.contains(label))
            .unwrap_or(false)
    }

    /// Marks a specific window to bypass the unsaved prompt on its next close event.
    pub fn mark_force_closing(&self, label: &str) {
        if let Ok(mut set) = self.force_closing.lock() {
            set.insert(label.to_string());
        }
    }

    /// Consumes a pending force-close flag for `label`.
    pub fn take_force_closing(&self, label: &str) -> bool {
        self.force_closing
            .lock()
            .map(|mut set| set.remove(label))
            .unwrap_or(false)
    }

    /// Marks that a close confirmation modal has already been requested for `label`.
    /// Clicking `X` a second time without cancelling closes immediately as a failsafe.
    pub fn mark_awaiting_confirm(&self, label: &str) {
        if let Ok(mut set) = self.awaiting_confirm.lock() {
            set.insert(label.to_string());
        }
    }

    /// Clears the awaiting-confirmation flag (e.g., when user clicks Cancel).
    pub fn clear_awaiting_confirm(&self, label: &str) {
        if let Ok(mut set) = self.awaiting_confirm.lock() {
            set.remove(label);
        }
    }

    /// Consumes an awaiting-confirmation flag, returning `true` if already awaiting.
    pub fn take_awaiting_confirm(&self, label: &str) -> bool {
        self.awaiting_confirm
            .lock()
            .map(|mut set| set.remove(label))
            .unwrap_or(false)
    }

    /// Cleans up per-window tracking after a window is destroyed.
    pub fn clear_window(&self, label: &str) {
        if let Ok(mut set) = self.frontend_ready.lock() {
            set.remove(label);
        }
        if let Ok(mut set) = self.force_closing.lock() {
            set.remove(label);
        }
        if let Ok(mut set) = self.awaiting_confirm.lock() {
            set.remove(label);
        }
    }
}

/// Computes the unsaved-changes scope, pending items, and whether closing this window exits the app.
pub fn unsaved_items_for_window(state: &AppState, label: &str) -> (String, Vec<UnsavedItem>, bool) {
    let summary = state.unsaved_summary().unwrap_or_default();
    if label.starts_with("output-viewer") {
        ("output".to_string(), summary.outputs, false)
    } else if label.starts_with("syntax-editor") {
        ("syntax".to_string(), summary.syntax, false)
    } else {
        let mut all = Vec::with_capacity(
            summary.datasets.len() + summary.outputs.len() + summary.syntax.len(),
        );
        all.extend(summary.datasets);
        all.extend(summary.outputs);
        all.extend(summary.syntax);
        ("all".to_string(), all, true)
    }
}

/// Shuts down all windows and exits the process cleanly off the IPC callback thread.
pub fn trigger_clean_app_exit(app: AppHandle) {
    let guard = app.state::<CloseGuardState>();
    guard.set_exiting(true);
    tauri::async_runtime::spawn(async move {
        for (_, win) in app.webview_windows() {
            let _ = win.hide();
        }
        for (_, win) in app.webview_windows() {
            let _ = win.destroy();
        }
        app.exit(0);
    });
    // Hard failsafe: if WebView2 COM teardown stalls the Win32 message loop after app.exit(0),
    // guarantee the process still exits cleanly rather than hanging open.
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_millis(300));
        std::process::exit(0);
    });
}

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
pub async fn consume_startup_files(app: AppHandle) -> StartupConsumeReport {
    let app_clone = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        let startup = app_clone.state::<StartupArgsState>();
        let paths: Vec<PathBuf> = startup
            .pending
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default();
        let mut report = StartupConsumeReport::default();
        for p in paths {
            open_startup_path(&app_clone, &state, &p, &mut report);
        }
        if !report.errors.is_empty() {
            let _ = emit_status_message(
                &app_clone,
                format!("Startup file warning: {}", report.errors.join("; ")),
                StatusLevel::Warning,
            );
        }
        report
    })
    .await
    .unwrap_or_default()
}

/// Returns all open datasets, output documents, and syntax documents with unsaved changes.
#[tauri::command]
pub fn get_unsaved_summary(
    state: State<'_, AppState>,
) -> Result<UnsavedSummary, SerializedStatError> {
    state.unsaved_summary()
}

/// Marks the calling window's frontend unsaved-changes confirmation handler as mounted.
#[tauri::command]
pub async fn register_close_guard(window: WebviewWindow, app: AppHandle) {
    let guard = app.state::<CloseGuardState>();
    guard.mark_frontend_ready(window.label());
}

/// Unmarks the calling window's frontend unsaved-changes confirmation handler on unmount.
#[tauri::command]
pub async fn unregister_close_guard(window: WebviewWindow, app: AppHandle) {
    let guard = app.state::<CloseGuardState>();
    guard.unmark_frontend_ready(window.label());
}

/// Clears the pending close-confirmation flag when the user clicks Cancel in the unsaved modal.
#[tauri::command]
pub async fn cancel_close_window(window: WebviewWindow, app: AppHandle) {
    let guard = app.state::<CloseGuardState>();
    guard.clear_awaiting_confirm(window.label());
}

/// Confirms closing the calling window (or exiting the entire app when `full_exit` is `true`).
/// When `discard_unsaved` is `true` ("Don't Save"), clears dirty flags for the closed window's scope.
#[tauri::command]
pub async fn confirm_close_window(
    app: AppHandle,
    window: WebviewWindow,
    full_exit: bool,
    discard_unsaved: Option<bool>,
) {
    let label = window.label().to_string();
    let guard = app.state::<CloseGuardState>();
    guard.clear_awaiting_confirm(&label);
    if discard_unsaved.unwrap_or(false) {
        let state = app.state::<AppState>();
        let _ = state.clear_unsaved_for_window(&label);
    }
    if full_exit {
        tracing::info!("StatNova Desktop exiting cleanly after confirmation");
        trigger_clean_app_exit(app);
    } else {
        guard.mark_force_closing(&label);
        tauri::async_runtime::spawn(async move {
            let _ = window.hide();
            if window.destroy().is_err() {
                let _ = window.close();
            }
        });
    }
}

/// Opens a window of `kind` or brings it into focus if already open.
///
/// MUST remain `async` + `spawn_blocking` so `WebviewWindowBuilder::build()` never runs
/// on the Windows main UI thread (which causes a WebView2 deadlock).
#[tauri::command]
pub async fn open_window(
    app: AppHandle,
    kind: WindowKind,
) -> Result<WindowInfo, SerializedStatError> {
    tauri::async_runtime::spawn_blocking(move || open_or_focus_window(&app, kind))
        .await
        .map_err(|e| {
            SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
                "Worker task failed: {e}"
            )))
        })?
}

/// Focuses an existing window by its Tauri label.
#[tauri::command]
pub async fn focus_window(
    app: AppHandle,
    label: String,
) -> Result<WindowInfo, SerializedStatError> {
    tauri::async_runtime::spawn_blocking(move || focus_window_by_label(&app, &label))
        .await
        .map_err(|e| {
            SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
                "Worker task failed: {e}"
            )))
        })?
}

/// Lists all open desktop windows.
#[tauri::command]
pub async fn list_windows(app: AppHandle) -> Vec<WindowInfo> {
    list_open_windows(&app)
}

/// Exits the desktop application cleanly without deadlocking WebView2 IPC callbacks.
#[tauri::command]
pub async fn exit_app(app: AppHandle) {
    tracing::info!("StatNova Desktop exiting cleanly");
    trigger_clean_app_exit(app);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_guard_state_tracks_ready_force_confirm_and_exit() {
        let guard = CloseGuardState::default();
        assert!(!guard.is_exiting());
        assert!(!guard.is_frontend_ready("data-editor"));
        assert!(!guard.take_force_closing("data-editor"));
        assert!(!guard.take_awaiting_confirm("data-editor"));

        guard.mark_frontend_ready("data-editor");
        assert!(guard.is_frontend_ready("data-editor"));

        guard.mark_awaiting_confirm("data-editor");
        guard.clear_awaiting_confirm("data-editor");
        assert!(!guard.take_awaiting_confirm("data-editor"));

        guard.mark_awaiting_confirm("data-editor");
        assert!(guard.take_awaiting_confirm("data-editor"));
        assert!(!guard.take_awaiting_confirm("data-editor"));

        guard.mark_force_closing("data-editor");
        assert!(guard.take_force_closing("data-editor"));
        assert!(!guard.take_force_closing("data-editor"));

        guard.clear_window("data-editor");
        assert!(!guard.is_frontend_ready("data-editor"));

        guard.set_exiting(true);
        assert!(guard.is_exiting());
    }

    #[test]
    fn unsaved_items_for_window_clean_fresh_session_allows_immediate_close() {
        let state = AppState::new();
        let (scope, items, full_exit) = unsaved_items_for_window(&state, "data-editor");
        assert_eq!(scope, "all");
        assert!(items.is_empty());
        assert!(full_exit);

        let (out_scope, out_items, out_exit) = unsaved_items_for_window(&state, "output-viewer");
        assert_eq!(out_scope, "output");
        assert!(out_items.is_empty());
        assert!(!out_exit);

        let (syn_scope, syn_items, syn_exit) = unsaved_items_for_window(&state, "syntax-editor");
        assert_eq!(syn_scope, "syntax");
        assert!(syn_items.is_empty());
        assert!(!syn_exit);
    }

    #[test]
    fn clear_unsaved_for_window_clears_only_target_scope() {
        let state = AppState::new();
        let _ = state.update_syntax_content("DESCRIPTIVES VARIABLES=x.".to_string());
        assert_eq!(state.unsaved_summary().unwrap().syntax.len(), 1);

        // Clearing output-viewer scope must not clear syntax dirty flag.
        state.clear_unsaved_for_window("output-viewer").unwrap();
        assert_eq!(state.unsaved_summary().unwrap().syntax.len(), 1);

        // Clearing syntax-editor scope clears syntax dirty flag.
        state.clear_unsaved_for_window("syntax-editor").unwrap();
        assert!(state.unsaved_summary().unwrap().syntax.is_empty());
    }
}
