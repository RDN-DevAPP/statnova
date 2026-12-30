//! Tauri IPC commands for Stage 7 Output Viewer, Interactive Pivot Table Editor,
//! Workbook Mode, Multi-Format Exporters, and OMS Control Panel.

use stat_core::prelude::SerializedStatError;
use stat_output::{
    ExportFormat, ExportOptions, ExportSummary, MoveDirection, OmsFlushReport, OmsRule,
    PivotAction, PivotRenderOptions, RenderedPivotGrid,
};
use stat_syntax::ExecutionResult;
use tauri::{AppHandle, Manager, State};
use uuid::Uuid;

use crate::events::{
    emit_data_mutated, emit_dataset_changed, emit_output_changed, emit_status_message, StatusLevel,
};
use crate::state::{AppState, ClipboardPayload, OmsRuleView, OutputDocumentSnapshot, WindowKind};
use crate::windows::open_or_focus_window;

/// Response returned by [`run_workbook_syntax_cell`].
#[derive(Debug, Clone, serde::Serialize)]
pub struct WorkbookRunResponse {
    /// Updated Output Viewer document snapshot (with linked output group).
    pub output_snapshot: OutputDocumentSnapshot,
    /// Syntax execution log and timing summary.
    pub execution: ExecutionResult,
}

/// Returns the active [`OutputDocumentSnapshot`].
#[tauri::command]
pub fn get_output_document(
    state: State<'_, AppState>,
) -> Result<OutputDocumentSnapshot, SerializedStatError> {
    state.output_snapshot()
}

/// Creates a new empty Output Document and makes it active.
#[tauri::command]
pub async fn new_output_document(
    app: AppHandle,
) -> Result<OutputDocumentSnapshot, SerializedStatError> {
    let app_clone = app.clone();
    let snap = tauri::async_runtime::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        let snap = state.new_output_document()?;
        let _ = open_or_focus_window(&app_clone, WindowKind::OutputViewer);
        Ok::<OutputDocumentSnapshot, SerializedStatError>(snap)
    })
    .await
    .map_err(|e| {
        SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
            "Worker task failed: {e}"
        )))
    })??;
    let state = app.state::<AppState>();
    emit_output_changed(&app, &state)?;
    Ok(snap)
}

/// Switches the active Output Document by UUID.
#[tauri::command]
pub fn set_active_output_document(
    app: AppHandle,
    state: State<'_, AppState>,
    doc_id: Uuid,
) -> Result<OutputDocumentSnapshot, SerializedStatError> {
    let snap = state.set_active_output_document(doc_id)?;
    emit_output_changed(&app, &state)?;
    Ok(snap)
}

/// Opens a `.snvo` Output Document archive from disk.
#[tauri::command]
pub async fn open_output_file(
    app: AppHandle,
    path: String,
) -> Result<OutputDocumentSnapshot, SerializedStatError> {
    let app_clone = app.clone();
    let snap = tauri::async_runtime::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        state.open_output_file(&path)
    })
    .await
    .map_err(|e| {
        SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
            "Worker task failed: {e}"
        )))
    })??;
    let state = app.state::<AppState>();
    let _ = open_or_focus_window(&app, WindowKind::OutputViewer);
    emit_output_changed(&app, &state)?;
    emit_status_message(
        &app,
        format!("Opened output document '{}'", snap.active_document.title),
        StatusLevel::Info,
    )?;
    Ok(snap)
}

/// Saves the active Output Document to a `.snvo` archive on disk.
#[tauri::command]
pub async fn save_output_file(
    app: AppHandle,
    path: String,
) -> Result<OutputDocumentSnapshot, SerializedStatError> {
    let app_clone = app.clone();
    let snap = tauri::async_runtime::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        state.save_output_file(&path)
    })
    .await
    .map_err(|e| {
        SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
            "Worker task failed: {e}"
        )))
    })??;
    let state = app.state::<AppState>();
    emit_output_changed(&app, &state)?;
    emit_status_message(
        &app,
        format!("Saved output document '{}'", snap.active_document.title),
        StatusLevel::Info,
    )?;
    Ok(snap)
}

/// Loads the rich Stage 7 sample research output document into the active Output Viewer.
#[tauri::command]
pub fn load_sample_output_document(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<OutputDocumentSnapshot, SerializedStatError> {
    let snap = state.load_sample_output_document()?;
    emit_output_changed(&app, &state)?;
    emit_status_message(
        &app,
        "Loaded Sample Research Output (APA Descriptives, 3D Crosstabs, ANOVA & Regression)",
        StatusLevel::Info,
    )?;
    Ok(snap)
}

/// Deletes one or more nodes from the active Output Document (undoable).
#[tauri::command]
pub fn delete_output_nodes(
    app: AppHandle,
    state: State<'_, AppState>,
    node_ids: Vec<Uuid>,
) -> Result<OutputDocumentSnapshot, SerializedStatError> {
    let snap = state.delete_output_nodes(&node_ids)?;
    emit_output_changed(&app, &state)?;
    Ok(snap)
}

/// Toggles visibility (show/hide) of a node in the Output Document (undoable).
#[tauri::command]
pub fn set_output_node_visibility(
    app: AppHandle,
    state: State<'_, AppState>,
    node_id: Uuid,
    visible: bool,
) -> Result<OutputDocumentSnapshot, SerializedStatError> {
    let snap = state.set_output_node_visibility(node_id, visible)?;
    emit_output_changed(&app, &state)?;
    Ok(snap)
}

/// Renames a node's Outline Tree label (undoable).
#[tauri::command]
pub fn rename_output_node(
    app: AppHandle,
    state: State<'_, AppState>,
    node_id: Uuid,
    label: String,
) -> Result<OutputDocumentSnapshot, SerializedStatError> {
    let snap = state.rename_output_node(node_id, label)?;
    emit_output_changed(&app, &state)?;
    Ok(snap)
}

/// Reorders a node up or down among its siblings (undoable).
#[tauri::command]
pub fn move_output_node(
    app: AppHandle,
    state: State<'_, AppState>,
    node_id: Uuid,
    direction: MoveDirection,
) -> Result<OutputDocumentSnapshot, SerializedStatError> {
    let snap = state.move_output_node(node_id, direction)?;
    emit_output_changed(&app, &state)?;
    Ok(snap)
}

/// Undoes the last edit in the active Output Document.
#[tauri::command]
pub fn undo_output_edit(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<OutputDocumentSnapshot, SerializedStatError> {
    let snap = state.undo_output_edit()?;
    emit_output_changed(&app, &state)?;
    Ok(snap)
}

/// Redoes the last undone edit in the active Output Document.
#[tauri::command]
pub fn redo_output_edit(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<OutputDocumentSnapshot, SerializedStatError> {
    let snap = state.redo_output_edit()?;
    emit_output_changed(&app, &state)?;
    Ok(snap)
}

/// Renders a multidimensional [`stat_core::output::PivotTable`] for a given layer slice.
#[tauri::command]
pub fn render_pivot_table(
    state: State<'_, AppState>,
    node_id: Uuid,
    active_layers: Vec<usize>,
    show_footnotes: bool,
    hide_empty_rows: bool,
) -> Result<RenderedPivotGrid, SerializedStatError> {
    let opts = PivotRenderOptions {
        show_footnotes,
        hide_empty_rows,
        hide_empty_cols: false,
    };
    state.render_pivot_table(node_id, &active_layers, &opts)
}

/// Applies an interactive [`PivotAction`] (Transpose, MoveDimension, edit cell/decimals/footnotes, style).
#[tauri::command]
pub fn apply_pivot_action(
    app: AppHandle,
    state: State<'_, AppState>,
    node_id: Uuid,
    action: PivotAction,
) -> Result<OutputDocumentSnapshot, SerializedStatError> {
    let snap = state.apply_pivot_action(node_id, action)?;
    emit_output_changed(&app, &state)?;
    Ok(snap)
}

/// Builds Rich HTML (MS Word APA), Plain Text, and LaTeX clipboard payloads for a pivot table.
#[tauri::command]
pub fn get_pivot_clipboard_payload(
    state: State<'_, AppState>,
    node_id: Uuid,
    active_layers: Vec<usize>,
) -> Result<ClipboardPayload, SerializedStatError> {
    state.get_pivot_clipboard_payload(node_id, &active_layers)
}

/// Adds a Workbook Note (`"note"`) or Syntax (`"syntax"`) cell.
#[tauri::command]
pub fn add_workbook_cell(
    app: AppHandle,
    state: State<'_, AppState>,
    kind: String,
    content: String,
    at_index: Option<usize>,
) -> Result<OutputDocumentSnapshot, SerializedStatError> {
    let snap = state.add_workbook_cell(&kind, content, at_index)?;
    emit_output_changed(&app, &state)?;
    Ok(snap)
}

/// Updates the Markdown or SPSS code content of a Workbook cell.
#[tauri::command]
pub fn update_workbook_cell(
    app: AppHandle,
    state: State<'_, AppState>,
    node_id: Uuid,
    content: String,
) -> Result<OutputDocumentSnapshot, SerializedStatError> {
    let snap = state.update_workbook_cell(node_id, content)?;
    emit_output_changed(&app, &state)?;
    Ok(snap)
}

/// Executes an inline Workbook Syntax cell against the active dataset and links its output below.
#[tauri::command]
pub async fn run_workbook_syntax_cell(
    app: AppHandle,
    node_id: Uuid,
) -> Result<WorkbookRunResponse, SerializedStatError> {
    let app_clone = app.clone();
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        state.run_workbook_syntax_cell(node_id)
    })
    .await
    .map_err(|e| {
        SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
            "Worker task failed: {e}"
        )))
    })??;
    let state = app.state::<AppState>();
    emit_dataset_changed(&app, &state)?;
    if let Some((ds_id, version)) = outcome.mutated_dataset {
        emit_data_mutated(&app, ds_id, version)?;
    }
    emit_output_changed(&app, &state)?;
    emit_status_message(
        &app,
        format!(
            "Workbook cell executed: {} command(s) in {}ms",
            outcome.execution.succeeded, outcome.execution.total_duration_ms
        ),
        StatusLevel::Info,
    )?;
    Ok(WorkbookRunResponse {
        output_snapshot: outcome.output_snapshot,
        execution: outcome.execution,
    })
}

/// Exports the active Output Document to HTML, DOCX, XLSX, PDF, LaTeX, Markdown, Text, JSON, or SNVO.
#[tauri::command]
pub async fn export_output_document(
    app: AppHandle,
    path: String,
    format: ExportFormat,
    options: ExportOptions,
) -> Result<ExportSummary, SerializedStatError> {
    let app_clone = app.clone();
    let summary = tauri::async_runtime::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        state.export_output_document(&path, format, &options)
    })
    .await
    .map_err(|e| {
        SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
            "Worker task failed: {e}"
        )))
    })??;
    emit_status_message(
        &app,
        format!(
            "Exported {:?} ({} bytes, {} table(s)) to {}",
            summary.format, summary.bytes_written, summary.tables_exported, summary.path
        ),
        StatusLevel::Info,
    )?;
    Ok(summary)
}

/// Lists all OMS rules together with their current buffered output counts.
#[tauri::command]
pub fn oms_list_rules(state: State<'_, AppState>) -> Result<Vec<OmsRuleView>, SerializedStatError> {
    state.oms_list_rules()
}

/// Inserts or updates an OMS rule.
#[tauri::command]
pub fn oms_upsert_rule(
    app: AppHandle,
    state: State<'_, AppState>,
    rule: OmsRule,
) -> Result<Vec<OmsRuleView>, SerializedStatError> {
    let rules = state.oms_upsert_rule(rule)?;
    emit_output_changed(&app, &state)?;
    Ok(rules)
}

/// Deletes an OMS rule by UUID.
#[tauri::command]
pub fn oms_delete_rule(
    app: AppHandle,
    state: State<'_, AppState>,
    rule_id: Uuid,
) -> Result<Vec<OmsRuleView>, SerializedStatError> {
    let rules = state.oms_delete_rule(rule_id)?;
    emit_output_changed(&app, &state)?;
    Ok(rules)
}

/// Flushes all active OMS rules to their destination files immediately.
#[tauri::command]
pub fn oms_flush_all(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<OmsFlushReport>, SerializedStatError> {
    let reports = state.oms_flush_all()?;
    emit_output_changed(&app, &state)?;
    emit_status_message(
        &app,
        format!("OMS flushed {} rule(s) to disk", reports.len()),
        StatusLevel::Info,
    )?;
    Ok(reports)
}
