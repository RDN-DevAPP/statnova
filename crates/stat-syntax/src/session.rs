//! Stateful multi-dataset execution session for SPSS syntax scripts.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use stat_core::prelude::{Dataset, ProcedureOutput, ProcedureRegistry};
use stat_output::OmsManager;
use uuid::Uuid;

use crate::bridge::ScriptBridgeConfig;
use crate::error::{SyntaxError, SyntaxResult};

/// Severity/status of a single executed SPSS command in [`ExecutionResult`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyntaxLogStatus {
    /// Informational or no-op command (`EXECUTE`, `TITLE`).
    Info,
    /// Command completed successfully.
    Success,
    /// Non-fatal warning.
    Warning,
    /// Command failed.
    Error,
}

/// One line in the execution log returned to the Syntax Editor or CLI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyntaxLogEntry {
    /// Canonical command name (e.g. `"COMPUTE"`, `"RECODE"`).
    pub command_name: String,
    /// 1-based starting line of the command in the executed script.
    pub line: usize,
    /// Execution status.
    pub status: SyntaxLogStatus,
    /// Summary message.
    pub message: String,
    /// Execution duration in milliseconds.
    pub duration_ms: u64,
    /// Optional captured stdout (for `BEGIN PROGRAM` blocks).
    pub stdout: Option<String>,
    /// Optional captured stderr (for `BEGIN PROGRAM` blocks).
    pub stderr: Option<String>,
}

/// Aggregated result of executing an SPSS syntax script.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionResult {
    /// Total non-comment statements attempted.
    pub statements_executed: usize,
    /// Number of commands that succeeded.
    pub succeeded: usize,
    /// Number of commands that failed.
    pub failed: usize,
    /// Total wall-clock runtime in milliseconds.
    pub total_duration_ms: u64,
    /// Ordered execution log entries.
    pub logs: Vec<SyntaxLogEntry>,
    /// Structured `ProcedureOutput` objects produced (for Output Viewer & Production reports).
    pub outputs: Vec<ProcedureOutput>,
    /// Names of datasets created or modified during execution.
    pub modified_datasets: Vec<String>,
}

/// Mutable runtime context shared across commands during script execution.
pub struct SyntaxSession {
    /// Open datasets keyed by UUID.
    pub datasets: IndexMap<Uuid, Dataset>,
    /// Currently active dataset ID.
    pub active_dataset_id: Option<Uuid>,
    /// Counter for auto-generated dataset names (`DataSet1`, `DataSet2`, ...).
    pub dataset_counter: usize,
    /// Deterministic PRNG seed set via `SET SEED=<n>.`.
    pub random_seed: Option<u64>,
    /// Registered statistical procedures (used by generic procedure dispatch).
    pub registry: ProcedureRegistry,
    /// External Python3 / R subprocess bridge settings.
    pub bridge_config: ScriptBridgeConfig,
    /// Cooperative cancellation flag.
    pub cancel_flag: Arc<AtomicBool>,
    /// Output Management System manager handling `OMS` / `OMSEND` commands.
    pub oms_manager: OmsManager,
    /// Optional base directory used to resolve relative file paths in scripts.
    pub base_dir: Option<PathBuf>,
    /// Pending `TEMPORARY.` snapshot restored after next procedure / `EXECUTE.`.
    pub(crate) temporary_snapshot: Option<(Uuid, Dataset)>,
    /// Pending `DATA LIST` variable schema if `BEGIN DATA.` appears as a separate statement.
    pub(crate) pending_data_list: Option<Vec<crate::ast::DataListVar>>,
}

impl Default for SyntaxSession {
    fn default() -> Self {
        Self::new()
    }
}

impl SyntaxSession {
    /// Creates an empty syntax session with a fresh empty `DataSet1`.
    pub fn new() -> Self {
        let mut datasets = IndexMap::new();
        let ds = Dataset::new("DataSet1");
        let id = ds.id;
        datasets.insert(id, ds);
        Self {
            datasets,
            active_dataset_id: Some(id),
            dataset_counter: 1,
            random_seed: None,
            registry: ProcedureRegistry::new(),
            bridge_config: ScriptBridgeConfig::default(),
            cancel_flag: Arc::new(AtomicBool::new(false)),
            oms_manager: OmsManager::new(),
            base_dir: None,
            temporary_snapshot: None,
            pending_data_list: None,
        }
    }

    /// Creates a session from existing datasets and registries (used by Tauri backend).
    pub fn from_parts(
        datasets: IndexMap<Uuid, Dataset>,
        active_dataset_id: Option<Uuid>,
        dataset_counter: usize,
        registry: ProcedureRegistry,
        bridge_config: ScriptBridgeConfig,
    ) -> Self {
        Self {
            datasets,
            active_dataset_id,
            dataset_counter,
            random_seed: None,
            registry,
            bridge_config,
            cancel_flag: Arc::new(AtomicBool::new(false)),
            oms_manager: OmsManager::new(),
            base_dir: None,
            temporary_snapshot: None,
            pending_data_list: None,
        }
    }

    /// Sets the base working directory for resolving relative file paths.
    pub fn with_base_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.base_dir = Some(dir.into());
        self
    }

    /// Resolves a path from a script against `base_dir` if it is relative.
    pub fn resolve_path(&self, raw: &str) -> PathBuf {
        let p = Path::new(raw);
        if p.is_absolute() {
            p.to_path_buf()
        } else if let Some(base) = &self.base_dir {
            base.join(p)
        } else {
            p.to_path_buf()
        }
    }

    /// Returns a reference to the active dataset, if any.
    pub fn active_dataset(&self) -> Option<&Dataset> {
        self.active_dataset_id.and_then(|id| self.datasets.get(&id))
    }

    /// Returns a mutable reference to the active dataset, or `DatasetNotFound`.
    pub fn active_dataset_mut(&mut self) -> SyntaxResult<&mut Dataset> {
        let id = self
            .active_dataset_id
            .ok_or_else(|| SyntaxError::DatasetNotFound("No active dataset".into()))?;
        self.datasets
            .get_mut(&id)
            .ok_or_else(|| SyntaxError::DatasetNotFound(format!("Active dataset {id} not found")))
    }

    /// Looks up a dataset UUID by name (case-insensitive).
    pub fn find_dataset_id_by_name(&self, name: &str) -> Option<Uuid> {
        self.datasets
            .iter()
            .find(|(_, ds)| ds.name.eq_ignore_ascii_case(name))
            .map(|(id, _)| *id)
    }

    /// Inserts or replaces a dataset by name (if a dataset with the same name exists, replaces it)
    /// and optionally activates it.
    pub fn upsert_dataset(&mut self, dataset: Dataset, activate: bool) -> Uuid {
        if let Some(existing_id) = self.find_dataset_id_by_name(&dataset.name) {
            if let Some(slot) = self.datasets.get_mut(&existing_id) {
                let mut updated = dataset;
                updated.id = existing_id;
                *slot = updated;
                if activate {
                    self.active_dataset_id = Some(existing_id);
                }
                return existing_id;
            }
        }
        let id = dataset.id;
        self.datasets.insert(id, dataset);
        if activate {
            self.active_dataset_id = Some(id);
        }
        id
    }

    /// Generates the next unique default dataset name (`DataSet2`, `DataSet3`, ...).
    pub fn next_dataset_name(&mut self) -> String {
        loop {
            self.dataset_counter += 1;
            let cand = format!("DataSet{}", self.dataset_counter);
            if self.find_dataset_id_by_name(&cand).is_none() {
                return cand;
            }
        }
    }

    /// Activates an existing dataset by name (case-insensitive).
    pub fn activate_by_name(&mut self, name: &str) -> SyntaxResult<Uuid> {
        let id = self
            .find_dataset_id_by_name(name)
            .ok_or_else(|| SyntaxError::DatasetNotFound(name.to_string()))?;
        self.active_dataset_id = Some(id);
        Ok(id)
    }
}
