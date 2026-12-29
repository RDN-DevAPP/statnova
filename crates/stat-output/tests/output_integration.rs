//! Comprehensive integration tests for `stat-output` (Stage 7).

use std::fs::File;
use std::io::Read;

use calamine::{open_workbook_auto, Data, Reader};
use stat_core::prelude::{CellValue, OutputItem, PivotTable, ProcedureOutput, TableStylePreset};
use stat_output::{
    apply_pivot_action, build_sample_3d_crosstab, create_sample_output_document, export_document,
    export_document_html, export_document_latex, export_document_pdf_bytes, format_cell_for_style,
    render_pivot_grid, DimensionTray, ExportFormat, ExportOptions, MoveDirection, OmsManager,
    OmsRule, OutputDocument, PivotAction, PivotRenderOptions,
};
use zip::ZipArchive;

#[test]
fn multidimensional_3d_pivot_engine_transpose_move_and_apa_formatting() {
    let mut table = build_sample_3d_crosstab();
    // Initial: Layer=Wilayah[2], Row=Gender[2], Col=Pendidikan[3]
    // Cell [0, 1, 1] (Jawa, Perempuan, S1) == 14 with footnote "a"
    let grid0 = render_pivot_grid(&table, &[0], &PivotRenderOptions::default()).unwrap();
    assert_eq!(grid0.layer_selectors.len(), 1);
    assert_eq!(grid0.body_rows.len(), 2);
    assert_eq!(grid0.data_col_count, 3);
    assert_eq!(grid0.body_rows[1].data_cells[1].formatted_text, "14");
    assert_eq!(
        grid0.body_rows[1].data_cells[1].footnote_refs,
        vec!["a".to_string()]
    );

    // Layer 1 (Luar Jawa): [1, 0, 1] == 7
    let grid1 = render_pivot_grid(&table, &[1], &PivotRenderOptions::default()).unwrap();
    assert_eq!(grid1.body_rows[0].data_cells[1].formatted_text, "7");

    // 1. Transpose Rows <-> Cols -> Row=Pendidikan[3], Col=Gender[2]
    apply_pivot_action(&mut table, PivotAction::TransposeRowsAndColumns).unwrap();
    let grid_t = render_pivot_grid(&table, &[0], &PivotRenderOptions::default()).unwrap();
    assert_eq!(grid_t.row_dim_titles, vec!["Pendidikan"]);
    assert_eq!(grid_t.body_rows.len(), 3);
    assert_eq!(grid_t.data_col_count, 2);
    // Old [0, 1, 1] (Perempuan, S1) is now [0, 1, 1] (S1, Perempuan) == 14
    // Old [0, 0, 2] (Laki-laki, S2/S3) == 5 is now [0, 2, 0] (S2/S3, Laki-laki) == 5
    assert_eq!(grid_t.body_rows[1].data_cells[1].formatted_text, "14");
    assert_eq!(grid_t.body_rows[2].data_cells[0].formatted_text, "5");

    // 2. Move Layer (Wilayah) -> Row[0]: creates nested 2D rows with row_span == 3
    apply_pivot_action(
        &mut table,
        PivotAction::MoveDimension {
            from_tray: DimensionTray::Layer,
            from_index: 0,
            to_tray: DimensionTray::Row,
            to_index: 0,
        },
    )
    .unwrap();
    let grid_nested = render_pivot_grid(&table, &[], &PivotRenderOptions::default()).unwrap();
    assert!(grid_nested.layer_selectors.is_empty());
    assert_eq!(grid_nested.row_header_col_count, 2);
    assert_eq!(grid_nested.body_rows.len(), 6); // 2 Wilayah * 3 Pendidikan
    assert_eq!(grid_nested.body_rows[0].row_headers[0].row_span, 3);
    assert!(grid_nested.body_rows[1].row_headers[0].is_vmerge_continuation);
    assert_eq!(grid_nested.body_rows[3].row_headers[0].label, "Luar Jawa");
    assert_eq!(grid_nested.body_rows[3].row_headers[0].row_span, 3);

    // 3. Move Col (Gender) -> Layer[0]: now 1 Layer selector (Gender) and 1 default Value column
    apply_pivot_action(
        &mut table,
        PivotAction::MoveDimension {
            from_tray: DimensionTray::Column,
            from_index: 0,
            to_tray: DimensionTray::Layer,
            to_index: 0,
        },
    )
    .unwrap();
    let grid_layer_g = render_pivot_grid(&table, &[1], &PivotRenderOptions::default()).unwrap();
    assert_eq!(grid_layer_g.layer_selectors.len(), 1);
    assert_eq!(grid_layer_g.layer_selectors[0].dimension_name, "Gender");
    // Layer=Perempuan(1), Row=(Jawa=0, S1=1) -> row index 1 -> value 14
    assert_eq!(grid_layer_g.body_rows[1].data_cells[0].formatted_text, "14");

    // 4. Cell edit, decimals, footnotes, and APA vs Classic p-value formatting
    let coords = grid_layer_g.body_rows[1].data_cells[0].coords.clone();
    apply_pivot_action(
        &mut table,
        PivotAction::SetCellValue {
            coords,
            value: CellValue::Number {
                value: 14.5678,
                decimals: 4,
            },
        },
    )
    .unwrap();
    apply_pivot_action(
        &mut table,
        PivotAction::SetColumnDecimals {
            col_leaf_index: 0,
            decimals: 2,
        },
    )
    .unwrap();
    let after_dec = render_pivot_grid(&table, &[1], &PivotRenderOptions::default()).unwrap();
    assert_eq!(after_dec.body_rows[1].data_cells[0].formatted_text, "14.57");

    apply_pivot_action(
        &mut table,
        PivotAction::UpsertFootnote {
            key: "b".into(),
            text: "Added note".into(),
        },
    )
    .unwrap();
    assert_eq!(
        table.footnotes.get("b").map(String::as_str),
        Some("Added note")
    );
    apply_pivot_action(&mut table, PivotAction::RemoveFootnote { key: "a".into() }).unwrap();
    assert!(!table.footnotes.contains_key("a"));

    // APA vs Classic p-value formatting
    assert_eq!(
        format_cell_for_style(&CellValue::PValue(0.0002), TableStylePreset::ApaStyle),
        "< .001"
    );
    assert_eq!(
        format_cell_for_style(&CellValue::PValue(0.042), TableStylePreset::ApaStyle),
        ".042"
    );
    assert_eq!(
        format_cell_for_style(&CellValue::PValue(0.042), TableStylePreset::SpssClassic),
        "0.042"
    );
}

#[test]
fn output_document_tree_ops_and_snvo_roundtrip() {
    let tmp = tempfile::tempdir().unwrap();
    let snvo_path = tmp.path().join("research.snvo");

    let mut doc = create_sample_output_document();
    assert!(doc.pivot_table_count() >= 4);
    let first_id = doc.nodes[0].id;
    let second_id = doc.nodes[1].id;

    doc.rename_node(first_id, "Executive Summary".into())
        .unwrap();
    doc.set_visibility(second_id, false).unwrap();
    assert!(doc.move_node(first_id, MoveDirection::Down));
    assert_eq!(doc.nodes[1].id, first_id);

    doc.save_snvo(&snvo_path).unwrap();
    let loaded = OutputDocument::load_snvo(&snvo_path).unwrap();
    assert_eq!(loaded.title, doc.title);
    assert_eq!(loaded.nodes.len(), doc.nodes.len());
    assert_eq!(loaded.nodes[1].label, "Executive Summary");
    assert!(!loaded.nodes[0].visible);
    assert_eq!(loaded.pivot_table_count(), doc.pivot_table_count());

    // Delete works cleanly
    let mut loaded_mut = loaded;
    let removed = loaded_mut.delete_nodes(&[first_id]);
    assert_eq!(removed, 1);
    assert!(loaded_mut.find_node(first_id).is_none());
}

#[test]
fn all_six_exporters_html_docx_xlsx_pdf_latex_markdown_json() {
    let tmp = tempfile::tempdir().unwrap();
    let mut doc = create_sample_output_document();
    // Inject XSS & LaTeX special characters to verify safe escaping
    doc.add_workbook_note(
        "Special chars: <script>alert('xss')</script> & 100% $50 #1 _test_".into(),
        None,
    );

    let opts = ExportOptions::default();

    // 1. HTML
    let html_path = tmp.path().join("out.html");
    let html_sum = export_document(&doc, &html_path, ExportFormat::Html, &opts).unwrap();
    assert!(html_sum.bytes_written > 500);
    let html = export_document_html(&doc, &opts).unwrap();
    assert!(html.contains("border-top:1.5pt solid #000000"));
    assert!(html.contains("border-bottom:1.5pt solid #000000"));
    assert!(html.contains("<sup"));
    assert!(!html.contains("<script>alert"));
    assert!(html.contains("&lt;script&gt;alert"));

    // 2. DOCX (verify valid OpenXML zip archive & XML contents)
    let docx_path = tmp.path().join("out.docx");
    let docx_sum = export_document(&doc, &docx_path, ExportFormat::Docx, &opts).unwrap();
    assert!(docx_sum.bytes_written > 500);
    let mut zip = ZipArchive::new(File::open(&docx_path).unwrap()).unwrap();
    assert!(zip.by_name("[Content_Types].xml").is_ok());
    assert!(zip.by_name("word/styles.xml").is_ok());
    let mut doc_xml = String::new();
    zip.by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut doc_xml)
        .unwrap();
    assert!(doc_xml.contains("<w:tblBorders>"));
    assert!(doc_xml.contains("Descriptive Statistics"));
    assert!(doc_xml.contains("74.86"));
    assert!(doc_xml.contains("&lt;script&gt;"));

    // 3. Excel (.xlsx) — verify readable by calamine with real numeric cells
    let xlsx_path = tmp.path().join("out.xlsx");
    export_document(&doc, &xlsx_path, ExportFormat::Xlsx, &opts).unwrap();
    let mut wb = open_workbook_auto(&xlsx_path).unwrap();
    let range = wb.worksheet_range("Output").unwrap();
    let mut found_numeric_mean = false;
    for row in range.rows() {
        for cell in row {
            if let Data::Float(v) = cell {
                if (*v - 74.86).abs() < 1e-6 {
                    found_numeric_mean = true;
                }
            }
        }
    }
    assert!(
        found_numeric_mean,
        "expected Excel float cell 74.86 in exported .xlsx"
    );

    // Also test one_sheet_per_table mode
    let xlsx_multi = tmp.path().join("out_multi.xlsx");
    let multi_opts = ExportOptions {
        one_sheet_per_table: true,
        ..ExportOptions::default()
    };
    export_document(&doc, &xlsx_multi, ExportFormat::Xlsx, &multi_opts).unwrap();
    let wb_multi = open_workbook_auto(&xlsx_multi).unwrap();
    assert!(wb_multi.sheet_names().len() >= 4);

    // 4. PDF 1.4 — verify header, xref, %%EOF, and multi-page break on >60 rows
    let pdf_path = tmp.path().join("out.pdf");
    export_document(&doc, &pdf_path, ExportFormat::Pdf, &opts).unwrap();
    let pdf_bytes = std::fs::read(&pdf_path).unwrap();
    assert!(pdf_bytes.starts_with(b"%PDF-1.4\n"));
    let pdf_str = String::from_utf8_lossy(&pdf_bytes);
    assert!(pdf_str.contains("\nxref\n"));
    assert!(pdf_str.ends_with("%%EOF\n"));

    // Build a 75-row table to confirm multi-page pagination works
    let mut long_doc = OutputDocument::new("Long Multi-Page Table");
    let row_labels: Vec<String> = (1..=75).map(|i| format!("Case_{i:03}")).collect();
    let matrix: Vec<Vec<CellValue>> = (1..=75)
        .map(|i| {
            vec![
                CellValue::Integer(i),
                CellValue::Number {
                    value: i as f64 * 1.25,
                    decimals: 2,
                },
            ]
        })
        .collect();
    let long_tbl = PivotTable::new_simple_2d(
        "75-Row Stress Table",
        "Case",
        row_labels,
        "Metric",
        vec!["Index".into(), "Value".into()],
        matrix,
    )
    .unwrap();
    let mut p_out = ProcedureOutput::new("test.long", "Long Table");
    p_out.push_item(OutputItem::PivotTable(long_tbl));
    long_doc.append_procedure_output(p_out);
    let long_pdf = export_document_pdf_bytes(&long_doc, &ExportOptions::default()).unwrap();
    let long_pdf_str = String::from_utf8_lossy(&long_pdf);
    assert!(
        long_pdf_str.contains("Page 2 of"),
        "expected >60-row PDF table to span multiple pages"
    );

    // 5. LaTeX (.tex)
    let tex_path = tmp.path().join("out.tex");
    export_document(&doc, &tex_path, ExportFormat::Latex, &opts).unwrap();
    let tex = export_document_latex(&doc, &opts).unwrap();
    assert!(tex.contains("\\toprule"));
    assert!(tex.contains("\\midrule"));
    assert!(tex.contains("\\bottomrule"));
    assert!(tex.contains("\\begin{threeparttable}"));
    assert!(tex.contains("\\&"));
    assert!(tex.contains("\\%"));
    assert!(tex.contains("\\$50"));
    assert!(tex.contains("\\#1"));
    assert!(tex.contains("\\_test\\_"));

    // 6. Markdown, Plain Text & JSON
    let md_path = tmp.path().join("out.md");
    let txt_path = tmp.path().join("out.txt");
    let json_path = tmp.path().join("out.json");
    assert!(
        export_document(&doc, &md_path, ExportFormat::Markdown, &opts)
            .unwrap()
            .bytes_written
            > 100
    );
    assert!(
        export_document(&doc, &txt_path, ExportFormat::Text, &opts)
            .unwrap()
            .bytes_written
            > 100
    );
    assert!(
        export_document(&doc, &json_path, ExportFormat::Json, &opts)
            .unwrap()
            .bytes_written
            > 100
    );
    let json_val: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
    assert_eq!(json_val["title"], doc.title);
}

#[test]
fn oms_manager_filters_captures_suppresses_and_flushes_html_and_docx() {
    let tmp = tempfile::tempdir().unwrap();
    let html_out = tmp.path().join("oms_desc.html");
    let docx_out = tmp.path().join("oms_desc.docx");

    let mut oms = OmsManager::new();
    let mut r_html = OmsRule::new("Capture Descriptives HTML", ExportFormat::Html, &html_out);
    r_html.command_filter = vec!["DESCRIPTIVES".into()];
    r_html.subtype_filter = vec!["PivotTable".into()];
    r_html.exclude_from_viewer = true;

    let mut r_docx = OmsRule::new("Capture Descriptives DOCX", ExportFormat::Docx, &docx_out);
    r_docx.command_filter = vec!["DESCRIPTIVES".into()];
    r_docx.subtype_filter = vec!["TABLES".into()];

    oms.upsert_rule(r_html);
    oms.upsert_rule(r_docx);

    // Build a DESCRIPTIVES output (matches) and a REGRESSION output (should NOT match)
    let mut desc = ProcedureOutput::new("base.descriptives", "Descriptives");
    desc.push_item(OutputItem::PivotTable(build_sample_3d_crosstab()));
    let c1 = oms.capture(&desc);
    assert_eq!(c1.matched_rule_ids.len(), 2);
    assert!(c1.suppress_from_viewer);

    let mut reg = ProcedureOutput::new("glm.linear_regression", "Linear Regression");
    reg.push_item(OutputItem::Title("Ignored by filter".into()));
    let c2 = oms.capture(&reg);
    assert!(c2.matched_rule_ids.is_empty());
    assert!(!c2.suppress_from_viewer);

    let reports = oms.flush_all().unwrap();
    assert_eq!(reports.len(), 2);
    assert_eq!(reports[0].outputs_flushed, 1);
    assert!(html_out.exists());
    assert!(docx_out.exists());
    assert!(std::fs::read_to_string(&html_out)
        .unwrap()
        .contains("Crosstabulation"));
    let mut z = ZipArchive::new(File::open(&docx_out).unwrap()).unwrap();
    assert!(z.by_name("word/document.xml").is_ok());
}
