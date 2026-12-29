//! Rich HTML exporter with full inline CSS (APA Style / SPSS Classic / Compact / Academic)
//! designed both for standalone `.html` files and direct rich clipboard paste into MS Word & Google Docs.

use stat_core::prelude::{OutputItem, PivotTable, TableStylePreset};

use crate::document::OutputDocument;
use crate::error::OutputResult;
use crate::export::{collect_export_entries, ExportEntry, ExportOptions};
use crate::pivot_engine::{
    render_pivot_grid_with_style, CellAlign, PivotRenderOptions, RenderedPivotGrid,
};

/// Escapes HTML special characters to guarantee XSS-safe output.
pub fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Renders a single [`PivotTable`] slice as self-contained inline-styled HTML
/// ready for MS Word / Google Docs `text/html` clipboard paste.
pub fn render_single_pivot_html(
    table: &PivotTable,
    active_layers: &[usize],
    style_override: Option<TableStylePreset>,
) -> OutputResult<String> {
    let style = style_override.unwrap_or(table.style);
    let grid =
        render_pivot_grid_with_style(table, active_layers, &PivotRenderOptions::default(), style)?;
    Ok(render_grid_html(&grid))
}

/// Renders a [`RenderedPivotGrid`] with full inline CSS matching its `TableStylePreset`.
pub fn render_grid_html(grid: &RenderedPivotGrid) -> String {
    let is_apa = matches!(
        grid.style,
        TableStylePreset::ApaStyle | TableStylePreset::Academic
    );
    let is_compact = matches!(grid.style, TableStylePreset::Compact);
    let font_family = if is_apa {
        "'Times New Roman', Times, Georgia, serif"
    } else {
        "'Segoe UI', Arial, sans-serif"
    };
    let font_size = if is_compact { "9pt" } else { "10pt" };
    let cell_pad = if is_compact { "2px 6px" } else { "4px 8px" };

    let mut html = String::new();
    html.push_str(&format!(
        "<div style=\"margin:14px 0;font-family:{font_family};font-size:{font_size};color:#000000;\">"
    ));

    // Table title (italic/bold APA style)
    if is_apa {
        html.push_str(&format!(
            "<div style=\"font-style:italic;font-weight:bold;margin-bottom:4px;font-size:10.5pt;\">{}</div>",
            escape_html(&grid.title)
        ));
    } else {
        html.push_str(&format!(
            "<div style=\"font-weight:bold;margin-bottom:4px;font-size:10.5pt;color:#0F4C81;\">{}</div>",
            escape_html(&grid.title)
        ));
    }

    // Active Layer banner if 3D+
    if !grid.layer_selectors.is_empty() {
        let parts: Vec<String> = grid
            .layer_selectors
            .iter()
            .map(|ls| {
                let val = ls
                    .options
                    .get(ls.active_index)
                    .map(String::as_str)
                    .unwrap_or("");
                format!("{}: {}", ls.dimension_name, val)
            })
            .collect();
        html.push_str(&format!(
            "<div style=\"font-size:9pt;color:#334155;margin-bottom:4px;\">Layer — {}</div>",
            escape_html(&parts.join(" | "))
        ));
    }

    let table_border = if is_apa {
        "border-collapse:collapse;border-top:1.5pt solid #000000;border-bottom:1.5pt solid #000000;width:auto;min-width:340px;"
    } else {
        "border-collapse:collapse;border:1px solid #94A3B8;width:auto;min-width:340px;"
    };
    html.push_str(&format!(
        "<table style=\"{table_border}font-family:{font_family};font-size:{font_size};\">"
    ));

    // Multi-level THEAD
    html.push_str("<thead>");
    let header_depth = grid.col_header_rows.len().max(1);
    for (h_idx, h_row) in grid.col_header_rows.iter().enumerate() {
        let is_last_header = h_idx + 1 == header_depth;
        let hdr_bottom = if is_last_header {
            if is_apa {
                "border-bottom:1pt solid #000000;"
            } else {
                "border-bottom:1.5px solid #64748B;"
            }
        } else if is_apa {
            "border-bottom:0.5pt solid #000000;"
        } else {
            "border-bottom:1px solid #CBD5E1;"
        };
        let hdr_bg = if is_apa {
            ""
        } else {
            "background-color:#F1F5F9;"
        };
        let hdr_sides = if is_apa {
            "border-left:none;border-right:none;"
        } else {
            "border-left:1px solid #CBD5E1;border-right:1px solid #CBD5E1;"
        };

        html.push_str("<tr>");
        if h_idx == 0 {
            for title in &grid.row_dim_titles {
                let row_span_attr = if header_depth > 1 {
                    format!(" rowspan=\"{header_depth}\"")
                } else {
                    String::new()
                };
                let stub_bottom = if is_apa {
                    "border-bottom:1pt solid #000000;"
                } else {
                    "border-bottom:1.5px solid #64748B;"
                };
                html.push_str(&format!(
                    "<th{row_span_attr} style=\"padding:{cell_pad};text-align:left;font-weight:bold;{hdr_bg}{stub_bottom}{hdr_sides}vertical-align:bottom;\">{}</th>",
                    escape_html(title)
                ));
            }
        }
        for cell in h_row {
            let cs_attr = if cell.col_span > 1 {
                format!(" colspan=\"{}\"", cell.col_span)
            } else {
                String::new()
            };
            let align = if cell.col_span > 1 { "center" } else { "right" };
            html.push_str(&format!(
                "<th{cs_attr} style=\"padding:{cell_pad};text-align:{align};font-weight:bold;{hdr_bg}{hdr_bottom}{hdr_sides}\">{}</th>",
                escape_html(&cell.label)
            ));
        }
        html.push_str("</tr>");
    }
    html.push_str("</thead>");

    // TBODY
    html.push_str("<tbody>");
    for (r_idx, body_row) in grid.body_rows.iter().enumerate() {
        let stripe = if !is_apa && r_idx % 2 == 1 {
            "background-color:#F8FAFC;"
        } else {
            ""
        };
        let cell_border = if is_apa {
            "border:none;"
        } else {
            "border:1px solid #E2E8F0;"
        };

        html.push_str(&format!("<tr style=\"{stripe}\">"));
        for rh in &body_row.row_headers {
            if rh.is_vmerge_continuation {
                continue;
            }
            let rs_attr = if rh.row_span > 1 {
                format!(" rowspan=\"{}\"", rh.row_span)
            } else {
                String::new()
            };
            html.push_str(&format!(
                "<th{rs_attr} style=\"padding:{cell_pad};text-align:left;font-weight:normal;{cell_border}vertical-align:top;\">{}</th>",
                escape_html(&rh.label)
            ));
        }
        for dc in &body_row.data_cells {
            let align = match dc.align {
                CellAlign::Left => "left",
                CellAlign::Right => "right",
                CellAlign::Center => "center",
            };
            let mut text_html = escape_html(&dc.formatted_text);
            if !dc.footnote_refs.is_empty() {
                text_html.push_str(&format!(
                    "<sup style=\"font-size:7.5pt;\">{}</sup>",
                    escape_html(&dc.footnote_refs.join(","))
                ));
            }
            html.push_str(&format!(
                "<td style=\"padding:{cell_pad};text-align:{align};{cell_border}\">{text_html}</td>"
            ));
        }
        html.push_str("</tr>");
    }
    html.push_str("</tbody></table>");

    // Caption & Footnotes (APA *Note.*)
    if let Some(cap) = &grid.caption {
        html.push_str(&format!(
            "<div style=\"margin-top:4px;font-size:9pt;\"><em>Note.</em> {}</div>",
            escape_html(cap)
        ));
    }
    for (k, v) in &grid.footnotes {
        html.push_str(&format!(
            "<div style=\"margin-top:2px;font-size:9pt;\"><sup>{}</sup> {}</div>",
            escape_html(k),
            escape_html(v)
        ));
    }

    html.push_str("</div>");
    html
}

/// Exports an entire [`OutputDocument`] to a standalone rich HTML file.
pub fn export_document_html(doc: &OutputDocument, options: &ExportOptions) -> OutputResult<String> {
    let title = options.document_title.as_deref().unwrap_or(&doc.title);
    let entries = collect_export_entries(doc, options);

    let mut html = String::new();
    html.push_str("<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\">");
    html.push_str(&format!("<title>{}</title>", escape_html(title)));
    html.push_str(
        "<style>body{font-family:'Segoe UI',system-ui,sans-serif;max-width:960px;margin:28px auto;padding:0 18px;color:#0f172a;line-height:1.45;font-size:13px}\
        h1{color:#0f4c81;border-bottom:2px solid #0f4c81;padding-bottom:6px;margin-bottom:14px}\
        h2{color:#1e293b;margin-top:24px;border-bottom:1px solid #cbd5e1;padding-bottom:3px}\
        pre{background:#f8fafc;border:1px solid #cbd5e1;padding:10px;border-radius:3px;font-family:Consolas,monospace;font-size:12px;overflow-x:auto}\
        .warn{border:1px solid #f59e0b;background:#fffbeb;color:#92400e;padding:8px 12px;border-radius:3px;margin:8px 0}\
        .note-box{border-left:3px solid #0f4c81;background:#f8fafc;padding:8px 12px;margin:10px 0}</style></head><body>",
    );
    html.push_str(&format!("<h1>{}</h1>", escape_html(title)));

    for entry in entries {
        match entry {
            ExportEntry::SectionHeading { title: sec_t, .. } => {
                html.push_str(&format!("<h2>{}</h2>", escape_html(sec_t)));
            }
            ExportEntry::Item(item) => match item {
                OutputItem::Title(t) => {
                    html.push_str(&format!("<h3>{}</h3>", escape_html(t)));
                }
                OutputItem::Notes(pairs) => {
                    html.push_str(
                        "<table style=\"border-collapse:collapse;border:1px solid #cbd5e1;margin:8px 0;font-size:9.5pt;\"><tbody>",
                    );
                    for (k, v) in pairs {
                        html.push_str(&format!(
                            "<tr><th style=\"border:1px solid #cbd5e1;padding:3px 8px;background:#f1f5f9;text-align:left;\">{}</th>\
                            <td style=\"border:1px solid #cbd5e1;padding:3px 8px;\">{}</td></tr>",
                            escape_html(k),
                            escape_html(v)
                        ));
                    }
                    html.push_str("</tbody></table>");
                }
                OutputItem::PivotTable(tbl) => {
                    let zeros = vec![0usize; tbl.layer_dimensions.len()];
                    html.push_str(&render_single_pivot_html(
                        tbl,
                        &zeros,
                        options.style_override,
                    )?);
                }
                OutputItem::TextBlock(text) => {
                    html.push_str(&format!("<pre>{}</pre>", escape_html(text)));
                }
                OutputItem::Chart(ch) => {
                    let subtitle_html = ch
                        .subtitle
                        .as_deref()
                        .map(|s| format!(" — {}", escape_html(s)))
                        .unwrap_or_default();
                    let png_url = ch
                        .spec_json
                        .get("rendered_png_data_url")
                        .and_then(|v| v.as_str())
                        .filter(|s| s.starts_with("data:image/"));
                    let svg_raw = ch
                        .spec_json
                        .get("rendered_svg")
                        .and_then(|v| v.as_str())
                        .filter(|s| s.trim_start().starts_with("<svg"));
                    if let Some(png) = png_url {
                        html.push_str(&format!(
                            "<figure style=\"margin:12px 0;\"><figcaption style=\"font-weight:bold;margin-bottom:4px;\">{}{}</figcaption><img src=\"{}\" alt=\"{}\" style=\"max-width:100%;height:auto;border:1px solid #cbd5e1;\" /></figure>",
                            escape_html(&ch.title),
                            subtitle_html,
                            escape_html(png),
                            escape_html(&ch.title),
                        ));
                    } else if let Some(svg) = svg_raw {
                        html.push_str(&format!(
                            "<figure style=\"margin:12px 0;\"><figcaption style=\"font-weight:bold;margin-bottom:4px;\">{}{}</figcaption><div style=\"border:1px solid #cbd5e1;padding:6px;\">{svg}</div></figure>",
                            escape_html(&ch.title),
                            subtitle_html,
                        ));
                    } else {
                        html.push_str(&format!(
                            "<div class=\"note-box\"><strong>[Chart: {}]</strong>{}</div>",
                            escape_html(&ch.title),
                            subtitle_html,
                        ));
                    }
                }
                OutputItem::Warning(msg) => {
                    html.push_str(&format!(
                        "<div class=\"warn\"><strong>Warning:</strong> {}</div>",
                        escape_html(msg)
                    ));
                }
            },
            ExportEntry::WorkbookNote(md) => {
                html.push_str("<div class=\"note-box\">");
                for line in md.lines() {
                    let trimmed = line.trim();
                    if let Some(h) = trimmed.strip_prefix("# ") {
                        html.push_str(&format!("<h3>{}</h3>", escape_html(h)));
                    } else if let Some(h) = trimmed.strip_prefix("## ") {
                        html.push_str(&format!("<h4>{}</h4>", escape_html(h)));
                    } else if !trimmed.is_empty() {
                        html.push_str(&format!(
                            "<p style=\"margin:4px 0;\">{}</p>",
                            escape_html(trimmed)
                        ));
                    }
                }
                html.push_str("</div>");
            }
            ExportEntry::WorkbookSyntax(code) => {
                html.push_str(&format!("<pre>{}</pre>", escape_html(code)));
            }
        }
    }

    html.push_str("</body></html>");
    Ok(html)
}
