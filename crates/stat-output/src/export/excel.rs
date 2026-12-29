//! Pure-Rust Microsoft Excel (`.xlsx`) exporter via `rust_xlsxwriter`.
//!
//! Writes numeric cells as real Excel numbers with matching decimal number formats,
//! supports multi-level merged headers, APA borders, footnotes, and both single-sheet
//! (`"Output"`) and `one_sheet_per_table` layouts.

use std::collections::HashSet;
use std::path::Path;

use rust_xlsxwriter::{Format, FormatAlign, FormatBorder, Workbook, Worksheet};
use stat_core::prelude::{CellValue, OutputItem, TableStylePreset};

use crate::document::OutputDocument;
use crate::error::{OutputError, OutputResult};
use crate::export::{collect_export_entries, ExportEntry, ExportOptions};
use crate::pivot_engine::{render_pivot_grid_with_style, PivotRenderOptions, RenderedPivotGrid};

fn map_xlsx_err(err: rust_xlsxwriter::XlsxError) -> OutputError {
    OutputError::ExportError {
        format: "xlsx".into(),
        detail: err.to_string(),
    }
}

/// Exports `doc` to a Microsoft Excel `.xlsx` workbook at `path`.
pub fn export_document_xlsx(
    doc: &OutputDocument,
    path: &Path,
    options: &ExportOptions,
) -> OutputResult<()> {
    let entries = collect_export_entries(doc, options);
    let mut wb = Workbook::new();

    if options.one_sheet_per_table {
        let mut used_names = HashSet::new();
        let mut table_idx = 0usize;
        for entry in &entries {
            if let ExportEntry::Item(OutputItem::PivotTable(tbl)) = entry {
                table_idx += 1;
                let sheet_name = unique_sheet_name(&tbl.title, table_idx, &mut used_names);
                let ws = wb.add_worksheet();
                ws.set_name(&sheet_name).map_err(map_xlsx_err)?;
                let zeros = vec![0usize; tbl.layer_dimensions.len()];
                let style = options.style_override.unwrap_or(tbl.style);
                let grid = render_pivot_grid_with_style(
                    tbl,
                    &zeros,
                    &PivotRenderOptions::default(),
                    style,
                )?;
                let _ = write_pivot_grid_to_sheet(ws, 0, &grid)?;
                ws.autofit();
            }
        }
        if table_idx == 0 {
            let ws = wb.add_worksheet();
            ws.set_name("Output").map_err(map_xlsx_err)?;
            let doc_title = options.document_title.as_deref().unwrap_or(&doc.title);
            ws.write_string(0, 0, doc_title).map_err(map_xlsx_err)?;
        }
    } else {
        let ws = wb.add_worksheet();
        ws.set_name("Output").map_err(map_xlsx_err)?;
        let mut row: u32 = 0;

        let title_fmt = Format::new().set_bold().set_font_size(14);
        let h2_fmt = Format::new().set_bold().set_font_size(11);
        let italic_fmt = Format::new().set_italic();
        let doc_title = options.document_title.as_deref().unwrap_or(&doc.title);
        ws.write_string_with_format(row, 0, doc_title, &title_fmt)
            .map_err(map_xlsx_err)?;
        row += 2;

        for entry in &entries {
            match entry {
                ExportEntry::SectionHeading { title, .. } => {
                    ws.write_string_with_format(row, 0, *title, &h2_fmt)
                        .map_err(map_xlsx_err)?;
                    row += 1;
                }
                ExportEntry::Item(item) => match item {
                    OutputItem::Title(t) => {
                        ws.write_string_with_format(row, 0, t, &h2_fmt)
                            .map_err(map_xlsx_err)?;
                        row += 1;
                    }
                    OutputItem::Notes(pairs) => {
                        for (k, v) in pairs {
                            ws.write_string_with_format(row, 0, k, &Format::new().set_bold())
                                .map_err(map_xlsx_err)?;
                            ws.write_string(row, 1, v).map_err(map_xlsx_err)?;
                            row += 1;
                        }
                        row += 1;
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
                        row = write_pivot_grid_to_sheet(ws, row, &grid)?;
                        row += 2;
                    }
                    OutputItem::TextBlock(text) => {
                        for line in text.lines() {
                            ws.write_string(row, 0, line).map_err(map_xlsx_err)?;
                            row += 1;
                        }
                        row += 1;
                    }
                    OutputItem::Chart(ch) => {
                        ws.write_string_with_format(
                            row,
                            0,
                            format!("[Chart: {}]", ch.title),
                            &italic_fmt,
                        )
                        .map_err(map_xlsx_err)?;
                        row += 2;
                    }
                    OutputItem::Warning(msg) => {
                        ws.write_string_with_format(
                            row,
                            0,
                            format!("Warning: {msg}"),
                            &Format::new().set_bold(),
                        )
                        .map_err(map_xlsx_err)?;
                        row += 2;
                    }
                },
                ExportEntry::WorkbookNote(md) => {
                    for line in md.lines() {
                        if !line.trim().is_empty() {
                            ws.write_string(row, 0, line.trim()).map_err(map_xlsx_err)?;
                            row += 1;
                        }
                    }
                    row += 1;
                }
                ExportEntry::WorkbookSyntax(code) => {
                    for line in code.lines() {
                        ws.write_string(row, 0, line).map_err(map_xlsx_err)?;
                        row += 1;
                    }
                    row += 1;
                }
            }
        }
        ws.autofit();
    }

    wb.save(path).map_err(map_xlsx_err)?;
    Ok(())
}

fn write_pivot_grid_to_sheet(
    ws: &mut Worksheet,
    start_row: u32,
    grid: &RenderedPivotGrid,
) -> OutputResult<u32> {
    let is_apa = matches!(
        grid.style,
        TableStylePreset::ApaStyle | TableStylePreset::Academic
    );
    let mut row = start_row;

    let title_fmt = Format::new().set_bold().set_italic();
    ws.write_string_with_format(row, 0, &grid.title, &title_fmt)
        .map_err(map_xlsx_err)?;
    row += 1;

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
        ws.write_string(row, 0, format!("Layer: {}", info.join(" | ")))
            .map_err(map_xlsx_err)?;
        row += 1;
    }

    let hdr_depth = grid.col_header_rows.len().max(1) as u32;
    let stub_cols = grid.row_header_col_count as u16;

    // Header rows
    for (h_idx, h_row) in grid.col_header_rows.iter().enumerate() {
        let is_first = h_idx == 0;
        let is_last = h_idx + 1 == grid.col_header_rows.len();
        let mut h_fmt = Format::new().set_bold().set_align(FormatAlign::Right);
        if is_first {
            h_fmt = h_fmt.set_border_top(FormatBorder::Medium);
        }
        if is_last {
            h_fmt = h_fmt.set_border_bottom(FormatBorder::Thin);
        }
        if !is_apa {
            h_fmt = h_fmt
                .set_border_left(FormatBorder::Thin)
                .set_border_right(FormatBorder::Thin);
        }

        if is_first {
            let mut stub_hdr_fmt = Format::new().set_bold().set_align(FormatAlign::Left);
            stub_hdr_fmt = stub_hdr_fmt
                .set_border_top(FormatBorder::Medium)
                .set_border_bottom(FormatBorder::Thin);
            for (c_i, title) in grid.row_dim_titles.iter().enumerate() {
                let col_u16 = c_i as u16;
                if hdr_depth > 1 {
                    ws.merge_range(
                        row,
                        col_u16,
                        row + hdr_depth - 1,
                        col_u16,
                        title,
                        &stub_hdr_fmt,
                    )
                    .map_err(map_xlsx_err)?;
                } else {
                    ws.write_string_with_format(row, col_u16, title, &stub_hdr_fmt)
                        .map_err(map_xlsx_err)?;
                }
            }
        }

        let mut col_cursor = stub_cols;
        for hc in h_row {
            let span = hc.col_span.max(1) as u16;
            if span > 1 {
                let centered = h_fmt.clone().set_align(FormatAlign::Center);
                ws.merge_range(
                    row,
                    col_cursor,
                    row,
                    col_cursor + span - 1,
                    &hc.label,
                    &centered,
                )
                .map_err(map_xlsx_err)?;
            } else {
                ws.write_string_with_format(row, col_cursor, &hc.label, &h_fmt)
                    .map_err(map_xlsx_err)?;
            }
            col_cursor += span;
        }
        row += 1;
    }

    // Body rows
    let total_body = grid.body_rows.len();
    for (r_idx, body_row) in grid.body_rows.iter().enumerate() {
        let is_last_row = r_idx + 1 == total_body;

        for (s_idx, rh) in body_row.row_headers.iter().enumerate() {
            if rh.is_vmerge_continuation {
                continue;
            }
            let mut stub_fmt = Format::new().set_align(FormatAlign::Left);
            if is_last_row || (r_idx + rh.row_span == total_body) {
                stub_fmt = stub_fmt.set_border_bottom(FormatBorder::Medium);
            }
            let col_u16 = s_idx as u16;
            if rh.row_span > 1 {
                ws.merge_range(
                    row,
                    col_u16,
                    row + (rh.row_span as u32) - 1,
                    col_u16,
                    &rh.label,
                    &stub_fmt,
                )
                .map_err(map_xlsx_err)?;
            } else {
                ws.write_string_with_format(row, col_u16, &rh.label, &stub_fmt)
                    .map_err(map_xlsx_err)?;
            }
        }

        for (d_idx, dc) in body_row.data_cells.iter().enumerate() {
            let col_u16 = stub_cols + d_idx as u16;
            let mut base_fmt = Format::new();
            if is_last_row {
                base_fmt = base_fmt.set_border_bottom(FormatBorder::Medium);
            }
            if !is_apa {
                base_fmt = base_fmt
                    .set_border_left(FormatBorder::Thin)
                    .set_border_right(FormatBorder::Thin);
            }

            match &dc.raw_value {
                CellValue::Number { value, decimals } if value.is_finite() => {
                    let nf = number_format_string(*decimals);
                    let fmt = base_fmt.set_num_format(nf).set_align(FormatAlign::Right);
                    ws.write_number_with_format(row, col_u16, *value, &fmt)
                        .map_err(map_xlsx_err)?;
                }
                CellValue::Integer(i) => {
                    let fmt = base_fmt.set_num_format("0").set_align(FormatAlign::Right);
                    ws.write_number_with_format(row, col_u16, *i as f64, &fmt)
                        .map_err(map_xlsx_err)?;
                }
                CellValue::Percent { value, decimals } if value.is_finite() => {
                    let nf = format!("{}%", number_format_string(*decimals));
                    let fmt = base_fmt.set_num_format(nf).set_align(FormatAlign::Right);
                    // Excel percent format multiplies by 100, so write value / 100.0
                    ws.write_number_with_format(row, col_u16, *value / 100.0, &fmt)
                        .map_err(map_xlsx_err)?;
                }
                CellValue::PValue(p) if p.is_finite() => {
                    let fmt = base_fmt
                        .set_num_format("0.000")
                        .set_align(FormatAlign::Right);
                    ws.write_number_with_format(row, col_u16, *p, &fmt)
                        .map_err(map_xlsx_err)?;
                }
                _ => {
                    let fmt = base_fmt.set_align(FormatAlign::Left);
                    ws.write_string_with_format(row, col_u16, &dc.formatted_text, &fmt)
                        .map_err(map_xlsx_err)?;
                }
            }
        }
        row += 1;
    }

    // Caption & Footnotes
    if let Some(cap) = &grid.caption {
        ws.write_string_with_format(row, 0, format!("Note. {cap}"), &Format::new().set_italic())
            .map_err(map_xlsx_err)?;
        row += 1;
    }
    for (k, v) in &grid.footnotes {
        ws.write_string(row, 0, format!("{k}. {v}"))
            .map_err(map_xlsx_err)?;
        row += 1;
    }

    Ok(row)
}

fn number_format_string(decimals: u8) -> String {
    if decimals == 0 {
        "0".into()
    } else {
        format!("0.{}", "0".repeat(usize::from(decimals)))
    }
}

fn unique_sheet_name(raw: &str, idx: usize, used: &mut HashSet<String>) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if matches!(c, '\\' | '/' | '?' | '*' | '[' | ']' | ':') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim();
    let base = if trimmed.is_empty() {
        format!("Table_{idx}")
    } else {
        trimmed.chars().take(26).collect()
    };
    let mut cand = base.clone();
    let mut n = 2usize;
    while used.contains(&cand.to_ascii_uppercase()) {
        cand = format!("{base}_{n}");
        n += 1;
    }
    used.insert(cand.to_ascii_uppercase());
    cand
}
