//! Markdown (`.md`), Plain Text ASCII (`.txt`), and JSON (`.json`) exporters.

use stat_core::prelude::{OutputItem, PivotTable, TableStylePreset};

use crate::document::OutputDocument;
use crate::error::OutputResult;
use crate::export::{collect_export_entries, ExportEntry, ExportOptions};
use crate::pivot_engine::{
    render_pivot_grid_with_style, CellAlign, PivotRenderOptions, RenderedPivotGrid,
};

/// Renders a single [`PivotTable`] slice as aligned plain text (suitable for clipboard `text/plain`).
pub fn render_single_pivot_plain_text(
    table: &PivotTable,
    active_layers: &[usize],
    style_override: Option<TableStylePreset>,
) -> OutputResult<String> {
    let style = style_override.unwrap_or(table.style);
    let grid =
        render_pivot_grid_with_style(table, active_layers, &PivotRenderOptions::default(), style)?;
    Ok(render_grid_plain_text(&grid))
}

/// Renders a [`RenderedPivotGrid`] as tab-aligned plain text (pastes cleanly into spreadsheets/editors).
pub fn render_grid_plain_text(grid: &RenderedPivotGrid) -> String {
    let mut out = String::new();
    out.push_str(&grid.title);
    out.push('\n');

    if !grid.layer_selectors.is_empty() {
        let info: Vec<String> = grid
            .layer_selectors
            .iter()
            .map(|ls| {
                format!(
                    "{}: {}",
                    ls.dimension_name,
                    ls.options
                        .get(ls.active_index)
                        .map(String::as_str)
                        .unwrap_or("")
                )
            })
            .collect();
        out.push_str(&format!("Layer: {}\n", info.join(" | ")));
    }

    for (h_idx, h_row) in grid.col_header_rows.iter().enumerate() {
        let mut cols: Vec<String> = if h_idx == 0 {
            grid.row_dim_titles.clone()
        } else {
            vec![String::new(); grid.row_header_col_count]
        };
        for hc in h_row {
            cols.push(hc.label.clone());
            for _ in 1..hc.col_span {
                cols.push(String::new());
            }
        }
        out.push_str(&cols.join("\t"));
        out.push('\n');
    }

    for row in &grid.body_rows {
        let mut cols: Vec<String> = row
            .row_headers
            .iter()
            .map(|rh| {
                if rh.is_vmerge_continuation {
                    String::new()
                } else {
                    rh.label.clone()
                }
            })
            .collect();
        for dc in &row.data_cells {
            let mut txt = dc.formatted_text.clone();
            if !dc.footnote_refs.is_empty() {
                txt.push('^');
                txt.push_str(&dc.footnote_refs.join(","));
            }
            cols.push(txt);
        }
        out.push_str(&cols.join("\t"));
        out.push('\n');
    }

    if let Some(cap) = &grid.caption {
        out.push_str(&format!("Note. {cap}\n"));
    }
    for (k, v) in &grid.footnotes {
        out.push_str(&format!("{k}. {v}\n"));
    }
    out
}

/// Renders a [`RenderedPivotGrid`] as a GitHub-Flavored Markdown table.
pub fn render_grid_markdown(grid: &RenderedPivotGrid) -> String {
    let mut md = String::new();
    md.push_str(&format!("### {}\n\n", grid.title));

    let stub_cols = grid.row_header_col_count.max(1);
    let data_cols = grid.data_col_count.max(1);

    // Flatten multi-level headers into a single Markdown header row (`Outer / Inner`)
    let mut leaf_headers = vec![String::new(); data_cols];
    for h_row in &grid.col_header_rows {
        let mut cursor = 0usize;
        for hc in h_row {
            let span = hc.col_span.max(1);
            for slot in leaf_headers.iter_mut().skip(cursor).take(span) {
                if !slot.is_empty() {
                    slot.push_str(" / ");
                }
                slot.push_str(&hc.label);
            }
            cursor += span;
        }
    }

    let mut header_cells: Vec<String> = grid
        .row_dim_titles
        .iter()
        .map(|s| escape_md_cell(s))
        .collect();
    header_cells.extend(leaf_headers.iter().map(|s| escape_md_cell(s)));
    md.push_str(&format!("| {} |\n", header_cells.join(" | ")));

    let mut sep_cells = vec!["---".to_string(); stub_cols];
    for c in 0..data_cols {
        let is_left = grid
            .body_rows
            .first()
            .and_then(|r| r.data_cells.get(c))
            .is_some_and(|dc| matches!(dc.align, CellAlign::Left));
        sep_cells.push(if is_left { "---" } else { "---:" }.into());
    }
    md.push_str(&format!("| {} |\n", sep_cells.join(" | ")));

    for row in &grid.body_rows {
        let mut cells: Vec<String> = row
            .row_headers
            .iter()
            .map(|rh| {
                if rh.is_vmerge_continuation {
                    String::new()
                } else {
                    escape_md_cell(&rh.label)
                }
            })
            .collect();
        for dc in &row.data_cells {
            let mut txt = escape_md_cell(&dc.formatted_text);
            if !dc.footnote_refs.is_empty() {
                txt.push_str(&format!("<sup>{}</sup>", dc.footnote_refs.join(",")));
            }
            cells.push(txt);
        }
        md.push_str(&format!("| {} |\n", cells.join(" | ")));
    }
    md.push('\n');

    if let Some(cap) = &grid.caption {
        md.push_str(&format!("*Note.* {cap}\n\n"));
    }
    for (k, v) in &grid.footnotes {
        md.push_str(&format!("^{k} {v}\n"));
    }
    if !grid.footnotes.is_empty() {
        md.push('\n');
    }
    md
}

fn escape_md_cell(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ")
}

/// Exports `doc` to GitHub-Flavored Markdown (`.md`).
pub fn export_document_markdown(
    doc: &OutputDocument,
    options: &ExportOptions,
) -> OutputResult<String> {
    let title = options.document_title.as_deref().unwrap_or(&doc.title);
    let entries = collect_export_entries(doc, options);
    let mut md = format!("# {title}\n\n");

    for entry in entries {
        match entry {
            ExportEntry::SectionHeading { title: sec_t, .. } => {
                md.push_str(&format!("## {sec_t}\n\n"));
            }
            ExportEntry::Item(item) => match item {
                OutputItem::Title(t) => md.push_str(&format!("### {t}\n\n")),
                OutputItem::Notes(pairs) => {
                    md.push_str("| Property | Value |\n| --- | --- |\n");
                    for (k, v) in pairs {
                        md.push_str(&format!(
                            "| {} | {} |\n",
                            escape_md_cell(k),
                            escape_md_cell(v)
                        ));
                    }
                    md.push('\n');
                }
                OutputItem::PivotTable(tbl) => {
                    let zeros = vec![0usize; tbl.layer_dimensions.len()];
                    let style = options.style_override.unwrap_or(tbl.style);
                    let grid = render_pivot_grid_with_style(
                        tbl,
                        &zeros,
                        &PivotRenderOptions::default(),
                        style,
                    )?;
                    md.push_str(&render_grid_markdown(&grid));
                }
                OutputItem::TextBlock(text) => {
                    md.push_str("```text\n");
                    md.push_str(text);
                    if !text.ends_with('\n') {
                        md.push('\n');
                    }
                    md.push_str("```\n\n");
                }
                OutputItem::Chart(ch) => {
                    if let Some(png) = ch
                        .spec_json
                        .get("rendered_png_data_url")
                        .and_then(|v| v.as_str())
                        .filter(|s| s.starts_with("data:image/"))
                    {
                        md.push_str(&format!("![{}]({png})\n\n", ch.title));
                    } else {
                        md.push_str(&format!("> **[Chart]** {}\n\n", ch.title));
                    }
                }
                OutputItem::Warning(msg) => {
                    md.push_str(&format!("> **Warning:** {msg}\n\n"));
                }
            },
            ExportEntry::WorkbookNote(note) => {
                md.push_str(note);
                md.push_str("\n\n");
            }
            ExportEntry::WorkbookSyntax(code) => {
                md.push_str("```spss\n");
                md.push_str(code);
                if !code.ends_with('\n') {
                    md.push('\n');
                }
                md.push_str("```\n\n");
            }
        }
    }
    Ok(md)
}

/// Exports `doc` to Plain Text ASCII (`.txt`).
pub fn export_document_plain_text(
    doc: &OutputDocument,
    options: &ExportOptions,
) -> OutputResult<String> {
    let title = options.document_title.as_deref().unwrap_or(&doc.title);
    let entries = collect_export_entries(doc, options);
    let mut out = format!("=== {title} ===\n\n");

    for entry in entries {
        match entry {
            ExportEntry::SectionHeading { title: sec_t, .. } => {
                out.push_str(&format!("--- {sec_t} ---\n"));
            }
            ExportEntry::Item(item) => match item {
                OutputItem::Title(t) => out.push_str(&format!("{t}\n")),
                OutputItem::Notes(pairs) => {
                    for (k, v) in pairs {
                        out.push_str(&format!("  {k}: {v}\n"));
                    }
                    out.push('\n');
                }
                OutputItem::PivotTable(tbl) => {
                    out.push_str(&tbl.to_plain_text());
                    out.push('\n');
                }
                OutputItem::TextBlock(text) => {
                    out.push_str(text);
                    out.push_str("\n\n");
                }
                OutputItem::Chart(ch) => {
                    out.push_str(&format!("[Chart: {}]\n\n", ch.title));
                }
                OutputItem::Warning(msg) => {
                    out.push_str(&format!("WARNING: {msg}\n\n"));
                }
            },
            ExportEntry::WorkbookNote(note) => {
                out.push_str(note);
                out.push_str("\n\n");
            }
            ExportEntry::WorkbookSyntax(code) => {
                out.push_str(code);
                out.push_str("\n\n");
            }
        }
    }
    Ok(out)
}

/// Exports `doc` to pretty-printed JSON (`.json`).
pub fn export_document_json(
    doc: &OutputDocument,
    _options: &ExportOptions,
) -> OutputResult<String> {
    Ok(serde_json::to_string_pretty(doc)?)
}
