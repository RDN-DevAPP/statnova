//! Pure-Rust PDF 1.4 vector table & document writer.
//!
//! Uses standard built-in Type1 PDF fonts (`Helvetica`, `Helvetica-Bold`,
//! `Helvetica-Oblique`, `Courier`) with zero external font files or C bindings,
//! A4 pagination with automatic page breaks, repeated table headers across page
//! boundaries, APA horizontal rules, right-aligned numbers, and `Page X of Y` footers.

use std::fmt::Write as _;

use stat_core::prelude::OutputItem;

use crate::document::OutputDocument;
use crate::error::OutputResult;
use crate::export::{collect_export_entries, ExportEntry, ExportOptions};
use crate::pivot_engine::{
    render_pivot_grid_with_style, CellAlign, PivotRenderOptions, RenderedPivotGrid,
};

const PAGE_W: f64 = 595.28;
const PAGE_H: f64 = 841.89;
const MARGIN: f64 = 54.0;
const USABLE_W: f64 = PAGE_W - 2.0 * MARGIN;
const TOP_Y: f64 = PAGE_H - MARGIN;
const BOTTOM_Y: f64 = MARGIN + 18.0;

struct PdfCanvas {
    pages: Vec<String>,
    current: String,
    y: f64,
}

impl PdfCanvas {
    fn new() -> Self {
        Self {
            pages: Vec::new(),
            current: String::new(),
            y: TOP_Y,
        }
    }

    fn new_page(&mut self) {
        let finished = std::mem::take(&mut self.current);
        self.pages.push(finished);
        self.y = TOP_Y;
    }

    fn ensure_space(&mut self, needed_pt: f64) {
        if self.y - needed_pt < BOTTOM_Y {
            self.new_page();
        }
    }

    fn draw_text(&mut self, x: f64, y: f64, font: &str, size: f64, text: &str) {
        let escaped = pdf_escape_string(text);
        let _ = writeln!(
            self.current,
            "BT /{font} {size:.2} Tf 1 0 0 1 {x:.2} {y:.2} Tm ({escaped}) Tj ET"
        );
    }

    fn draw_line(&mut self, x1: f64, y1: f64, x2: f64, y2: f64, width: f64) {
        let _ = writeln!(
            self.current,
            "{width:.2} w 0 0 0 RG {x1:.2} {y1:.2} m {x2:.2} {y2:.2} l S"
        );
    }

    fn write_wrapped_paragraph(&mut self, text: &str, font: &str, size: f64, leading: f64) {
        let max_chars = ((USABLE_W / (size * 0.52)) as usize).max(20);
        for raw_line in text.lines() {
            let trimmed = raw_line.trim_end();
            if trimmed.is_empty() {
                self.y -= leading * 0.5;
                continue;
            }
            for chunk in wrap_text(trimmed, max_chars) {
                self.ensure_space(leading);
                self.draw_text(MARGIN, self.y, font, size, &chunk);
                self.y -= leading;
            }
        }
    }

    fn write_pivot_table(&mut self, grid: &RenderedPivotGrid) {
        // Reserve space for title + at least header + 2 body rows
        self.ensure_space(64.0);

        // Table title (APA italic bold -> F3/F2)
        self.draw_text(MARGIN, self.y, "F2", 10.5, &truncate_pdf(&grid.title, 88));
        self.y -= 14.0;

        if !grid.layer_selectors.is_empty() {
            let parts: Vec<String> = grid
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
            self.draw_text(
                MARGIN,
                self.y,
                "F3",
                9.0,
                &truncate_pdf(&format!("Layer: {}", parts.join(" | ")), 95),
            );
            self.y -= 12.0;
        }

        let stub_count = grid.row_header_col_count.max(1);
        let data_count = grid.data_col_count.max(1);
        let total_cols = stub_count + data_count;

        // Allocate column widths: stub columns get slightly wider share, data columns share remainder evenly.
        let stub_share = if data_count <= 3 { 0.42 } else { 0.34 };
        let stub_col_w = (USABLE_W * stub_share) / (stub_count as f64);
        let data_col_w = (USABLE_W * (1.0 - stub_share)) / (data_count as f64);
        let mut col_x = Vec::with_capacity(total_cols + 1);
        let mut cx = MARGIN;
        for c in 0..total_cols {
            col_x.push(cx);
            cx += if c < stub_count {
                stub_col_w
            } else {
                data_col_w
            };
        }
        col_x.push(MARGIN + USABLE_W);

        let font_size = if total_cols > 8 { 7.5 } else { 8.5 };
        let row_h = 13.5;

        let draw_header = |canvas: &mut PdfCanvas| {
            // Top APA thick rule
            canvas.draw_line(
                MARGIN,
                canvas.y + 4.0,
                MARGIN + USABLE_W,
                canvas.y + 4.0,
                1.4,
            );
            canvas.y -= 9.5;

            for (h_idx, h_row) in grid.col_header_rows.iter().enumerate() {
                if h_idx == 0 {
                    for (s_i, st) in grid.row_dim_titles.iter().enumerate() {
                        let max_ch = ((stub_col_w / (font_size * 0.55)) as usize).max(4);
                        canvas.draw_text(
                            col_x[s_i] + 2.0,
                            canvas.y,
                            "F2",
                            font_size,
                            &truncate_pdf(st, max_ch),
                        );
                    }
                }
                let mut data_c = 0usize;
                for hc in h_row {
                    let span = hc.col_span.max(1);
                    let x_left = col_x.get(stub_count + data_c).copied().unwrap_or(MARGIN);
                    let x_right = col_x
                        .get((stub_count + data_c + span).min(total_cols))
                        .copied()
                        .unwrap_or(MARGIN + USABLE_W);
                    let cell_w = (x_right - x_left).max(12.0);
                    let max_ch = ((cell_w / (font_size * 0.55)) as usize).max(3);
                    let txt = truncate_pdf(&hc.label, max_ch);
                    let est_w = estimate_text_width(&txt, font_size);
                    let tx = if span > 1 {
                        x_left + ((cell_w - est_w) * 0.5).max(1.0)
                    } else {
                        (x_right - est_w - 2.0).max(x_left + 1.0)
                    };
                    canvas.draw_text(tx, canvas.y, "F2", font_size, &txt);
                    data_c += span;
                }
                canvas.y -= row_h;
            }
            // Header bottom APA rule
            canvas.draw_line(
                MARGIN,
                canvas.y + 8.0,
                MARGIN + USABLE_W,
                canvas.y + 8.0,
                0.75,
            );
            canvas.y -= 4.0;
        };

        draw_header(self);

        for body_row in &grid.body_rows {
            if self.y - row_h < BOTTOM_Y {
                // Close rule on current page, open next page, repeat column header!
                self.draw_line(MARGIN, self.y + 6.0, MARGIN + USABLE_W, self.y + 6.0, 0.5);
                self.new_page();
                self.draw_text(
                    MARGIN,
                    self.y,
                    "F3",
                    8.5,
                    &truncate_pdf(&format!("{} (continued)", grid.title), 88),
                );
                self.y -= 12.0;
                draw_header(self);
            }

            // Stub row headers
            for (s_i, rh) in body_row.row_headers.iter().enumerate() {
                if rh.is_vmerge_continuation {
                    continue;
                }
                let max_ch = ((stub_col_w / (font_size * 0.54)) as usize).max(4);
                let txt = truncate_pdf(&rh.label, max_ch);
                self.draw_text(col_x[s_i] + 2.0, self.y, "F1", font_size, &txt);
            }

            // Data cells
            for (d_i, dc) in body_row.data_cells.iter().enumerate() {
                let col_idx = stub_count + d_i;
                if col_idx >= total_cols {
                    break;
                }
                let x_left = col_x[col_idx];
                let x_right = col_x[col_idx + 1];
                let cell_w = (x_right - x_left).max(10.0);
                let mut text = dc.formatted_text.clone();
                if !dc.footnote_refs.is_empty() {
                    text.push('^');
                    text.push_str(&dc.footnote_refs.join(","));
                }
                let max_ch = ((cell_w / (font_size * 0.54)) as usize).max(3);
                let txt = truncate_pdf(&text, max_ch);
                let est_w = estimate_text_width(&txt, font_size);
                let tx = match dc.align {
                    CellAlign::Left => x_left + 2.0,
                    CellAlign::Center => x_left + ((cell_w - est_w) * 0.5).max(1.0),
                    CellAlign::Right => (x_right - est_w - 2.0).max(x_left + 1.0),
                };
                self.draw_text(tx, self.y, "F1", font_size, &txt);
            }
            self.y -= row_h;
        }

        // Bottom APA thick rule
        self.draw_line(MARGIN, self.y + 8.0, MARGIN + USABLE_W, self.y + 8.0, 1.4);
        self.y -= 4.0;

        // Caption & Footnotes
        if let Some(cap) = &grid.caption {
            self.write_wrapped_paragraph(&format!("Note. {cap}"), "F3", 8.0, 10.5);
        }
        for (k, v) in &grid.footnotes {
            self.write_wrapped_paragraph(&format!("{k}. {v}"), "F1", 8.0, 10.5);
        }
        self.y -= 10.0;
    }

    fn finish_pdf_bytes(mut self) -> Vec<u8> {
        if !self.current.is_empty() || self.pages.is_empty() {
            let last = std::mem::take(&mut self.current);
            self.pages.push(last);
        }

        let total_pages = self.pages.len();
        for (idx, page_stream) in self.pages.iter_mut().enumerate() {
            let footer = format!("StatNova Output   |   Page {} of {}", idx + 1, total_pages);
            let escaped = pdf_escape_string(&footer);
            let _ = writeln!(
                page_stream,
                "BT /F1 8.00 Tf 1 0 0 1 {MARGIN:.2} 32.00 Tm ({escaped}) Tj ET"
            );
        }

        assemble_pdf_1_4(&self.pages)
    }
}

/// Renders an [`OutputDocument`] into a complete valid PDF 1.4 byte vector.
pub fn export_document_pdf_bytes(
    doc: &OutputDocument,
    options: &ExportOptions,
) -> OutputResult<Vec<u8>> {
    let title = options.document_title.as_deref().unwrap_or(&doc.title);
    let entries = collect_export_entries(doc, options);

    let mut canvas = PdfCanvas::new();

    // Document Title Banner
    canvas.draw_text(MARGIN, canvas.y, "F2", 15.0, &truncate_pdf(title, 70));
    canvas.y -= 8.0;
    canvas.draw_line(MARGIN, canvas.y, MARGIN + USABLE_W, canvas.y, 1.2);
    canvas.y -= 16.0;

    for entry in entries {
        match entry {
            ExportEntry::SectionHeading { title: sec_t, .. } => {
                canvas.ensure_space(24.0);
                canvas.draw_text(MARGIN, canvas.y, "F2", 12.0, &truncate_pdf(sec_t, 78));
                canvas.y -= 16.0;
            }
            ExportEntry::Item(item) => match item {
                OutputItem::Title(t) => {
                    canvas.ensure_space(20.0);
                    canvas.draw_text(MARGIN, canvas.y, "F2", 11.0, &truncate_pdf(t, 82));
                    canvas.y -= 15.0;
                }
                OutputItem::Notes(pairs) => {
                    for (k, v) in pairs {
                        canvas.write_wrapped_paragraph(&format!("{k}: {v}"), "F1", 8.5, 11.5);
                    }
                    canvas.y -= 6.0;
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
                    canvas.write_pivot_table(&grid);
                }
                OutputItem::TextBlock(text) => {
                    canvas.write_wrapped_paragraph(text, "F4", 8.0, 10.5);
                    canvas.y -= 6.0;
                }
                OutputItem::Chart(ch) => {
                    canvas.write_wrapped_paragraph(
                        &format!("[Chart: {}]", ch.title),
                        "F3",
                        9.0,
                        12.0,
                    );
                    canvas.y -= 6.0;
                }
                OutputItem::Warning(msg) => {
                    canvas.write_wrapped_paragraph(&format!("WARNING: {msg}"), "F2", 9.0, 12.0);
                    canvas.y -= 6.0;
                }
            },
            ExportEntry::WorkbookNote(md) => {
                for line in md.lines() {
                    let clean = line.trim().trim_start_matches('#').trim();
                    if !clean.is_empty() {
                        let font = if line.trim_start().starts_with('#') {
                            "F2"
                        } else {
                            "F1"
                        };
                        canvas.write_wrapped_paragraph(clean, font, 9.5, 12.5);
                    }
                }
                canvas.y -= 6.0;
            }
            ExportEntry::WorkbookSyntax(code) => {
                canvas.write_wrapped_paragraph(code, "F4", 8.0, 10.5);
                canvas.y -= 6.0;
            }
        }
    }

    Ok(canvas.finish_pdf_bytes())
}

fn assemble_pdf_1_4(page_streams: &[String]) -> Vec<u8> {
    // Object ID layout:
    // 1 = Catalog
    // 2 = Pages
    // 3 = Font F1 (Helvetica)
    // 4 = Font F2 (Helvetica-Bold)
    // 5 = Font F3 (Helvetica-Oblique)
    // 6 = Font F4 (Courier)
    // For each page i in 0..N:
    //   page_obj_id    = 7 + 2*i
    //   content_obj_id = 8 + 2*i
    let n = page_streams.len();
    let total_objects = 6 + 2 * n;

    let mut buf: Vec<u8> = Vec::new();
    buf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    let mut offsets: Vec<usize> = vec![0; total_objects + 1];

    let write_obj = |buf: &mut Vec<u8>, offsets: &mut [usize], id: usize, body: &str| {
        offsets[id] = buf.len();
        let header = format!("{id} 0 obj\n{body}\nendobj\n");
        buf.extend_from_slice(header.as_bytes());
    };

    write_obj(
        &mut buf,
        &mut offsets,
        1,
        "<< /Type /Catalog /Pages 2 0 R >>",
    );

    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 7 + 2 * i)).collect();
    write_obj(
        &mut buf,
        &mut offsets,
        2,
        &format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.join(" ")),
    );

    write_obj(
        &mut buf,
        &mut offsets,
        3,
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
    );
    write_obj(
        &mut buf,
        &mut offsets,
        4,
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>",
    );
    write_obj(
        &mut buf,
        &mut offsets,
        5,
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Oblique /Encoding /WinAnsiEncoding >>",
    );
    write_obj(
        &mut buf,
        &mut offsets,
        6,
        "<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>",
    );

    let resources = "<< /Font << /F1 3 0 R /F2 4 0 R /F3 5 0 R /F4 6 0 R >> >>";
    for (i, stream) in page_streams.iter().enumerate() {
        let page_id = 7 + 2 * i;
        let content_id = 8 + 2 * i;
        write_obj(
            &mut buf,
            &mut offsets,
            page_id,
            &format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {PAGE_W:.2} {PAGE_H:.2}] /Resources {resources} /Contents {content_id} 0 R >>"
            ),
        );
        let stream_bytes = stream.as_bytes();
        offsets[content_id] = buf.len();
        let prefix = format!(
            "{content_id} 0 obj\n<< /Length {} >>\nstream\n",
            stream_bytes.len()
        );
        buf.extend_from_slice(prefix.as_bytes());
        buf.extend_from_slice(stream_bytes);
        buf.extend_from_slice(b"\nendstream\nendobj\n");
    }

    let xref_offset = buf.len();
    let xref_header = format!("xref\n0 {}\n0000000000 65535 f \n", total_objects + 1);
    buf.extend_from_slice(xref_header.as_bytes());
    for offset in offsets.iter().skip(1) {
        let line = format!("{offset:010} 00000 n \n");
        buf.extend_from_slice(line.as_bytes());
    }

    let trailer = format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
        total_objects + 1
    );
    buf.extend_from_slice(trailer.as_bytes());
    buf
}

fn pdf_escape_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            '×' => out.push('x'),
            '–' | '—' => out.push('-'),
            '²' => out.push_str("^2"),
            '…' => out.push_str("..."),
            '\u{2018}' | '\u{2019}' => out.push('\''),
            '\u{201C}' | '\u{201D}' => out.push('"'),
            c if c.is_ascii() && !c.is_ascii_control() => out.push(c),
            c if (c as u32) >= 0xA0 && (c as u32) <= 0xFF => {
                let code = c as u32;
                let _ = write!(out, "\\{code:03o}");
            }
            _ => out.push('?'),
        }
    }
    out
}

fn estimate_text_width(text: &str, font_size: f64) -> f64 {
    let mut units = 0.0;
    for ch in text.chars() {
        units += match ch {
            'i' | 'l' | '!' | '.' | ',' | ':' | ';' | '|' => 0.28,
            'f' | 'j' | 'r' | 't' | '(' | ')' | ' ' => 0.34,
            'm' | 'w' | 'M' | 'W' => 0.78,
            c if c.is_ascii_uppercase() => 0.64,
            c if c.is_ascii_digit() => 0.56,
            _ => 0.52,
        };
    }
    units * font_size
}

fn truncate_pdf(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else if max_chars <= 3 {
        s.chars().take(max_chars).collect()
    } else {
        let head: String = s.chars().take(max_chars - 2).collect();
        format!("{head}..")
    }
}

fn wrap_text(s: &str, max_chars: usize) -> Vec<String> {
    if s.chars().count() <= max_chars {
        return vec![s.to_string()];
    }
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in s.split_whitespace() {
        if current.is_empty() {
            current.push_str(word);
        } else if current.chars().count() + 1 + word.chars().count() <= max_chars {
            current.push(' ');
            current.push_str(word);
        } else {
            lines.push(std::mem::take(&mut current));
            current.push_str(word);
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}
