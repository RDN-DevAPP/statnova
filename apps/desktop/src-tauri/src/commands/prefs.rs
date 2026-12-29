//! UI preferences and recent files IPC commands.

use stat_core::prelude::SerializedStatError;
use tauri::{AppHandle, State};

use crate::events::{emit_dataset_changed, emit_prefs_changed};
use crate::state::{AppState, RecentFileEntry, UiPreferences, UiPreferencesPatch};

/// Returns the current UI preferences.
#[tauri::command]
pub fn get_ui_prefs(state: State<'_, AppState>) -> Result<UiPreferences, SerializedStatError> {
    state.get_prefs()
}

/// Applies a partial patch to UI preferences and notifies all windows.
#[tauri::command]
pub fn update_ui_prefs(
    app: AppHandle,
    state: State<'_, AppState>,
    patch: UiPreferencesPatch,
) -> Result<UiPreferences, SerializedStatError> {
    let updated = state.update_prefs(patch)?;
    emit_prefs_changed(&app, &updated)?;
    emit_dataset_changed(&app, &state)?;
    Ok(updated)
}

/// Toggles `show_value_labels` across all windows.
#[tauri::command]
pub fn toggle_value_labels(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<UiPreferences, SerializedStatError> {
    let updated = state.toggle_value_labels()?;
    emit_prefs_changed(&app, &updated)?;
    emit_dataset_changed(&app, &state)?;
    Ok(updated)
}

/// Returns the list of recently opened data files.
#[tauri::command]
pub fn get_recent_files(
    state: State<'_, AppState>,
) -> Result<Vec<RecentFileEntry>, SerializedStatError> {
    state.recent_files()
}
