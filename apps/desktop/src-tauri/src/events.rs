//! Cross-window Tauri event names and emission helpers.

use serde::Serialize;
use stat_core::prelude::{ProcedureOutput, SerializedStatError, StatError};
use tauri::{AppHandle, Emitter};
use uuid::Uuid;

use crate::state::{AppState, SyntaxDocument, UiPreferences};
use crate::windows::{list_open_windows, sync_data_editor_title};

/// Emitted whenever datasets, active dataset selection, or recent files change.
pub const EVENT_DATASET_CHANGED: &str = "statnova://dataset-changed";
/// Emitted whenever UI preferences (theme, value labels, gridlines, output mode) change.
pub const EVENT_PREFS_CHANGED: &str = "statnova://prefs-changed";
/// Emitted whenever the list/focus of open windows changes.
pub const EVENT_WINDOWS_CHANGED: &str = "statnova://windows-changed";
/// Emitted for transient status bar or toast notifications.
pub const EVENT_STATUS_MESSAGE: &str = "statnova://status-message";
/// Emitted whenever cells, cases, or variable metadata mutate so grids refresh smoothly.
pub const EVENT_DATA_MUTATED: &str = "statnova://data-mutated";
/// Emitted whenever the active syntax document is opened, created, saved, or updated.
pub const EVENT_SYNTAX_CHANGED: &str = "statnova://syntax-changed";
/// Emitted when a dialog Paste button appends syntax into the Syntax Editor.
pub const EVENT_SYNTAX_PASTED: &str = "statnova://syntax-pasted";
/// Emitted when syntax execution or a procedure appends items to the Output Viewer log.
pub const EVENT_OUTPUT_APPENDED: &str = "statnova://output-appended";
/// Emitted whenever the active OutputDocument changes (append, pivot edit, workbook edit, undo/redo).
pub const EVENT_OUTPUT_CHANGED: &str = "statnova://output-changed";

/// Severity level for status bar / toast notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StatusLevel {
    /// Informational message.
    Info,
    /// Non-fatal warning.
    Warning,
    /// Error notification.
    Error,
}

/// Payload emitted on [`EVENT_STATUS_MESSAGE`].
#[derive(Debug, Clone, Serialize)]
pub struct StatusMessagePayload {
    /// Human-readable message.
    pub message: String,
    /// Severity level.
    pub level: StatusLevel,
}

/// Payload emitted on [`EVENT_DATA_MUTATED`].
#[derive(Debug, Clone, Serialize)]
pub struct DataMutatedPayload {
    /// Mutated dataset id.
    pub dataset_id: Uuid,
    /// Monotonically increasing mutation version counter.
    pub version: u64,
}

/// Payload emitted on [`EVENT_SYNTAX_PASTED`].
#[derive(Debug, Clone, Serialize)]
pub struct SyntaxPastedPayload {
    /// Updated syntax document after appending the pasted snippet.
    pub document: SyntaxDocument,
    /// 1-based start line of the inserted snippet.
    pub inserted_from_line: usize,
    /// 1-based end line of the inserted snippet.
    pub inserted_to_line: usize,
}

fn map_emit_err(err: tauri::Error) -> SerializedStatError {
    SerializedStatError::from(StatError::ComputationError(err.to_string()))
}

/// Updates the Data Editor window title and broadcasts [`EVENT_DATASET_CHANGED`] to all windows.
pub fn emit_dataset_changed(app: &AppHandle, state: &AppState) -> Result<(), SerializedStatError> {
    let windows = list_open_windows(app);
    let snapshot = state.snapshot(windows)?;
    sync_data_editor_title(app, snapshot.active_dataset.as_ref());
    app.emit(EVENT_DATASET_CHANGED, &snapshot)
        .map_err(map_emit_err)
}

/// Broadcasts [`EVENT_PREFS_CHANGED`] to all windows.
pub fn emit_prefs_changed(
    app: &AppHandle,
    prefs: &UiPreferences,
) -> Result<(), SerializedStatError> {
    app.emit(EVENT_PREFS_CHANGED, prefs).map_err(map_emit_err)
}

/// Broadcasts [`EVENT_WINDOWS_CHANGED`] to all windows.
pub fn emit_windows_changed(app: &AppHandle) -> Result<(), SerializedStatError> {
    let windows = list_open_windows(app);
    app.emit(EVENT_WINDOWS_CHANGED, &windows)
        .map_err(map_emit_err)
}

/// Broadcasts [`EVENT_STATUS_MESSAGE`] to all windows.
pub fn emit_status_message(
    app: &AppHandle,
    message: impl Into<String>,
    level: StatusLevel,
) -> Result<(), SerializedStatError> {
    let payload = StatusMessagePayload {
        message: message.into(),
        level,
    };
    app.emit(EVENT_STATUS_MESSAGE, payload)
        .map_err(map_emit_err)
}

/// Broadcasts [`EVENT_DATA_MUTATED`] to all windows so virtual grids refresh their caches.
pub fn emit_data_mutated(
    app: &AppHandle,
    dataset_id: Uuid,
    version: u64,
) -> Result<(), SerializedStatError> {
    let payload = DataMutatedPayload {
        dataset_id,
        version,
    };
    app.emit(EVENT_DATA_MUTATED, payload).map_err(map_emit_err)
}

/// Broadcasts [`EVENT_SYNTAX_CHANGED`] to all windows.
pub fn emit_syntax_changed(
    app: &AppHandle,
    doc: &SyntaxDocument,
) -> Result<(), SerializedStatError> {
    app.emit(EVENT_SYNTAX_CHANGED, doc).map_err(map_emit_err)
}

/// Broadcasts [`EVENT_SYNTAX_PASTED`] to all windows so Syntax Editor scrolls & highlights the pasted block.
pub fn emit_syntax_pasted(
    app: &AppHandle,
    document: SyntaxDocument,
    inserted_from_line: usize,
    inserted_to_line: usize,
) -> Result<(), SerializedStatError> {
    let payload = SyntaxPastedPayload {
        document,
        inserted_from_line,
        inserted_to_line,
    };
    app.emit(EVENT_SYNTAX_PASTED, payload).map_err(map_emit_err)
}

/// Broadcasts [`EVENT_OUTPUT_APPENDED`] to all windows so Output Viewer renders new outputs.
pub fn emit_output_appended(
    app: &AppHandle,
    outputs: &[ProcedureOutput],
) -> Result<(), SerializedStatError> {
    app.emit(EVENT_OUTPUT_APPENDED, outputs)
        .map_err(map_emit_err)
}

/// Broadcasts [`EVENT_OUTPUT_CHANGED`] with the full active [`crate::state::OutputDocumentSnapshot`].
pub fn emit_output_changed(app: &AppHandle, state: &AppState) -> Result<(), SerializedStatError> {
    let snap = state.output_snapshot()?;
    app.emit(EVENT_OUTPUT_CHANGED, &snap).map_err(map_emit_err)
}
