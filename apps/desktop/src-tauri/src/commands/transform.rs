//! IPC commands for Menu `Transform` operations backed by `stat-transform`.

use serde::{Deserialize, Serialize};
use stat_core::prelude::SerializedStatError;
use stat_transform::{
    automatic_recode, compute_variable, count_values_within_cases, create_dummy_variables,
    optimal_binning, rank_cases, recode_into_different, recode_into_same, replace_missing_values,
    shift_values, visual_binning, AutoRecodeConfig, ComputeConfig, CountValuesConfig,
    DummyVarsConfig, OptimalBinningConfig, RankCasesConfig, RecodeDifferentConfig,
    RecodeSameConfig, ReplaceMissingConfig, ShiftValuesConfig, TransformReport,
    VisualBinningConfig,
};
use tauri::{AppHandle, State};

use crate::events::{emit_data_mutated, emit_dataset_changed, emit_status_message, StatusLevel};
use crate::state::{ActiveSessionSnapshot, AppState};
use crate::windows::list_open_windows;

/// Standard response payload for Transform & Data operations.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransformCommandResponse {
    /// Updated session snapshot (including `can_undo`/`can_redo` and `data_version`).
    pub snapshot: ActiveSessionSnapshot,
    /// Structured execution report.
    pub report: TransformReport,
}

/// Response returned by live expression validation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExpressionValidationResponse {
    /// `true` if syntax, functions, and variable references are all valid.
    pub valid: bool,
    /// Referenced variable names detected in the expression.
    pub referenced_variables: Vec<String>,
    /// Error message when `valid == false`.
    pub error: Option<String>,
}

pub(crate) fn finalize_transform(
    app: &AppHandle,
    state: &AppState,
    report: TransformReport,
    mutated: Option<(uuid::Uuid, u64)>,
) -> Result<TransformCommandResponse, SerializedStatError> {
    if let Some((dataset_id, version)) = mutated {
        emit_data_mutated(app, dataset_id, version)?;
    }
    emit_dataset_changed(app, state)?;
    emit_status_message(app, report.summary.clone(), StatusLevel::Info)?;
    let snapshot = state.snapshot(list_open_windows(app))?;
    Ok(TransformCommandResponse { snapshot, report })
}

/// Live-validates an SPSS expression against the active dataset.
#[tauri::command]
pub fn transform_validate_expression(
    state: State<'_, AppState>,
    expression: String,
) -> Result<ExpressionValidationResponse, SerializedStatError> {
    match state.validate_active_expression(&expression) {
        Ok(refs) => Ok(ExpressionValidationResponse {
            valid: true,
            referenced_variables: refs,
            error: None,
        }),
        Err(err) => Ok(ExpressionValidationResponse {
            valid: false,
            referenced_variables: Vec::new(),
            error: Some(err.message),
        }),
    }
}

/// Computes a new or existing variable from an SPSS expression.
#[tauri::command]
pub fn transform_compute_variable(
    app: AppHandle,
    state: State<'_, AppState>,
    config: ComputeConfig,
) -> Result<TransformCommandResponse, SerializedStatError> {
    let label = format!("Compute {}", config.target_variable);
    let (report, id, ver) = state.mutate_active_with_undo(
        label,
        |r: &TransformReport| r.summary.clone(),
        |ds| compute_variable(ds, &config),
    )?;
    finalize_transform(&app, &state, report, Some((id, ver)))
}

/// Counts value occurrences across variables within each case.
#[tauri::command]
pub fn transform_count_values(
    app: AppHandle,
    state: State<'_, AppState>,
    config: CountValuesConfig,
) -> Result<TransformCommandResponse, SerializedStatError> {
    let label = format!("Count into {}", config.target_variable);
    let (report, id, ver) = state.mutate_active_with_undo(
        label,
        |r: &TransformReport| r.summary.clone(),
        |ds| count_values_within_cases(ds, &config),
    )?;
    finalize_transform(&app, &state, report, Some((id, ver)))
}

/// Creates a lagged or led variable.
#[tauri::command]
pub fn transform_shift_values(
    app: AppHandle,
    state: State<'_, AppState>,
    config: ShiftValuesConfig,
) -> Result<TransformCommandResponse, SerializedStatError> {
    let label = format!(
        "Shift {} -> {}",
        config.source_variable, config.target_variable
    );
    let (report, id, ver) = state.mutate_active_with_undo(
        label,
        |r: &TransformReport| r.summary.clone(),
        |ds| shift_values(ds, &config),
    )?;
    finalize_transform(&app, &state, report, Some((id, ver)))
}

/// Replaces missing values into new imputed variables.
#[tauri::command]
pub fn transform_replace_missing(
    app: AppHandle,
    state: State<'_, AppState>,
    config: ReplaceMissingConfig,
) -> Result<TransformCommandResponse, SerializedStatError> {
    let (report, id, ver) = state.mutate_active_with_undo(
        "Replace Missing Values",
        |r: &TransformReport| r.summary.clone(),
        |ds| replace_missing_values(ds, &config),
    )?;
    finalize_transform(&app, &state, report, Some((id, ver)))
}

/// Recodes variables in place.
#[tauri::command]
pub fn transform_recode_same(
    app: AppHandle,
    state: State<'_, AppState>,
    config: RecodeSameConfig,
) -> Result<TransformCommandResponse, SerializedStatError> {
    let (report, id, ver) = state.mutate_active_with_undo(
        "Recode into Same Variables",
        |r: &TransformReport| r.summary.clone(),
        |ds| recode_into_same(ds, &config),
    )?;
    finalize_transform(&app, &state, report, Some((id, ver)))
}

/// Recodes variables into different output variables.
#[tauri::command]
pub fn transform_recode_different(
    app: AppHandle,
    state: State<'_, AppState>,
    config: RecodeDifferentConfig,
) -> Result<TransformCommandResponse, SerializedStatError> {
    let (report, id, ver) = state.mutate_active_with_undo(
        "Recode into Different Variables",
        |r: &TransformReport| r.summary.clone(),
        |ds| recode_into_different(ds, &config),
    )?;
    finalize_transform(&app, &state, report, Some((id, ver)))
}

/// Automatically recodes string/numeric variables into sequential integer codes + value labels.
#[tauri::command]
pub fn transform_auto_recode(
    app: AppHandle,
    state: State<'_, AppState>,
    config: AutoRecodeConfig,
) -> Result<TransformCommandResponse, SerializedStatError> {
    let (report, id, ver) = state.mutate_active_with_undo(
        "Automatic Recode",
        |r: &TransformReport| r.summary.clone(),
        |ds| automatic_recode(ds, &config),
    )?;
    finalize_transform(&app, &state, report, Some((id, ver)))
}

/// Creates 0/1 dummy indicator variables.
#[tauri::command]
pub fn transform_dummy_variables(
    app: AppHandle,
    state: State<'_, AppState>,
    config: DummyVarsConfig,
) -> Result<TransformCommandResponse, SerializedStatError> {
    let (report, id, ver) = state.mutate_active_with_undo(
        "Create Dummy Variables",
        |r: &TransformReport| r.summary.clone(),
        |ds| create_dummy_variables(ds, &config),
    )?;
    finalize_transform(&app, &state, report, Some((id, ver)))
}

/// Bins a numeric variable using Equal Width, Percentiles, Mean/SD, or Custom Cutpoints.
#[tauri::command]
pub fn transform_visual_binning(
    app: AppHandle,
    state: State<'_, AppState>,
    config: VisualBinningConfig,
) -> Result<TransformCommandResponse, SerializedStatError> {
    let label = format!("Visual Binning -> {}", config.target_variable);
    let (report, id, ver) = state.mutate_active_with_undo(
        label,
        |r: &TransformReport| r.summary.clone(),
        |ds| visual_binning(ds, &config),
    )?;
    finalize_transform(&app, &state, report, Some((id, ver)))
}

/// Supervised optimal binning (MDLP entropy splits).
#[tauri::command]
pub fn transform_optimal_binning(
    app: AppHandle,
    state: State<'_, AppState>,
    config: OptimalBinningConfig,
) -> Result<TransformCommandResponse, SerializedStatError> {
    let label = format!("Optimal Binning -> {}", config.target_variable);
    let (report, id, ver) = state.mutate_active_with_undo(
        label,
        |r: &TransformReport| r.summary.clone(),
        |ds| optimal_binning(ds, &config),
    )?;
    finalize_transform(&app, &state, report, Some((id, ver)))
}

/// Ranks cases (with optional grouping, tie methods, Ntiles, Savage, and Normal Scores).
#[tauri::command]
pub fn transform_rank_cases(
    app: AppHandle,
    state: State<'_, AppState>,
    config: RankCasesConfig,
) -> Result<TransformCommandResponse, SerializedStatError> {
    let (report, id, ver) = state.mutate_active_with_undo(
        "Rank Cases",
        |r: &TransformReport| r.summary.clone(),
        |ds| rank_cases(ds, &config),
    )?;
    finalize_transform(&app, &state, report, Some((id, ver)))
}
