//! Unified multi-format Pure-Rust exporter dispatch for [`OutputDocument`].

pub mod docx;
pub mod excel;
pub mod html;
pub mod latex;
pub mod pdf;
pub mod text;

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use stat_core::prelude::{OutputItem, TableStylePreset};
use uuid::Uuid;

use crate::document::{OutputDocument, OutputNode, OutputNodeKind};
use crate::error::OutputResult;

/// Output export file format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    /// Rich HTML with inline APA/SPSS CSS (also used for MS Word clipboard).
    Html,
    /// Microsoft Word OpenXML (`.docx`).
    Docx,
    /// Microsoft Excel workbook (`.xlsx`).
    Xlsx,
    /// Vector PDF 1.4 document (`.pdf`).
    Pdf,
    /// Publication-ready LaTeX with `booktabs` + `threeparttable` (`.tex`).
    Latex,
    /// GitHub-Flavored Markdown (`.md`).
    Markdown,
    /// Plain ASCII text (`.txt`).
    Text,
    /// Structured JSON (`.json`).
    Json,
    /// Native lossless StatNova Output archive (`.snvo`).
    Snvo,
}

impl ExportFormat {
    /// Recommended file extension without leading dot.
    pub fn extension(self) -> &'static str {
        match self {
            ExportFormat::Html => "html",
            ExportFormat::Docx => "docx",
            ExportFormat::Xlsx => "xlsx",
            ExportFormat::Pdf => "pdf",
            ExportFormat::Latex => "tex",
            ExportFormat::Markdown => "md",
            ExportFormat::Text => "txt",
            ExportFormat::Json => "json",
            ExportFormat::Snvo => "snvo",
        }
    }

    /// Parses a format keyword (e.g. from SPSS `OMS /DESTINATION FORMAT=...`).
    pub fn from_keyword(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "HTML" | "HTM" => Some(ExportFormat::Html),
            "DOCX" | "WORD" | "DOC" => Some(ExportFormat::Docx),
            "XLSX" | "EXCEL" | "XLS" => Some(ExportFormat::Xlsx),
            "PDF" => Some(ExportFormat::Pdf),
            "LATEX" | "TEX" => Some(ExportFormat::Latex),
            "MD" | "MARKDOWN" => Some(ExportFormat::Markdown),
            "TXT" | "TEXT" => Some(ExportFormat::Text),
            "JSON" => Some(ExportFormat::Json),
            "SNVO" => Some(ExportFormat::Snvo),
            _ => None,
        }
    }
}

/// Which nodes of an [`OutputDocument`] are included in an export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ExportScope {
    /// Export only nodes marked `visible == true`.
    #[default]
    AllVisible,
    /// Export every node including hidden ones.
    AllIncludingHidden,
    /// Export only explicitly selected node UUIDs (and children of selected groups).
    SelectedNodes { ids: Vec<Uuid> },
}

/// Options controlling document export across all formats.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportOptions {
    /// Node selection scope.
    #[serde(default)]
    pub scope: ExportScope,
    /// Optional TableLook override applied to all exported pivot tables.
    #[serde(default)]
    pub style_override: Option<TableStylePreset>,
    /// Include `OutputItem::Notes` and `OutputNodeKind::WorkbookNote` entries.
    #[serde(default = "default_true")]
    pub include_notes: bool,
    /// Include `OutputNodeKind::WorkbookSyntax` entries.
    #[serde(default = "default_true")]
    pub include_syntax_cells: bool,
    /// Excel-specific: place each pivot table on its own worksheet instead of one `"Output"` sheet.
    #[serde(default)]
    pub one_sheet_per_table: bool,
    /// Optional override title for the exported document header.
    #[serde(default)]
    pub document_title: Option<String>,
}

fn default_true() -> bool {
    true
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            scope: ExportScope::AllVisible,
            style_override: None,
            include_notes: true,
            include_syntax_cells: true,
            one_sheet_per_table: false,
            document_title: None,
        }
    }
}

/// Summary returned after exporting an [`OutputDocument`] to disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportSummary {
    /// Written file path.
    pub path: String,
    /// Export format used.
    pub format: ExportFormat,
    /// File size in bytes.
    pub bytes_written: u64,
    /// Number of pivot tables included.
    pub tables_exported: usize,
    /// Total top-level & leaf items exported.
    pub nodes_exported: usize,
}

/// Flattened exportable element derived from [`OutputDocument`] after applying [`ExportOptions`].
#[derive(Debug, Clone)]
pub(crate) enum ExportEntry<'a> {
    SectionHeading { title: &'a str },
    Item(&'a OutputItem),
    WorkbookNote(&'a str),
    WorkbookSyntax(&'a str),
}

pub(crate) fn collect_export_entries<'a>(
    doc: &'a OutputDocument,
    options: &ExportOptions,
) -> Vec<ExportEntry<'a>> {
    let selected_set: Option<HashSet<Uuid>> = match &options.scope {
        ExportScope::SelectedNodes { ids } => Some(ids.iter().copied().collect()),
        _ => None,
    };

    let mut entries = Vec::new();
    for node in &doc.nodes {
        collect_node(node, options, selected_set.as_ref(), false, &mut entries);
    }
    entries
}

fn collect_node<'a>(
    node: &'a OutputNode,
    options: &ExportOptions,
    selected: Option<&HashSet<Uuid>>,
    parent_selected: bool,
    out: &mut Vec<ExportEntry<'a>>,
) {
    let visibility_ok = match options.scope {
        ExportScope::AllVisible => node.visible,
        ExportScope::AllIncludingHidden | ExportScope::SelectedNodes { .. } => true,
    };
    if !visibility_ok {
        return;
    }

    let is_selected = parent_selected || selected.is_none_or(|set| set.contains(&node.id));

    match &node.kind {
        OutputNodeKind::ProcedureGroup { children, .. } => {
            let mut child_entries = Vec::new();
            for ch in children {
                collect_node(ch, options, selected, is_selected, &mut child_entries);
            }
            if !child_entries.is_empty() || is_selected {
                out.push(ExportEntry::SectionHeading { title: &node.label });
                out.extend(child_entries);
            }
        }
        OutputNodeKind::Item { item } => {
            if !is_selected {
                return;
            }
            if matches!(item, OutputItem::Notes(_)) && !options.include_notes {
                return;
            }
            out.push(ExportEntry::Item(item));
        }
        OutputNodeKind::WorkbookNote { markdown } => {
            if is_selected && options.include_notes {
                out.push(ExportEntry::WorkbookNote(markdown));
            }
        }
        OutputNodeKind::WorkbookSyntax { code, .. } => {
            if is_selected && options.include_syntax_cells {
                out.push(ExportEntry::WorkbookSyntax(code));
            }
        }
    }
}

/// Exports `doc` to `path` in the requested [`ExportFormat`].
pub fn export_document(
    doc: &OutputDocument,
    path: impl AsRef<Path>,
    format: ExportFormat,
    options: &ExportOptions,
) -> OutputResult<ExportSummary> {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let entries = collect_export_entries(doc, options);
    let tables_exported = entries
        .iter()
        .filter(|e| matches!(e, ExportEntry::Item(OutputItem::PivotTable(_))))
        .count();
    let nodes_exported = entries.len();

    match format {
        ExportFormat::Html => {
            let content = html::export_document_html(doc, options)?;
            fs::write(path, content.as_bytes())?;
        }
        ExportFormat::Docx => {
            let bytes = docx::export_document_docx_bytes(doc, options)?;
            fs::write(path, bytes)?;
        }
        ExportFormat::Xlsx => {
            excel::export_document_xlsx(doc, path, options)?;
        }
        ExportFormat::Pdf => {
            let bytes = pdf::export_document_pdf_bytes(doc, options)?;
            fs::write(path, bytes)?;
        }
        ExportFormat::Latex => {
            let content = latex::export_document_latex(doc, options)?;
            fs::write(path, content.as_bytes())?;
        }
        ExportFormat::Markdown => {
            let content = text::export_document_markdown(doc, options)?;
            fs::write(path, content.as_bytes())?;
        }
        ExportFormat::Text => {
            let content = text::export_document_plain_text(doc, options)?;
            fs::write(path, content.as_bytes())?;
        }
        ExportFormat::Json => {
            let content = text::export_document_json(doc, options)?;
            fs::write(path, content.as_bytes())?;
        }
        ExportFormat::Snvo => {
            doc.save_snvo(path)?;
        }
    }

    let bytes_written = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    Ok(ExportSummary {
        path: path.display().to_string(),
        format,
        bytes_written,
        tables_exported,
        nodes_exported,
    })
}
