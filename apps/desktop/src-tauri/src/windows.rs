//! Multi-window lifecycle management (`DataEditor`, `OutputViewer`, `SyntaxEditor`).

use std::sync::{Mutex, OnceLock};

use stat_core::prelude::{DatasetSummary, SerializedStatError, StatError};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

use crate::events::emit_windows_changed;
use crate::state::{format_data_editor_title, WindowInfo, WindowKind};

fn window_create_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn window_spec(kind: WindowKind) -> (&'static str, &'static str, &'static str, f64, f64) {
    match kind {
        WindowKind::DataEditor => (
            "data-editor",
            "Untitled1 [DataSet1] - StatNova Data Editor",
            "index.html?window=data",
            1280.0,
            800.0,
        ),
        WindowKind::OutputViewer => (
            "output-viewer",
            "Output1 [Document1] - StatNova Viewer",
            "index.html?window=output",
            1050.0,
            740.0,
        ),
        WindowKind::SyntaxEditor => (
            "syntax-editor",
            "Syntax1 - StatNova Syntax Editor",
            "index.html?window=syntax",
            960.0,
            640.0,
        ),
    }
}

fn kind_from_label(label: &str) -> WindowKind {
    if label.starts_with("output-viewer") {
        WindowKind::OutputViewer
    } else if label.starts_with("syntax-editor") {
        WindowKind::SyntaxEditor
    } else {
        WindowKind::DataEditor
    }
}

fn map_tauri_err(err: tauri::Error) -> SerializedStatError {
    SerializedStatError::from(StatError::ComputationError(err.to_string()))
}

/// Lists all currently open Tauri webview windows.
pub fn list_open_windows(app: &AppHandle) -> Vec<WindowInfo> {
    let mut list: Vec<WindowInfo> = app
        .webview_windows()
        .into_iter()
        .map(|(label, win)| {
            let title = win.title().unwrap_or_else(|_| label.clone());
            let focused = win.is_focused().unwrap_or(false);
            WindowInfo {
                kind: kind_from_label(&label),
                label,
                title,
                focused,
            }
        })
        .collect();
    list.sort_by(|a, b| a.label.cmp(&b.label));
    list
}

/// Opens a window for `kind` if it does not exist yet, or brings it into focus.
///
/// IMPORTANT: Must only be called from an `async` Tauri command or background thread
/// (never from a synchronous command or main-thread event handler) to avoid the
/// Windows WebView2 `WebviewWindowBuilder::build()` deadlock.
pub fn open_or_focus_window(
    app: &AppHandle,
    kind: WindowKind,
) -> Result<WindowInfo, SerializedStatError> {
    let _create_guard = window_create_lock().lock().ok();
    let (label, default_title, url, width, height) = window_spec(kind);

    if let Some(existing) = app.get_webview_window(label) {
        let _ = existing.unminimize();
        let _ = existing.show();
        let _ = existing.set_focus();
        let title = existing
            .title()
            .unwrap_or_else(|_| default_title.to_string());
        let _ = emit_windows_changed(app);
        return Ok(WindowInfo {
            label: label.to_string(),
            kind,
            title,
            focused: true,
        });
    }

    let built = match WebviewWindowBuilder::new(app, label, WebviewUrl::App(url.into()))
        .title(default_title)
        .inner_size(width, height)
        .min_inner_size(760.0, 520.0)
        .resizable(true)
        .build()
    {
        Ok(w) => w,
        Err(err) => {
            if let Some(existing) = app.get_webview_window(label) {
                let _ = existing.unminimize();
                let _ = existing.show();
                let _ = existing.set_focus();
                existing
            } else {
                return Err(map_tauri_err(err));
            }
        }
    };

    let _ = built.set_focus();
    let title = built.title().unwrap_or_else(|_| default_title.to_string());
    let _ = emit_windows_changed(app);

    Ok(WindowInfo {
        label: label.to_string(),
        kind,
        title,
        focused: true,
    })
}

/// Focuses an already-open window by its label.
pub fn focus_window_by_label(
    app: &AppHandle,
    label: &str,
) -> Result<WindowInfo, SerializedStatError> {
    let win = app.get_webview_window(label).ok_or_else(|| {
        SerializedStatError::from(StatError::InvalidParameter {
            name: "label".to_string(),
            reason: format!("window '{label}' is not open"),
        })
    })?;
    let _ = win.unminimize();
    let _ = win.show();
    win.set_focus().map_err(map_tauri_err)?;
    let title = win.title().unwrap_or_else(|_| label.to_string());
    emit_windows_changed(app)?;
    Ok(WindowInfo {
        label: label.to_string(),
        kind: kind_from_label(label),
        title,
        focused: true,
    })
}

/// Updates the `data-editor` window title to reflect the active dataset & file name.
pub fn sync_data_editor_title(app: &AppHandle, summary: Option<&DatasetSummary>) {
    if let Some(win) = app.get_webview_window("data-editor") {
        let title = format_data_editor_title(summary);
        let _ = win.set_title(&title);
    }
}
