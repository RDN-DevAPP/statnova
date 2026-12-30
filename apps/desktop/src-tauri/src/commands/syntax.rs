//! Tauri IPC commands for SPSS Syntax Editor, Paste generator, Python/R Bridge,
//! Output Viewer log, and Production Facility jobs.

use stat_core::prelude::{ProcedureOutput, SerializedStatError};
use stat_syntax::{
    detect_script_runtimes, extract_command_at_line, extract_command_outline, load_production_job,
    save_production_job, validate_script, CommandOutlineEntry, ExecutionResult, PasteSyntaxRequest,
    ProductionJobReport, ProductionJobSpec, RuntimeStatusReport, ScriptBridgeConfig, SourceSpan,
    SyntaxDiagnostic,
};
use tauri::{AppHandle, Manager, State};

use crate::events::{
    emit_data_mutated, emit_dataset_changed, emit_output_appended, emit_output_changed,
    emit_status_message, emit_syntax_changed, emit_syntax_pasted, StatusLevel,
};
use crate::state::{to_ipc_syntax_error, AppState, SyntaxDocument, WindowKind};
use crate::windows::open_or_focus_window;

/// Response returned by [`validate_syntax`] containing diagnostics + outline entries.
#[derive(Debug, Clone, serde::Serialize)]
pub struct SyntaxValidationResponse {
    /// All lexer & parser diagnostics.
    pub diagnostics: Vec<SyntaxDiagnostic>,
    /// Navigable command outline entries.
    pub outline: Vec<CommandOutlineEntry>,
}

/// Response returned by [`paste_syntax_to_editor`] and [`generate_and_paste_syntax`].
#[derive(Debug, Clone, serde::Serialize)]
pub struct PasteSyntaxResponse {
    /// Updated syntax document.
    pub document: SyntaxDocument,
    /// Exact SPSS snippet that was appended.
    pub snippet: String,
    /// 1-based starting line of the appended snippet.
    pub inserted_from_line: usize,
    /// 1-based ending line of the appended snippet.
    pub inserted_to_line: usize,
}

/// Response returned by [`extract_current_command`].
#[derive(Debug, Clone, serde::Serialize)]
pub struct ExtractedCommandResponse {
    /// Source span of the extracted command.
    pub span: SourceSpan,
    /// Extracted SPSS command text.
    pub snippet: String,
}

/// Returns the active [`SyntaxDocument`].
#[tauri::command]
pub fn get_syntax_state(state: State<'_, AppState>) -> Result<SyntaxDocument, SerializedStatError> {
    state.active_syntax_document()
}

/// Updates the active syntax document's text content.
#[tauri::command]
pub async fn update_syntax_content(
    app: AppHandle,
    content: String,
) -> Result<SyntaxDocument, SerializedStatError> {
    let state = app.state::<AppState>();
    let doc = state.update_syntax_content(content)?;
    emit_syntax_changed(&app, &doc)?;
    Ok(doc)
}

/// Creates a fresh empty syntax document and activates it.
#[tauri::command]
pub async fn new_syntax_document(app: AppHandle) -> Result<SyntaxDocument, SerializedStatError> {
    let app_clone = app.clone();
    let doc = tauri::async_runtime::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        let doc = state.new_syntax_document()?;
        let _ = open_or_focus_window(&app_clone, WindowKind::SyntaxEditor);
        Ok::<SyntaxDocument, SerializedStatError>(doc)
    })
    .await
    .map_err(|e| {
        SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
            "Worker task failed: {e}"
        )))
    })??;
    emit_syntax_changed(&app, &doc)?;
    Ok(doc)
}

/// Opens a `.sps` syntax file from disk into the Syntax Editor.
#[tauri::command]
pub async fn open_syntax_file(
    app: AppHandle,
    path: String,
) -> Result<SyntaxDocument, SerializedStatError> {
    let app_clone = app.clone();
    let doc = tauri::async_runtime::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        let doc = state.open_syntax_file(&path)?;
        let _ = open_or_focus_window(&app_clone, WindowKind::SyntaxEditor);
        Ok::<SyntaxDocument, SerializedStatError>(doc)
    })
    .await
    .map_err(|e| {
        SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
            "Worker task failed: {e}"
        )))
    })??;
    emit_syntax_changed(&app, &doc)?;
    emit_status_message(
        &app,
        format!("Opened syntax '{}'", doc.title),
        StatusLevel::Info,
    )?;
    Ok(doc)
}

/// Saves the active syntax document to `path`.
#[tauri::command]
pub async fn save_syntax_file(
    app: AppHandle,
    path: String,
    content: Option<String>,
) -> Result<SyntaxDocument, SerializedStatError> {
    let app_clone = app.clone();
    let doc = tauri::async_runtime::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        state.save_syntax_file(&path, content)
    })
    .await
    .map_err(|e| {
        SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
            "Worker task failed: {e}"
        )))
    })??;
    emit_syntax_changed(&app, &doc)?;
    emit_status_message(
        &app,
        format!("Saved syntax '{}'", doc.title),
        StatusLevel::Info,
    )?;
    Ok(doc)
}

/// Validates SPSS syntax text and returns inline diagnostics + command outline.
#[tauri::command]
pub async fn validate_syntax(
    source: String,
) -> Result<SyntaxValidationResponse, SerializedStatError> {
    tauri::async_runtime::spawn_blocking(move || {
        let diagnostics = validate_script(&source);
        let outline = extract_command_outline(&source);
        SyntaxValidationResponse {
            diagnostics,
            outline,
        }
    })
    .await
    .map_err(|e| {
        SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
            "Worker task failed: {e}"
        )))
    })
}

/// Extracts the full command covering `line_1based` (for *Run Current Command*).
#[tauri::command]
pub async fn extract_current_command(
    source: String,
    line_1based: usize,
) -> Result<Option<ExtractedCommandResponse>, SerializedStatError> {
    tauri::async_runtime::spawn_blocking(move || {
        extract_command_at_line(&source, line_1based)
            .map(|(span, snippet)| ExtractedCommandResponse { span, snippet })
    })
    .await
    .map_err(|e| {
        SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
            "Worker task failed: {e}"
        )))
    })
}

/// Appends raw SPSS syntax text to the Syntax Editor, focuses it, and notifies all windows.
#[tauri::command]
pub async fn paste_syntax_to_editor(
    app: AppHandle,
    snippet: String,
) -> Result<PasteSyntaxResponse, SerializedStatError> {
    let app_clone = app.clone();
    let snippet_clone = snippet.clone();
    let (doc, from_line, to_line) = tauri::async_runtime::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        let pasted = state.paste_syntax_to_editor(&snippet_clone)?;
        let _ = open_or_focus_window(&app_clone, WindowKind::SyntaxEditor);
        Ok::<(SyntaxDocument, usize, usize), SerializedStatError>(pasted)
    })
    .await
    .map_err(|e| {
        SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
            "Worker task failed: {e}"
        )))
    })??;
    emit_syntax_changed(&app, &doc)?;
    emit_syntax_pasted(&app, doc.clone(), from_line, to_line)?;
    emit_status_message(&app, "Pasted syntax to Syntax Editor", StatusLevel::Info)?;
    Ok(PasteSyntaxResponse {
        document: doc,
        snippet,
        inserted_from_line: from_line,
        inserted_to_line: to_line,
    })
}

/// Generates canonical SPSS syntax from a Stage 5 dialog DTO and pastes it into Syntax Editor.
#[tauri::command]
pub async fn generate_and_paste_syntax(
    app: AppHandle,
    request: PasteSyntaxRequest,
) -> Result<PasteSyntaxResponse, SerializedStatError> {
    let snippet = request.to_syntax();
    let app_clone = app.clone();
    let snippet_clone = snippet.clone();
    let (doc, from_line, to_line) = tauri::async_runtime::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        let pasted = state.paste_syntax_to_editor(&snippet_clone)?;
        let _ = open_or_focus_window(&app_clone, WindowKind::SyntaxEditor);
        Ok::<(SyntaxDocument, usize, usize), SerializedStatError>(pasted)
    })
    .await
    .map_err(|e| {
        SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
            "Worker task failed: {e}"
        )))
    })??;
    emit_syntax_changed(&app, &doc)?;
    emit_syntax_pasted(&app, doc.clone(), from_line, to_line)?;
    emit_status_message(&app, "Pasted syntax to Syntax Editor", StatusLevel::Info)?;
    Ok(PasteSyntaxResponse {
        document: doc,
        snippet,
        inserted_from_line: from_line,
        inserted_to_line: to_line,
    })
}

/// Executes an SPSS syntax script against the active desktop session (with Undo/Redo support).
#[tauri::command]
pub async fn run_syntax(
    app: AppHandle,
    source: String,
) -> Result<ExecutionResult, SerializedStatError> {
    let app_clone = app.clone();
    let (result, mutated) = tauri::async_runtime::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        state.run_syntax_script(&source)
    })
    .await
    .map_err(|e| {
        SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
            "Worker task failed: {e}"
        )))
    })??;

    let state = app.state::<AppState>();
    emit_dataset_changed(&app, &state)?;
    if let Some((ds_id, version)) = mutated {
        emit_data_mutated(&app, ds_id, version)?;
    }
    if !result.outputs.is_empty() {
        let app_for_win = app.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            let _ = open_or_focus_window(&app_for_win, WindowKind::OutputViewer);
        })
        .await;
        emit_output_appended(&app, &result.outputs)?;
        emit_output_changed(&app, &state)?;
    }
    emit_status_message(
        &app,
        format!(
            "Syntax executed: {} command(s) in {}ms",
            result.succeeded, result.total_duration_ms
        ),
        StatusLevel::Info,
    )?;
    Ok(result)
}

/// Returns all accumulated `ProcedureOutput` items for the Output Viewer window.
#[tauri::command]
pub fn get_output_log(
    state: State<'_, AppState>,
) -> Result<Vec<ProcedureOutput>, SerializedStatError> {
    state.get_output_log()
}

/// Clears the accumulated Output Viewer log.
#[tauri::command]
pub fn clear_output_log(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), SerializedStatError> {
    state.clear_output_log()?;
    emit_output_appended(&app, &[])?;
    Ok(())
}

/// Probes host availability and versions of Python3 and Rscript.
#[tauri::command]
pub async fn detect_script_runtimes_cmd(
    app: AppHandle,
    override_config: Option<ScriptBridgeConfig>,
) -> Result<RuntimeStatusReport, SerializedStatError> {
    let cfg = match override_config {
        Some(c) => c,
        None => app.state::<AppState>().get_script_bridge_config()?,
    };
    tauri::async_runtime::spawn_blocking(move || detect_script_runtimes(&cfg))
        .await
        .map_err(|e| {
            SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
                "Worker task failed: {e}"
            )))
        })
}

/// Returns the current Python3 / R bridge configuration.
#[tauri::command]
pub fn get_script_bridge_config(
    state: State<'_, AppState>,
) -> Result<ScriptBridgeConfig, SerializedStatError> {
    state.get_script_bridge_config()
}

/// Updates the Python3 / R bridge configuration.
#[tauri::command]
pub fn update_script_bridge_config(
    app: AppHandle,
    state: State<'_, AppState>,
    config: ScriptBridgeConfig,
) -> Result<ScriptBridgeConfig, SerializedStatError> {
    let updated = state.update_script_bridge_config(config)?;
    emit_status_message(
        &app,
        "Updated Python / R scripting bridge settings",
        StatusLevel::Info,
    )?;
    Ok(updated)
}

/// Loads a `.spj` Production Facility job specification file from disk.
#[tauri::command]
pub fn load_production_job_file(path: String) -> Result<ProductionJobSpec, SerializedStatError> {
    load_production_job(&path).map_err(to_ipc_syntax_error)
}

/// Saves a `.spj` Production Facility job specification file to disk.
#[tauri::command]
pub fn save_production_job_file(
    spec: ProductionJobSpec,
    path: String,
) -> Result<(), SerializedStatError> {
    save_production_job(&spec, &path).map_err(to_ipc_syntax_error)
}

/// Executes a Production Facility job directly from the desktop UI.
#[tauri::command]
pub async fn run_production_job_ui(
    app: AppHandle,
    spec: ProductionJobSpec,
) -> Result<ProductionJobReport, SerializedStatError> {
    let app_clone = app.clone();
    let report = tauri::async_runtime::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        state.run_production_job_spec(&spec)
    })
    .await
    .map_err(|e| {
        SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
            "Worker task failed: {e}"
        )))
    })??;

    let state = app.state::<AppState>();
    if !report.outputs.is_empty() {
        emit_output_appended(&app, &report.outputs)?;
        emit_output_changed(&app, &state)?;
    }
    let level = if report.failed == 0 {
        StatusLevel::Info
    } else {
        StatusLevel::Warning
    };
    emit_status_message(
        &app,
        format!(
            "Production job '{}': {} succeeded, {} failed ({}ms)",
            report.job_name, report.succeeded, report.failed, report.duration_ms
        ),
        level,
    )?;
    Ok(report)
}
