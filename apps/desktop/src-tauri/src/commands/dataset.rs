//! Dataset session & preview IPC commands.

use stat_core::prelude::{DatasetPage, DatasetSummary, SerializedStatError, VariableMetadata};
use tauri::{AppHandle, State};

use crate::events::emit_dataset_changed;
use crate::state::{ActiveSessionSnapshot, AppState};
use crate::windows::list_open_windows;

/// Returns the complete active session snapshot (datasets, prefs, recent files, windows).
#[tauri::command]
pub fn get_session_snapshot(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ActiveSessionSnapshot, SerializedStatError> {
    state.snapshot(list_open_windows(&app))
}

/// Creates a new empty dataset (`DataSet{N}`) and activates it.
#[tauri::command]
pub fn new_dataset(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<DatasetSummary, SerializedStatError> {
    let summary = state.new_dataset()?;
    emit_dataset_changed(&app, &state)?;
    Ok(summary)
}

/// Switches the active dataset in the Data Editor.
#[tauri::command]
pub fn set_active_dataset(
    app: AppHandle,
    state: State<'_, AppState>,
    dataset_id: String,
) -> Result<DatasetSummary, SerializedStatError> {
    let summary = state.set_active_dataset(&dataset_id)?;
    emit_dataset_changed(&app, &state)?;
    Ok(summary)
}

/// Closes an open dataset.
#[tauri::command]
pub fn close_dataset(
    app: AppHandle,
    state: State<'_, AppState>,
    dataset_id: String,
) -> Result<Option<DatasetSummary>, SerializedStatError> {
    let summary = state.close_dataset(&dataset_id)?;
    emit_dataset_changed(&app, &state)?;
    Ok(summary)
}

/// Returns a virtual-scrolled slice of the active dataset using `Dataset::slice_page`.
#[tauri::command]
pub fn get_dataset_preview_page(
    state: State<'_, AppState>,
    offset: usize,
    limit: usize,
) -> Result<DatasetPage, SerializedStatError> {
    state.preview_page(offset, limit)
}

/// Returns ordered variable metadata for the active dataset (Variable View preview).
#[tauri::command]
pub fn get_variable_metadata_list(
    state: State<'_, AppState>,
) -> Result<Vec<VariableMetadata>, SerializedStatError> {
    state.active_variables()
}
