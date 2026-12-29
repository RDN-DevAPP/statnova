//! Pure-Rust Microsoft Word (`.docx`) OOXML exporter built directly over `zip::ZipWriter`.
//!
//! Generates valid OpenXML packages with APA Style / SPSS Classic `<w:tblBorders>`,
//! multi-level `<w:gridSpan>` and `<w:vMerge>`, right-aligned numeric cells,
//! superscript footnotes, and italic *Note.* paragraphs.

use std::io::{Cursor, Write};

use stat_core::prelude::{OutputItem, TableStylePreset};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::document::OutputDocument;
use crate::error::OutputResult;
use crate::export::{collect_export_entries, ExportEntry, ExportOptions};
use crate::pivot_engine::{
    render_pivot_grid_with_style, CellAlign, PivotRenderOptions, RenderedPivotGrid,
};

fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

/// Builds a complete `.docx` file in memory and returns its raw bytes.
pub fn export_document_docx_bytes(
    doc: &OutputDocument,
    options: &ExportOptions,
) -> OutputResult<Vec<u8>> {
    let mut cursor = Cursor::new(Vec::new());
    let mut zip = ZipWriter::new(&mut cursor);
    let file_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    zip.start_file("[Content_Types].xml", file_opts)?;
    zip.write_all(CONTENT_TYPES_XML.as_bytes())?;

    zip.start_file("_rels/.rels", file_opts)?;
    zip.write_all(ROOT_RELS_XML.as_bytes())?;

    zip.start_file("word/_rels/document.xml.rels", file_opts)?;
    zip.write_all(DOC_RELS_XML.as_bytes())?;

    zip.start_file("word/styles.xml", file_opts)?;
    zip.write_all(STYLES_XML.as_bytes())?;

    let document_xml = build_document_xml(doc, options)?;
    zip.start_file("word/document.xml", file_opts)?;
    zip.write_all(document_xml.as_bytes())?;

    zip.finish()?;
    Ok(cursor.into_inner())
}

fn build_document_xml(doc: &OutputDocument, options: &ExportOptions) -> OutputResult<String> {
    let title = options.document_title.as_deref().unwrap_or(&doc.title);
    let entries = collect_export_entries(doc, options);

    let mut body = String::new();
    body.push_str(&w_paragraph(title, Some("Heading1"), false, false, "left"));

    for entry in entries {
        match entry {
            ExportEntry::SectionHeading { title: sec_t, .. } => {
                body.push_str(&w_paragraph(sec_t, Some("Heading2"), false, false, "left"));
            }
            ExportEntry::Item(item) => match item {
                OutputItem::Title(t) => {
                    body.push_str(&w_paragraph(t, Some("Heading2"), false, false, "left"));
                }
                OutputItem::Notes(pairs) => {
                    body.push_str(&render_notes_table_ooxml(pairs));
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
                    body.push_str(&render_pivot_grid_ooxml(&grid));
                }
                OutputItem::TextBlock(text) => {
                    for line in text.lines() {
                        body.push_str(&w_code_paragraph(line));
                    }
                }
                OutputItem::Chart(ch) => {
                    let text = match &ch.subtitle {
                        Some(sub) => format!("[Chart: {} — {sub}]", ch.title),
                        None => format!("[Chart: {}]", ch.title),
                    };
                    body.push_str(&w_paragraph(&text, None, false, true, "left"));
                }
                OutputItem::Warning(msg) => {
                    body.push_str(&w_paragraph(
                        &format!("Warning: {msg}"),
                        None,
                        true,
                        false,
                        "left",
                    ));
                }
            },
            ExportEntry::WorkbookNote(md) => {
                for line in md.lines() {
                    let trimmed = line.trim();
                    if let Some(h) = trimmed.strip_prefix("# ") {
                        body.push_str(&w_paragraph(h, Some("Heading2"), false, false, "left"));
                    } else if let Some(h) = trimmed.strip_prefix("## ") {
                        body.push_str(&w_paragraph(h, None, true, false, "left"));
                    } else if !trimmed.is_empty() {
                        body.push_str(&w_paragraph(trimmed, None, false, false, "left"));
                    }
                }
            }
            ExportEntry::WorkbookSyntax(code) => {
                for line in code.lines() {
                    body.push_str(&w_code_paragraph(line));
                }
            }
        }
    }

    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    {body}
    <w:sectPr>
      <w:pgSz w:w="11906" w:h="16838"/>
      <w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>
    </w:sectPr>
  </w:body>
</w:document>"#
    ))
}

fn w_paragraph(text: &str, style: Option<&str>, bold: bool, italic: bool, jc: &str) -> String {
    let mut ppr = String::new();
    if let Some(s) = style {
        ppr.push_str(&format!("<w:pStyle w:val=\"{s}\"/>"));
    }
    if jc != "left" {
        ppr.push_str(&format!("<w:jc w:val=\"{jc}\"/>"));
    }
    let ppr_xml = if ppr.is_empty() {
        String::new()
    } else {
        format!("<w:pPr>{ppr}</w:pPr>")
    };

    let mut rpr = String::new();
    if bold {
        rpr.push_str("<w:b/>");
    }
    if italic {
        rpr.push_str("<w:i/>");
    }
    let rpr_xml = if rpr.is_empty() {
        String::new()
    } else {
        format!("<w:rPr>{rpr}</w:rPr>")
    };

    format!(
        "<w:p>{ppr_xml}<w:r>{rpr_xml}<w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>",
        escape_xml(text)
    )
}

fn w_code_paragraph(line: &str) -> String {
    format!(
        "<w:p><w:pPr><w:pStyle w:val=\"Code\"/></w:pPr><w:r><w:rPr><w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\"/><w:sz w:val=\"18\"/></w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>",
        escape_xml(line)
    )
}

fn render_notes_table_ooxml(pairs: &[(String, String)]) -> String {
    let mut xml = String::new();
    xml.push_str(
        "<w:tbl><w:tblPr><w:tblBorders>\
        <w:top w:val=\"single\" w:sz=\"4\" w:color=\"CBD5E1\"/>\
        <w:bottom w:val=\"single\" w:sz=\"4\" w:color=\"CBD5E1\"/>\
        <w:left w:val=\"single\" w:sz=\"4\" w:color=\"CBD5E1\"/>\
        <w:right w:val=\"single\" w:sz=\"4\" w:color=\"CBD5E1\"/>\
        <w:insideH w:val=\"single\" w:sz=\"4\" w:color=\"E2E8F0\"/>\
        <w:insideV w:val=\"single\" w:sz=\"4\" w:color=\"E2E8F0\"/>\
        </w:tblBorders></w:tblPr>",
    );
    for (k, v) in pairs {
        xml.push_str(&format!(
            "<w:tr><w:tc>{}</w:tc><w:tc>{}</w:tc></w:tr>",
            w_paragraph(k, None, true, false, "left"),
            w_paragraph(v, None, false, false, "left")
        ));
    }
    xml.push_str("</w:tbl>");
    xml
}

fn render_pivot_grid_ooxml(grid: &RenderedPivotGrid) -> String {
    let is_apa = matches!(
        grid.style,
        TableStylePreset::ApaStyle | TableStylePreset::Academic
    );
    let mut xml = String::new();

    // Title paragraph
    xml.push_str(&w_paragraph(&grid.title, None, true, is_apa, "left"));

    // Layer note if present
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
        xml.push_str(&w_paragraph(
            &format!("Layer: {}", info.join(" | ")),
            None,
            false,
            true,
            "left",
        ));
    }

    // Table borders
    let tbl_borders = if is_apa {
        "<w:tblBorders>\
            <w:top w:val=\"single\" w:sz=\"12\" w:space=\"0\" w:color=\"000000\"/>\
            <w:bottom w:val=\"single\" w:sz=\"12\" w:space=\"0\" w:color=\"000000\"/>\
            <w:left w:val=\"none\"/>\
            <w:right w:val=\"none\"/>\
            <w:insideH w:val=\"none\"/>\
            <w:insideV w:val=\"none\"/>\
         </w:tblBorders>"
    } else {
        "<w:tblBorders>\
            <w:top w:val=\"single\" w:sz=\"6\" w:space=\"0\" w:color=\"64748B\"/>\
            <w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"0\" w:color=\"64748B\"/>\
            <w:left w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"CBD5E1\"/>\
            <w:right w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"CBD5E1\"/>\
            <w:insideH w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"E2E8F0\"/>\
            <w:insideV w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"E2E8F0\"/>\
         </w:tblBorders>"
    };

    xml.push_str(&format!(
        "<w:tbl><w:tblPr><w:tblW w:w=\"9000\" w:type=\"dxa\"/>{tbl_borders}</w:tblPr>"
    ));

    // Header rows
    let header_depth = grid.col_header_rows.len().max(1);
    for (h_idx, h_row) in grid.col_header_rows.iter().enumerate() {
        let is_last_header = h_idx + 1 == header_depth;
        let hdr_bottom = if is_last_header {
            "<w:tcBorders><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"0\" w:color=\"000000\"/></w:tcBorders>"
        } else {
            "<w:tcBorders><w:bottom w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"64748B\"/></w:tcBorders>"
        };
        let shade = if is_apa {
            ""
        } else {
            "<w:shd w:val=\"clear\" w:fill=\"F1F5F9\"/>"
        };

        xml.push_str("<w:tr><w:trPr><w:tblHeader/></w:trPr>");
        for title in &grid.row_dim_titles {
            let vmerge = if header_depth > 1 {
                if h_idx == 0 {
                    "<w:vMerge w:val=\"restart\"/>"
                } else {
                    "<w:vMerge/>"
                }
            } else {
                ""
            };
            let cell_text = if h_idx == 0 { title.as_str() } else { "" };
            xml.push_str(&format!(
                "<w:tc><w:tcPr>{vmerge}{shade}{hdr_bottom}</w:tcPr>{}</w:tc>",
                w_paragraph(cell_text, None, true, false, "left")
            ));
        }

        for hc in h_row {
            let span_xml = if hc.col_span > 1 {
                format!("<w:gridSpan w:val=\"{}\"/>", hc.col_span)
            } else {
                String::new()
            };
            let jc = if hc.col_span > 1 { "center" } else { "right" };
            xml.push_str(&format!(
                "<w:tc><w:tcPr>{span_xml}{shade}{hdr_bottom}</w:tcPr>{}</w:tc>",
                w_paragraph(&hc.label, None, true, false, jc)
            ));
        }
        xml.push_str("</w:tr>");
    }

    // Body rows
    for row in &grid.body_rows {
        xml.push_str("<w:tr>");
        for rh in &row.row_headers {
            let vmerge = if rh.is_vmerge_continuation {
                "<w:vMerge/>"
            } else if rh.row_span > 1 {
                "<w:vMerge w:val=\"restart\"/>"
            } else {
                ""
            };
            let text = if rh.is_vmerge_continuation {
                ""
            } else {
                rh.label.as_str()
            };
            xml.push_str(&format!(
                "<w:tc><w:tcPr>{vmerge}</w:tcPr>{}</w:tc>",
                w_paragraph(text, None, false, false, "left")
            ));
        }

        for dc in &row.data_cells {
            let jc = match dc.align {
                CellAlign::Left => "left",
                CellAlign::Right => "right",
                CellAlign::Center => "center",
            };
            let mut runs = format!(
                "<w:r><w:t xml:space=\"preserve\">{}</w:t></w:r>",
                escape_xml(&dc.formatted_text)
            );
            if !dc.footnote_refs.is_empty() {
                runs.push_str(&format!(
                    "<w:r><w:rPr><w:vertAlign w:val=\"superscript\"/><w:sz w:val=\"16\"/></w:rPr><w:t>{}</w:t></w:r>",
                    escape_xml(&dc.footnote_refs.join(","))
                ));
            }
            xml.push_str(&format!(
                "<w:tc><w:p><w:pPr><w:jc w:val=\"{jc}\"/></w:pPr>{runs}</w:p></w:tc>"
            ));
        }
        xml.push_str("</w:tr>");
    }
    xml.push_str("</w:tbl>");

    // Caption (*Note.*) & footnotes
    if let Some(cap) = &grid.caption {
        xml.push_str(&format!(
            "<w:p><w:r><w:rPr><w:i/><w:sz w:val=\"18\"/></w:rPr><w:t xml:space=\"preserve\">Note. </w:t></w:r>\
            <w:r><w:rPr><w:sz w:val=\"18\"/></w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>",
            escape_xml(cap)
        ));
    }
    for (k, v) in &grid.footnotes {
        xml.push_str(&format!(
            "<w:p><w:r><w:rPr><w:vertAlign w:val=\"superscript\"/><w:sz w:val=\"16\"/></w:rPr><w:t>{}</w:t></w:r>\
            <w:r><w:rPr><w:sz w:val=\"18\"/></w:rPr><w:t xml:space=\"preserve\"> {}</w:t></w:r></w:p>",
            escape_xml(k),
            escape_xml(v)
        ));
    }

    // Spacer paragraph
    xml.push_str("<w:p/>");
    xml
}

const CONTENT_TYPES_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
  <Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
</Types>"#;

const ROOT_RELS_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#;

const DOC_RELS_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#;

const STYLES_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:docDefaults>
    <w:rPrDefault>
      <w:rPr>
        <w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman"/>
        <w:sz w:val="20"/>
      </w:rPr>
    </w:rPrDefault>
  </w:docDefaults>
  <w:style w:type="paragraph" w:styleId="Heading1">
    <w:name w:val="heading 1"/>
    <w:pPr><w:spacing w:before="200" w:after="120"/></w:pPr>
    <w:rPr><w:b/><w:color w:val="0F4C81"/><w:sz w:val="28"/></w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Heading2">
    <w:name w:val="heading 2"/>
    <w:pPr><w:spacing w:before="160" w:after="80"/></w:pPr>
    <w:rPr><w:b/><w:color w:val="1E293B"/><w:sz w:val="24"/></w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Code">
    <w:name w:val="Code"/>
    <w:pPr><w:spacing w:before="20" w:after="20"/></w:pPr>
    <w:rPr><w:rFonts w:ascii="Consolas" w:hAnsi="Consolas"/><w:sz w:val="18"/></w:rPr>
  </w:style>
</w:styles>"#;
