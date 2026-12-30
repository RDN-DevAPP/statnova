//! Tauri IPC commands for Stage 8 statistical procedures (`stat-base`),
//! ProcedureRegistry inspection, Paste syntax generation, and Multiple Response Sets.

use serde::Serialize;
use stat_core::prelude::{
    MissingValueHandling, MultipleResponseSet, ProcedureMetadata, ProcedureOutput, ProcedureParams,
    SerializedStatError,
};
use stat_syntax::generate_procedure_syntax;
use tauri::{AppHandle, Manager, State};

use crate::commands::syntax::PasteSyntaxResponse;
use crate::events::{
    emit_data_mutated, emit_dataset_changed, emit_output_appended, emit_output_changed,
    emit_status_message, emit_syntax_changed, emit_syntax_pasted, StatusLevel,
};
use crate::state::{AppState, OutputDocumentSnapshot, WindowKind};
use crate::windows::open_or_focus_window;

/// Response payload returned by [`run_statistical_procedure`].
#[derive(Debug, Clone, Serialize)]
pub struct ProcedureExecutionResponse {
    /// Completed procedure output with pivot tables, notes, charts, and warnings.
    pub output: ProcedureOutput,
    /// Updated Output Viewer document snapshot.
    pub output_snapshot: OutputDocumentSnapshot,
    /// `true` if the procedure also mutated the active dataset (e.g. Save Z-Scores).
    pub dataset_mutated: bool,
}

/// Lists metadata of all statistical procedures currently registered in `ProcedureRegistry`.
#[tauri::command]
pub fn list_registered_procedures(
    state: State<'_, AppState>,
) -> Result<Vec<ProcedureMetadata>, SerializedStatError> {
    state.list_registered_procedures()
}

/// Executes a registered statistical procedure against the active dataset on a worker thread,
/// routes its output through OMS & Output Viewer, records Undo if the dataset mutated, and focuses
/// the Output Viewer window.
#[tauri::command]
pub async fn run_statistical_procedure(
    app: AppHandle,
    procedure_id: String,
    params: ProcedureParams,
    missing_handling: Option<MissingValueHandling>,
    confidence_level: Option<f64>,
) -> Result<ProcedureExecutionResponse, SerializedStatError> {
    let app_clone = app.clone();
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        let t0 = std::time::Instant::now();
        let res = state.run_statistical_procedure(
            &procedure_id,
            params,
            missing_handling,
            confidence_level,
        );
        match res {
            Ok(o) => {
                tracing::info!(
                    procedure_id = %procedure_id,
                    duration_ms = t0.elapsed().as_millis(),
                    dataset_mutated = o.mutated_dataset.is_some(),
                    "Executed statistical procedure"
                );
                Ok(o)
            }
            Err(e) => {
                tracing::error!(procedure_id = %procedure_id, error = %e.message, "Procedure execution failed");
                Err(e)
            }
        }
    })
    .await
    .map_err(|e| {
        SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
            "Worker task failed: {e}"
        )))
    })??;

    let state = app.state::<AppState>();
    if let Some((ds_id, ver)) = outcome.mutated_dataset {
        emit_data_mutated(&app, ds_id, ver)?;
        emit_dataset_changed(&app, &state)?;
    }

    let _ = open_or_focus_window(&app, WindowKind::OutputViewer);
    emit_output_appended(&app, std::slice::from_ref(&outcome.output))?;
    emit_output_changed(&app, &state)?;
    emit_status_message(
        &app,
        format!(
            "{} completed ({}ms)",
            outcome.output.title, outcome.output.execution_time_ms
        ),
        StatusLevel::Info,
    )?;

    Ok(ProcedureExecutionResponse {
        output: outcome.output,
        output_snapshot: outcome.output_snapshot,
        dataset_mutated: outcome.mutated_dataset.is_some(),
    })
}

/// Generates clean IBM SPSS command syntax for a statistical procedure dialog and
/// pastes it directly into the Syntax Editor window.
#[tauri::command]
pub async fn paste_procedure_syntax(
    app: AppHandle,
    procedure_id: String,
    params: ProcedureParams,
) -> Result<PasteSyntaxResponse, SerializedStatError> {
    let snippet = generate_procedure_syntax(&procedure_id, &params);
    let app_clone = app.clone();
    let snippet_clone = snippet.clone();
    let (doc, from_line, to_line) = tauri::async_runtime::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        let pasted = state.paste_syntax_to_editor(&snippet_clone)?;
        let _ = open_or_focus_window(&app_clone, WindowKind::SyntaxEditor);
        Ok::<(crate::state::SyntaxDocument, usize, usize), SerializedStatError>(pasted)
    })
    .await
    .map_err(|e| {
        SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
            "Worker task failed: {e}"
        )))
    })??;
    emit_syntax_changed(&app, &doc)?;
    emit_syntax_pasted(&app, doc.clone(), from_line, to_line)?;
    emit_status_message(
        &app,
        "Pasted procedure syntax to Syntax Editor",
        StatusLevel::Info,
    )?;
    Ok(PasteSyntaxResponse {
        document: doc,
        snippet,
        inserted_from_line: from_line,
        inserted_to_line: to_line,
    })
}

/// Lists all Multiple Response Sets defined on the active dataset.
#[tauri::command]
pub fn list_multiple_response_sets(
    state: State<'_, AppState>,
) -> Result<Vec<MultipleResponseSet>, SerializedStatError> {
    state.list_multiple_response_sets()
}

/// Creates or replaces a Multiple Response Set on the active dataset (with Undo support).
#[tauri::command]
pub fn define_multiple_response_set(
    app: AppHandle,
    state: State<'_, AppState>,
    set: MultipleResponseSet,
) -> Result<Vec<MultipleResponseSet>, SerializedStatError> {
    let set_name = set.name.clone();
    let (sets, ds_id, ver) = state.define_multiple_response_set(set)?;
    emit_data_mutated(&app, ds_id, ver)?;
    emit_dataset_changed(&app, &state)?;
    emit_status_message(
        &app,
        format!("Saved Multiple Response Set '{set_name}'"),
        StatusLevel::Info,
    )?;
    Ok(sets)
}

/// Deletes a Multiple Response Set from the active dataset (with Undo support).
#[tauri::command]
pub fn delete_multiple_response_set(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
) -> Result<Vec<MultipleResponseSet>, SerializedStatError> {
    let (sets, ds_id, ver) = state.delete_multiple_response_set(&name)?;
    emit_data_mutated(&app, ds_id, ver)?;
    emit_dataset_changed(&app, &state)?;
    emit_status_message(
        &app,
        format!("Deleted Multiple Response Set '{name}'"),
        StatusLevel::Info,
    )?;
    Ok(sets)
}
