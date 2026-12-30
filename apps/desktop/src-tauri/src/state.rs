//! Multi-dataset session state, recent files, and UI preferences for StatNova Desktop.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::RwLock;

use chrono::{DateTime, NaiveDate, Utc};
use indexmap::IndexMap;
use ordered_float::OrderedFloat;
use polars::prelude::{Column, DataFrame, PlSmallStr};
use serde::{Deserialize, Serialize};
use stat_core::prelude::*;
use stat_io::{
    detect_format, read_dataset, write_dataset, FileFormat, IoError, ReadOptions, WriteOptions,
};
use stat_output::{
    apply_pivot_action as engine_apply_pivot_action, create_sample_output_document,
    export_document, render_pivot_grid, render_single_pivot_html, render_single_pivot_latex,
    render_single_pivot_plain_text, ExportFormat, ExportOptions, ExportSummary, MoveDirection,
    OmsFlushReport, OmsManager, OmsRule, OutputDocument, OutputError, OutputNodeKind, PivotAction,
    PivotRenderOptions, RenderedPivotGrid,
};
use stat_syntax::{
    execute_script, run_production_job, ExecutionResult, ProductionJobReport, ProductionJobSpec,
    ScriptBridgeConfig, SyntaxError, SyntaxSession,
};
use uuid::Uuid;

use crate::history::EditHistory;

/// Maximum number of entries kept in `Recently Used Data`.
pub const MAX_RECENT_FILES: usize = 15;

/// Visual theme for the desktop application.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AppTheme {
    /// Classic SPSS-inspired light theme.
    #[default]
    ClassicLight,
    /// Modern analytical dark slate theme.
    ModernDark,
}

/// Output Viewer presentation mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OutputViewMode {
    /// Classic SPSS split-pane (Outline Tree + Viewer Canvas).
    #[default]
    ClassicViewer,
    /// Interactive notebook/workbook layout.
    WorkbookMode,
}

/// User interface preferences synchronized across all open windows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiPreferences {
    /// Display value labels instead of raw codes in Data View.
    pub show_value_labels: bool,
    /// Show grid lines in Data View / Variable View.
    pub show_gridlines: bool,
    /// Active visual theme.
    pub theme: AppTheme,
    /// Output Viewer layout mode.
    pub output_mode: OutputViewMode,
    /// Show or hide the main toolbar.
    pub show_toolbar: bool,
    /// Show or hide the bottom status bar.
    pub show_status_bar: bool,
}

impl Default for UiPreferences {
    fn default() -> Self {
        Self {
            show_value_labels: false,
            show_gridlines: true,
            theme: AppTheme::ClassicLight,
            output_mode: OutputViewMode::ClassicViewer,
            show_toolbar: true,
            show_status_bar: true,
        }
    }
}

/// Partial update payload for [`UiPreferences`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UiPreferencesPatch {
    /// Optional override for `show_value_labels`.
    pub show_value_labels: Option<bool>,
    /// Optional override for `show_gridlines`.
    pub show_gridlines: Option<bool>,
    /// Optional override for `theme`.
    pub theme: Option<AppTheme>,
    /// Optional override for `output_mode`.
    pub output_mode: Option<OutputViewMode>,
    /// Optional override for `show_toolbar`.
    pub show_toolbar: Option<bool>,
    /// Optional override for `show_status_bar`.
    pub show_status_bar: Option<bool>,
}

/// Recently opened data file entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentFileEntry {
    /// Full file system path.
    pub path: String,
    /// Base file name.
    pub file_name: String,
    /// Detected file format.
    pub format: FileFormat,
    /// UTC timestamp when the file was opened/saved.
    pub opened_at: DateTime<Utc>,
}

/// Window metadata returned to the frontend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowKind {
    /// Primary Data Editor window.
    DataEditor,
    /// Output Viewer window.
    OutputViewer,
    /// Syntax Editor window.
    SyntaxEditor,
}

/// Live window descriptor synchronized across windows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowInfo {
    /// Tauri window label.
    pub label: String,
    /// Window category.
    pub kind: WindowKind,
    /// Current window title.
    pub title: String,
    /// Whether this window currently holds focus.
    pub focused: bool,
}

/// Complete session snapshot consumed by React stores across windows.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveSessionSnapshot {
    /// Currently active dataset summary, if any.
    pub active_dataset: Option<DatasetSummary>,
    /// All open datasets in the session.
    pub open_datasets: Vec<DatasetSummary>,
    /// Synchronized UI preferences.
    pub ui_prefs: UiPreferences,
    /// Recently opened files (newest first).
    pub recent_files: Vec<RecentFileEntry>,
    /// Current processor status bar message.
    pub status_message: String,
    /// Currently open desktop windows.
    pub open_windows: Vec<WindowInfo>,
    /// `true` if the active dataset has an undo step available.
    pub can_undo: bool,
    /// `true` if the active dataset has a redo step available.
    pub can_redo: bool,
    /// Description of the next undo step, if any.
    pub undo_label: Option<String>,
    /// Description of the next redo step, if any.
    pub redo_label: Option<String>,
    /// Monotonic mutation counter for the active dataset (used by virtualized grids).
    pub data_version: u64,
}

/// Open SPSS syntax document managed by the Syntax Editor window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyntaxDocument {
    /// Unique identifier.
    pub id: Uuid,
    /// Display title (e.g. `"Syntax1"` or file basename).
    pub title: String,
    /// Optional disk path for saved `.sps` files.
    pub file_path: Option<String>,
    /// Full `.sps` source text.
    pub content: String,
    /// `true` if edited since last save.
    pub is_modified: bool,
}

impl SyntaxDocument {
    /// Creates a starter syntax document with a brief comment header.
    pub fn new_starter(title: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            title: title.into(),
            file_path: None,
            content: "* StatNova SPSS Syntax Editor.\n* Press Ctrl+R to run selection/current command, Ctrl+Shift+R to run all.\n\n".into(),
            is_modified: false,
        }
    }
}

/// Maximum number of undo steps retained per Output Document.
pub const MAX_OUTPUT_HISTORY: usize = 30;

/// Bounded per-document Undo/Redo stack for Output Viewer & Pivot Table Editor.
#[derive(Debug, Clone, Default)]
pub struct OutputEditHistory {
    undo_stack: VecDeque<(String, OutputDocument, OutputDocument)>,
    redo_stack: VecDeque<(String, OutputDocument, OutputDocument)>,
}

impl OutputEditHistory {
    /// Creates an empty output history stack.
    pub fn new() -> Self {
        Self::default()
    }

    /// Pushes a before/after snapshot and clears the redo branch.
    pub fn push(
        &mut self,
        label: impl Into<String>,
        before: OutputDocument,
        after: OutputDocument,
    ) {
        self.redo_stack.clear();
        self.undo_stack.push_back((label.into(), before, after));
        while self.undo_stack.len() > MAX_OUTPUT_HISTORY {
            self.undo_stack.pop_front();
        }
    }

    /// Reverts the most recent edit.
    pub fn undo(&mut self, current: &mut OutputDocument) -> Option<String> {
        let (label, before, after) = self.undo_stack.pop_back()?;
        *current = before.clone();
        self.redo_stack.push_back((label.clone(), before, after));
        Some(label)
    }

    /// Re-applies the most recently undone edit.
    pub fn redo(&mut self, current: &mut OutputDocument) -> Option<String> {
        let (label, before, after) = self.redo_stack.pop_back()?;
        *current = after.clone();
        self.undo_stack.push_back((label.clone(), before, after));
        Some(label)
    }

    /// `true` if an undo step exists.
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// `true` if a redo step exists.
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Label of the top undo step.
    pub fn undo_label(&self) -> Option<String> {
        self.undo_stack.back().map(|(l, _, _)| l.clone())
    }

    /// Label of the top redo step.
    pub fn redo_label(&self) -> Option<String> {
        self.redo_stack.back().map(|(l, _, _)| l.clone())
    }
}

/// Summary descriptor of an open Output Document.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutputDocumentSummary {
    /// Document UUID.
    pub id: Uuid,
    /// Display title.
    pub title: String,
    /// Optional `.snvo` path on disk.
    pub file_path: Option<String>,
    /// Dirty flag.
    pub is_modified: bool,
    /// Number of top-level nodes.
    pub node_count: usize,
    /// Number of pivot tables inside the document.
    pub pivot_table_count: usize,
}

/// Complete Output Viewer snapshot synchronized across windows.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutputDocumentSnapshot {
    /// Active Output Document (for Classic Viewer & Workbook Mode).
    pub active_document: OutputDocument,
    /// All open Output Documents in this session.
    pub open_documents: Vec<OutputDocumentSummary>,
    /// Whether output undo is available.
    pub can_undo: bool,
    /// Whether output redo is available.
    pub can_redo: bool,
    /// Label of next output undo step.
    pub undo_label: Option<String>,
    /// Label of next output redo step.
    pub redo_label: Option<String>,
    /// Number of configured OMS rules.
    pub oms_rule_count: usize,
}

/// Multi-format clipboard payload for 1-click Copy APA Table / LaTeX.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipboardPayload {
    /// Inline-styled APA/SPSS HTML for MS Word & Google Docs paste.
    pub html: String,
    /// Tab-aligned plain text fallback.
    pub plain_text: String,
    /// Publication-ready LaTeX `threeparttable` snippet.
    pub latex: String,
}

/// Outcome returned by [`AppState::run_workbook_syntax_cell`].
pub struct WorkbookSyntaxRunOutcome {
    /// Updated Output Viewer document snapshot.
    pub output_snapshot: OutputDocumentSnapshot,
    /// Syntax execution log and summary.
    pub execution: ExecutionResult,
    /// Mutated active dataset id & version, if any.
    pub mutated_dataset: Option<(Uuid, u64)>,
}

/// Outcome returned by [`AppState::run_statistical_procedure`].
pub struct ProcedureRunOutcome {
    /// Completed statistical procedure output.
    pub output: ProcedureOutput,
    /// Updated Output Viewer document snapshot.
    pub output_snapshot: OutputDocumentSnapshot,
    /// Mutated active dataset id & version when the procedure added/changed variables.
    pub mutated_dataset: Option<(Uuid, u64)>,
}

/// OMS rule paired with its pending buffered output count.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OmsRuleView {
    /// Rule configuration.
    pub rule: OmsRule,
    /// Number of captured procedure outputs awaiting flush.
    pub buffered_count: usize,
}

/// One unsaved document entry returned by [`AppState::unsaved_summary`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnsavedItem {
    /// `"dataset" | "output" | "syntax"`
    pub kind: String,
    pub id: String,
    pub title: String,
    pub file_path: Option<String>,
}

/// Summary of all modified documents across datasets, outputs, and syntax editors.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UnsavedSummary {
    pub datasets: Vec<UnsavedItem>,
    pub outputs: Vec<UnsavedItem>,
    pub syntax: Vec<UnsavedItem>,
    pub total_count: usize,
}

/// Internal session state protected by an `RwLock`.
pub struct SessionData {
    /// Open datasets keyed by their UUID.
    pub datasets: IndexMap<Uuid, Dataset>,
    /// Active dataset id.
    pub active_dataset_id: Option<Uuid>,
    /// Counter for generating `DataSet1`, `DataSet2`, ...
    pub dataset_counter: usize,
    /// Recently used files (capped at [`MAX_RECENT_FILES`]).
    pub recent_files: Vec<RecentFileEntry>,
    /// Synchronized UI preferences.
    pub ui_prefs: UiPreferences,
    /// Status bar processor message.
    pub status_message: String,
    /// Per-dataset undo/redo history stacks.
    pub histories: HashMap<Uuid, EditHistory>,
    /// Per-dataset mutation counters for cache invalidation.
    pub data_versions: HashMap<Uuid, u64>,
    /// Open syntax editor documents.
    pub syntax_documents: IndexMap<Uuid, SyntaxDocument>,
    /// Active syntax document id.
    pub active_syntax_id: Option<Uuid>,
    /// Counter for generating `Syntax1`, `Syntax2`, ...
    pub syntax_counter: usize,
    /// Registered statistical procedures for generic syntax dispatch.
    pub procedure_registry: ProcedureRegistry,
    /// External Python3 / R subprocess bridge configuration.
    pub script_bridge_config: ScriptBridgeConfig,
    /// Accumulated output log displayed in legacy Output Viewer log calls.
    pub output_log: Vec<ProcedureOutput>,
    /// Open Output Viewer / Workbook documents (Stage 7).
    pub output_documents: IndexMap<Uuid, OutputDocument>,
    /// Active Output Document id.
    pub active_output_id: Option<Uuid>,
    /// Counter for generating `Output1`, `Output2`, ...
    pub output_counter: usize,
    /// Per-output-document undo/redo history stacks (max 30 steps).
    pub output_histories: HashMap<Uuid, OutputEditHistory>,
    /// Session Output Management System (OMS) rule & buffer manager.
    pub oms_manager: OmsManager,
}

impl Default for SessionData {
    fn default() -> Self {
        let initial = Dataset::new("DataSet1");
        let id = initial.id;
        let mut datasets = IndexMap::new();
        datasets.insert(id, initial);
        let mut histories = HashMap::new();
        histories.insert(id, EditHistory::new());
        let mut data_versions = HashMap::new();
        data_versions.insert(id, 1);
        let starter_syntax = SyntaxDocument::new_starter("Syntax1");
        let syntax_id = starter_syntax.id;
        let mut syntax_documents = IndexMap::new();
        syntax_documents.insert(syntax_id, starter_syntax);
        let starter_output = OutputDocument::new("Output1");
        let output_id = starter_output.id;
        let mut output_documents = IndexMap::new();
        output_documents.insert(output_id, starter_output);
        let mut output_histories = HashMap::new();
        output_histories.insert(output_id, OutputEditHistory::new());
        let mut procedure_registry = ProcedureRegistry::new();
        let _ = stat_base::register_all(&mut procedure_registry);
        let _ = stat_glm::register_all(&mut procedure_registry);
        let _ = stat_ml::register_all(&mut procedure_registry);
        let _ = stat_addons::register_all(&mut procedure_registry);
        Self {
            datasets,
            active_dataset_id: Some(id),
            dataset_counter: 1,
            recent_files: Vec::new(),
            ui_prefs: UiPreferences::default(),
            status_message: "StatNova Processor is ready".to_string(),
            histories,
            data_versions,
            syntax_documents,
            active_syntax_id: Some(syntax_id),
            syntax_counter: 1,
            procedure_registry,
            script_bridge_config: ScriptBridgeConfig::default(),
            output_log: Vec::new(),
            output_documents,
            active_output_id: Some(output_id),
            output_counter: 1,
            output_histories,
            oms_manager: OmsManager::new(),
        }
    }
}

/// Result of [`AppState::replace_in_dataset`].
pub struct ReplaceOutcome {
    /// Number of modified cells.
    pub replaced_count: usize,
    /// Next match to highlight, if replacing one cell at a time.
    pub next_match: Option<FindMatch>,
    /// Dataset id and incremented mutation version when at least one cell changed.
    pub mutated: Option<(Uuid, u64)>,
}

/// Thread-safe application state managed by Tauri.
pub struct AppState {
    inner: RwLock<SessionData>,
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

/// Converts a [`StatError`] into an IPC-ready [`SerializedStatError`].
pub fn to_ipc_stat_error(err: StatError) -> SerializedStatError {
    SerializedStatError::from(err)
}

/// Converts an [`IoError`] into an IPC-ready [`SerializedStatError`].
pub fn to_ipc_io_error(err: IoError) -> SerializedStatError {
    SerializedStatError::from(StatError::from(err))
}

/// Converts a [`stat_transform::TransformError`] into an IPC-ready [`SerializedStatError`].
pub fn to_ipc_transform_error(err: stat_transform::TransformError) -> SerializedStatError {
    SerializedStatError::from(StatError::from(err))
}

fn lock_poisoned_error() -> SerializedStatError {
    SerializedStatError::from(StatError::ComputationError(
        "application state lock poisoned".to_string(),
    ))
}

fn parse_uuid(id_str: &str) -> Result<Uuid, SerializedStatError> {
    Uuid::parse_str(id_str).map_err(|e| {
        SerializedStatError::from(StatError::InvalidParameter {
            name: "dataset_id".to_string(),
            reason: format!("invalid dataset UUID '{id_str}': {e}"),
        })
    })
}

/// Formats the classic IBM SPSS Data Editor window title for a dataset summary.
pub fn format_data_editor_title(summary: Option<&DatasetSummary>) -> String {
    match summary {
        Some(s) => {
            let doc = s
                .file_path
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Untitled1".to_string());
            format!("{doc} [{}] - StatNova Data Editor", s.name)
        }
        None => "StatNova Data Editor".to_string(),
    }
}

impl AppState {
    /// Creates a new [`AppState`] initialized with an empty `DataSet1`.
    pub fn new() -> Self {
        Self {
            inner: RwLock::new(SessionData::default()),
        }
    }

    fn next_dataset_name(data: &mut SessionData) -> String {
        loop {
            data.dataset_counter += 1;
            let candidate = format!("DataSet{}", data.dataset_counter);
            if !data.datasets.values().any(|d| d.name == candidate) {
                return candidate;
            }
        }
    }

    fn push_recent_file(data: &mut SessionData, path: &Path, format: FileFormat) {
        let path_str = path.to_string_lossy().into_owned();
        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path_str.clone());
        data.recent_files.retain(|r| r.path != path_str);
        data.recent_files.insert(
            0,
            RecentFileEntry {
                path: path_str,
                file_name,
                format,
                opened_at: Utc::now(),
            },
        );
        data.recent_files.truncate(MAX_RECENT_FILES);
    }

    fn bump_version(data: &mut SessionData, id: Uuid) -> u64 {
        let entry = data.data_versions.entry(id).or_insert(1);
        *entry += 1;
        *entry
    }

    fn build_snapshot(guard: &SessionData, open_windows: Vec<WindowInfo>) -> ActiveSessionSnapshot {
        let active_dataset = guard
            .active_dataset_id
            .and_then(|id| guard.datasets.get(&id))
            .map(Dataset::summary);
        let open_datasets = guard.datasets.values().map(Dataset::summary).collect();
        let active_hist = guard
            .active_dataset_id
            .and_then(|id| guard.histories.get(&id));
        let data_version = guard
            .active_dataset_id
            .and_then(|id| guard.data_versions.get(&id).copied())
            .unwrap_or(0);
        ActiveSessionSnapshot {
            active_dataset,
            open_datasets,
            ui_prefs: guard.ui_prefs.clone(),
            recent_files: guard.recent_files.clone(),
            status_message: guard.status_message.clone(),
            open_windows,
            can_undo: active_hist.is_some_and(EditHistory::can_undo),
            can_redo: active_hist.is_some_and(EditHistory::can_redo),
            undo_label: active_hist.and_then(EditHistory::undo_label),
            redo_label: active_hist.and_then(EditHistory::redo_label),
            data_version,
        }
    }

    /// Returns a full snapshot of the active session.
    pub fn snapshot(
        &self,
        open_windows: Vec<WindowInfo>,
    ) -> Result<ActiveSessionSnapshot, SerializedStatError> {
        let guard = self.inner.read().map_err(|_| lock_poisoned_error())?;
        Ok(Self::build_snapshot(&guard, open_windows))
    }

    /// Creates a new empty dataset (`DataSet{N}`) and activates it.
    pub fn new_dataset(&self) -> Result<DatasetSummary, SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let name = Self::next_dataset_name(&mut guard);
        let ds = Dataset::new(name);
        let id = ds.id;
        let summary = ds.summary();
        guard.datasets.insert(id, ds);
        guard.histories.insert(id, EditHistory::new());
        guard.data_versions.insert(id, 1);
        guard.active_dataset_id = Some(id);
        guard.status_message = format!("Created empty dataset '{}'", summary.name);
        Ok(summary)
    }

    /// Switches the active dataset to `dataset_id`.
    pub fn set_active_dataset(
        &self,
        dataset_id: &str,
    ) -> Result<DatasetSummary, SerializedStatError> {
        let uuid = parse_uuid(dataset_id)?;
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let summary = guard
            .datasets
            .get(&uuid)
            .map(Dataset::summary)
            .ok_or_else(|| {
                SerializedStatError::from(StatError::InvalidParameter {
                    name: "dataset_id".to_string(),
                    reason: format!("dataset '{dataset_id}' is not open"),
                })
            })?;
        guard.active_dataset_id = Some(uuid);
        guard.status_message = format!("Active dataset: {}", summary.name);
        Ok(summary)
    }

    /// Closes an open dataset. When the last dataset is closed, a fresh empty dataset is created
    /// so the Data Editor always retains a valid active workspace.
    pub fn close_dataset(
        &self,
        dataset_id: &str,
    ) -> Result<Option<DatasetSummary>, SerializedStatError> {
        let uuid = parse_uuid(dataset_id)?;
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        if guard.datasets.shift_remove(&uuid).is_none() {
            return Err(SerializedStatError::from(StatError::InvalidParameter {
                name: "dataset_id".to_string(),
                reason: format!("dataset '{dataset_id}' is not open"),
            }));
        }
        guard.histories.remove(&uuid);
        guard.data_versions.remove(&uuid);

        if guard.datasets.is_empty() {
            let name = Self::next_dataset_name(&mut guard);
            let fresh = Dataset::new(name);
            let fresh_id = fresh.id;
            let summary = fresh.summary();
            guard.datasets.insert(fresh_id, fresh);
            guard.histories.insert(fresh_id, EditHistory::new());
            guard.data_versions.insert(fresh_id, 1);
            guard.active_dataset_id = Some(fresh_id);
            guard.status_message = format!("Closed dataset; opened empty '{}'", summary.name);
            return Ok(Some(summary));
        }

        if guard.active_dataset_id == Some(uuid) {
            let next_id = guard.datasets.keys().next().copied();
            guard.active_dataset_id = next_id;
        }
        let active = guard
            .active_dataset_id
            .and_then(|id| guard.datasets.get(&id))
            .map(Dataset::summary);
        guard.status_message = "Dataset closed".to_string();
        Ok(active)
    }

    /// Returns a formatted [`DatasetPage`] window for the active dataset.
    pub fn preview_page(
        &self,
        offset: usize,
        limit: usize,
    ) -> Result<DatasetPage, SerializedStatError> {
        let guard = self.inner.read().map_err(|_| lock_poisoned_error())?;
        let ds = guard
            .active_dataset_id
            .and_then(|id| guard.datasets.get(&id))
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;
        ds.slice_page(offset, limit, guard.ui_prefs.show_value_labels)
            .map_err(to_ipc_stat_error)
    }

    /// Returns the ordered variable metadata list of the active dataset.
    pub fn active_variables(&self) -> Result<Vec<VariableMetadata>, SerializedStatError> {
        let guard = self.inner.read().map_err(|_| lock_poisoned_error())?;
        let ds = guard
            .active_dataset_id
            .and_then(|id| guard.datasets.get(&id))
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;
        Ok(ds.variables().values().cloned().collect())
    }

    /// Loads a dataset from disk via `stat-io`, opens or replaces the initial untouched
    /// empty dataset (matching SPSS behavior), and records it in `recent_files`.
    pub fn open_file(
        &self,
        path: &Path,
        mut options: ReadOptions,
    ) -> Result<DatasetSummary, SerializedStatError> {
        let format = match options.format {
            Some(f) => f,
            None => detect_format(path).map_err(to_ipc_io_error)?,
        };
        options.format = Some(format);

        let mut ds = read_dataset(path, options).map_err(to_ipc_io_error)?;
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;

        // Replace untouched initial empty placeholder if it is the only open dataset.
        let replace_placeholder = guard.datasets.len() == 1
            && guard
                .datasets
                .values()
                .next()
                .is_some_and(|d| d.var_count() == 0 && d.file_path.is_none() && !d.is_modified);
        if replace_placeholder {
            guard.datasets.clear();
        }

        let ds_name = Self::next_dataset_name(&mut guard);
        ds.name = ds_name;
        ds.file_path = Some(PathBuf::from(path));
        ds.is_modified = false;

        let id = ds.id;
        let summary = ds.summary();
        guard.datasets.insert(id, ds);
        guard.histories.insert(id, EditHistory::new());
        guard.data_versions.insert(id, 1);
        guard.active_dataset_id = Some(id);
        Self::push_recent_file(&mut guard, path, format);
        guard.status_message = format!(
            "Opened '{}' ({} cases, {} variables)",
            summary
                .file_path
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| summary.name.clone()),
            summary.row_count,
            summary.var_count
        );
        Ok(summary)
    }

    /// Inserts an already-loaded [`Dataset`] (e.g., from a SQLite database query) as the
    /// active dataset, replacing an untouched initial empty placeholder when present.
    pub fn insert_loaded_dataset(
        &self,
        mut ds: Dataset,
    ) -> Result<DatasetSummary, SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;

        let replace_placeholder = guard.datasets.len() == 1
            && guard
                .datasets
                .values()
                .next()
                .is_some_and(|d| d.var_count() == 0 && d.file_path.is_none() && !d.is_modified);
        if replace_placeholder {
            guard.datasets.clear();
        }

        let trimmed = ds.name.trim().to_string();
        let name_taken = !trimmed.is_empty() && guard.datasets.values().any(|d| d.name == trimmed);
        if trimmed.is_empty() || name_taken {
            ds.name = Self::next_dataset_name(&mut guard);
        } else {
            ds.name = trimmed;
        }
        ds.is_modified = false;

        let id = ds.id;
        let summary = ds.summary();
        guard.datasets.insert(id, ds);
        guard.histories.insert(id, EditHistory::new());
        guard.data_versions.insert(id, 1);
        guard.active_dataset_id = Some(id);
        guard.status_message = format!(
            "Imported '{}' ({} cases, {} variables)",
            summary.name, summary.row_count, summary.var_count
        );
        Ok(summary)
    }

    /// Saves the active dataset to `path` via `stat-io`, clears `is_modified`, and updates `recent_files`.
    pub fn save_active_file(
        &self,
        path: Option<&Path>,
        options: WriteOptions,
    ) -> Result<DatasetSummary, SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let active_id = guard
            .active_dataset_id
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let target_path = {
            let ds = guard
                .datasets
                .get(&active_id)
                .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;
            match path {
                Some(p) => p.to_path_buf(),
                None => ds.file_path.clone().ok_or_else(|| {
                    SerializedStatError::from(StatError::InvalidParameter {
                        name: "path".to_string(),
                        reason: "active dataset has no file path yet; use Save As".to_string(),
                    })
                })?,
            }
        };

        {
            let ds = guard
                .datasets
                .get(&active_id)
                .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;
            write_dataset(ds, &target_path, options).map_err(to_ipc_io_error)?;
        }

        let summary = {
            let ds = guard
                .datasets
                .get_mut(&active_id)
                .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;
            ds.file_path = Some(target_path.clone());
            ds.is_modified = false;
            ds.summary()
        };

        if let Ok(fmt) = detect_format(&target_path) {
            Self::push_recent_file(&mut guard, &target_path, fmt);
        }
        guard.status_message = format!("Saved '{}'", target_path.display());
        Ok(summary)
    }

    /// Populates a 50-case Indonesian student research sample dataset covering numeric,
    /// string, value labels, user-missing values, and SPSS ISO dates.
    pub fn load_sample_dataset(&self) -> Result<DatasetSummary, SerializedStatError> {
        const NAMES: [&str; 25] = [
            "Andi Pratama",
            "Budi Santoso",
            "Citra Lestari",
            "Dewi Anggraini",
            "Eko Wijaya",
            "Fitri Handayani",
            "Gilang Ramadhan",
            "Hana Permata",
            "Indra Kusuma",
            "Joko Susilo",
            "Kartika Sari",
            "Lukman Hakim",
            "Maya Puspita",
            "Nadia Putri",
            "Oki Setiawan",
            "Putri Wulandari",
            "Qori Amalia",
            "Rizky Saputra",
            "Sari Rahmawati",
            "Taufik Hidayat",
            "Ulfa Zahra",
            "Vina Melati",
            "Wahyu Nugroho",
            "Xena Maharani",
            "Yusuf Maulana",
        ];

        let mut ids: Vec<i64> = Vec::with_capacity(50);
        let mut nama: Vec<String> = Vec::with_capacity(50);
        let mut gender: Vec<i64> = Vec::with_capacity(50);
        let mut usia: Vec<Option<i64>> = Vec::with_capacity(50);
        let mut motivasi_x1: Vec<f64> = Vec::with_capacity(50);
        let mut disiplin_x2: Vec<f64> = Vec::with_capacity(50);
        let mut kinerja_y: Vec<Option<f64>> = Vec::with_capacity(50);
        let mut tanggal_survei: Vec<NaiveDate> = Vec::with_capacity(50);

        for i in 0..50usize {
            let case_no = (i + 1) as i64;
            ids.push(case_no);
            let base_name = NAMES[i % NAMES.len()];
            let suffix = if i >= NAMES.len() { " II" } else { "" };
            nama.push(format!("{base_name}{suffix}"));
            gender.push(if i % 2 == 0 { 1 } else { 2 });
            usia.push(match i {
                9 | 34 => Some(99),
                21 => None,
                _ => Some(19 + (i as i64 % 6)),
            });
            let m = 3.10 + ((i * 7) % 19) as f64 * 0.10;
            let d = 2.95 + ((i * 5) % 20) as f64 * 0.10;
            let k = 62.0 + (m * 4.5) + (d * 3.8) - (i % 5) as f64 * 1.15;
            motivasi_x1.push((m * 100.0).round() / 100.0);
            disiplin_x2.push((d * 100.0).round() / 100.0);
            kinerja_y.push(if i == 41 {
                None
            } else {
                Some((k * 100.0).round() / 100.0)
            });
            let day = ((i % 28) + 1) as u32;
            let month = if i < 28 { 3 } else { 4 };
            tanggal_survei.push(NaiveDate::from_ymd_opt(2026, month, day).unwrap_or_default());
        }

        let df = DataFrame::new_infer_height(vec![
            Column::new(PlSmallStr::from("id"), &ids),
            Column::new(PlSmallStr::from("nama"), &nama),
            Column::new(PlSmallStr::from("gender"), &gender),
            Column::new(PlSmallStr::from("usia"), &usia),
            Column::new(PlSmallStr::from("motivasi_x1"), &motivasi_x1),
            Column::new(PlSmallStr::from("disiplin_x2"), &disiplin_x2),
            Column::new(PlSmallStr::from("kinerja_y"), &kinerja_y),
            Column::new(PlSmallStr::from("tanggal_survei"), &tanggal_survei),
        ])
        .map_err(|e| to_ipc_stat_error(StatError::Polars(e)))?;

        let mut ds = Dataset::from_dataframe("SampleSurvey", df).map_err(to_ipc_stat_error)?;
        ds.update_metadata("id", |m| {
            m.label = Some("ID Responden".into());
            m.width = 6;
            m.decimals = 0;
            m.columns = 6;
            Ok(())
        })
        .map_err(to_ipc_stat_error)?;

        ds.update_metadata("nama", |m| {
            m.label = Some("Nama Lengkap Mahasiswa".into());
            m.width = 32;
            m.columns = 18;
            Ok(())
        })
        .map_err(to_ipc_stat_error)?;

        ds.update_metadata("gender", |m| {
            m.label = Some("Jenis Kelamin".into());
            m.measure = MeasureLevel::Nominal;
            m.width = 4;
            m.decimals = 0;
            m.columns = 10;
            m.value_labels.insert(ValueKey::num(1.0), "Laki-laki");
            m.value_labels.insert(ValueKey::num(2.0), "Perempuan");
            Ok(())
        })
        .map_err(to_ipc_stat_error)?;

        ds.update_metadata("usia", |m| {
            m.label = Some("Usia (Tahun)".into());
            m.measure = MeasureLevel::Scale;
            m.width = 4;
            m.decimals = 0;
            m.columns = 8;
            m.missing_values = MissingValues::DiscreteNumeric(vec![OrderedFloat(99.0)]);
            m.value_labels.insert(ValueKey::num(99.0), "Tidak Menjawab");
            Ok(())
        })
        .map_err(to_ipc_stat_error)?;

        ds.update_metadata("motivasi_x1", |m| {
            m.label = Some("Skor Motivasi Belajar (X1)".into());
            m.measure = MeasureLevel::Scale;
            m.decimals = 2;
            m.columns = 11;
            Ok(())
        })
        .map_err(to_ipc_stat_error)?;

        ds.update_metadata("disiplin_x2", |m| {
            m.label = Some("Skor Disiplin Akademik (X2)".into());
            m.measure = MeasureLevel::Scale;
            m.decimals = 2;
            m.columns = 11;
            Ok(())
        })
        .map_err(to_ipc_stat_error)?;

        ds.update_metadata("kinerja_y", |m| {
            m.label = Some("Indeks Kinerja Studi (Y)".into());
            m.measure = MeasureLevel::Scale;
            m.decimals = 2;
            m.columns = 11;
            Ok(())
        })
        .map_err(to_ipc_stat_error)?;

        ds.update_metadata("tanggal_survei", |m| {
            m.label = Some("Tanggal Pengisian Survei".into());
            m.columns = 13;
            Ok(())
        })
        .map_err(to_ipc_stat_error)?;

        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let replace_placeholder = guard.datasets.len() == 1
            && guard
                .datasets
                .values()
                .next()
                .is_some_and(|d| d.var_count() == 0 && d.file_path.is_none() && !d.is_modified);
        if replace_placeholder {
            guard.datasets.clear();
            guard.histories.clear();
            guard.data_versions.clear();
        }
        let name = Self::next_dataset_name(&mut guard);
        ds.name = name;
        let id = ds.id;
        let summary = ds.summary();
        guard.datasets.insert(id, ds);
        guard.histories.insert(id, EditHistory::new());
        guard.data_versions.insert(id, 1);
        guard.active_dataset_id = Some(id);
        guard.status_message = format!(
            "Loaded sample dataset '{}' ({} cases, {} variables)",
            summary.name, summary.row_count, summary.var_count
        );
        Ok(summary)
    }

    // -----------------------------------------------------------------------
    // Interactive Data Editor Operations (with Undo/Redo)
    // -----------------------------------------------------------------------

    fn capture_cell_input(
        ds: &Dataset,
        row_index: usize,
        col_index: usize,
    ) -> Result<CellInput, SerializedStatError> {
        if row_index >= ds.row_count() {
            return Ok(CellInput::Empty);
        }
        let page = ds
            .slice_page(row_index, 1, false)
            .map_err(to_ipc_stat_error)?;
        let Some(row) = page.rows.first() else {
            return Ok(CellInput::Empty);
        };
        let Some(cell) = row.get(col_index) else {
            return Ok(CellInput::Empty);
        };
        Ok(match cell {
            CellDisplayValue::SystemMissing => CellInput::Empty,
            CellDisplayValue::Numeric { raw, .. } => CellInput::Numeric(*raw),
            CellDisplayValue::String { raw, .. } => CellInput::String(raw.clone()),
            CellDisplayValue::Labeled { raw, .. } => match raw {
                ValueKey::Numeric(v) => CellInput::Numeric(v.0),
                ValueKey::String(s) => CellInput::String(s.clone()),
            },
        })
    }

    /// Updates a single cell by `(row_index, var_name)` with Undo/Redo tracking.
    pub fn set_cell_value(
        &self,
        row_index: usize,
        var_name: &str,
        raw_value: Option<String>,
    ) -> Result<(Uuid, u64), SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let active_id = guard
            .active_dataset_id
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let input = match raw_value {
            None => CellInput::Empty,
            Some(s) => CellInput::RawText(s),
        };

        let SessionData {
            datasets,
            histories,
            ..
        } = &mut *guard;
        let ds = datasets
            .get_mut(&active_id)
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let col_idx = ds
            .variables()
            .get_index_of(var_name)
            .ok_or_else(|| to_ipc_stat_error(StatError::VariableNotFound(var_name.to_string())))?;

        let within_bounds = row_index < ds.row_count();
        if within_bounds {
            let old_val = Self::capture_cell_input(ds, row_index, col_idx)?;
            ds.set_cell(row_index, var_name, input.clone())
                .map_err(to_ipc_stat_error)?;
            let new_val = Self::capture_cell_input(ds, row_index, col_idx)?;
            histories.entry(active_id).or_default().push_cell_delta(
                format!("Edit {var_name}[{}]", row_index + 1),
                row_index,
                var_name,
                old_val,
                new_val,
            );
        } else {
            let before = ds.clone();
            ds.set_cell(row_index, var_name, input)
                .map_err(to_ipc_stat_error)?;
            let after = ds.clone();
            histories.entry(active_id).or_default().push_snapshot(
                format!("Edit {var_name}[{}]", row_index + 1),
                before,
                after,
            );
        }

        let version = Self::bump_version(&mut guard, active_id);
        guard.status_message = format!("Updated {var_name} at case {}", row_index + 1);
        Ok((active_id, version))
    }

    /// Updates a cell by column index; automatically creates phantom variables
    /// (`VAR00001`, ...) when `col_index >= var_count()`.
    pub fn set_cell_by_col_index(
        &self,
        row_index: usize,
        col_index: usize,
        raw_value: Option<String>,
    ) -> Result<(Uuid, u64), SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let active_id = guard
            .active_dataset_id
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let SessionData {
            datasets,
            histories,
            ..
        } = &mut *guard;
        let ds = datasets
            .get_mut(&active_id)
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        if col_index < ds.var_count() {
            let var_name = ds
                .variables()
                .get_index(col_index)
                .map(|(k, _)| k.clone())
                .ok_or_else(|| {
                    to_ipc_stat_error(StatError::VariableNotFound(format!("col {col_index}")))
                })?;
            drop(guard);
            return self.set_cell_value(row_index, &var_name, raw_value);
        }

        let before = ds.clone();
        let input = match &raw_value {
            None => CellInput::Empty,
            Some(s) => CellInput::RawText(s.clone()),
        };

        let mut target_name = String::new();
        for c in ds.var_count()..=col_index {
            let name = ds.next_auto_variable_name();
            let meta = if c == col_index {
                match raw_value.as_deref().map(str::trim) {
                    None | Some("") | Some(".") => {
                        VariableMetadata::new_numeric(&name).map_err(to_ipc_stat_error)?
                    }
                    Some(text) => {
                        let normalized = if !text.contains('.') && text.matches(',').count() == 1 {
                            text.replace(',', ".")
                        } else {
                            text.to_string()
                        };
                        if normalized.parse::<f64>().is_ok_and(f64::is_finite) {
                            VariableMetadata::new_numeric(&name).map_err(to_ipc_stat_error)?
                        } else {
                            VariableMetadata::new_string(
                                &name,
                                text.len().clamp(8, stat_core::metadata::MAX_STRING_BYTES),
                            )
                            .map_err(to_ipc_stat_error)?
                        }
                    }
                }
            } else {
                VariableMetadata::new_numeric(&name).map_err(to_ipc_stat_error)?
            };
            ds.insert_empty_variable_at(ds.var_count(), meta)
                .map_err(to_ipc_stat_error)?;
            if c == col_index {
                target_name = name;
            }
        }

        ds.set_cell(row_index, &target_name, input)
            .map_err(to_ipc_stat_error)?;
        let after = ds.clone();
        histories.entry(active_id).or_default().push_snapshot(
            format!("Create {target_name} & edit [{}]", row_index + 1),
            before,
            after,
        );

        let version = Self::bump_version(&mut guard, active_id);
        guard.status_message = format!("Created variable '{target_name}'");
        Ok((active_id, version))
    }

    /// Pastes a rectangular cell matrix from clipboard with Undo/Redo tracking.
    pub fn bulk_paste_cells(
        &self,
        start_row: usize,
        start_col: usize,
        matrix: Vec<Vec<String>>,
    ) -> Result<(BulkPasteResult, Uuid, u64), SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let active_id = guard
            .active_dataset_id
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let SessionData {
            datasets,
            histories,
            ..
        } = &mut *guard;
        let ds = datasets
            .get_mut(&active_id)
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let before = ds.clone();
        let res = ds
            .bulk_paste(start_row, start_col, matrix)
            .map_err(to_ipc_stat_error)?;
        if res.rows_affected > 0 && res.cols_affected > 0 {
            let after = ds.clone();
            histories.entry(active_id).or_default().push_snapshot(
                format!("Paste {}x{} cells", res.rows_affected, res.cols_affected),
                before,
                after,
            );
        }
        let version = Self::bump_version(&mut guard, active_id);
        guard.status_message = format!("Pasted {}x{} cells", res.rows_affected, res.cols_affected);
        Ok((res, active_id, version))
    }

    /// Clears selected cells to system-missing with Undo/Redo tracking.
    pub fn clear_selected_cells(
        &self,
        cells: Vec<(usize, String)>,
    ) -> Result<(Uuid, u64), SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let active_id = guard
            .active_dataset_id
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let SessionData {
            datasets,
            histories,
            ..
        } = &mut *guard;
        let ds = datasets
            .get_mut(&active_id)
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let before = ds.clone();
        let cleared = ds.clear_cells(&cells).map_err(to_ipc_stat_error)?;
        if cleared > 0 {
            let after = ds.clone();
            histories.entry(active_id).or_default().push_snapshot(
                format!("Clear {cleared} cell(s)"),
                before,
                after,
            );
        }
        let version = Self::bump_version(&mut guard, active_id);
        guard.status_message = format!("Cleared {cleared} cell(s)");
        Ok((active_id, version))
    }

    /// Inserts `count` empty cases at `at_row` with Undo/Redo tracking.
    pub fn insert_cases(
        &self,
        at_row: usize,
        count: usize,
    ) -> Result<(Uuid, u64), SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let active_id = guard
            .active_dataset_id
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let SessionData {
            datasets,
            histories,
            ..
        } = &mut *guard;
        let ds = datasets
            .get_mut(&active_id)
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        if ds.var_count() == 0 {
            let auto_name = ds.next_auto_variable_name();
            let meta = VariableMetadata::new_numeric(&auto_name).map_err(to_ipc_stat_error)?;
            let before = ds.clone();
            ds.insert_empty_variable_at(0, meta)
                .map_err(to_ipc_stat_error)?;
            ds.insert_cases(0, count).map_err(to_ipc_stat_error)?;
            let after = ds.clone();
            histories.entry(active_id).or_default().push_snapshot(
                format!("Insert {count} case(s)"),
                before,
                after,
            );
        } else {
            let before = ds.clone();
            ds.insert_cases(at_row, count).map_err(to_ipc_stat_error)?;
            let after = ds.clone();
            histories.entry(active_id).or_default().push_snapshot(
                format!("Insert {count} case(s)"),
                before,
                after,
            );
        }

        let version = Self::bump_version(&mut guard, active_id);
        guard.status_message = format!("Inserted {count} case(s)");
        Ok((active_id, version))
    }

    /// Deletes cases at `row_indices` with Undo/Redo tracking.
    pub fn delete_cases(
        &self,
        row_indices: Vec<usize>,
    ) -> Result<(Uuid, u64), SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let active_id = guard
            .active_dataset_id
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let SessionData {
            datasets,
            histories,
            ..
        } = &mut *guard;
        let ds = datasets
            .get_mut(&active_id)
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let before = ds.clone();
        let deleted = ds.delete_cases(&row_indices).map_err(to_ipc_stat_error)?;
        if deleted > 0 {
            let after = ds.clone();
            histories.entry(active_id).or_default().push_snapshot(
                format!("Delete {deleted} case(s)"),
                before,
                after,
            );
        }
        let version = Self::bump_version(&mut guard, active_id);
        guard.status_message = format!("Deleted {deleted} case(s)");
        Ok((active_id, version))
    }

    /// Inserts an empty variable at `at_index` (or at the end) with Undo/Redo tracking.
    pub fn insert_variable(
        &self,
        at_index: Option<usize>,
        name: Option<String>,
    ) -> Result<(Uuid, u64), SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let active_id = guard
            .active_dataset_id
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let SessionData {
            datasets,
            histories,
            ..
        } = &mut *guard;
        let ds = datasets
            .get_mut(&active_id)
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let var_name = match name {
            Some(n) if !n.trim().is_empty() => n.trim().to_string(),
            _ => ds.next_auto_variable_name(),
        };
        let meta = VariableMetadata::new_numeric(&var_name).map_err(to_ipc_stat_error)?;
        let idx = at_index.unwrap_or_else(|| ds.var_count());
        let before = ds.clone();
        ds.insert_empty_variable_at(idx, meta)
            .map_err(to_ipc_stat_error)?;
        let after = ds.clone();
        histories.entry(active_id).or_default().push_snapshot(
            format!("Insert variable '{var_name}'"),
            before,
            after,
        );

        let version = Self::bump_version(&mut guard, active_id);
        guard.status_message = format!("Inserted variable '{var_name}'");
        Ok((active_id, version))
    }

    /// Deletes a variable with Undo/Redo tracking.
    pub fn delete_variable(&self, var_name: &str) -> Result<(Uuid, u64), SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let active_id = guard
            .active_dataset_id
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let SessionData {
            datasets,
            histories,
            ..
        } = &mut *guard;
        let ds = datasets
            .get_mut(&active_id)
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let before = ds.clone();
        ds.remove_variable(var_name).map_err(to_ipc_stat_error)?;
        let after = ds.clone();
        histories.entry(active_id).or_default().push_snapshot(
            format!("Delete variable '{var_name}'"),
            before,
            after,
        );

        let version = Self::bump_version(&mut guard, active_id);
        guard.status_message = format!("Deleted variable '{var_name}'");
        Ok((active_id, version))
    }

    /// Renames a variable in place with Undo/Redo tracking.
    pub fn rename_variable(
        &self,
        old_name: &str,
        new_name: &str,
    ) -> Result<(Uuid, u64), SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let active_id = guard
            .active_dataset_id
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let SessionData {
            datasets,
            histories,
            ..
        } = &mut *guard;
        let ds = datasets
            .get_mut(&active_id)
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let before = ds.clone();
        ds.rename_variable(old_name, new_name)
            .map_err(to_ipc_stat_error)?;
        let after = ds.clone();
        histories.entry(active_id).or_default().push_snapshot(
            format!("Rename '{old_name}' to '{new_name}'"),
            before,
            after,
        );

        let version = Self::bump_version(&mut guard, active_id);
        guard.status_message = format!("Renamed '{old_name}' to '{new_name}'");
        Ok((active_id, version))
    }

    /// Updates variable metadata with Undo/Redo tracking.
    pub fn update_variable_metadata(
        &self,
        var_name: &str,
        metadata: VariableMetadata,
    ) -> Result<(Uuid, u64), SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let active_id = guard
            .active_dataset_id
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let SessionData {
            datasets,
            histories,
            ..
        } = &mut *guard;
        let ds = datasets
            .get_mut(&active_id)
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let before = ds.clone();
        ds.update_metadata(var_name, |m| {
            *m = metadata;
            Ok(())
        })
        .map_err(to_ipc_stat_error)?;
        let after = ds.clone();
        histories.entry(active_id).or_default().push_snapshot(
            format!("Update metadata '{var_name}'"),
            before,
            after,
        );

        let version = Self::bump_version(&mut guard, active_id);
        guard.status_message = format!("Updated metadata for '{var_name}'");
        Ok((active_id, version))
    }

    /// Converts a variable's display/storage type with Undo/Redo tracking.
    pub fn change_variable_type(
        &self,
        var_name: &str,
        var_type: VariableType,
        width: u32,
        decimals: u8,
    ) -> Result<(Uuid, u64), SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let active_id = guard
            .active_dataset_id
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let SessionData {
            datasets,
            histories,
            ..
        } = &mut *guard;
        let ds = datasets
            .get_mut(&active_id)
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let before = ds.clone();
        ds.change_variable_type(var_name, var_type, width, decimals)
            .map_err(to_ipc_stat_error)?;
        let after = ds.clone();
        histories.entry(active_id).or_default().push_snapshot(
            format!("Change type '{var_name}'"),
            before,
            after,
        );

        let version = Self::bump_version(&mut guard, active_id);
        guard.status_message = format!("Changed variable type for '{var_name}'");
        Ok((active_id, version))
    }

    /// Reorders variables with Undo/Redo tracking.
    pub fn reorder_variables(
        &self,
        ordered_names: &[String],
    ) -> Result<(Uuid, u64), SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let active_id = guard
            .active_dataset_id
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let SessionData {
            datasets,
            histories,
            ..
        } = &mut *guard;
        let ds = datasets
            .get_mut(&active_id)
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let before = ds.clone();
        ds.reorder_variables(ordered_names)
            .map_err(to_ipc_stat_error)?;
        let after = ds.clone();
        histories
            .entry(active_id)
            .or_default()
            .push_snapshot("Reorder variables", before, after);

        let version = Self::bump_version(&mut guard, active_id);
        guard.status_message = "Reordered variables".to_string();
        Ok((active_id, version))
    }

    /// Searches for the next matching cell from `(from_row, from_col)`.
    pub fn find_in_dataset(
        &self,
        options: &FindOptions,
        from_row: usize,
        from_col: usize,
    ) -> Result<Option<FindMatch>, SerializedStatError> {
        let guard = self.inner.read().map_err(|_| lock_poisoned_error())?;
        let ds = guard
            .active_dataset_id
            .and_then(|id| guard.datasets.get(&id))
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;
        ds.find_next(options, from_row, from_col)
            .map_err(to_ipc_stat_error)
    }

    /// Replaces either all occurrences (`replace_all = true`) or the next matching
    /// cell at/after `(current_row, current_col)`.
    pub fn replace_in_dataset(
        &self,
        options: &FindOptions,
        replacement: &str,
        replace_all: bool,
        current_row: usize,
        current_col: usize,
    ) -> Result<ReplaceOutcome, SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let active_id = guard
            .active_dataset_id
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let SessionData {
            datasets,
            histories,
            ..
        } = &mut *guard;
        let ds = datasets
            .get_mut(&active_id)
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        if replace_all {
            let before = ds.clone();
            let count = ds
                .replace_all(options, replacement)
                .map_err(to_ipc_stat_error)?;
            if count > 0 {
                let after = ds.clone();
                histories.entry(active_id).or_default().push_snapshot(
                    format!("Replace All ({count})"),
                    before,
                    after,
                );
                let version = Self::bump_version(&mut guard, active_id);
                guard.status_message = format!("Replaced {count} occurrence(s)");
                return Ok(ReplaceOutcome {
                    replaced_count: count,
                    next_match: None,
                    mutated: Some((active_id, version)),
                });
            }
            return Ok(ReplaceOutcome {
                replaced_count: 0,
                next_match: None,
                mutated: None,
            });
        }

        let mut single_opts = options.clone();
        single_opts.search_backwards = false;
        let hit = ds
            .find_next(&single_opts, current_row, current_col)
            .map_err(to_ipc_stat_error)?;
        let Some(matched) = hit else {
            return Ok(ReplaceOutcome {
                replaced_count: 0,
                next_match: None,
                mutated: None,
            });
        };

        let meta = ds.get_variable(&matched.var_name).cloned().ok_or_else(|| {
            to_ipc_stat_error(StatError::VariableNotFound(matched.var_name.clone()))
        })?;
        let next_text = if single_opts.match_entire_cell {
            replacement.to_string()
        } else if single_opts.match_case {
            matched
                .matched_text
                .replace(&single_opts.query, replacement)
        } else {
            let lower_hay = matched.matched_text.to_lowercase();
            let lower_q = single_opts.query.to_lowercase();
            if let Some(pos) = lower_hay.find(&lower_q) {
                let end = pos + lower_q.len();
                if matched.matched_text.is_char_boundary(pos)
                    && matched.matched_text.is_char_boundary(end)
                {
                    format!(
                        "{}{}{}",
                        &matched.matched_text[..pos],
                        replacement,
                        &matched.matched_text[end..]
                    )
                } else {
                    replacement.to_string()
                }
            } else {
                replacement.to_string()
            }
        };

        let old_val = Self::capture_cell_input(ds, matched.row_index, matched.col_index)?;
        ds.set_cell(
            matched.row_index,
            &matched.var_name,
            CellInput::RawText(next_text),
        )
        .map_err(to_ipc_stat_error)?;
        let new_val = Self::capture_cell_input(ds, matched.row_index, matched.col_index)?;
        if meta.var_type.is_numeric() || meta.var_type.is_string() {
            histories.entry(active_id).or_default().push_cell_delta(
                format!("Replace {}[{}]", matched.var_name, matched.row_index + 1),
                matched.row_index,
                matched.var_name.clone(),
                old_val,
                new_val,
            );
        }

        let next_hit = ds
            .find_next(options, matched.row_index, matched.col_index)
            .map_err(to_ipc_stat_error)?;
        let version = Self::bump_version(&mut guard, active_id);
        guard.status_message = format!(
            "Replaced '{}' at case {}",
            matched.var_name,
            matched.row_index + 1
        );
        Ok(ReplaceOutcome {
            replaced_count: 1,
            next_match: next_hit,
            mutated: Some((active_id, version)),
        })
    }

    /// Undoes the most recent edit on the active dataset.
    pub fn undo_edit(&self) -> Result<Option<(Uuid, u64, String)>, SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let active_id = guard
            .active_dataset_id
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let SessionData {
            datasets,
            histories,
            ..
        } = &mut *guard;
        let ds = datasets
            .get_mut(&active_id)
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;
        let hist = histories.entry(active_id).or_default();
        let undone = hist.undo(ds).map_err(to_ipc_stat_error)?;
        if let Some(desc) = undone {
            let version = Self::bump_version(&mut guard, active_id);
            guard.status_message = format!("Undo: {desc}");
            return Ok(Some((active_id, version, desc)));
        }
        Ok(None)
    }

    /// Re-applies the most recently undone edit on the active dataset.
    pub fn redo_edit(&self) -> Result<Option<(Uuid, u64, String)>, SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let active_id = guard
            .active_dataset_id
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let SessionData {
            datasets,
            histories,
            ..
        } = &mut *guard;
        let ds = datasets
            .get_mut(&active_id)
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;
        let hist = histories.entry(active_id).or_default();
        let redone = hist.redo(ds).map_err(to_ipc_stat_error)?;
        if let Some(desc) = redone {
            let version = Self::bump_version(&mut guard, active_id);
            guard.status_message = format!("Redo: {desc}");
            return Ok(Some((active_id, version, desc)));
        }
        Ok(None)
    }

    // -----------------------------------------------------------------------
    // Stage 5: Data & Transform Integration (with Undo/Redo & Multi-Dataset)
    // -----------------------------------------------------------------------

    /// Runs a mutating transformation on the active dataset and pushes a before/after
    /// snapshot onto `EditHistory` so `Undo`/`Redo` reverts the operation in one click.
    pub fn mutate_active_with_undo<T, F, S>(
        &self,
        undo_label: impl Into<String>,
        status_fn: S,
        op: F,
    ) -> Result<(T, Uuid, u64), SerializedStatError>
    where
        F: FnOnce(&mut Dataset) -> stat_transform::TransformResult<T>,
        S: FnOnce(&T) -> String,
    {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let active_id = guard
            .active_dataset_id
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let SessionData {
            datasets,
            histories,
            ..
        } = &mut *guard;
        let ds = datasets
            .get_mut(&active_id)
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let before = ds.clone();
        let result = op(ds).map_err(to_ipc_transform_error)?;
        let after = ds.clone();
        histories
            .entry(active_id)
            .or_default()
            .push_snapshot(undo_label, before, after);

        let version = Self::bump_version(&mut guard, active_id);
        guard.status_message = status_fn(&result);
        Ok((result, active_id, version))
    }

    /// Registers a newly generated dataset (Transpose, Merge, Restructure, Aggregate,
    /// Select Cases Copy, or ADP New Dataset) and activates it.
    pub fn add_generated_dataset(
        &self,
        mut new_ds: Dataset,
        status: impl Into<String>,
    ) -> Result<(Uuid, u64), SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        if new_ds.name.trim().is_empty()
            || guard
                .datasets
                .values()
                .any(|d| d.name.eq_ignore_ascii_case(&new_ds.name))
        {
            new_ds.name = Self::next_dataset_name(&mut guard);
        }
        let id = new_ds.id;
        guard.datasets.insert(id, new_ds);
        guard.histories.insert(id, EditHistory::new());
        guard.data_versions.insert(id, 1);
        guard.active_dataset_id = Some(id);
        guard.status_message = status.into();
        Ok((id, 1))
    }

    /// Returns a cloned copy of the active dataset (for read-only source operations).
    pub fn active_dataset_clone(&self) -> Result<Dataset, SerializedStatError> {
        let guard = self.inner.read().map_err(|_| lock_poisoned_error())?;
        guard
            .active_dataset_id
            .and_then(|id| guard.datasets.get(&id))
            .cloned()
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))
    }

    /// Returns a cloned copy of an open dataset by UUID string.
    pub fn dataset_clone_by_id(&self, dataset_id: &str) -> Result<Dataset, SerializedStatError> {
        let uuid = parse_uuid(dataset_id)?;
        let guard = self.inner.read().map_err(|_| lock_poisoned_error())?;
        guard.datasets.get(&uuid).cloned().ok_or_else(|| {
            SerializedStatError::from(StatError::InvalidParameter {
                name: "dataset_id".into(),
                reason: format!("dataset '{dataset_id}' is not open"),
            })
        })
    }

    /// Validates an SPSS expression against the active dataset's dictionary.
    pub fn validate_active_expression(
        &self,
        expression: &str,
    ) -> Result<Vec<String>, SerializedStatError> {
        let guard = self.inner.read().map_err(|_| lock_poisoned_error())?;
        let ds = guard
            .active_dataset_id
            .and_then(|id| guard.datasets.get(&id))
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;
        let ast =
            stat_transform::validate_expression(ds, expression).map_err(to_ipc_transform_error)?;
        let mut refs = Vec::new();
        ast.referenced_variables(&mut refs);
        Ok(refs)
    }

    /// Returns a clone of the current UI preferences.
    pub fn get_prefs(&self) -> Result<UiPreferences, SerializedStatError> {
        let guard = self.inner.read().map_err(|_| lock_poisoned_error())?;
        Ok(guard.ui_prefs.clone())
    }

    /// Applies a partial patch to [`UiPreferences`] and returns the updated preferences.
    pub fn update_prefs(
        &self,
        patch: UiPreferencesPatch,
    ) -> Result<UiPreferences, SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        if let Some(v) = patch.show_value_labels {
            guard.ui_prefs.show_value_labels = v;
        }
        if let Some(v) = patch.show_gridlines {
            guard.ui_prefs.show_gridlines = v;
        }
        if let Some(v) = patch.theme {
            guard.ui_prefs.theme = v;
        }
        if let Some(v) = patch.output_mode {
            guard.ui_prefs.output_mode = v;
        }
        if let Some(v) = patch.show_toolbar {
            guard.ui_prefs.show_toolbar = v;
        }
        if let Some(v) = patch.show_status_bar {
            guard.ui_prefs.show_status_bar = v;
        }
        Ok(guard.ui_prefs.clone())
    }

    /// Toggles `show_value_labels` and returns the updated [`UiPreferences`].
    pub fn toggle_value_labels(&self) -> Result<UiPreferences, SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        guard.ui_prefs.show_value_labels = !guard.ui_prefs.show_value_labels;
        guard.status_message = if guard.ui_prefs.show_value_labels {
            "Value Labels display: ON".to_string()
        } else {
            "Value Labels display: OFF".to_string()
        };
        Ok(guard.ui_prefs.clone())
    }

    /// Returns the recent files list.
    pub fn recent_files(&self) -> Result<Vec<RecentFileEntry>, SerializedStatError> {
        let guard = self.inner.read().map_err(|_| lock_poisoned_error())?;
        Ok(guard.recent_files.clone())
    }

    /// Updates the status bar message.
    pub fn set_status(&self, msg: impl Into<String>) -> Result<(), SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        guard.status_message = msg.into();
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Stage 6: SPSS Syntax Editor, Output Viewer Log, Bridge & Production Jobs
    // -----------------------------------------------------------------------

    /// Returns the active [`SyntaxDocument`], creating a default one if none exists.
    pub fn active_syntax_document(&self) -> Result<SyntaxDocument, SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        if let Some(id) = guard.active_syntax_id {
            if let Some(doc) = guard.syntax_documents.get(&id) {
                return Ok(doc.clone());
            }
        }
        guard.syntax_counter += 1;
        let doc = SyntaxDocument::new_starter(format!("Syntax{}", guard.syntax_counter));
        let id = doc.id;
        guard.syntax_documents.insert(id, doc.clone());
        guard.active_syntax_id = Some(id);
        Ok(doc)
    }

    /// Creates a brand-new empty syntax document and makes it active.
    pub fn new_syntax_document(&self) -> Result<SyntaxDocument, SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        guard.syntax_counter += 1;
        let doc = SyntaxDocument::new_starter(format!("Syntax{}", guard.syntax_counter));
        let id = doc.id;
        guard.syntax_documents.insert(id, doc.clone());
        guard.active_syntax_id = Some(id);
        guard.status_message = format!("Created {}", doc.title);
        Ok(doc)
    }

    /// Updates the active syntax document's source text.
    pub fn update_syntax_content(
        &self,
        content: String,
    ) -> Result<SyntaxDocument, SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let id = match guard.active_syntax_id {
            Some(id) if guard.syntax_documents.contains_key(&id) => id,
            _ => {
                guard.syntax_counter += 1;
                let doc = SyntaxDocument::new_starter(format!("Syntax{}", guard.syntax_counter));
                let id = doc.id;
                guard.syntax_documents.insert(id, doc);
                guard.active_syntax_id = Some(id);
                id
            }
        };
        let doc = guard
            .syntax_documents
            .get_mut(&id)
            .ok_or_else(lock_poisoned_error)?;
        if doc.content != content {
            doc.content = content;
            doc.is_modified = true;
        }
        Ok(doc.clone())
    }

    /// Opens a `.sps` file from disk into a syntax document and activates it.
    pub fn open_syntax_file(&self, path: &str) -> Result<SyntaxDocument, SerializedStatError> {
        let content = std::fs::read_to_string(path).map_err(|e| {
            SerializedStatError::from(StatError::ComputationError(format!(
                "Failed to read syntax file '{path}': {e}"
            )))
        })?;
        let title = Path::new(path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Syntax.sps".into());
        let doc = SyntaxDocument {
            id: Uuid::new_v4(),
            title,
            file_path: Some(path.to_string()),
            content,
            is_modified: false,
        };
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let id = doc.id;
        guard.syntax_documents.insert(id, doc.clone());
        guard.active_syntax_id = Some(id);
        guard.status_message = format!("Opened syntax file '{}'", doc.title);
        Ok(doc)
    }

    /// Saves the active syntax document to disk at `path`.
    pub fn save_syntax_file(
        &self,
        path: &str,
        content_override: Option<String>,
    ) -> Result<SyntaxDocument, SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let id = match guard.active_syntax_id {
            Some(id) if guard.syntax_documents.contains_key(&id) => id,
            _ => {
                guard.syntax_counter += 1;
                let doc = SyntaxDocument::new_starter(format!("Syntax{}", guard.syntax_counter));
                let id = doc.id;
                guard.syntax_documents.insert(id, doc);
                guard.active_syntax_id = Some(id);
                id
            }
        };
        let doc = guard
            .syntax_documents
            .get_mut(&id)
            .ok_or_else(lock_poisoned_error)?;
        if let Some(c) = content_override {
            doc.content = c;
        }
        std::fs::write(path, &doc.content).map_err(|e| {
            SerializedStatError::from(StatError::ComputationError(format!(
                "Failed to write syntax file '{path}': {e}"
            )))
        })?;
        doc.file_path = Some(path.to_string());
        doc.title = Path::new(path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| doc.title.clone());
        doc.is_modified = false;
        let saved = doc.clone();
        guard.status_message = format!("Saved syntax file '{}'", saved.title);
        Ok(saved)
    }

    /// Appends `snippet` to the active syntax document and returns `(doc, from_line, to_line)`.
    pub fn paste_syntax_to_editor(
        &self,
        snippet: &str,
    ) -> Result<(SyntaxDocument, usize, usize), SerializedStatError> {
        let trimmed = snippet.trim();
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let id = match guard.active_syntax_id {
            Some(id) if guard.syntax_documents.contains_key(&id) => id,
            _ => {
                guard.syntax_counter += 1;
                let doc = SyntaxDocument::new_starter(format!("Syntax{}", guard.syntax_counter));
                let id = doc.id;
                guard.syntax_documents.insert(id, doc);
                guard.active_syntax_id = Some(id);
                id
            }
        };
        let doc = guard
            .syntax_documents
            .get_mut(&id)
            .ok_or_else(lock_poisoned_error)?;

        if !doc.content.is_empty() && !doc.content.ends_with('\n') {
            doc.content.push('\n');
        }
        if !doc.content.is_empty() && !doc.content.ends_with("\n\n") {
            doc.content.push('\n');
        }
        let from_line = doc.content.bytes().filter(|&b| b == b'\n').count() + 1;
        doc.content.push_str(trimmed);
        doc.content.push('\n');
        let added_lines = trimmed.lines().count().max(1);
        let to_line = from_line + added_lines - 1;
        doc.is_modified = true;

        let cloned = doc.clone();
        guard.status_message = "Pasted command syntax into Syntax Editor".into();
        Ok((cloned, from_line, to_line))
    }

    /// Executes an SPSS syntax script against the session's datasets with Undo/Redo support.
    pub fn run_syntax_script(
        &self,
        source: &str,
    ) -> Result<(ExecutionResult, Option<(Uuid, u64)>), SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;

        // Capture pre-execution snapshot of the active dataset for Undo/Redo.
        let before_active: Option<(Uuid, Dataset)> = guard
            .active_dataset_id
            .and_then(|id| guard.datasets.get(&id).map(|d| (id, d.clone())));

        let datasets = std::mem::take(&mut guard.datasets);
        let active_id = guard.active_dataset_id;
        let counter = guard.dataset_counter;
        let registry = std::mem::take(&mut guard.procedure_registry);
        let bridge_cfg = guard.script_bridge_config.clone();

        let mut session =
            SyntaxSession::from_parts(datasets, active_id, counter, registry, bridge_cfg);
        let exec_res = execute_script(&mut session, source);

        // Always restore datasets & registry back into SessionData.
        guard.datasets = session.datasets;
        guard.active_dataset_id = session.active_dataset_id;
        guard.dataset_counter = session.dataset_counter;
        guard.procedure_registry = session.registry;

        // Ensure every open dataset has history & version entries.
        let all_ids: Vec<Uuid> = guard.datasets.keys().copied().collect();
        for id in all_ids {
            guard.histories.entry(id).or_default();
            guard.data_versions.entry(id).or_insert(1);
        }

        let result = exec_res.map_err(to_ipc_syntax_error)?;

        // Push structural Undo snapshot for the active dataset if it existed before and after.
        let mut mutated_info = None;
        if let Some((prev_id, before_ds)) = before_active {
            if let Some(after_ds) = guard.datasets.get(&prev_id).cloned() {
                let changed = !result.modified_datasets.is_empty()
                    || after_ds.row_count() != before_ds.row_count()
                    || after_ds.var_count() != before_ds.var_count();
                if changed {
                    guard.histories.entry(prev_id).or_default().push_snapshot(
                        "Run Syntax",
                        before_ds,
                        after_ds,
                    );
                }
            }
        }
        if let Some(cur_id) = guard.active_dataset_id {
            let ver_entry = guard.data_versions.entry(cur_id).or_insert(1);
            *ver_entry += 1;
            mutated_info = Some((cur_id, *ver_entry));
        }

        if !result.outputs.is_empty() {
            for out in &result.outputs {
                let capture = guard.oms_manager.capture(out);
                if !capture.suppress_from_viewer {
                    guard.output_log.push(out.clone());
                    let out_id = ensure_active_output_id(&mut guard);
                    if let Some(doc) = guard.output_documents.get_mut(&out_id) {
                        doc.append_procedure_output(out.clone());
                    }
                }
            }
        }
        guard.status_message = format!(
            "Syntax executed: {} command(s) in {}ms",
            result.succeeded, result.total_duration_ms
        );

        Ok((result, mutated_info))
    }

    /// Returns all accumulated `ProcedureOutput` objects for the Output Viewer.
    pub fn get_output_log(&self) -> Result<Vec<ProcedureOutput>, SerializedStatError> {
        let guard = self.inner.read().map_err(|_| lock_poisoned_error())?;
        Ok(guard.output_log.clone())
    }

    /// Clears the Output Viewer log and resets the active Output Document's nodes.
    pub fn clear_output_log(&self) -> Result<(), SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        guard.output_log.clear();
        let out_id = ensure_active_output_id(&mut guard);
        if let Some(doc) = guard.output_documents.get_mut(&out_id) {
            doc.nodes.clear();
            doc.touch();
        }
        Ok(())
    }

    /// Returns the active Python3 / R bridge configuration.
    pub fn get_script_bridge_config(&self) -> Result<ScriptBridgeConfig, SerializedStatError> {
        let guard = self.inner.read().map_err(|_| lock_poisoned_error())?;
        Ok(guard.script_bridge_config.clone())
    }

    /// Replaces the Python3 / R bridge configuration.
    pub fn update_script_bridge_config(
        &self,
        config: ScriptBridgeConfig,
    ) -> Result<ScriptBridgeConfig, SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        guard.script_bridge_config = config.clone();
        guard.status_message = "Updated Python / R scripting bridge settings".into();
        Ok(config)
    }

    /// Runs a [`ProductionJobSpec`] in an isolated `SyntaxSession` using current bridge settings.
    pub fn run_production_job_spec(
        &self,
        spec: &ProductionJobSpec,
    ) -> Result<ProductionJobReport, SerializedStatError> {
        let bridge_cfg = self.get_script_bridge_config()?;
        let mut session = SyntaxSession::new();
        let _ = stat_base::register_all(&mut session.registry);
        let _ = stat_glm::register_all(&mut session.registry);
        let _ = stat_ml::register_all(&mut session.registry);
        let _ = stat_addons::register_all(&mut session.registry);
        session.bridge_config = bridge_cfg;
        let report = run_production_job(spec, &mut session).map_err(to_ipc_syntax_error)?;
        if !report.outputs.is_empty() {
            let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
            for out in &report.outputs {
                let capture = guard.oms_manager.capture(out);
                if !capture.suppress_from_viewer {
                    guard.output_log.push(out.clone());
                    let out_id = ensure_active_output_id(&mut guard);
                    if let Some(doc) = guard.output_documents.get_mut(&out_id) {
                        doc.append_procedure_output(out.clone());
                    }
                }
            }
        }
        Ok(report)
    }

    // -----------------------------------------------------------------------
    // Stage 8: Statistical Procedures & Multiple Response Sets
    // -----------------------------------------------------------------------

    /// Lists static metadata for all procedures registered in the session registry.
    pub fn list_registered_procedures(
        &self,
    ) -> Result<Vec<ProcedureMetadata>, SerializedStatError> {
        let guard = self.inner.read().map_err(|_| lock_poisoned_error())?;
        Ok(guard.procedure_registry.list_metadata())
    }

    /// Runs a registered statistical procedure on the active dataset, attaches SPSS syntax,
    /// pushes an Undo snapshot when the dataset is modified, routes output through OMS &
    /// the active OutputDocument, and returns the execution outcome.
    pub fn run_statistical_procedure(
        &self,
        procedure_id: &str,
        params: ProcedureParams,
        missing_handling: Option<MissingValueHandling>,
        confidence_level: Option<f64>,
    ) -> Result<ProcedureRunOutcome, SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let active_id = guard
            .active_dataset_id
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let before_ds = guard
            .datasets
            .get(&active_id)
            .cloned()
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let ctx = ExecutionContext {
            missing_handling: missing_handling.unwrap_or(MissingValueHandling::Listwise),
            confidence_level: confidence_level.unwrap_or(0.95).clamp(0.5, 0.9999),
            ..ExecutionContext::default()
        };

        let SessionData {
            datasets,
            procedure_registry,
            ..
        } = &mut *guard;
        let ds = datasets
            .get_mut(&active_id)
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let mut proc_output = procedure_registry
            .run(procedure_id, ds, &params, &ctx)
            .map_err(to_ipc_stat_error)?;
        proc_output.syntax = Some(stat_syntax::generate_procedure_syntax(
            procedure_id,
            &params,
        ));

        let dataset_changed =
            ds.var_count() != before_ds.var_count() || ds.row_count() != before_ds.row_count();
        let after_ds = dataset_changed.then(|| ds.clone());

        let mut mutated_dataset = None;
        if let Some(after) = after_ds {
            guard.histories.entry(active_id).or_default().push_snapshot(
                format!("Run {}", proc_output.title),
                before_ds,
                after,
            );
            let ver = Self::bump_version(&mut guard, active_id);
            mutated_dataset = Some((active_id, ver));
        }

        let capture = guard.oms_manager.capture(&proc_output);
        let out_id = ensure_active_output_id(&mut guard);
        if !capture.suppress_from_viewer {
            guard.output_log.push(proc_output.clone());
            if let Some(doc) = guard.output_documents.get(&out_id).cloned() {
                let mut updated = doc.clone();
                updated.append_procedure_output(proc_output.clone());
                guard.output_documents.insert(out_id, updated.clone());
                guard.output_histories.entry(out_id).or_default().push(
                    format!("Run {}", proc_output.title),
                    doc,
                    updated,
                );
            }
        }

        guard.status_message = format!(
            "{} finished in {}ms",
            proc_output.title, proc_output.execution_time_ms
        );
        let output_snapshot = build_output_snapshot(&guard, out_id);

        Ok(ProcedureRunOutcome {
            output: proc_output,
            output_snapshot,
            mutated_dataset,
        })
    }

    /// Lists all Multiple Response Sets defined on the active dataset.
    pub fn list_multiple_response_sets(
        &self,
    ) -> Result<Vec<MultipleResponseSet>, SerializedStatError> {
        let guard = self.inner.read().map_err(|_| lock_poisoned_error())?;
        let active_id = guard
            .active_dataset_id
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;
        let ds = guard
            .datasets
            .get(&active_id)
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;
        Ok(ds.multiple_response_sets().values().cloned().collect())
    }

    /// Creates or replaces a Multiple Response Set on the active dataset (with Undo snapshot).
    pub fn define_multiple_response_set(
        &self,
        set: MultipleResponseSet,
    ) -> Result<(Vec<MultipleResponseSet>, Uuid, u64), SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let active_id = guard
            .active_dataset_id
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;
        let set_name = set.name.clone();

        let SessionData {
            datasets,
            histories,
            ..
        } = &mut *guard;
        let ds = datasets
            .get_mut(&active_id)
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let before = ds.clone();
        if ds.multiple_response_sets().contains_key(&set.name) {
            ds.remove_multiple_response_set(&set.name)
                .map_err(to_ipc_stat_error)?;
        }
        if let Err(err) = ds.add_multiple_response_set(set) {
            *ds = before;
            return Err(to_ipc_stat_error(err));
        }
        let after = ds.clone();
        let all_sets: Vec<MultipleResponseSet> =
            ds.multiple_response_sets().values().cloned().collect();
        histories.entry(active_id).or_default().push_snapshot(
            format!("Define MR Set {set_name}"),
            before,
            after,
        );
        let ver = Self::bump_version(&mut guard, active_id);
        guard.status_message = format!("Saved Multiple Response Set '{set_name}'");
        Ok((all_sets, active_id, ver))
    }

    /// Removes a Multiple Response Set from the active dataset (with Undo snapshot).
    pub fn delete_multiple_response_set(
        &self,
        name: &str,
    ) -> Result<(Vec<MultipleResponseSet>, Uuid, u64), SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let active_id = guard
            .active_dataset_id
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let SessionData {
            datasets,
            histories,
            ..
        } = &mut *guard;
        let ds = datasets
            .get_mut(&active_id)
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;

        let before = ds.clone();
        ds.remove_multiple_response_set(name)
            .map_err(to_ipc_stat_error)?;
        let after = ds.clone();
        let all_sets: Vec<MultipleResponseSet> =
            ds.multiple_response_sets().values().cloned().collect();
        histories.entry(active_id).or_default().push_snapshot(
            format!("Delete MR Set {name}"),
            before,
            after,
        );
        let ver = Self::bump_version(&mut guard, active_id);
        guard.status_message = format!("Deleted Multiple Response Set '{name}'");
        Ok((all_sets, active_id, ver))
    }

    // -----------------------------------------------------------------------
    // Stage 7: Output Viewer, Interactive Pivot Editor, Workbook, Export & OMS
    // -----------------------------------------------------------------------

    /// Returns a snapshot of the active [`OutputDocument`] and undo/redo state.
    pub fn output_snapshot(&self) -> Result<OutputDocumentSnapshot, SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let active_id = ensure_active_output_id(&mut guard);
        Ok(build_output_snapshot(&guard, active_id))
    }

    /// Creates a brand-new empty Output Document and activates it.
    pub fn new_output_document(&self) -> Result<OutputDocumentSnapshot, SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        guard.output_counter += 1;
        let doc = OutputDocument::new(format!("Output{}", guard.output_counter));
        let id = doc.id;
        guard.output_documents.insert(id, doc);
        guard.output_histories.insert(id, OutputEditHistory::new());
        guard.active_output_id = Some(id);
        Ok(build_output_snapshot(&guard, id))
    }

    /// Switches the active Output Document by UUID.
    pub fn set_active_output_document(
        &self,
        doc_id: Uuid,
    ) -> Result<OutputDocumentSnapshot, SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        if !guard.output_documents.contains_key(&doc_id) {
            return Err(to_ipc_output_error(OutputError::NodeNotFound(doc_id)));
        }
        guard.active_output_id = Some(doc_id);
        Ok(build_output_snapshot(&guard, doc_id))
    }

    /// Loads a `.snvo` archive from disk into the session and makes it active.
    pub fn open_output_file(
        &self,
        path: &str,
    ) -> Result<OutputDocumentSnapshot, SerializedStatError> {
        let doc = OutputDocument::load_snvo(Path::new(path)).map_err(to_ipc_output_error)?;
        let id = doc.id;
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        guard.output_documents.insert(id, doc);
        guard.output_histories.insert(id, OutputEditHistory::new());
        guard.active_output_id = Some(id);
        Ok(build_output_snapshot(&guard, id))
    }

    /// Saves the active Output Document to a `.snvo` archive at `path`.
    pub fn save_output_file(
        &self,
        path: &str,
    ) -> Result<OutputDocumentSnapshot, SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let active_id = ensure_active_output_id(&mut guard);
        let doc = guard
            .output_documents
            .get_mut(&active_id)
            .ok_or_else(lock_poisoned_error)?;
        let p = PathBuf::from(path);
        doc.save_snvo(&p).map_err(to_ipc_output_error)?;
        doc.file_path = Some(p);
        doc.is_modified = false;
        if let Some(fname) = Path::new(path).file_name() {
            doc.title = fname.to_string_lossy().into_owned();
        }
        Ok(build_output_snapshot(&guard, active_id))
    }

    /// Loads the rich Stage 7 sample research document into the active Output Viewer.
    pub fn load_sample_output_document(
        &self,
    ) -> Result<OutputDocumentSnapshot, SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let active_id = ensure_active_output_id(&mut guard);
        let before = guard
            .output_documents
            .get(&active_id)
            .cloned()
            .ok_or_else(lock_poisoned_error)?;
        let mut sample = create_sample_output_document();
        sample.id = active_id;
        guard.output_documents.insert(active_id, sample.clone());
        guard.output_histories.entry(active_id).or_default().push(
            "Load Sample Output",
            before,
            sample,
        );
        Ok(build_output_snapshot(&guard, active_id))
    }

    fn mutate_active_output<F>(
        &self,
        description: impl Into<String>,
        f: F,
    ) -> Result<OutputDocumentSnapshot, SerializedStatError>
    where
        F: FnOnce(&mut OutputDocument) -> Result<(), OutputError>,
    {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let active_id = ensure_active_output_id(&mut guard);
        let before = guard
            .output_documents
            .get(&active_id)
            .cloned()
            .ok_or_else(lock_poisoned_error)?;
        let doc = guard
            .output_documents
            .get_mut(&active_id)
            .ok_or_else(lock_poisoned_error)?;
        f(doc).map_err(to_ipc_output_error)?;
        let after = doc.clone();
        guard
            .output_histories
            .entry(active_id)
            .or_default()
            .push(description, before, after);
        Ok(build_output_snapshot(&guard, active_id))
    }

    /// Deletes one or more nodes from the active Output Document.
    pub fn delete_output_nodes(
        &self,
        ids: &[Uuid],
    ) -> Result<OutputDocumentSnapshot, SerializedStatError> {
        self.mutate_active_output("Delete Output Nodes", |doc| {
            doc.delete_nodes(ids);
            Ok(())
        })
    }

    /// Sets visibility on one node in the active Output Document.
    pub fn set_output_node_visibility(
        &self,
        node_id: Uuid,
        visible: bool,
    ) -> Result<OutputDocumentSnapshot, SerializedStatError> {
        self.mutate_active_output(
            if visible {
                "Show Output Item"
            } else {
                "Hide Output Item"
            },
            |doc| doc.set_visibility(node_id, visible),
        )
    }

    /// Renames one node's Outline label.
    pub fn rename_output_node(
        &self,
        node_id: Uuid,
        label: String,
    ) -> Result<OutputDocumentSnapshot, SerializedStatError> {
        self.mutate_active_output("Rename Output Node", |doc| doc.rename_node(node_id, label))
    }

    /// Moves a node up or down among its siblings.
    pub fn move_output_node(
        &self,
        node_id: Uuid,
        direction: MoveDirection,
    ) -> Result<OutputDocumentSnapshot, SerializedStatError> {
        self.mutate_active_output("Reorder Output Node", |doc| {
            doc.move_node(node_id, direction);
            Ok(())
        })
    }

    /// Undoes the last edit in the active Output Document.
    pub fn undo_output_edit(&self) -> Result<OutputDocumentSnapshot, SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let active_id = ensure_active_output_id(&mut guard);
        let mut doc = guard
            .output_documents
            .get(&active_id)
            .cloned()
            .ok_or_else(lock_poisoned_error)?;
        if let Some(hist) = guard.output_histories.get_mut(&active_id) {
            let _ = hist.undo(&mut doc);
        }
        guard.output_documents.insert(active_id, doc);
        Ok(build_output_snapshot(&guard, active_id))
    }

    /// Redoes the last undone edit in the active Output Document.
    pub fn redo_output_edit(&self) -> Result<OutputDocumentSnapshot, SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        let active_id = ensure_active_output_id(&mut guard);
        let mut doc = guard
            .output_documents
            .get(&active_id)
            .cloned()
            .ok_or_else(lock_poisoned_error)?;
        if let Some(hist) = guard.output_histories.get_mut(&active_id) {
            let _ = hist.redo(&mut doc);
        }
        guard.output_documents.insert(active_id, doc);
        Ok(build_output_snapshot(&guard, active_id))
    }

    /// Flattens a pivot table node into a [`RenderedPivotGrid`] for `active_layers`.
    pub fn render_pivot_table(
        &self,
        node_id: Uuid,
        active_layers: &[usize],
        options: &PivotRenderOptions,
    ) -> Result<RenderedPivotGrid, SerializedStatError> {
        let guard = self.inner.read().map_err(|_| lock_poisoned_error())?;
        let active_id = guard
            .active_output_id
            .ok_or_else(|| to_ipc_output_error(OutputError::NodeNotFound(node_id)))?;
        let doc = guard
            .output_documents
            .get(&active_id)
            .ok_or_else(|| to_ipc_output_error(OutputError::NodeNotFound(node_id)))?;
        let tbl = doc
            .find_pivot_table(node_id)
            .ok_or_else(|| to_ipc_output_error(OutputError::NodeNotFound(node_id)))?;
        render_pivot_grid(tbl, active_layers, options).map_err(to_ipc_output_error)
    }

    /// Applies an interactive [`PivotAction`] to a pivot table node with Undo/Redo support.
    pub fn apply_pivot_action(
        &self,
        node_id: Uuid,
        action: PivotAction,
    ) -> Result<OutputDocumentSnapshot, SerializedStatError> {
        let label = match &action {
            PivotAction::TransposeRowsAndColumns => "Transpose Pivot Table",
            PivotAction::MoveDimension { .. } => "Move Pivot Dimension",
            PivotAction::SwapDimensions { .. } => "Swap Pivot Dimensions",
            PivotAction::SetCellValue { .. } => "Edit Pivot Cell",
            PivotAction::SetColumnDecimals { .. } => "Change Column Decimals",
            PivotAction::SetTableDecimals { .. } => "Change Table Decimals",
            PivotAction::UpdateTitle { .. } => "Update Table Title",
            PivotAction::SetStylePreset { .. } => "Change TableLook Style",
            PivotAction::UpsertFootnote { .. } => "Update Footnote",
            PivotAction::RemoveFootnote { .. } => "Remove Footnote",
            PivotAction::ToggleHideEmptyRows { .. } => "Toggle Empty Rows",
        };
        self.mutate_active_output(label, |doc| {
            let tbl = doc
                .find_pivot_table_mut(node_id)
                .ok_or(OutputError::NodeNotFound(node_id))?;
            engine_apply_pivot_action(tbl, action)?;
            let new_title = tbl.title.clone();
            if let Some(node) = doc.find_node_mut(node_id) {
                node.label = new_title;
            }
            doc.touch();
            Ok(())
        })
    }

    /// Builds Rich HTML (MS Word APA), Plain Text, and LaTeX clipboard payloads for a pivot table.
    pub fn get_pivot_clipboard_payload(
        &self,
        node_id: Uuid,
        active_layers: &[usize],
    ) -> Result<ClipboardPayload, SerializedStatError> {
        let guard = self.inner.read().map_err(|_| lock_poisoned_error())?;
        let active_id = guard
            .active_output_id
            .ok_or_else(|| to_ipc_output_error(OutputError::NodeNotFound(node_id)))?;
        let doc = guard
            .output_documents
            .get(&active_id)
            .ok_or_else(|| to_ipc_output_error(OutputError::NodeNotFound(node_id)))?;
        let tbl = doc
            .find_pivot_table(node_id)
            .ok_or_else(|| to_ipc_output_error(OutputError::NodeNotFound(node_id)))?;
        let html =
            render_single_pivot_html(tbl, active_layers, None).map_err(to_ipc_output_error)?;
        let plain_text = render_single_pivot_plain_text(tbl, active_layers, None)
            .map_err(to_ipc_output_error)?;
        let latex =
            render_single_pivot_latex(tbl, active_layers, None).map_err(to_ipc_output_error)?;
        Ok(ClipboardPayload {
            html,
            plain_text,
            latex,
        })
    }

    /// Adds a Workbook Note or Syntax cell to the active Output Document.
    pub fn add_workbook_cell(
        &self,
        kind: &str,
        content: String,
        at_index: Option<usize>,
    ) -> Result<OutputDocumentSnapshot, SerializedStatError> {
        let is_syntax = kind.eq_ignore_ascii_case("syntax");
        self.mutate_active_output(
            if is_syntax {
                "Add Workbook Syntax Cell"
            } else {
                "Add Workbook Note Cell"
            },
            |doc| {
                if is_syntax {
                    doc.add_workbook_syntax(content, at_index);
                } else {
                    doc.add_workbook_note(content, at_index);
                }
                Ok(())
            },
        )
    }

    /// Updates the Markdown or SPSS code inside a Workbook cell.
    pub fn update_workbook_cell(
        &self,
        node_id: Uuid,
        content: String,
    ) -> Result<OutputDocumentSnapshot, SerializedStatError> {
        self.mutate_active_output("Edit Workbook Cell", |doc| {
            let node = doc
                .find_node_mut(node_id)
                .ok_or(OutputError::NodeNotFound(node_id))?;
            match &mut node.kind {
                OutputNodeKind::WorkbookNote { markdown } => {
                    *markdown = content;
                }
                OutputNodeKind::WorkbookSyntax { code, .. } => {
                    *code = content;
                }
                _ => {
                    return Err(OutputError::InvalidPivotOperation(
                        "Target node is not an editable Workbook cell".into(),
                    ));
                }
            }
            doc.touch();
            Ok(())
        })
    }

    /// Returns a clone of the currently active [`Dataset`].
    pub fn clone_active_dataset(&self) -> Result<Dataset, SerializedStatError> {
        let guard = self.inner.read().map_err(|_| lock_poisoned_error())?;
        let active_id = guard
            .active_dataset_id
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))?;
        guard
            .datasets
            .get(&active_id)
            .cloned()
            .ok_or_else(|| SerializedStatError::from(StatError::EmptyDataset))
    }

    /// Lists all currently modified datasets, output documents, and syntax documents.
    pub fn unsaved_summary(&self) -> Result<UnsavedSummary, SerializedStatError> {
        let guard = self.inner.read().map_err(|_| lock_poisoned_error())?;
        let datasets: Vec<UnsavedItem> = guard
            .datasets
            .values()
            .filter(|ds| ds.is_modified)
            .map(|ds| UnsavedItem {
                kind: "dataset".to_string(),
                id: ds.id.to_string(),
                title: ds.name.clone(),
                file_path: ds.file_path.as_ref().map(|p| p.display().to_string()),
            })
            .collect();
        let outputs: Vec<UnsavedItem> = guard
            .output_documents
            .values()
            .filter(|doc| doc.is_modified)
            .map(|doc| UnsavedItem {
                kind: "output".to_string(),
                id: doc.id.to_string(),
                title: doc.title.clone(),
                file_path: doc.file_path.as_ref().map(|p| p.display().to_string()),
            })
            .collect();
        let syntax: Vec<UnsavedItem> = guard
            .syntax_documents
            .values()
            .filter(|doc| doc.is_modified)
            .map(|doc| UnsavedItem {
                kind: "syntax".to_string(),
                id: doc.id.to_string(),
                title: doc.title.clone(),
                file_path: doc.file_path.clone(),
            })
            .collect();
        let total_count = datasets.len() + outputs.len() + syntax.len();
        Ok(UnsavedSummary {
            datasets,
            outputs,
            syntax,
            total_count,
        })
    }

    /// Clears `is_modified` flags for the document scope owned by `window_label`
    /// when the user explicitly chooses "Don't Save" before closing a window.
    pub fn clear_unsaved_for_window(&self, window_label: &str) -> Result<(), SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        if window_label.starts_with("output-viewer") {
            for doc in guard.output_documents.values_mut() {
                doc.is_modified = false;
            }
        } else if window_label.starts_with("syntax-editor") {
            for doc in guard.syntax_documents.values_mut() {
                doc.is_modified = false;
            }
        } else {
            for ds in guard.datasets.values_mut() {
                ds.is_modified = false;
            }
            for doc in guard.output_documents.values_mut() {
                doc.is_modified = false;
            }
            for doc in guard.syntax_documents.values_mut() {
                doc.is_modified = false;
            }
        }
        Ok(())
    }

    /// Updates an existing chart node's [`stat_core::prelude::ChartSpec`] with Undo/Redo support.
    pub fn update_chart_spec(
        &self,
        node_id: Uuid,
        spec: stat_core::prelude::ChartSpec,
    ) -> Result<OutputDocumentSnapshot, SerializedStatError> {
        self.mutate_active_output("Edit Chart", |doc| {
            let node = doc
                .find_node_mut(node_id)
                .ok_or(OutputError::NodeNotFound(node_id))?;
            match &mut node.kind {
                OutputNodeKind::Item {
                    item: stat_core::prelude::OutputItem::Chart(existing),
                } => {
                    node.label = spec.title.clone();
                    *existing = spec;
                    doc.touch();
                    Ok(())
                }
                _ => Err(OutputError::InvalidPivotOperation(
                    "Target node is not a Chart item".into(),
                )),
            }
        })
    }

    /// Appends a newly constructed [`stat_core::prelude::ChartSpec`] to the active Output Document.
    pub fn append_chart_spec(
        &self,
        spec: stat_core::prelude::ChartSpec,
    ) -> Result<OutputDocumentSnapshot, SerializedStatError> {
        let title = spec.title.clone();
        self.mutate_active_output(format!("Create Chart '{title}'"), |doc| {
            let mut proc_out = ProcedureOutput::new("graphs.chart_builder", &title);
            proc_out.push_item(stat_core::prelude::OutputItem::Chart(spec));
            doc.append_procedure_output(proc_out);
            Ok(())
        })
    }

    /// Executes an inline Workbook Syntax cell against the active dataset and links its output
    /// directly beneath that cell inside the Output Document.
    pub fn run_workbook_syntax_cell(
        &self,
        node_id: Uuid,
    ) -> Result<WorkbookSyntaxRunOutcome, SerializedStatError> {
        let code = {
            let guard = self.inner.read().map_err(|_| lock_poisoned_error())?;
            let active_id = guard
                .active_output_id
                .ok_or_else(|| to_ipc_output_error(OutputError::NodeNotFound(node_id)))?;
            let doc = guard
                .output_documents
                .get(&active_id)
                .ok_or_else(|| to_ipc_output_error(OutputError::NodeNotFound(node_id)))?;
            let node = doc
                .find_node(node_id)
                .ok_or_else(|| to_ipc_output_error(OutputError::NodeNotFound(node_id)))?;
            match &node.kind {
                OutputNodeKind::WorkbookSyntax { code, .. } => code.clone(),
                _ => {
                    return Err(to_ipc_output_error(OutputError::InvalidPivotOperation(
                        "Target node is not a WorkbookSyntax cell".into(),
                    )));
                }
            }
        };

        // Run syntax against datasets (without double-appending to document tail; we link directly below cell).
        let (exec_res, mutated) = {
            let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
            let before_active: Option<(Uuid, Dataset)> = guard
                .active_dataset_id
                .and_then(|id| guard.datasets.get(&id).map(|d| (id, d.clone())));

            let datasets = std::mem::take(&mut guard.datasets);
            let active_ds_id = guard.active_dataset_id;
            let counter = guard.dataset_counter;
            let registry = std::mem::take(&mut guard.procedure_registry);
            let bridge_cfg = guard.script_bridge_config.clone();

            let mut session =
                SyntaxSession::from_parts(datasets, active_ds_id, counter, registry, bridge_cfg);
            let res = execute_script(&mut session, &code);

            guard.datasets = session.datasets;
            guard.active_dataset_id = session.active_dataset_id;
            guard.dataset_counter = session.dataset_counter;
            guard.procedure_registry = session.registry;

            let all_ids: Vec<Uuid> = guard.datasets.keys().copied().collect();
            for id in all_ids {
                guard.histories.entry(id).or_default();
                guard.data_versions.entry(id).or_insert(1);
            }

            let exec_res = res.map_err(to_ipc_syntax_error)?;

            if let Some((prev_id, before_ds)) = before_active {
                if let Some(after_ds) = guard.datasets.get(&prev_id).cloned() {
                    if !exec_res.modified_datasets.is_empty()
                        || after_ds.row_count() != before_ds.row_count()
                        || after_ds.var_count() != before_ds.var_count()
                    {
                        guard.histories.entry(prev_id).or_default().push_snapshot(
                            "Workbook Syntax Cell",
                            before_ds,
                            after_ds,
                        );
                    }
                }
            }
            let mutated = guard.active_dataset_id.map(|cur_id| {
                let v = guard.data_versions.entry(cur_id).or_insert(1);
                *v += 1;
                (cur_id, *v)
            });

            // Build combined ProcedureOutput for the Workbook cell and insert/replace directly below cell.
            let mut combined = ProcedureOutput::new("workbook.syntax", "Workbook Cell Output");
            combined.syntax = Some(code.clone());
            combined.execution_time_ms = exec_res.total_duration_ms;
            for out in &exec_res.outputs {
                let cap = guard.oms_manager.capture(out);
                if !cap.suppress_from_viewer {
                    combined.items.extend(out.items.clone());
                }
            }
            if combined.items.is_empty() {
                let log_lines: Vec<String> = exec_res
                    .logs
                    .iter()
                    .map(|l| {
                        format!(
                            "[L{}] {} — {} ({}ms)",
                            l.line, l.command_name, l.message, l.duration_ms
                        )
                    })
                    .collect();
                combined.push_item(OutputItem::TextBlock(log_lines.join("\n")));
            }

            let active_out_id = ensure_active_output_id(&mut guard);
            let before_doc = guard
                .output_documents
                .get(&active_out_id)
                .cloned()
                .ok_or_else(lock_poisoned_error)?;
            if let Some(doc) = guard.output_documents.get_mut(&active_out_id) {
                let old_linked = doc.find_node(node_id).and_then(|n| match &n.kind {
                    OutputNodeKind::WorkbookSyntax {
                        linked_output_group_id,
                        ..
                    } => *linked_output_group_id,
                    _ => None,
                });
                if let Some(old_id) = old_linked {
                    doc.delete_nodes(&[old_id]);
                }
                let cell_pos = doc
                    .nodes
                    .iter()
                    .position(|n| n.id == node_id)
                    .unwrap_or(doc.nodes.len());
                let new_group_id = doc.insert_procedure_output_at(combined, cell_pos + 1);
                if let Some(cell_node) = doc.find_node_mut(node_id) {
                    if let OutputNodeKind::WorkbookSyntax {
                        last_run_status,
                        linked_output_group_id,
                        ..
                    } = &mut cell_node.kind
                    {
                        *last_run_status = Some(format!(
                            "OK: {} command(s) in {}ms",
                            exec_res.succeeded, exec_res.total_duration_ms
                        ));
                        *linked_output_group_id = Some(new_group_id);
                    }
                }
                let after_doc = doc.clone();
                guard
                    .output_histories
                    .entry(active_out_id)
                    .or_default()
                    .push("Run Workbook Syntax Cell", before_doc, after_doc);
            }

            (exec_res, mutated)
        };

        let snap = self.output_snapshot()?;
        Ok(WorkbookSyntaxRunOutcome {
            output_snapshot: snap,
            execution: exec_res,
            mutated_dataset: mutated,
        })
    }

    /// Exports the active Output Document to `path` in `format`.
    pub fn export_output_document(
        &self,
        path: &str,
        format: ExportFormat,
        options: &ExportOptions,
    ) -> Result<ExportSummary, SerializedStatError> {
        let doc = {
            let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
            let active_id = ensure_active_output_id(&mut guard);
            guard
                .output_documents
                .get(&active_id)
                .cloned()
                .ok_or_else(lock_poisoned_error)?
        };
        export_document(&doc, path, format, options).map_err(to_ipc_output_error)
    }

    /// Lists all configured OMS rules with pending buffer counts.
    pub fn oms_list_rules(&self) -> Result<Vec<OmsRuleView>, SerializedStatError> {
        let guard = self.inner.read().map_err(|_| lock_poisoned_error())?;
        Ok(guard
            .oms_manager
            .rules()
            .iter()
            .map(|r| OmsRuleView {
                buffered_count: guard.oms_manager.buffered_count(r.id),
                rule: r.clone(),
            })
            .collect())
    }

    /// Inserts or updates an OMS rule and returns the updated list.
    pub fn oms_upsert_rule(&self, rule: OmsRule) -> Result<Vec<OmsRuleView>, SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        guard.oms_manager.upsert_rule(rule);
        Ok(guard
            .oms_manager
            .rules()
            .iter()
            .map(|r| OmsRuleView {
                buffered_count: guard.oms_manager.buffered_count(r.id),
                rule: r.clone(),
            })
            .collect())
    }

    /// Deletes an OMS rule and returns the updated list.
    pub fn oms_delete_rule(&self, rule_id: Uuid) -> Result<Vec<OmsRuleView>, SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        guard.oms_manager.delete_rule(rule_id);
        Ok(guard
            .oms_manager
            .rules()
            .iter()
            .map(|r| OmsRuleView {
                buffered_count: guard.oms_manager.buffered_count(r.id),
                rule: r.clone(),
            })
            .collect())
    }

    /// Flushes all enabled OMS rules to disk immediately.
    pub fn oms_flush_all(&self) -> Result<Vec<OmsFlushReport>, SerializedStatError> {
        let mut guard = self.inner.write().map_err(|_| lock_poisoned_error())?;
        guard.oms_manager.flush_all().map_err(to_ipc_output_error)
    }
}

fn ensure_active_output_id(guard: &mut SessionData) -> Uuid {
    if let Some(id) = guard.active_output_id {
        if guard.output_documents.contains_key(&id) {
            return id;
        }
    }
    guard.output_counter += 1;
    let doc = OutputDocument::new(format!("Output{}", guard.output_counter));
    let id = doc.id;
    guard.output_documents.insert(id, doc);
    guard.output_histories.insert(id, OutputEditHistory::new());
    guard.active_output_id = Some(id);
    id
}

fn build_output_snapshot(guard: &SessionData, active_id: Uuid) -> OutputDocumentSnapshot {
    let active_document = guard
        .output_documents
        .get(&active_id)
        .cloned()
        .unwrap_or_else(|| OutputDocument::new("Output1"));
    let open_documents = guard
        .output_documents
        .values()
        .map(|d| OutputDocumentSummary {
            id: d.id,
            title: d.title.clone(),
            file_path: d.file_path.as_ref().map(|p| p.display().to_string()),
            is_modified: d.is_modified,
            node_count: d.nodes.len(),
            pivot_table_count: d.pivot_table_count(),
        })
        .collect();
    let hist = guard.output_histories.get(&active_id);
    OutputDocumentSnapshot {
        active_document,
        open_documents,
        can_undo: hist.is_some_and(OutputEditHistory::can_undo),
        can_redo: hist.is_some_and(OutputEditHistory::can_redo),
        undo_label: hist.and_then(OutputEditHistory::undo_label),
        redo_label: hist.and_then(OutputEditHistory::redo_label),
        oms_rule_count: guard.oms_manager.rules().len(),
    }
}

/// Converts a [`SyntaxError`] into a Tauri-ready [`SerializedStatError`].
pub fn to_ipc_syntax_error(err: SyntaxError) -> SerializedStatError {
    SerializedStatError::from(StatError::from(err))
}

/// Converts an [`OutputError`] into a Tauri-ready [`SerializedStatError`].
pub fn to_ipc_output_error(err: OutputError) -> SerializedStatError {
    SerializedStatError::from(StatError::from(err))
}

#[cfg(test)]
mod tests {
    use super::*;
    use polars::prelude::NamedFrom;
    use tempfile::TempDir;

    #[test]
    fn app_state_initializes_and_manages_multiple_datasets() {
        let state = AppState::new();
        let snap = state.snapshot(vec![]).unwrap();
        assert_eq!(snap.open_datasets.len(), 1);
        let ds1 = snap.active_dataset.unwrap();
        assert_eq!(ds1.name, "DataSet1");
        assert_eq!(ds1.row_count, 0);

        let ds2 = state.new_dataset().unwrap();
        assert_eq!(ds2.name, "DataSet2");
        let snap2 = state.snapshot(vec![]).unwrap();
        assert_eq!(snap2.open_datasets.len(), 2);
        assert_eq!(snap2.active_dataset.unwrap().id, ds2.id);

        // Switch back to DataSet1
        let switched = state.set_active_dataset(&ds1.id.to_string()).unwrap();
        assert_eq!(switched.id, ds1.id);

        // Close DataSet1 -> DataSet2 becomes active
        let after_close = state.close_dataset(&ds1.id.to_string()).unwrap().unwrap();
        assert_eq!(after_close.id, ds2.id);

        // Close last dataset -> fresh DataSet3 is created automatically
        let fresh = state.close_dataset(&ds2.id.to_string()).unwrap().unwrap();
        assert_eq!(fresh.name, "DataSet3");
    }

    #[test]
    fn recent_files_deduplicates_and_caps_at_15() {
        let dir = TempDir::new().unwrap();
        let state = AppState::new();

        for i in 0..18 {
            let p = dir.path().join(format!("file_{i}.csv"));
            std::fs::write(&p, "x,y\n1,2\n").unwrap();
            state.open_file(&p, ReadOptions::default()).unwrap();
        }
        let recents = state.recent_files().unwrap();
        assert_eq!(recents.len(), MAX_RECENT_FILES);
        assert!(recents[0].file_name == "file_17.csv");

        // Re-opening file_5 moves it to front without duplicating
        let p5 = dir.path().join("file_5.csv");
        state.open_file(&p5, ReadOptions::default()).unwrap();
        let recents2 = state.recent_files().unwrap();
        assert_eq!(recents2.len(), MAX_RECENT_FILES);
        assert_eq!(recents2[0].file_name, "file_5.csv");
    }

    #[test]
    fn preferences_update_and_toggle_value_labels() {
        let state = AppState::new();
        assert!(!state.get_prefs().unwrap().show_value_labels);
        let toggled = state.toggle_value_labels().unwrap();
        assert!(toggled.show_value_labels);

        let patched = state
            .update_prefs(UiPreferencesPatch {
                theme: Some(AppTheme::ModernDark),
                output_mode: Some(OutputViewMode::WorkbookMode),
                show_gridlines: Some(false),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(patched.theme, AppTheme::ModernDark);
        assert_eq!(patched.output_mode, OutputViewMode::WorkbookMode);
        assert!(!patched.show_gridlines);
        assert!(patched.show_value_labels);
    }

    #[test]
    fn opens_sav_and_csv_and_slices_with_value_labels() {
        let dir = TempDir::new().unwrap();
        let sav_path = dir.path().join("sample.sav");

        let df = DataFrame::new_infer_height(vec![
            polars::prelude::Series::new(PlSmallStr::from("sex"), &[1i64, 2]).into(),
            polars::prelude::Series::new(PlSmallStr::from("score"), &[85.0, 92.5]).into(),
        ])
        .unwrap();
        let mut ds = Dataset::from_dataframe("TestSav", df).unwrap();
        ds.update_metadata("sex", |m| {
            m.value_labels.insert(ValueKey::num(1.0), "Female");
            m.value_labels.insert(ValueKey::num(2.0), "Male");
            Ok(())
        })
        .unwrap();
        write_dataset(&ds, &sav_path, WriteOptions::default()).unwrap();

        let state = AppState::new();
        let summary = state.open_file(&sav_path, ReadOptions::default()).unwrap();
        assert_eq!(summary.row_count, 2);
        assert_eq!(summary.var_count, 2);

        let raw_page = state.preview_page(0, 20).unwrap();
        assert!(matches!(
            &raw_page.rows[0][0],
            CellDisplayValue::Numeric { raw, .. } if (*raw - 1.0).abs() < 1e-12
        ));

        state.toggle_value_labels().unwrap();
        let lbl_page = state.preview_page(0, 20).unwrap();
        assert_eq!(
            lbl_page.rows[0][0],
            CellDisplayValue::Labeled {
                raw: ValueKey::num(1.0),
                label: "Female".into(),
                is_user_missing: false,
            }
        );

        // Save back to CSV via AppState
        let csv_out = dir.path().join("exported.csv");
        let saved = state
            .save_active_file(Some(&csv_out), WriteOptions::default())
            .unwrap();
        assert!(!saved.is_modified);
        assert!(csv_out.exists());
    }

    #[test]
    fn error_conversions_produce_serialized_stat_error() {
        let s1 = to_ipc_stat_error(StatError::VariableNotFound("missing_var".into()));
        assert_eq!(s1.code, "VARIABLE_NOT_FOUND");
        assert!(s1.message.contains("missing_var"));

        let s2 = to_ipc_io_error(IoError::UnsupportedFormat("xyz".into()));
        assert_eq!(s2.code, "COMPUTATION_ERROR");
        assert!(s2.message.contains("xyz"));

        let s3 = to_ipc_io_error(IoError::Cancelled);
        assert_eq!(s3.code, "CANCELLED");
    }

    #[test]
    fn editor_operations_and_undo_redo_integration() {
        let state = AppState::new();
        let summary = state.load_sample_dataset().unwrap();
        assert_eq!(summary.row_count, 50);
        assert_eq!(summary.var_count, 8);

        // Single-cell edit + Undo + Redo
        state
            .set_cell_value(0, "usia", Some("25".to_string()))
            .unwrap();
        let snap1 = state.snapshot(vec![]).unwrap();
        assert!(snap1.can_undo);
        assert!(!snap1.can_redo);

        state.undo_edit().unwrap();
        let page_undone = state.preview_page(0, 1).unwrap();
        assert!(matches!(
            page_undone.rows[0][3],
            CellDisplayValue::Numeric { raw, .. } if (raw - 19.0).abs() < 1e-12
        ));

        state.redo_edit().unwrap();
        let page_redone = state.preview_page(0, 1).unwrap();
        assert!(matches!(
            page_redone.rows[0][3],
            CellDisplayValue::Numeric { raw, .. } if (raw - 25.0).abs() < 1e-12
        ));

        // Typing into phantom column creates VAR00001 automatically
        state
            .set_cell_by_col_index(0, 8, Some("Catatan Baru".to_string()))
            .unwrap();
        let vars = state.active_variables().unwrap();
        assert_eq!(vars.len(), 9);
        assert_eq!(vars[8].name, "VAR00001");
        assert!(vars[8].var_type.is_string());

        // Undo reverts phantom column creation
        state.undo_edit().unwrap();
        assert_eq!(state.active_variables().unwrap().len(), 8);
    }

    #[test]
    fn compute_sort_recode_undo_redo_lifecycle() {
        let state = AppState::new();
        state.load_sample_dataset().unwrap();

        // Step 1: Compute new variable `skor_total = motivasi_x1 + disiplin_x2`
        state
            .mutate_active_with_undo(
                "Compute skor_total",
                |r: &stat_transform::TransformReport| r.summary.clone(),
                |ds| {
                    stat_transform::compute_variable(
                        ds,
                        &stat_transform::ComputeConfig {
                            target_variable: "skor_total".into(),
                            target_label: Some("Total X1+X2".into()),
                            target_type: None,
                            expression: "motivasi_x1 + disiplin_x2".into(),
                            if_condition: None,
                            random_seed: None,
                        },
                    )
                },
            )
            .unwrap();
        assert_eq!(state.active_variables().unwrap().len(), 9);

        // Step 2: Sort descending by `id`
        state
            .mutate_active_with_undo(
                "Sort Cases",
                |r: &stat_transform::TransformReport| r.summary.clone(),
                |ds| {
                    stat_transform::sort_cases(
                        ds,
                        &[stat_transform::SortKey {
                            variable: "id".into(),
                            descending: true,
                        }],
                    )
                },
            )
            .unwrap();
        let sorted_first = state.preview_page(0, 1).unwrap();
        assert!(matches!(
            sorted_first.rows[0][0],
            CellDisplayValue::Numeric { raw, .. } if (raw - 50.0).abs() < 1e-12
        ));

        // Step 3: Recode `gender` in place (1 -> 10, 2 -> 20)
        state
            .mutate_active_with_undo(
                "Recode gender",
                |r: &stat_transform::TransformReport| r.summary.clone(),
                |ds| {
                    stat_transform::recode_into_same(
                        ds,
                        &stat_transform::RecodeSameConfig {
                            variables: vec!["gender".into()],
                            rules: vec![
                                stat_transform::RecodeRule {
                                    old: stat_transform::OldValueSpec::Value {
                                        value: ValueKey::num(1.0),
                                    },
                                    new: stat_transform::NewValueSpec::Value {
                                        value: ValueKey::num(10.0),
                                    },
                                },
                                stat_transform::RecodeRule {
                                    old: stat_transform::OldValueSpec::Value {
                                        value: ValueKey::num(2.0),
                                    },
                                    new: stat_transform::NewValueSpec::Value {
                                        value: ValueKey::num(20.0),
                                    },
                                },
                            ],
                            if_condition: None,
                        },
                    )
                },
            )
            .unwrap();
        let recoded_first = state.preview_page(0, 1).unwrap();
        assert!(matches!(
            recoded_first.rows[0][2],
            CellDisplayValue::Numeric { raw, .. } if (raw - 20.0).abs() < 1e-12
        ));

        // Undo 3x: reverts Recode -> Sort -> Compute
        state.undo_edit().unwrap();
        let after_undo_1 = state.preview_page(0, 1).unwrap();
        assert!(matches!(
            after_undo_1.rows[0][2],
            CellDisplayValue::Numeric { raw, .. } if (raw - 2.0).abs() < 1e-12
        ));

        state.undo_edit().unwrap();
        let after_undo_2 = state.preview_page(0, 1).unwrap();
        assert!(matches!(
            after_undo_2.rows[0][0],
            CellDisplayValue::Numeric { raw, .. } if (raw - 1.0).abs() < 1e-12
        ));

        state.undo_edit().unwrap();
        assert_eq!(state.active_variables().unwrap().len(), 8);

        // Redo 1x: restores Compute `skor_total`
        state.redo_edit().unwrap();
        assert_eq!(state.active_variables().unwrap().len(), 9);
    }

    #[test]
    fn syntax_paste_run_and_undo_integration() {
        let state = AppState::new();
        state.load_sample_dataset().unwrap();
        assert_eq!(state.active_variables().unwrap().len(), 8);

        let snippet = stat_syntax::generate_compute(&stat_transform::ComputeConfig {
            target_variable: "skor_gabungan".into(),
            target_label: Some("Gabungan X1 + X2".into()),
            target_type: None,
            expression: "motivasi_x1 + disiplin_x2".into(),
            if_condition: None,
            random_seed: None,
        });

        let (doc, from_line, to_line) = state.paste_syntax_to_editor(&snippet).unwrap();
        assert!(doc
            .content
            .contains("COMPUTE skor_gabungan = motivasi_x1 + disiplin_x2."));
        assert!(to_line >= from_line);

        let (exec_res, mutated) = state.run_syntax_script(&doc.content).unwrap();
        assert_eq!(exec_res.failed, 0);
        assert!(mutated.is_some());
        assert_eq!(state.active_variables().unwrap().len(), 9);

        // Undo reverts the syntax-computed variable cleanly
        state.undo_edit().unwrap();
        assert_eq!(state.active_variables().unwrap().len(), 8);

        // Redo restores it
        state.redo_edit().unwrap();
        assert_eq!(state.active_variables().unwrap().len(), 9);
    }

    #[test]
    fn output_pivot_undo_export_and_workbook_syntax_integration() {
        let tmp = TempDir::new().unwrap();
        let state = AppState::new();
        state.load_sample_dataset().unwrap();

        // 1. Load sample output document
        let snap = state.load_sample_output_document().unwrap();
        assert!(snap.active_document.pivot_table_count() >= 4);

        // Locate the first PivotTable node (Descriptive Statistics) and WorkbookSyntax node
        let mut first_pivot_id = None;
        let mut syntax_cell_id = None;
        for node in &snap.active_document.nodes {
            match &node.kind {
                OutputNodeKind::ProcedureGroup { children, .. } => {
                    for ch in children {
                        if first_pivot_id.is_none()
                            && matches!(
                                ch.kind,
                                OutputNodeKind::Item {
                                    item: OutputItem::PivotTable(_)
                                }
                            )
                        {
                            first_pivot_id = Some(ch.id);
                        }
                    }
                }
                OutputNodeKind::WorkbookSyntax { .. } => {
                    syntax_cell_id = Some(node.id);
                }
                _ => {}
            }
        }
        let pivot_id = first_pivot_id.expect("sample pivot table exists");
        let wb_syntax_id = syntax_cell_id.expect("sample workbook syntax cell exists");

        // 2. Render -> Transpose -> Undo -> Redo
        let grid_before = state
            .render_pivot_table(pivot_id, &[], &PivotRenderOptions::default())
            .unwrap();
        assert_eq!(grid_before.row_dim_titles, vec!["Variable"]);

        let snap_after = state
            .apply_pivot_action(pivot_id, PivotAction::TransposeRowsAndColumns)
            .unwrap();
        assert!(snap_after.can_undo);
        let grid_transposed = state
            .render_pivot_table(pivot_id, &[], &PivotRenderOptions::default())
            .unwrap();
        assert_eq!(grid_transposed.row_dim_titles, vec!["Statistic"]);

        state.undo_output_edit().unwrap();
        let grid_undone = state
            .render_pivot_table(pivot_id, &[], &PivotRenderOptions::default())
            .unwrap();
        assert_eq!(grid_undone.row_dim_titles, vec!["Variable"]);

        state.redo_output_edit().unwrap();
        let grid_redone = state
            .render_pivot_table(pivot_id, &[], &PivotRenderOptions::default())
            .unwrap();
        assert_eq!(grid_redone.row_dim_titles, vec!["Statistic"]);

        // 3. Export DOCX & PDF
        let docx_path = tmp.path().join("desktop_export.docx");
        let pdf_path = tmp.path().join("desktop_export.pdf");
        let docx_sum = state
            .export_output_document(
                docx_path.to_str().unwrap(),
                ExportFormat::Docx,
                &ExportOptions::default(),
            )
            .unwrap();
        assert!(docx_sum.bytes_written > 500);
        let pdf_sum = state
            .export_output_document(
                pdf_path.to_str().unwrap(),
                ExportFormat::Pdf,
                &ExportOptions::default(),
            )
            .unwrap();
        assert!(pdf_sum.bytes_written > 500);

        // 4. Run Workbook Syntax Cell -> mutates active dataset & links output group
        let wb_out = state.run_workbook_syntax_cell(wb_syntax_id).unwrap();
        assert_eq!(wb_out.execution.failed, 0);
        assert!(wb_out.mutated_dataset.is_some());
        assert!(state
            .active_variables()
            .unwrap()
            .iter()
            .any(|v| v.name == "indeks_gabungan"));
        let cell = wb_out
            .output_snapshot
            .active_document
            .find_node(wb_syntax_id)
            .unwrap();
        assert!(matches!(
            cell.kind,
            OutputNodeKind::WorkbookSyntax {
                linked_output_group_id: Some(_),
                ..
            }
        ));
    }

    #[test]
    fn stage8_analyze_reliability_and_descriptives_z_scores_undo_integration() {
        let state = AppState::new();
        assert_eq!(state.list_registered_procedures().unwrap().len(), 95);

        state.load_sample_dataset().unwrap();
        assert_eq!(state.active_variables().unwrap().len(), 8);

        // 1. Run Reliability Analysis on motivasi_x1, disiplin_x2, kinerja_y
        let rel_out = state
            .run_statistical_procedure(
                "base.reliability",
                ProcedureParams::new()
                    .with_param(
                        "items",
                        ParamValue::StringList(vec![
                            "motivasi_x1".into(),
                            "disiplin_x2".into(),
                            "kinerja_y".into(),
                        ]),
                    )
                    .with_param("item_total", ParamValue::Bool(true))
                    .with_param("icc", ParamValue::Bool(true)),
                None,
                None,
            )
            .unwrap();
        assert!(!rel_out.output.items.is_empty());
        assert!(rel_out
            .output
            .syntax
            .as_deref()
            .is_some_and(|s| s.contains("RELIABILITY")));
        assert!(rel_out.mutated_dataset.is_none());
        assert!(rel_out.output_snapshot.active_document.pivot_table_count() >= 4);

        // 2. Run Descriptives with save_z_scores=true -> adds Zmotivasi_x1 & pushes Undo
        let desc_out = state
            .run_statistical_procedure(
                "base.descriptives",
                ProcedureParams::new()
                    .with_param(
                        "variables",
                        ParamValue::StringList(vec!["motivasi_x1".into()]),
                    )
                    .with_param("save_z_scores", ParamValue::Bool(true)),
                None,
                None,
            )
            .unwrap();
        assert!(desc_out.mutated_dataset.is_some());
        assert_eq!(state.active_variables().unwrap().len(), 9);
        assert!(state
            .active_variables()
            .unwrap()
            .iter()
            .any(|v| v.name == "Zmotivasi_x1"));

        // 3. Undo removes Zmotivasi_x1 cleanly
        state.undo_edit().unwrap();
        assert_eq!(state.active_variables().unwrap().len(), 8);
    }

    #[test]
    fn stage9_linear_regression_save_predicted_and_undo() {
        let state = AppState::new();
        state.load_sample_dataset().unwrap();
        let initial_vars = state.active_variables().unwrap().len();
        assert_eq!(initial_vars, 8);

        let reg_out = state
            .run_statistical_procedure(
                "glm.linear_regression",
                ProcedureParams::new()
                    .with_param("dependent_var", ParamValue::String("kinerja_y".into()))
                    .with_param(
                        "independent_vars",
                        ParamValue::StringList(vec!["motivasi_x1".into(), "disiplin_x2".into()]),
                    )
                    .with_param("save_predicted", ParamValue::Bool(true))
                    .with_param("save_cooks", ParamValue::Bool(true))
                    .with_param("heteroskedasticity", ParamValue::Bool(true)),
                None,
                None,
            )
            .unwrap();
        assert!(reg_out.mutated_dataset.is_some());
        assert!(reg_out
            .output
            .syntax
            .as_deref()
            .is_some_and(|s| s.contains("REGRESSION")));
        let vars_after = state.active_variables().unwrap();
        assert_eq!(vars_after.len(), initial_vars + 2);
        assert!(vars_after.iter().any(|v| v.name == "PRE_1"));
        assert!(vars_after.iter().any(|v| v.name == "COO_1"));

        state.undo_edit().unwrap();
        assert_eq!(state.active_variables().unwrap().len(), initial_vars);
    }

    #[test]
    fn stage10_kmeans_save_cluster_and_undo() {
        let state = AppState::new();
        state.load_sample_dataset().unwrap();
        let initial_vars = state.active_variables().unwrap().len();

        let km_out = state
            .run_statistical_procedure(
                "ml.kmeans",
                ProcedureParams::new()
                    .with_param(
                        "variables",
                        ParamValue::StringList(vec!["motivasi_x1".into(), "disiplin_x2".into()]),
                    )
                    .with_param("n_clusters", ParamValue::Int(3))
                    .with_param("save_cluster_membership", ParamValue::Bool(true)),
                None,
                None,
            )
            .unwrap();
        assert!(km_out.mutated_dataset.is_some());
        assert!(km_out
            .output
            .syntax
            .as_deref()
            .is_some_and(|s| s.contains("QUICK CLUSTER")));
        let vars_after = state.active_variables().unwrap();
        assert_eq!(vars_after.len(), initial_vars + 1);
        assert!(vars_after.iter().any(|v| v.name == "QCL_1"));

        state.undo_edit().unwrap();
        assert_eq!(state.active_variables().unwrap().len(), initial_vars);
    }

    #[test]
    fn stage11_registry_complete_and_power_on_empty_dataset() {
        let state = AppState::new();
        let procs = state.list_registered_procedures().unwrap();
        assert_eq!(procs.len(), 95, "23 base + 20 glm + 13 ml + 39 addons = 95");
        assert!(procs.iter().any(|p| p.id == "addons.power_analysis"));
        assert!(procs.iter().any(|p| p.id == "addons.kaplan_meier"));
        assert!(procs.iter().any(|p| p.id == "addons.spatial_moran"));

        // Active starter dataset has 0 rows; Power Analysis must run cleanly on 0 rows!
        let p_out = state
            .run_statistical_procedure(
                "addons.power_analysis",
                ProcedureParams::new()
                    .with_param("test_type", ParamValue::String("independent_t".into()))
                    .with_param("effect_size", ParamValue::Float(0.5))
                    .with_param("power", ParamValue::Float(0.8))
                    .with_param("alpha", ParamValue::Float(0.05)),
                None,
                None,
            )
            .unwrap();
        assert!(!p_out.output.items.is_empty());
        assert!(p_out
            .output
            .syntax
            .as_deref()
            .is_some_and(|s| s.contains("POWER MEANS")));
    }
}
