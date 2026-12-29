//! Interactive Data View & Variable View IPC commands with Undo/Redo support.

use serde::{Deserialize, Serialize};
use stat_core::prelude::{
    BulkPasteResult, DatasetPage, FindMatch, FindOptions, SerializedStatError, VariableMetadata,
    VariableType,
};
use tauri::{AppHandle, Manager, State};

use crate::events::{emit_data_mutated, emit_dataset_changed, emit_status_message, StatusLevel};
use crate::state::{ActiveSessionSnapshot, AppState};
use crate::windows::list_open_windows;

/// Payload returned after pasting a clipboard matrix into the Data View.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BulkPasteResponse {
    /// Paste statistics and per-cell warnings.
    pub result: BulkPasteResult,
    /// Updated session snapshot (row/var counts and undo state).
    pub snapshot: ActiveSessionSnapshot,
}

/// Payload returned after running Replace / Replace All.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplaceResponse {
    /// Number of cells replaced.
    pub replaced_count: usize,
    /// Next match to highlight (when replacing one at a time).
    pub next_match: Option<FindMatch>,
    /// Updated session snapshot.
    pub snapshot: ActiveSessionSnapshot,
}

fn emit_and_snapshot(
    app: &AppHandle,
    state: &AppState,
    mutated: Option<(uuid::Uuid, u64)>,
) -> Result<ActiveSessionSnapshot, SerializedStatError> {
    if let Some((dataset_id, version)) = mutated {
        emit_data_mutated(app, dataset_id, version)?;
    }
    emit_dataset_changed(app, state)?;
    state.snapshot(list_open_windows(app))
}

/// Returns the ordered variable definitions for the active dataset (Variable View).
#[tauri::command]
pub fn get_variable_definitions(
    state: State<'_, AppState>,
) -> Result<Vec<VariableMetadata>, SerializedStatError> {
    state.active_variables()
}

/// Returns a virtual-scrolled window of rows respecting `show_value_labels`.
#[tauri::command]
pub async fn get_data_page(
    app: AppHandle,
    offset: usize,
    limit: usize,
) -> Result<DatasetPage, SerializedStatError> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        state.preview_page(offset, limit)
    })
    .await
    .map_err(|e| {
        SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
            "Worker task failed: {e}"
        )))
    })?
}

/// Sets a single cell by `(row_index, var_name)`.
#[tauri::command]
pub fn set_cell_value(
    app: AppHandle,
    state: State<'_, AppState>,
    row_index: usize,
    var_name: String,
    raw_value: Option<String>,
) -> Result<ActiveSessionSnapshot, SerializedStatError> {
    let mutated = state.set_cell_value(row_index, &var_name, raw_value)?;
    emit_and_snapshot(&app, &state, Some(mutated))
}

/// Sets a single cell by `(row_index, col_index)`, creating phantom variables automatically.
#[tauri::command]
pub fn set_cell_by_col_index(
    app: AppHandle,
    state: State<'_, AppState>,
    row_index: usize,
    col_index: usize,
    raw_value: Option<String>,
) -> Result<ActiveSessionSnapshot, SerializedStatError> {
    let mutated = state.set_cell_by_col_index(row_index, col_index, raw_value)?;
    emit_and_snapshot(&app, &state, Some(mutated))
}

/// Pastes a rectangular text matrix starting at `(start_row, start_col)`.
#[tauri::command]
pub fn bulk_paste_cells(
    app: AppHandle,
    state: State<'_, AppState>,
    start_row: usize,
    start_col: usize,
    matrix: Vec<Vec<String>>,
) -> Result<BulkPasteResponse, SerializedStatError> {
    let (result, dataset_id, version) = state.bulk_paste_cells(start_row, start_col, matrix)?;
    let snapshot = emit_and_snapshot(&app, &state, Some((dataset_id, version)))?;
    Ok(BulkPasteResponse { result, snapshot })
}

/// Clears selected cells to system-missing (`null`).
#[tauri::command]
pub fn clear_selected_cells(
    app: AppHandle,
    state: State<'_, AppState>,
    cells: Vec<(usize, String)>,
) -> Result<ActiveSessionSnapshot, SerializedStatError> {
    let mutated = state.clear_selected_cells(cells)?;
    emit_and_snapshot(&app, &state, Some(mutated))
}

/// Inserts `count` empty cases at `at_row`.
#[tauri::command]
pub fn insert_cases(
    app: AppHandle,
    state: State<'_, AppState>,
    at_row: usize,
    count: usize,
) -> Result<ActiveSessionSnapshot, SerializedStatError> {
    let mutated = state.insert_cases(at_row, count)?;
    emit_and_snapshot(&app, &state, Some(mutated))
}

/// Deletes the specified case row indices.
#[tauri::command]
pub fn delete_cases(
    app: AppHandle,
    state: State<'_, AppState>,
    row_indices: Vec<usize>,
) -> Result<ActiveSessionSnapshot, SerializedStatError> {
    let mutated = state.delete_cases(row_indices)?;
    emit_and_snapshot(&app, &state, Some(mutated))
}

/// Inserts a new variable at `at_index` (defaults to end).
#[tauri::command]
pub fn insert_variable(
    app: AppHandle,
    state: State<'_, AppState>,
    at_index: Option<usize>,
    name: Option<String>,
) -> Result<ActiveSessionSnapshot, SerializedStatError> {
    let mutated = state.insert_variable(at_index, name)?;
    emit_and_snapshot(&app, &state, Some(mutated))
}

/// Deletes a variable and cleans up dangling dictionary references.
#[tauri::command]
pub fn delete_variable(
    app: AppHandle,
    state: State<'_, AppState>,
    var_name: String,
) -> Result<ActiveSessionSnapshot, SerializedStatError> {
    let mutated = state.delete_variable(&var_name)?;
    emit_and_snapshot(&app, &state, Some(mutated))
}

/// Renames a variable in place while preserving column order.
#[tauri::command]
pub fn rename_variable(
    app: AppHandle,
    state: State<'_, AppState>,
    old_name: String,
    new_name: String,
) -> Result<ActiveSessionSnapshot, SerializedStatError> {
    let mutated = state.rename_variable(&old_name, &new_name)?;
    emit_and_snapshot(&app, &state, Some(mutated))
}

/// Updates non-name properties of a variable (Label, Values, Missing, Align, Measure, Role, etc.).
#[tauri::command]
pub fn update_variable_metadata(
    app: AppHandle,
    state: State<'_, AppState>,
    var_name: String,
    metadata: VariableMetadata,
) -> Result<ActiveSessionSnapshot, SerializedStatError> {
    let mutated = state.update_variable_metadata(&var_name, metadata)?;
    emit_and_snapshot(&app, &state, Some(mutated))
}

/// Converts a variable's type, width, and decimals safely.
#[tauri::command]
pub fn change_variable_type(
    app: AppHandle,
    state: State<'_, AppState>,
    var_name: String,
    var_type: VariableType,
    width: u32,
    decimals: u8,
) -> Result<ActiveSessionSnapshot, SerializedStatError> {
    let mutated = state.change_variable_type(&var_name, var_type, width, decimals)?;
    emit_and_snapshot(&app, &state, Some(mutated))
}

/// Reorders dataset variables to match `ordered_names`.
#[tauri::command]
pub fn reorder_variables(
    app: AppHandle,
    state: State<'_, AppState>,
    ordered_names: Vec<String>,
) -> Result<ActiveSessionSnapshot, SerializedStatError> {
    let mutated = state.reorder_variables(&ordered_names)?;
    emit_and_snapshot(&app, &state, Some(mutated))
}

/// Searches for the next cell matching `options`.
#[tauri::command]
pub fn find_in_dataset(
    state: State<'_, AppState>,
    options: FindOptions,
    from_row: usize,
    from_col: usize,
) -> Result<Option<FindMatch>, SerializedStatError> {
    state.find_in_dataset(&options, from_row, from_col)
}

/// Replaces one match or all matches in the active dataset.
#[tauri::command]
pub fn replace_in_dataset(
    app: AppHandle,
    state: State<'_, AppState>,
    options: FindOptions,
    replacement: String,
    replace_all: bool,
    current_row: usize,
    current_col: usize,
) -> Result<ReplaceResponse, SerializedStatError> {
    let outcome = state.replace_in_dataset(
        &options,
        &replacement,
        replace_all,
        current_row,
        current_col,
    )?;
    let snapshot = emit_and_snapshot(&app, &state, outcome.mutated)?;
    Ok(ReplaceResponse {
        replaced_count: outcome.replaced_count,
        next_match: outcome.next_match,
        snapshot,
    })
}

/// Undoes the most recent Data Editor action on the active dataset.
#[tauri::command]
pub fn undo_edit(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ActiveSessionSnapshot, SerializedStatError> {
    let mutated = state.undo_edit()?.map(|(id, ver, _)| (id, ver));
    emit_and_snapshot(&app, &state, mutated)
}

/// Re-applies the most recently undone Data Editor action on the active dataset.
#[tauri::command]
pub fn redo_edit(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ActiveSessionSnapshot, SerializedStatError> {
    let mutated = state.redo_edit()?.map(|(id, ver, _)| (id, ver));
    emit_and_snapshot(&app, &state, mutated)
}

/// Loads the built-in 50-case Indonesian student research sample dataset.
#[tauri::command]
pub async fn load_sample_dataset(
    app: AppHandle,
) -> Result<ActiveSessionSnapshot, SerializedStatError> {
    let app_clone = app.clone();
    let summary = tauri::async_runtime::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        state.load_sample_dataset()
    })
    .await
    .map_err(|e| {
        SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
            "Worker task failed: {e}"
        )))
    })??;
    let state = app.state::<AppState>();
    emit_status_message(
        &app,
        format!(
            "Loaded sample dataset '{}' ({} cases, {} variables)",
            summary.name, summary.row_count, summary.var_count
        ),
        StatusLevel::Info,
    )?;
    emit_and_snapshot(&app, &state, Some((summary.id, 1)))
}
