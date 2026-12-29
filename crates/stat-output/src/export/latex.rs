//! Publication-ready LaTeX (`.tex`) exporter using `booktabs`, `multirow`, and `threeparttable`.

use stat_core::prelude::{OutputItem, PivotTable, TableStylePreset};

use crate::document::OutputDocument;
use crate::error::OutputResult;
use crate::export::{collect_export_entries, ExportEntry, ExportOptions};
use crate::pivot_engine::{
    render_pivot_grid_with_style, CellAlign, PivotRenderOptions, RenderedPivotGrid,
};

/// Escapes all LaTeX reserved characters (`\`, `%`, `$`, `&`, `#`, `_`, `{`, `}`, `~`, `^`).
pub fn escape_latex(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\textbackslash{}"),
            '%' => out.push_str("\\%"),
            '$' => out.push_str("\\$"),
            '&' => out.push_str("\\&"),
            '#' => out.push_str("\\#"),
            '_' => out.push_str("\\_"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            '~' => out.push_str("\\textasciitilde{}"),
            '^' => out.push_str("\\textasciicircum{}"),
            '<' => out.push_str("\\textless{}"),
            '>' => out.push_str("\\textgreater{}"),
            '×' => out.push_str("$\\times$"),
            '²' => out.push_str("$^2$"),
            _ => out.push(ch),
        }
    }
    out
}

/// Renders a single [`PivotTable`] slice as a publication-ready LaTeX `table` + `threeparttable` snippet.
pub fn render_single_pivot_latex(
    table: &PivotTable,
    active_layers: &[usize],
    style_override: Option<TableStylePreset>,
) -> OutputResult<String> {
    let style = style_override.unwrap_or(table.style);
    let grid =
        render_pivot_grid_with_style(table, active_layers, &PivotRenderOptions::default(), style)?;
    Ok(render_grid_latex(&grid))
}

/// Renders a [`RenderedPivotGrid`] into a LaTeX `threeparttable` using `booktabs` and `multirow`.
pub fn render_grid_latex(grid: &RenderedPivotGrid) -> String {
    let stub_cols = grid.row_header_col_count.max(1);
    let data_cols = grid.data_col_count.max(1);
    let col_spec = format!("{}{}", "l".repeat(stub_cols), "r".repeat(data_cols));

    let mut tex = String::new();
    tex.push_str("\\begin{table}[htbp]\n");
    tex.push_str("\\centering\n");
    tex.push_str("\\begin{threeparttable}\n");
    tex.push_str(&format!("\\caption{{{}}}\n", escape_latex(&grid.title)));
    tex.push_str(&format!("\\begin{{tabular}}{{{col_spec}}}\n"));
    tex.push_str("\\toprule\n");

    let header_depth = grid.col_header_rows.len().max(1);
    for (h_idx, h_row) in grid.col_header_rows.iter().enumerate() {
        let mut cells = Vec::new();
        for title in &grid.row_dim_titles {
            if h_idx == 0 {
                if header_depth > 1 {
                    cells.push(format!(
                        "\\multirow{{{header_depth}}}{{*}}{{\\textbf{{{}}}}}",
                        escape_latex(title)
                    ));
                } else {
                    cells.push(format!("\\textbf{{{}}}", escape_latex(title)));
                }
            } else {
                cells.push(String::new());
            }
        }
        for hc in h_row {
            let lbl = format!("\\textbf{{{}}}", escape_latex(&hc.label));
            if hc.col_span > 1 {
                cells.push(format!("\\multicolumn{{{}}}{{c}}{{{lbl}}}", hc.col_span));
            } else {
                cells.push(lbl);
            }
        }
        tex.push_str(&format!("{} \\\\\n", cells.join(" & ")));
    }
    tex.push_str("\\midrule\n");

    for row in &grid.body_rows {
        let mut cells = Vec::new();
        for rh in &row.row_headers {
            if rh.is_vmerge_continuation {
                cells.push(String::new());
            } else if rh.row_span > 1 {
                cells.push(format!(
                    "\\multirow{{{}}}{{*}}{{{}}}",
                    rh.row_span,
                    escape_latex(&rh.label)
                ));
            } else {
                cells.push(escape_latex(&rh.label));
            }
        }
        for dc in &row.data_cells {
            let mut txt = escape_latex(&dc.formatted_text);
            if !dc.footnote_refs.is_empty() {
                for r in &dc.footnote_refs {
                    txt.push_str(&format!("\\tnote{{{}}}", escape_latex(r)));
                }
            }
            if matches!(dc.align, CellAlign::Left) {
                cells.push(format!("\\multicolumn{{1}}{{l}}{{{txt}}}"));
            } else {
                cells.push(txt);
            }
        }
        tex.push_str(&format!("{} \\\\\n", cells.join(" & ")));
    }

    tex.push_str("\\bottomrule\n");
    tex.push_str("\\end{tabular}\n");

    if grid.caption.is_some() || !grid.footnotes.is_empty() {
        tex.push_str("\\begin{tablenotes}[flushleft]\n\\small\n");
        if let Some(cap) = &grid.caption {
            tex.push_str(&format!("\\item \\textit{{Note.}} {}\n", escape_latex(cap)));
        }
        for (k, v) in &grid.footnotes {
            tex.push_str(&format!(
                "\\item[{}] {}\n",
                escape_latex(k),
                escape_latex(v)
            ));
        }
        tex.push_str("\\end{tablenotes}\n");
    }

    tex.push_str("\\end{threeparttable}\n");
    tex.push_str("\\end{table}\n");
    tex
}

/// Exports a full standalone `.tex` document compiling cleanly with `pdflatex` / Overleaf.
pub fn export_document_latex(
    doc: &OutputDocument,
    options: &ExportOptions,
) -> OutputResult<String> {
    let title = options.document_title.as_deref().unwrap_or(&doc.title);
    let entries = collect_export_entries(doc, options);

    let mut tex = String::new();
    tex.push_str("\\documentclass[11pt,a4paper]{article}\n");
    tex.push_str("\\usepackage[utf8]{inputenc}\n");
    tex.push_str("\\usepackage[margin=1in]{geometry}\n");
    tex.push_str("\\usepackage{booktabs}\n");
    tex.push_str("\\usepackage{multirow}\n");
    tex.push_str("\\usepackage{threeparttable}\n");
    tex.push_str(&format!("\\title{{{}}}\n", escape_latex(title)));
    tex.push_str("\\date{\\today}\n\n");
    tex.push_str("\\begin{document}\n\\maketitle\n\n");

    for entry in entries {
        match entry {
            ExportEntry::SectionHeading { title: sec_t, .. } => {
                tex.push_str(&format!("\\section*{{{}}}\n\n", escape_latex(sec_t)));
            }
            ExportEntry::Item(item) => match item {
                OutputItem::Title(t) => {
                    tex.push_str(&format!("\\subsection*{{{}}}\n\n", escape_latex(t)));
                }
                OutputItem::Notes(pairs) => {
                    tex.push_str("\\begin{itemize}\n");
                    for (k, v) in pairs {
                        tex.push_str(&format!(
                            "  \\item \\textbf{{{}}}: {}\n",
                            escape_latex(k),
                            escape_latex(v)
                        ));
                    }
                    tex.push_str("\\end{itemize}\n\n");
                }
                OutputItem::PivotTable(tbl) => {
                    let zeros = vec![0usize; tbl.layer_dimensions.len()];
                    tex.push_str(&render_single_pivot_latex(
                        tbl,
                        &zeros,
                        options.style_override,
                    )?);
                    tex.push('\n');
                }
                OutputItem::TextBlock(text) => {
                    tex.push_str("\\begin{verbatim}\n");
                    tex.push_str(text);
                    if !text.ends_with('\n') {
                        tex.push('\n');
                    }
                    tex.push_str("\\end{verbatim}\n\n");
                }
                OutputItem::Chart(ch) => {
                    tex.push_str(&format!(
                        "\\noindent\\textit{{[Chart: {}]}}\n\n",
                        escape_latex(&ch.title)
                    ));
                }
                OutputItem::Warning(msg) => {
                    tex.push_str(&format!(
                        "\\noindent\\textbf{{Warning:}} {}\n\n",
                        escape_latex(msg)
                    ));
                }
            },
            ExportEntry::WorkbookNote(md) => {
                for line in md.lines() {
                    let trimmed = line.trim();
                    if let Some(h) = trimmed.strip_prefix("# ") {
                        tex.push_str(&format!("\\subsection*{{{}}}\n", escape_latex(h)));
                    } else if !trimmed.is_empty() {
                        tex.push_str(&format!("{}\n\n", escape_latex(trimmed)));
                    }
                }
            }
            ExportEntry::WorkbookSyntax(code) => {
                tex.push_str("\\begin{verbatim}\n");
                tex.push_str(code);
                if !code.ends_with('\n') {
                    tex.push('\n');
                }
                tex.push_str("\\end{verbatim}\n\n");
            }
        }
    }

    tex.push_str("\\end{document}\n");
    Ok(tex)
}
