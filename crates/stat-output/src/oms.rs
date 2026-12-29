//! Output Management System (OMS) matching IBM SPSS Statistics `OMS` / `OMSEND`.
//!
//! Captures matching [`ProcedureOutput`] objects during syntax/UI execution and
//! flushes them automatically to `.html`, `.docx`, `.xlsx`, `.pdf`, `.tex`, `.md`, or `.json`.

use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use stat_core::prelude::{OutputItem, ProcedureOutput};
use uuid::Uuid;

use crate::document::OutputDocument;
use crate::error::{OutputError, OutputResult};
use crate::export::{export_document, ExportFormat, ExportOptions, ExportScope};

/// A single OMS routing rule capturing matching procedure outputs to a destination file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OmsRule {
    /// Unique identifier.
    pub id: Uuid,
    /// Human-readable rule label.
    pub name: String,
    /// Whether this rule is currently active.
    pub enabled: bool,
    /// Case-insensitive command/procedure filters (empty = match all commands).
    /// Examples: `["DESCRIPTIVES", "REGRESSION"]` or `["base.descriptives"]`.
    #[serde(default)]
    pub command_filter: Vec<String>,
    /// Case-insensitive item subtype filters (empty = match all items).
    /// Examples: `["PivotTable", "Notes", "TextBlock", "Title", "Chart", "Warning"]`.
    #[serde(default)]
    pub subtype_filter: Vec<String>,
    /// Target export file format.
    pub destination_format: ExportFormat,
    /// Target file path on disk.
    pub destination_path: PathBuf,
    /// If `true`, captured outputs are suppressed from the interactive Output Viewer.
    #[serde(default)]
    pub exclude_from_viewer: bool,
}

impl OmsRule {
    /// Creates a new enabled OMS rule.
    pub fn new(
        name: impl Into<String>,
        destination_format: ExportFormat,
        destination_path: impl Into<PathBuf>,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            enabled: true,
            command_filter: Vec::new(),
            subtype_filter: Vec::new(),
            destination_format,
            destination_path: destination_path.into(),
            exclude_from_viewer: false,
        }
    }

    /// Checks whether this rule matches a [`ProcedureOutput`]'s command/procedure id or title.
    pub fn matches_command(&self, output: &ProcedureOutput) -> bool {
        if self.command_filter.is_empty() {
            return true;
        }
        let pid_u = output.procedure_id.to_ascii_uppercase();
        let title_u = output.title.to_ascii_uppercase();
        self.command_filter.iter().any(|f| {
            let fu = f.trim().to_ascii_uppercase();
            fu.is_empty()
                || fu == "ALL"
                || pid_u == fu
                || pid_u.ends_with(&format!(".{fu}"))
                || pid_u.contains(&fu)
                || title_u.contains(&fu)
        })
    }

    /// Filters items inside `output` according to `subtype_filter`.
    pub fn filter_items(&self, output: &ProcedureOutput) -> Vec<OutputItem> {
        if self.subtype_filter.is_empty() {
            return output.items.clone();
        }
        output
            .items
            .iter()
            .filter(|item| item_matches_subtypes(item, &self.subtype_filter))
            .cloned()
            .collect()
    }
}

fn item_matches_subtypes(item: &OutputItem, filters: &[String]) -> bool {
    let kind_name = match item {
        OutputItem::Title(_) => "TITLE",
        OutputItem::Notes(_) => "NOTES",
        OutputItem::PivotTable(_) => "PIVOTTABLE",
        OutputItem::TextBlock(_) => "TEXTBLOCK",
        OutputItem::Chart(_) => "CHART",
        OutputItem::Warning(_) => "WARNING",
    };
    filters.iter().any(|f| {
        let u = f.trim().to_ascii_uppercase();
        u == "ALL"
            || u == kind_name
            || (u == "TABLES" && kind_name == "PIVOTTABLE")
            || (u == "TABLE" && kind_name == "PIVOTTABLE")
            || (u == "TEXTS" && matches!(kind_name, "TEXTBLOCK" | "TITLE" | "WARNING"))
            || (u == "CHARTS" && kind_name == "CHART")
    })
}

/// Outcome returned when [`OmsManager::capture`] inspects a [`ProcedureOutput`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureOutcome {
    /// IDs of rules that captured at least one item from the output.
    pub matched_rule_ids: Vec<Uuid>,
    /// `true` if any matched rule had `exclude_from_viewer == true`.
    pub suppress_from_viewer: bool,
}

/// Summary returned after flushing an OMS rule to disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OmsFlushReport {
    /// Flushed rule ID.
    pub rule_id: Uuid,
    /// Rule name.
    pub rule_name: String,
    /// Destination path written.
    pub destination_path: String,
    /// Format written.
    pub format: ExportFormat,
    /// Number of captured procedure outputs flushed.
    pub outputs_flushed: usize,
    /// File size in bytes after writing.
    pub bytes_written: u64,
}

/// Manages active OMS rules and their buffered captured outputs.
#[derive(Debug, Clone, Default)]
pub struct OmsManager {
    rules: Vec<OmsRule>,
    buffers: HashMap<Uuid, Vec<ProcedureOutput>>,
}

impl OmsManager {
    /// Creates an empty OMS manager.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns all configured rules.
    pub fn rules(&self) -> &[OmsRule] {
        &self.rules
    }

    /// Returns how many buffered outputs are pending flush for `rule_id`.
    pub fn buffered_count(&self, rule_id: Uuid) -> usize {
        self.buffers.get(&rule_id).map_or(0, Vec::len)
    }

    /// Inserts a new rule or updates an existing rule with matching `rule.id`.
    pub fn upsert_rule(&mut self, rule: OmsRule) -> Uuid {
        let id = rule.id;
        if let Some(existing) = self.rules.iter_mut().find(|r| r.id == id) {
            *existing = rule;
        } else {
            self.rules.push(rule);
        }
        self.buffers.entry(id).or_default();
        id
    }

    /// Deletes a rule and discards its pending buffer.
    pub fn delete_rule(&mut self, rule_id: Uuid) -> bool {
        let before = self.rules.len();
        self.rules.retain(|r| r.id != rule_id);
        self.buffers.remove(&rule_id);
        self.rules.len() < before
    }

    /// Removes all rules and clears all buffers.
    pub fn clear(&mut self) {
        self.rules.clear();
        self.buffers.clear();
    }

    /// Routes a [`ProcedureOutput`] through all enabled OMS rules.
    pub fn capture(&mut self, output: &ProcedureOutput) -> CaptureOutcome {
        let mut matched_rule_ids = Vec::new();
        let mut suppress_from_viewer = false;

        for rule in &self.rules {
            if !rule.enabled || !rule.matches_command(output) {
                continue;
            }
            let filtered_items = rule.filter_items(output);
            if filtered_items.is_empty() && !output.items.is_empty() {
                continue;
            }
            let mut captured = output.clone();
            captured.items = filtered_items;
            self.buffers.entry(rule.id).or_default().push(captured);
            matched_rule_ids.push(rule.id);
            if rule.exclude_from_viewer {
                suppress_from_viewer = true;
            }
        }

        CaptureOutcome {
            matched_rule_ids,
            suppress_from_viewer,
        }
    }

    /// Exports and clears buffered outputs for a single rule.
    pub fn flush_rule(&mut self, rule_id: Uuid) -> OutputResult<OmsFlushReport> {
        let rule = self
            .rules
            .iter()
            .find(|r| r.id == rule_id)
            .cloned()
            .ok_or_else(|| OutputError::OmsError(format!("OMS rule {rule_id} not found")))?;

        let captured = self.buffers.remove(&rule_id).unwrap_or_default();
        let count = captured.len();

        let mut doc = OutputDocument::new(rule.name.clone());
        for out in captured {
            doc.append_procedure_output(out);
        }

        let opts = ExportOptions {
            scope: ExportScope::AllVisible,
            document_title: Some(rule.name.clone()),
            ..ExportOptions::default()
        };
        let summary =
            export_document(&doc, &rule.destination_path, rule.destination_format, &opts)?;

        Ok(OmsFlushReport {
            rule_id: rule.id,
            rule_name: rule.name,
            destination_path: rule.destination_path.display().to_string(),
            format: rule.destination_format,
            outputs_flushed: count,
            bytes_written: summary.bytes_written,
        })
    }

    /// Flushes all enabled OMS rules that have captured outputs (or all enabled rules).
    pub fn flush_all(&mut self) -> OutputResult<Vec<OmsFlushReport>> {
        let ids: Vec<Uuid> = self
            .rules
            .iter()
            .filter(|r| r.enabled)
            .map(|r| r.id)
            .collect();
        let mut reports = Vec::with_capacity(ids.len());
        for id in ids {
            reports.push(self.flush_rule(id)?);
        }
        Ok(reports)
    }
}
