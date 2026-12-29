//! Tauri IPC commands for Stage 12 Custom Dialog Builder, Offline Extension Hub,
//! and Engine Health Diagnostics.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use stat_core::prelude::{SerializedStatError, StatError};
use stat_syntax::{detect_script_runtimes, ExecutionResult, RuntimeStatusReport};
use tauri::{AppHandle, Manager, State};

use crate::events::{
    emit_data_mutated, emit_dataset_changed, emit_output_changed, emit_status_message, StatusLevel,
};
use crate::state::AppState;

/// Supported input controls in a user-defined Custom Dialog (`.sncd.json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CustomControlKind {
    VarSingle,
    VarMulti,
    Numeric,
    Text,
    Select,
    Checkbox,
}

/// One control field inside a [`CustomDialogSpec`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomControlSpec {
    pub key: String,
    pub label: String,
    pub kind: CustomControlKind,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub default_value: Option<String>,
    #[serde(default)]
    pub options: Vec<String>,
}

/// Execution engine for a Custom Dialog template.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CustomDialogExecutionMode {
    SpssSyntax,
    Python3,
    R,
}

/// Portable Custom Dialog definition persisted in `app_data_dir/extensions/` and `.sncd.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomDialogSpec {
    pub id: String,
    pub title: String,
    pub category: String,
    pub description: String,
    pub controls: Vec<CustomControlSpec>,
    pub execution_mode: CustomDialogExecutionMode,
    /// Template containing `{{key}}` placeholders substituted before execution.
    pub template: String,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
}

fn default_enabled() -> bool {
    true
}

/// Engine health summary returned to `Help > Check Engine Health`.
#[derive(Debug, Clone, Serialize)]
pub struct EngineHealthReport {
    pub app_version: String,
    pub total_procedures: usize,
    pub base_procedures: usize,
    pub glm_procedures: usize,
    pub ml_procedures: usize,
    pub addons_procedures: usize,
    pub open_datasets: usize,
    pub runtimes: RuntimeStatusReport,
}

fn extensions_store_path(app: &AppHandle) -> Result<PathBuf, SerializedStatError> {
    let base = app
        .path()
        .app_data_dir()
        .unwrap_or_else(|_| std::env::temp_dir().join("statnova"));
    let dir = base.join("extensions");
    fs::create_dir_all(&dir).map_err(|e| {
        SerializedStatError::from(StatError::ComputationError(format!(
            "Failed to create extensions directory: {e}"
        )))
    })?;
    Ok(dir.join("custom_dialogs.json"))
}

fn read_all_dialogs(app: &AppHandle) -> Result<Vec<CustomDialogSpec>, SerializedStatError> {
    let path = extensions_store_path(app)?;
    if !path.exists() {
        return Ok(Vec::new());
    }
    let raw = fs::read_to_string(&path).map_err(|e| {
        SerializedStatError::from(StatError::ComputationError(format!(
            "Failed to read custom_dialogs.json: {e}"
        )))
    })?;
    let list: Vec<CustomDialogSpec> = serde_json::from_str(&raw).unwrap_or_default();
    Ok(list)
}

fn write_all_dialogs(
    app: &AppHandle,
    dialogs: &[CustomDialogSpec],
) -> Result<(), SerializedStatError> {
    let path = extensions_store_path(app)?;
    let raw = serde_json::to_string_pretty(dialogs).map_err(|e| {
        SerializedStatError::from(StatError::ComputationError(format!(
            "Failed to serialize custom dialogs: {e}"
        )))
    })?;
    fs::write(&path, raw).map_err(|e| {
        SerializedStatError::from(StatError::ComputationError(format!(
            "Failed to write custom_dialogs.json: {e}"
        )))
    })?;
    Ok(())
}

/// Lists all installed offline Custom Dialogs.
#[tauri::command]
pub fn list_custom_dialogs(app: AppHandle) -> Result<Vec<CustomDialogSpec>, SerializedStatError> {
    read_all_dialogs(&app)
}

/// Installs or updates a Custom Dialog in `app_data_dir/extensions/`.
#[tauri::command]
pub fn save_custom_dialog(
    app: AppHandle,
    dialog: CustomDialogSpec,
) -> Result<Vec<CustomDialogSpec>, SerializedStatError> {
    if dialog.id.trim().is_empty() || dialog.title.trim().is_empty() {
        return Err(SerializedStatError::from(StatError::InvalidParameter {
            name: "dialog".into(),
            reason: "Custom dialog id and title must not be empty".into(),
        }));
    }
    let mut list = read_all_dialogs(&app)?;
    if let Some(existing) = list.iter_mut().find(|d| d.id == dialog.id) {
        *existing = dialog.clone();
    } else {
        list.push(dialog.clone());
    }
    write_all_dialogs(&app, &list)?;
    emit_status_message(
        &app,
        format!("Saved custom dialog '{}'", dialog.title),
        StatusLevel::Info,
    )?;
    Ok(list)
}

/// Removes an installed Custom Dialog by ID.
#[tauri::command]
pub fn delete_custom_dialog(
    app: AppHandle,
    dialog_id: String,
) -> Result<Vec<CustomDialogSpec>, SerializedStatError> {
    let mut list = read_all_dialogs(&app)?;
    list.retain(|d| d.id != dialog_id);
    write_all_dialogs(&app, &list)?;
    Ok(list)
}

/// Enables or disables an installed Custom Dialog by ID.
#[tauri::command]
pub fn toggle_custom_dialog(
    app: AppHandle,
    dialog_id: String,
    enabled: bool,
) -> Result<Vec<CustomDialogSpec>, SerializedStatError> {
    let mut list = read_all_dialogs(&app)?;
    if let Some(item) = list.iter_mut().find(|d| d.id == dialog_id) {
        item.enabled = enabled;
    }
    write_all_dialogs(&app, &list)?;
    Ok(list)
}

/// Imports a `.sncd.json` Custom Dialog file from disk.
#[tauri::command]
pub fn import_custom_dialog_file(
    app: AppHandle,
    path: String,
) -> Result<Vec<CustomDialogSpec>, SerializedStatError> {
    let raw = fs::read_to_string(&path).map_err(|e| {
        SerializedStatError::from(StatError::ComputationError(format!(
            "Failed to read '{path}': {e}"
        )))
    })?;
    let dialog: CustomDialogSpec = serde_json::from_str(&raw).map_err(|e| {
        SerializedStatError::from(StatError::InvalidParameter {
            name: "path".into(),
            reason: format!("Invalid .sncd.json file: {e}"),
        })
    })?;
    save_custom_dialog(app, dialog)
}

/// Exports an installed Custom Dialog to a `.sncd.json` file on disk.
#[tauri::command]
pub fn export_custom_dialog_file(
    app: AppHandle,
    dialog_id: String,
    path: String,
) -> Result<(), SerializedStatError> {
    let list = read_all_dialogs(&app)?;
    let dialog = list
        .into_iter()
        .find(|d| d.id == dialog_id)
        .ok_or_else(|| {
            SerializedStatError::from(StatError::InvalidParameter {
                name: "dialog_id".into(),
                reason: format!("Custom dialog '{dialog_id}' not found"),
            })
        })?;
    let raw = serde_json::to_string_pretty(&dialog).map_err(|e| {
        SerializedStatError::from(StatError::ComputationError(format!(
            "Serialization error: {e}"
        )))
    })?;
    fs::write(&path, raw).map_err(|e| {
        SerializedStatError::from(StatError::ComputationError(format!(
            "Failed to write '{path}': {e}"
        )))
    })?;
    Ok(())
}

/// Renders a Custom Dialog's `{{key}}` template and runs it through SPSS Syntax, Python3, or R.
#[tauri::command]
pub fn run_custom_dialog(
    app: AppHandle,
    state: State<'_, AppState>,
    dialog_id: String,
    values: HashMap<String, String>,
) -> Result<ExecutionResult, SerializedStatError> {
    let list = read_all_dialogs(&app)?;
    let dialog = list
        .into_iter()
        .find(|d| d.id == dialog_id)
        .ok_or_else(|| {
            SerializedStatError::from(StatError::InvalidParameter {
                name: "dialog_id".into(),
                reason: format!("Custom dialog '{dialog_id}' not found"),
            })
        })?;

    let mut rendered = dialog.template.clone();
    for (k, v) in &values {
        rendered = rendered.replace(&format!("{{{{{k}}}}}"), v);
    }

    let script = match dialog.execution_mode {
        CustomDialogExecutionMode::SpssSyntax => rendered,
        CustomDialogExecutionMode::Python3 => {
            format!("BEGIN PROGRAM PYTHON3.\n{rendered}\nEND PROGRAM.")
        }
        CustomDialogExecutionMode::R => format!("BEGIN PROGRAM R.\n{rendered}\nEND PROGRAM."),
    };

    let (exec_res, mutated) = state.run_syntax_script(&script)?;
    if let Some((ds_id, ver)) = mutated {
        emit_data_mutated(&app, ds_id, ver)?;
    }
    emit_dataset_changed(&app, &state)?;
    emit_output_changed(&app, &state)?;
    emit_status_message(
        &app,
        format!("Custom dialog '{}' executed", dialog.title),
        StatusLevel::Info,
    )?;
    Ok(exec_res)
}

/// Returns live engine diagnostics (registered procedure counts, runtimes, datasets).
#[tauri::command]
pub fn get_engine_health(
    state: State<'_, AppState>,
) -> Result<EngineHealthReport, SerializedStatError> {
    let procs = state.list_registered_procedures()?;
    let base_procedures = procs.iter().filter(|p| p.id.starts_with("base.")).count();
    let glm_procedures = procs.iter().filter(|p| p.id.starts_with("glm.")).count();
    let ml_procedures = procs.iter().filter(|p| p.id.starts_with("ml.")).count();
    let addons_procedures = procs.iter().filter(|p| p.id.starts_with("addons.")).count();
    let snap = state.snapshot(Vec::new())?;
    let cfg = state.get_script_bridge_config()?;
    let runtimes = detect_script_runtimes(&cfg);

    Ok(EngineHealthReport {
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        total_procedures: procs.len(),
        base_procedures,
        glm_procedures,
        ml_procedures,
        addons_procedures,
        open_datasets: snap.open_datasets.len(),
        runtimes,
    })
}
