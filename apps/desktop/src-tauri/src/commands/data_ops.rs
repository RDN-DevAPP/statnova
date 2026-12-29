//! IPC commands for Menu `Data` operations (Sort, Transpose, Merge, Restructure,
//! Aggregate, Split, Select, Weight, Duplicates, Unusual, Validation, and ADP).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use stat_core::prelude::{Dataset, SerializedStatError, SplitFileConfig};
use stat_io::{read_dataset, ReadOptions};
use stat_transform::{
    aggregate_dataset, apply_select_cases, apply_split_file, apply_weight_cases,
    automated_data_preparation, identify_duplicate_cases, identify_unusual_cases, merge_add_cases,
    merge_add_variables, restructure_long_to_wide, restructure_wide_to_long, sort_cases,
    sort_variables, transpose_dataset, validate_data, AddCasesConfig, AddVariablesConfig,
    AdpConfig, AdpReport, AggregateConfig, AggregateOutputMode, DataValidationConfig,
    DuplicateCasesConfig, LongToWideConfig, SelectCasesConfig, SortKey, SortVariableBy,
    TransformReport, TransposeConfig, UnselectedBehavior, UnusualCasesConfig, ValidationReport,
    WideToLongConfig,
};
use tauri::{AppHandle, State};

use crate::commands::transform::{finalize_transform, TransformCommandResponse};
use crate::events::{emit_data_mutated, emit_dataset_changed, emit_status_message, StatusLevel};
use crate::state::{to_ipc_io_error, to_ipc_transform_error, ActiveSessionSnapshot, AppState};
use crate::windows::list_open_windows;

/// Source of the secondary dataset in `Merge Files` operations.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SecondaryDatasetSource {
    /// Another dataset currently open in the StatNova session.
    OpenDataset { dataset_id: String },
    /// An external file path read on demand via `stat-io`.
    ExternalFile { path: String },
}

/// Response returned by `data_validate`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidationCommandResponse {
    /// Updated session snapshot.
    pub snapshot: ActiveSessionSnapshot,
    /// Structured validation report.
    pub report: ValidationReport,
}

/// Response returned by `data_automated_prep`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdpCommandResponse {
    /// Updated session snapshot.
    pub snapshot: ActiveSessionSnapshot,
    /// Structured ADP action report.
    pub report: AdpReport,
}

fn load_secondary_dataset(
    state: &AppState,
    source: &SecondaryDatasetSource,
) -> Result<Dataset, SerializedStatError> {
    match source {
        SecondaryDatasetSource::OpenDataset { dataset_id } => state.dataset_clone_by_id(dataset_id),
        SecondaryDatasetSource::ExternalFile { path } => {
            let p = PathBuf::from(path);
            read_dataset(&p, ReadOptions::default()).map_err(to_ipc_io_error)
        }
    }
}

/// Sorts cases in the active dataset.
#[tauri::command]
pub fn data_sort_cases(
    app: AppHandle,
    state: State<'_, AppState>,
    keys: Vec<SortKey>,
) -> Result<TransformCommandResponse, SerializedStatError> {
    let (report, id, ver) = state.mutate_active_with_undo(
        "Sort Cases",
        |r: &TransformReport| r.summary.clone(),
        |ds| sort_cases(ds, &keys),
    )?;
    finalize_transform(&app, &state, report, Some((id, ver)))
}

/// Reorders variables in the active dataset by a Variable View attribute.
#[tauri::command]
pub fn data_sort_variables(
    app: AppHandle,
    state: State<'_, AppState>,
    by: SortVariableBy,
    descending: bool,
) -> Result<TransformCommandResponse, SerializedStatError> {
    let (report, id, ver) = state.mutate_active_with_undo(
        "Sort Variables",
        |r: &TransformReport| r.summary.clone(),
        |ds| sort_variables(ds, by, descending),
    )?;
    finalize_transform(&app, &state, report, Some((id, ver)))
}

/// Transposes the active dataset into a newly opened dataset.
#[tauri::command]
pub fn data_transpose(
    app: AppHandle,
    state: State<'_, AppState>,
    config: TransposeConfig,
) -> Result<TransformCommandResponse, SerializedStatError> {
    let source = state.active_dataset_clone()?;
    let transposed = transpose_dataset(&source, &config).map_err(to_ipc_transform_error)?;
    let rows = transposed.row_count();
    let cols = transposed.var_count();
    let ds_name = transposed.name.clone();
    let report = TransformReport {
        operation: "Transpose".into(),
        summary: format!("Created transposed dataset '{ds_name}' ({rows} cases, {cols} variables)"),
        created_variables: Vec::new(),
        modified_variables: Vec::new(),
        cases_affected: rows,
        warnings: Vec::new(),
        details: None,
    };
    let (id, ver) = state.add_generated_dataset(transposed, report.summary.clone())?;
    finalize_transform(&app, &state, report, Some((id, ver)))
}

/// Merges cases from a secondary open dataset or external file into a new dataset.
#[tauri::command]
pub fn data_merge_add_cases(
    app: AppHandle,
    state: State<'_, AppState>,
    secondary: SecondaryDatasetSource,
    config: AddCasesConfig,
) -> Result<TransformCommandResponse, SerializedStatError> {
    let primary = state.active_dataset_clone()?;
    let sec_ds = load_secondary_dataset(&state, &secondary)?;
    let merged = merge_add_cases(&primary, &sec_ds, &config).map_err(to_ipc_transform_error)?;
    let rows = merged.row_count();
    let cols = merged.var_count();
    let name = merged.name.clone();
    let report = TransformReport {
        operation: "Merge Files (Add Cases)".into(),
        summary: format!("Merged '{name}' ({rows} cases, {cols} variables)"),
        created_variables: Vec::new(),
        modified_variables: Vec::new(),
        cases_affected: rows,
        warnings: Vec::new(),
        details: None,
    };
    let (id, ver) = state.add_generated_dataset(merged, report.summary.clone())?;
    finalize_transform(&app, &state, report, Some((id, ver)))
}

/// Merges variables from a secondary open dataset or external file into a new dataset.
#[tauri::command]
pub fn data_merge_add_variables(
    app: AppHandle,
    state: State<'_, AppState>,
    secondary: SecondaryDatasetSource,
    config: AddVariablesConfig,
) -> Result<TransformCommandResponse, SerializedStatError> {
    let primary = state.active_dataset_clone()?;
    let sec_ds = load_secondary_dataset(&state, &secondary)?;
    let merged = merge_add_variables(&primary, &sec_ds, &config).map_err(to_ipc_transform_error)?;
    let rows = merged.row_count();
    let cols = merged.var_count();
    let name = merged.name.clone();
    let report = TransformReport {
        operation: "Merge Files (Add Variables)".into(),
        summary: format!("Merged '{name}' ({rows} cases, {cols} variables)"),
        created_variables: Vec::new(),
        modified_variables: Vec::new(),
        cases_affected: rows,
        warnings: Vec::new(),
        details: None,
    };
    let (id, ver) = state.add_generated_dataset(merged, report.summary.clone())?;
    finalize_transform(&app, &state, report, Some((id, ver)))
}

/// Restructures variables into cases (Wide -> Long) into a new dataset.
#[tauri::command]
pub fn data_restructure_wide_to_long(
    app: AppHandle,
    state: State<'_, AppState>,
    config: WideToLongConfig,
) -> Result<TransformCommandResponse, SerializedStatError> {
    let source = state.active_dataset_clone()?;
    let out_ds = restructure_wide_to_long(&source, &config).map_err(to_ipc_transform_error)?;
    let rows = out_ds.row_count();
    let cols = out_ds.var_count();
    let name = out_ds.name.clone();
    let report = TransformReport {
        operation: "Restructure (Wide to Long)".into(),
        summary: format!("Created long dataset '{name}' ({rows} cases, {cols} variables)"),
        created_variables: Vec::new(),
        modified_variables: Vec::new(),
        cases_affected: rows,
        warnings: Vec::new(),
        details: None,
    };
    let (id, ver) = state.add_generated_dataset(out_ds, report.summary.clone())?;
    finalize_transform(&app, &state, report, Some((id, ver)))
}

/// Restructures cases into variables (Long -> Wide) into a new dataset.
#[tauri::command]
pub fn data_restructure_long_to_wide(
    app: AppHandle,
    state: State<'_, AppState>,
    config: LongToWideConfig,
) -> Result<TransformCommandResponse, SerializedStatError> {
    let source = state.active_dataset_clone()?;
    let out_ds = restructure_long_to_wide(&source, &config).map_err(to_ipc_transform_error)?;
    let rows = out_ds.row_count();
    let cols = out_ds.var_count();
    let name = out_ds.name.clone();
    let report = TransformReport {
        operation: "Restructure (Long to Wide)".into(),
        summary: format!("Created wide dataset '{name}' ({rows} cases, {cols} variables)"),
        created_variables: Vec::new(),
        modified_variables: Vec::new(),
        cases_affected: rows,
        warnings: Vec::new(),
        details: None,
    };
    let (id, ver) = state.add_generated_dataset(out_ds, report.summary.clone())?;
    finalize_transform(&app, &state, report, Some((id, ver)))
}

/// Aggregates the active dataset (either adding columns in place or opening a new dataset).
#[tauri::command]
pub fn data_aggregate(
    app: AppHandle,
    state: State<'_, AppState>,
    config: AggregateConfig,
) -> Result<TransformCommandResponse, SerializedStatError> {
    match &config.output_mode {
        AggregateOutputMode::AddToActiveDataset => {
            let (out, id, ver) = state.mutate_active_with_undo(
                "Aggregate",
                |o: &stat_transform::AggregateOutput| o.report.summary.clone(),
                |ds| aggregate_dataset(ds, &config),
            )?;
            finalize_transform(&app, &state, out.report, Some((id, ver)))
        }
        AggregateOutputMode::CreateNewDataset { .. } => {
            let mut cloned = state.active_dataset_clone()?;
            let out = aggregate_dataset(&mut cloned, &config).map_err(to_ipc_transform_error)?;
            let Some(new_ds) = out.new_dataset else {
                return Err(SerializedStatError::from(
                    stat_core::error::StatError::ComputationError(
                        "aggregate failed to produce new dataset".into(),
                    ),
                ));
            };
            let (id, ver) = state.add_generated_dataset(new_ds, out.report.summary.clone())?;
            finalize_transform(&app, &state, out.report, Some((id, ver)))
        }
    }
}

/// Applies Split File configuration (and optional grouping sort).
#[tauri::command]
pub fn data_split_file(
    app: AppHandle,
    state: State<'_, AppState>,
    config: SplitFileConfig,
    sort_by_grouping_vars: bool,
) -> Result<TransformCommandResponse, SerializedStatError> {
    let (report, id, ver) = state.mutate_active_with_undo(
        "Split File",
        |r: &TransformReport| r.summary.clone(),
        |ds| apply_split_file(ds, config, sort_by_grouping_vars),
    )?;
    finalize_transform(&app, &state, report, Some((id, ver)))
}

/// Applies Select Cases (FilterOut, DeleteUnselected, or CopyToNewDataset).
#[tauri::command]
pub fn data_select_cases(
    app: AppHandle,
    state: State<'_, AppState>,
    config: SelectCasesConfig,
) -> Result<TransformCommandResponse, SerializedStatError> {
    match &config.output {
        UnselectedBehavior::CopyToNewDataset { .. } => {
            let mut cloned = state.active_dataset_clone()?;
            let out = apply_select_cases(&mut cloned, &config).map_err(to_ipc_transform_error)?;
            if let Some(new_ds) = out.new_dataset {
                let (id, ver) = state.add_generated_dataset(new_ds, out.report.summary.clone())?;
                finalize_transform(&app, &state, out.report, Some((id, ver)))
            } else {
                finalize_transform(&app, &state, out.report, None)
            }
        }
        UnselectedBehavior::FilterOut | UnselectedBehavior::DeleteUnselected => {
            let (out, id, ver) = state.mutate_active_with_undo(
                "Select Cases",
                |o: &stat_transform::SelectCasesOutput| o.report.summary.clone(),
                |ds| apply_select_cases(ds, &config),
            )?;
            finalize_transform(&app, &state, out.report, Some((id, ver)))
        }
    }
}

/// Sets or clears Weight Cases on the active dataset.
#[tauri::command]
pub fn data_weight_cases(
    app: AppHandle,
    state: State<'_, AppState>,
    weight_var: Option<String>,
) -> Result<TransformCommandResponse, SerializedStatError> {
    let (report, id, ver) = state.mutate_active_with_undo(
        "Weight Cases",
        |r: &TransformReport| r.summary.clone(),
        |ds| apply_weight_cases(ds, weight_var),
    )?;
    finalize_transform(&app, &state, report, Some((id, ver)))
}

/// Identifies duplicate cases and appends Primary / Sequence indicator variables.
#[tauri::command]
pub fn data_identify_duplicates(
    app: AppHandle,
    state: State<'_, AppState>,
    config: DuplicateCasesConfig,
) -> Result<TransformCommandResponse, SerializedStatError> {
    let (report, id, ver) = state.mutate_active_with_undo(
        "Identify Duplicate Cases",
        |r: &TransformReport| r.summary.clone(),
        |ds| identify_duplicate_cases(ds, &config),
    )?;
    finalize_transform(&app, &state, report, Some((id, ver)))
}

/// Identifies unusual cases using SPSS-style peer-group anomaly detection.
#[tauri::command]
pub fn data_identify_unusual(
    app: AppHandle,
    state: State<'_, AppState>,
    config: UnusualCasesConfig,
) -> Result<TransformCommandResponse, SerializedStatError> {
    let (report, id, ver) = state.mutate_active_with_undo(
        "Identify Unusual Cases",
        |r: &TransformReport| r.summary.clone(),
        |ds| identify_unusual_cases(ds, &config),
    )?;
    finalize_transform(&app, &state, report, Some((id, ver)))
}

/// Runs Data Validation rules and returns the full violation report.
#[tauri::command]
pub fn data_validate(
    app: AppHandle,
    state: State<'_, AppState>,
    config: DataValidationConfig,
) -> Result<ValidationCommandResponse, SerializedStatError> {
    let adds_indicator = config
        .add_violation_count_var
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());

    let (report, mutated) = if adds_indicator {
        let (rep, id, ver) = state.mutate_active_with_undo(
            "Validate Data",
            |r: &ValidationReport| {
                format!(
                    "Validation completed: {} violation(s) across {} case(s)",
                    r.total_violations, r.cases_with_violations
                )
            },
            |ds| validate_data(ds, &config),
        )?;
        (rep, Some((id, ver)))
    } else {
        let mut cloned = state.active_dataset_clone()?;
        let rep = validate_data(&mut cloned, &config).map_err(to_ipc_transform_error)?;
        let _ = state.set_status(format!(
            "Validation completed: {} violation(s) across {} case(s)",
            rep.total_violations, rep.cases_with_violations
        ));
        (rep, None)
    };

    if let Some((dataset_id, version)) = mutated {
        emit_data_mutated(&app, dataset_id, version)?;
    }
    emit_dataset_changed(&app, &state)?;
    emit_status_message(
        &app,
        format!(
            "Validation: {} violation(s) across {} case(s)",
            report.total_violations, report.cases_with_violations
        ),
        if report.total_violations > 0 {
            StatusLevel::Warning
        } else {
            StatusLevel::Info
        },
    )?;
    let snapshot = state.snapshot(list_open_windows(&app))?;
    Ok(ValidationCommandResponse { snapshot, report })
}

/// Runs Automated Data Preparation (ADP).
#[tauri::command]
pub fn data_automated_prep(
    app: AppHandle,
    state: State<'_, AppState>,
    config: AdpConfig,
) -> Result<AdpCommandResponse, SerializedStatError> {
    let (report, mutated) = if config.create_new_dataset {
        let mut cloned = state.active_dataset_clone()?;
        let out =
            automated_data_preparation(&mut cloned, &config).map_err(to_ipc_transform_error)?;
        let mutated = if let Some(new_ds) = out.new_dataset {
            Some(state.add_generated_dataset(new_ds, out.report.summary.clone())?)
        } else {
            None
        };
        (out.report, mutated)
    } else {
        let (out, id, ver) = state.mutate_active_with_undo(
            "Automated Data Preparation",
            |o: &stat_transform::AdpOutput| o.report.summary.clone(),
            |ds| automated_data_preparation(ds, &config),
        )?;
        (out.report, Some((id, ver)))
    };

    if let Some((dataset_id, version)) = mutated {
        emit_data_mutated(&app, dataset_id, version)?;
    }
    emit_dataset_changed(&app, &state)?;
    emit_status_message(&app, report.summary.clone(), StatusLevel::Info)?;
    let snapshot = state.snapshot(list_open_windows(&app))?;
    Ok(AdpCommandResponse { snapshot, report })
}
