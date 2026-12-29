//! Unified Output Document model supporting Classic Output Viewer, Workbook Mode,
//! hierarchical Outline Tree manipulation, and `.snvo` ZIP archive persistence.

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use stat_core::prelude::{OutputItem, PivotTable, ProcedureOutput, TableStylePreset};
use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::error::{OutputError, OutputResult};

/// Manifest stored inside `.snvo` archives (`manifest.json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnvoManifest {
    /// Archive schema version.
    pub format_version: u32,
    /// Producer application name.
    pub app: String,
    /// Document title.
    pub title: String,
    /// Timestamp when saved.
    pub saved_at: DateTime<Utc>,
}

/// Direction for moving an [`OutputNode`] up or down among its siblings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoveDirection {
    /// Move earlier in the list.
    Up,
    /// Move later in the list.
    Down,
}

/// Payload variant of an [`OutputNode`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OutputNodeKind {
    /// Top-level procedure folder grouping all items produced by one statistical/syntax run.
    ProcedureGroup {
        /// Canonical procedure id (e.g. `"base.descriptives"`).
        procedure_id: String,
        /// Equivalent SPSS command syntax if available.
        syntax: Option<String>,
        /// Execution duration in milliseconds.
        execution_time_ms: u64,
        /// Execution timestamp.
        timestamp: DateTime<Utc>,
        /// Ordered child nodes (Titles, Notes, PivotTables, Charts, Warnings, TextBlocks).
        children: Vec<OutputNode>,
    },
    /// Leaf statistical output item from `stat-core`.
    Item {
        /// Wrapped [`OutputItem`].
        item: OutputItem,
    },
    /// Researcher interpretation / Markdown note cell (Workbook Mode).
    WorkbookNote {
        /// Markdown text content.
        markdown: String,
    },
    /// Executable inline SPSS syntax cell (Workbook Mode).
    WorkbookSyntax {
        /// SPSS `.sps` syntax code.
        code: String,
        /// Summary of the most recent execution of this cell.
        last_run_status: Option<String>,
        /// Optional UUID of the [`OutputNodeKind::ProcedureGroup`] generated directly below this cell.
        linked_output_group_id: Option<Uuid>,
    },
}

/// A node in the hierarchical Output Viewer / Workbook document tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutputNode {
    /// Unique identifier.
    pub id: Uuid,
    /// Node payload.
    pub kind: OutputNodeKind,
    /// Outline Tree display label.
    pub label: String,
    /// Whether this node is visible in the viewer and default exports (`AllVisible`).
    pub visible: bool,
    /// Whether a group node is collapsed in the Outline Tree / Workbook.
    pub collapsed: bool,
    /// Optional selection state.
    #[serde(default)]
    pub selected: bool,
}

impl OutputNode {
    /// Builds a leaf `Item` node with an auto-derived Outline label.
    pub fn from_output_item(item: OutputItem) -> Self {
        let label = match &item {
            OutputItem::Title(t) => format!("Title: {t}"),
            OutputItem::Notes(_) => "Notes".into(),
            OutputItem::PivotTable(tbl) => tbl.title.clone(),
            OutputItem::TextBlock(_) => "Log / Text Output".into(),
            OutputItem::Chart(ch) => format!("Chart: {}", ch.title),
            OutputItem::Warning(_) => "Warning".into(),
        };
        Self {
            id: Uuid::new_v4(),
            kind: OutputNodeKind::Item { item },
            label,
            visible: true,
            collapsed: false,
            selected: false,
        }
    }

    /// Builds a `WorkbookNote` node.
    pub fn workbook_note(markdown: String) -> Self {
        let first_line = markdown
            .lines()
            .find(|l| !l.trim().is_empty())
            .map(|l| l.trim().trim_start_matches('#').trim())
            .unwrap_or("Research Note");
        let label = truncate_label(first_line, 48);
        Self {
            id: Uuid::new_v4(),
            kind: OutputNodeKind::WorkbookNote { markdown },
            label,
            visible: true,
            collapsed: false,
            selected: false,
        }
    }

    /// Builds a `WorkbookSyntax` node.
    pub fn workbook_syntax(code: String) -> Self {
        let first_line = code
            .lines()
            .find(|l| !l.trim().is_empty())
            .map(str::trim)
            .unwrap_or("SPSS Syntax Cell");
        let label = format!("Syntax: {}", truncate_label(first_line, 40));
        Self {
            id: Uuid::new_v4(),
            kind: OutputNodeKind::WorkbookSyntax {
                code,
                last_run_status: None,
                linked_output_group_id: None,
            },
            label,
            visible: true,
            collapsed: false,
            selected: false,
        }
    }
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let head: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{head}…")
    }
}

/// Complete StatNova Output Document (`.snvo`), backing both Classic Viewer and Workbook Mode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutputDocument {
    /// Unique identifier.
    pub id: Uuid,
    /// Display title (e.g. `"Output1"`).
    pub title: String,
    /// Optional saved `.snvo` path on disk.
    pub file_path: Option<PathBuf>,
    /// Creation timestamp (UTC).
    pub created_at: DateTime<Utc>,
    /// Last modification timestamp (UTC).
    pub modified_at: DateTime<Utc>,
    /// Dirty flag indicating unsaved edits.
    pub is_modified: bool,
    /// Default TableLook preset for newly rendered tables.
    pub default_table_style: TableStylePreset,
    /// Top-level document nodes.
    pub nodes: Vec<OutputNode>,
}

impl Default for OutputDocument {
    fn default() -> Self {
        Self::new("Output1")
    }
}

impl OutputDocument {
    /// Creates an empty [`OutputDocument`] with APA Style as the default TableLook.
    pub fn new(title: impl Into<String>) -> Self {
        let now = Utc::now();
        Self {
            id: Uuid::new_v4(),
            title: title.into(),
            file_path: None,
            created_at: now,
            modified_at: now,
            is_modified: false,
            default_table_style: TableStylePreset::ApaStyle,
            nodes: Vec::new(),
        }
    }

    /// Marks the document modified and updates `modified_at`.
    pub fn touch(&mut self) {
        self.is_modified = true;
        self.modified_at = Utc::now();
    }

    /// Appends a [`ProcedureOutput`] as a `ProcedureGroup` folder containing child leaf nodes.
    pub fn append_procedure_output(&mut self, output: ProcedureOutput) -> Uuid {
        let group_node = Self::build_procedure_group(output);
        let id = group_node.id;
        self.nodes.push(group_node);
        self.touch();
        id
    }

    /// Inserts a [`ProcedureOutput`] at `at_index` (or pushes to the end if out of bounds).
    pub fn insert_procedure_output_at(&mut self, output: ProcedureOutput, at_index: usize) -> Uuid {
        let group_node = Self::build_procedure_group(output);
        let id = group_node.id;
        let idx = at_index.min(self.nodes.len());
        self.nodes.insert(idx, group_node);
        self.touch();
        id
    }

    fn build_procedure_group(output: ProcedureOutput) -> OutputNode {
        let mut children: Vec<OutputNode> = output
            .items
            .into_iter()
            .map(OutputNode::from_output_item)
            .collect();
        for warn in output.warnings {
            children.push(OutputNode::from_output_item(OutputItem::Warning(warn)));
        }
        OutputNode {
            id: output.id,
            kind: OutputNodeKind::ProcedureGroup {
                procedure_id: output.procedure_id,
                syntax: output.syntax,
                execution_time_ms: output.execution_time_ms,
                timestamp: output.timestamp,
                children,
            },
            label: output.title,
            visible: true,
            collapsed: false,
            selected: false,
        }
    }

    /// Adds a Markdown note cell to the document (at `at_index` if provided, else appended).
    pub fn add_workbook_note(&mut self, markdown: String, at_index: Option<usize>) -> Uuid {
        let node = OutputNode::workbook_note(markdown);
        let id = node.id;
        match at_index {
            Some(i) => self.nodes.insert(i.min(self.nodes.len()), node),
            None => self.nodes.push(node),
        }
        self.touch();
        id
    }

    /// Adds an executable SPSS syntax cell to the document.
    pub fn add_workbook_syntax(&mut self, code: String, at_index: Option<usize>) -> Uuid {
        let node = OutputNode::workbook_syntax(code);
        let id = node.id;
        match at_index {
            Some(i) => self.nodes.insert(i.min(self.nodes.len()), node),
            None => self.nodes.push(node),
        }
        self.touch();
        id
    }

    /// Recursively searches for a node by UUID.
    pub fn find_node(&self, id: Uuid) -> Option<&OutputNode> {
        find_node_in_slice(&self.nodes, id)
    }

    /// Recursively searches for a mutable node by UUID.
    pub fn find_node_mut(&mut self, id: Uuid) -> Option<&mut OutputNode> {
        find_node_mut_in_slice(&mut self.nodes, id)
    }

    /// Returns a reference to the [`PivotTable`] stored in node `node_id`, if any.
    pub fn find_pivot_table(&self, node_id: Uuid) -> Option<&PivotTable> {
        match &self.find_node(node_id)?.kind {
            OutputNodeKind::Item {
                item: OutputItem::PivotTable(tbl),
            } => Some(tbl),
            _ => None,
        }
    }

    /// Returns a mutable reference to the [`PivotTable`] stored in node `node_id`, if any.
    pub fn find_pivot_table_mut(&mut self, node_id: Uuid) -> Option<&mut PivotTable> {
        match &mut self.find_node_mut(node_id)?.kind {
            OutputNodeKind::Item {
                item: OutputItem::PivotTable(tbl),
            } => Some(tbl),
            _ => None,
        }
    }

    /// Deletes all nodes whose UUIDs appear in `ids` (at top level or inside groups).
    /// Returns total number of removed nodes.
    pub fn delete_nodes(&mut self, ids: &[Uuid]) -> usize {
        if ids.is_empty() {
            return 0;
        }
        let removed = delete_nodes_in_vec(&mut self.nodes, ids);
        if removed > 0 {
            self.touch();
        }
        removed
    }

    /// Sets visibility on a node (toggles show/hide without deleting).
    pub fn set_visibility(&mut self, id: Uuid, visible: bool) -> OutputResult<()> {
        let node = self
            .find_node_mut(id)
            .ok_or(OutputError::NodeNotFound(id))?;
        node.visible = visible;
        self.touch();
        Ok(())
    }

    /// Renames a node's Outline label.
    pub fn rename_node(&mut self, id: Uuid, new_label: String) -> OutputResult<()> {
        let node = self
            .find_node_mut(id)
            .ok_or(OutputError::NodeNotFound(id))?;
        node.label = new_label;
        self.touch();
        Ok(())
    }

    /// Moves a node one step up or down within its sibling vector.
    pub fn move_node(&mut self, id: Uuid, direction: MoveDirection) -> bool {
        let moved = move_node_in_vec(&mut self.nodes, id, direction);
        if moved {
            self.touch();
        }
        moved
    }

    /// Counts total pivot tables in the document (including inside `ProcedureGroup`s).
    pub fn pivot_table_count(&self) -> usize {
        count_pivots_in_slice(&self.nodes)
    }

    /// Saves this document to a lossless `.snvo` ZIP archive (`manifest.json` + `document.json`).
    pub fn save_snvo(&self, path: &Path) -> OutputResult<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let file = File::create(path)?;
        let mut zip = ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        let manifest = SnvoManifest {
            format_version: 1,
            app: "StatNova".into(),
            title: self.title.clone(),
            saved_at: Utc::now(),
        };
        let manifest_json = serde_json::to_string_pretty(&manifest)?;
        zip.start_file("manifest.json", opts)?;
        zip.write_all(manifest_json.as_bytes())?;

        let mut copy = self.clone();
        copy.file_path = Some(path.to_path_buf());
        copy.is_modified = false;
        let doc_json = serde_json::to_string_pretty(&copy)?;
        zip.start_file("document.json", opts)?;
        zip.write_all(doc_json.as_bytes())?;

        zip.finish()?;
        Ok(())
    }

    /// Loads an [`OutputDocument`] from a `.snvo` ZIP archive.
    pub fn load_snvo(path: &Path) -> OutputResult<Self> {
        let file = File::open(path)?;
        let mut archive = ZipArchive::new(file)?;

        // Verify manifest.json exists and is valid.
        {
            let mut m_entry = archive.by_name("manifest.json").map_err(|_| {
                OutputError::InvalidDocumentFormat(
                    "Missing manifest.json inside .snvo archive".into(),
                )
            })?;
            let mut m_buf = String::new();
            m_entry.read_to_string(&mut m_buf)?;
            let manifest: SnvoManifest = serde_json::from_str(&m_buf)?;
            if manifest.format_version == 0 {
                return Err(OutputError::InvalidDocumentFormat(
                    "Unsupported .snvo format_version 0".into(),
                ));
            }
        }

        let mut d_entry = archive.by_name("document.json").map_err(|_| {
            OutputError::InvalidDocumentFormat("Missing document.json inside .snvo archive".into())
        })?;
        let mut d_buf = String::new();
        d_entry.read_to_string(&mut d_buf)?;
        let mut doc: OutputDocument = serde_json::from_str(&d_buf)?;
        doc.file_path = Some(path.to_path_buf());
        doc.is_modified = false;
        Ok(doc)
    }
}

fn find_node_in_slice(nodes: &[OutputNode], id: Uuid) -> Option<&OutputNode> {
    for n in nodes {
        if n.id == id {
            return Some(n);
        }
        if let OutputNodeKind::ProcedureGroup { children, .. } = &n.kind {
            if let Some(found) = find_node_in_slice(children, id) {
                return Some(found);
            }
        }
    }
    None
}

fn find_node_mut_in_slice(nodes: &mut [OutputNode], id: Uuid) -> Option<&mut OutputNode> {
    for n in nodes {
        if n.id == id {
            return Some(n);
        }
        if let OutputNodeKind::ProcedureGroup { children, .. } = &mut n.kind {
            if let Some(found) = find_node_mut_in_slice(children, id) {
                return Some(found);
            }
        }
    }
    None
}

fn delete_nodes_in_vec(nodes: &mut Vec<OutputNode>, ids: &[Uuid]) -> usize {
    let before = nodes.len();
    nodes.retain(|n| !ids.contains(&n.id));
    let mut removed = before - nodes.len();
    for n in nodes.iter_mut() {
        if let OutputNodeKind::ProcedureGroup { children, .. } = &mut n.kind {
            removed += delete_nodes_in_vec(children, ids);
        }
    }
    removed
}

fn move_node_in_vec(nodes: &mut [OutputNode], id: Uuid, dir: MoveDirection) -> bool {
    if let Some(pos) = nodes.iter().position(|n| n.id == id) {
        match dir {
            MoveDirection::Up if pos > 0 => {
                nodes.swap(pos - 1, pos);
                return true;
            }
            MoveDirection::Down if pos + 1 < nodes.len() => {
                nodes.swap(pos, pos + 1);
                return true;
            }
            _ => return false,
        }
    }
    for n in nodes.iter_mut() {
        if let OutputNodeKind::ProcedureGroup { children, .. } = &mut n.kind {
            if move_node_in_vec(children, id, dir) {
                return true;
            }
        }
    }
    false
}

fn count_pivots_in_slice(nodes: &[OutputNode]) -> usize {
    let mut total = 0usize;
    for n in nodes {
        match &n.kind {
            OutputNodeKind::Item {
                item: OutputItem::PivotTable(_),
            } => total += 1,
            OutputNodeKind::ProcedureGroup { children, .. } => {
                total += count_pivots_in_slice(children);
            }
            _ => {}
        }
    }
    total
}
