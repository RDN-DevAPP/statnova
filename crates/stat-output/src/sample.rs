//! Rich sample [`OutputDocument`] generator showcasing all Stage 7 capabilities:
//! APA Descriptives, 3D Crosstabulation with Layer selector, One-Way ANOVA,
//! Linear Regression Coefficients with `< .001` p-values & footnotes, Workbook
//! Note & Syntax cells, and ChartSpec preview cards.

use indexmap::IndexMap;
use stat_core::prelude::{
    CellValue, ChartSpec, ChartType, OutputItem, PivotCell, PivotDimension, PivotTable,
    ProcedureOutput, TableStylePreset,
};
use uuid::Uuid;

use crate::document::OutputDocument;

/// Builds a rich research [`OutputDocument`] ready for interactive demo & testing.
pub fn create_sample_output_document() -> OutputDocument {
    let mut doc = OutputDocument::new("Sample Research Output — StatNova");
    doc.default_table_style = TableStylePreset::ApaStyle;

    // 1. Workbook Research Note (Introduction / Bab 4 interpretation)
    doc.add_workbook_note(
        "# Ringkasan Hasil Analisis Survei Mahasiswa (N = 50)\n\n\
        Dokumen ini menampilkan contoh output **APA Style 7th Edition** dari StatNova:\n\
        - **Descriptive Statistics** untuk variabel Motivasi, Disiplin, dan Kinerja\n\
        - **3D Crosstabulation** (*Gender × Pendidikan | Layer: Wilayah*) — klik ganda tabel untuk membuka **Interactive Pivot Table Editor**\n\
        - **One-Way ANOVA** & **Regresi Linear** lengkap dengan p-value `< .001` dan footnotes `a, b`."
            .into(),
        None,
    );

    // 2. Descriptive Statistics (APA Style)
    let mut desc_out = ProcedureOutput::new("base.descriptives", "Descriptives");
    desc_out.syntax = Some(
        "DESCRIPTIVES VARIABLES=usia motivasi_x1 disiplin_x2 kinerja_y\n  /STATISTICS=MEAN STDDEV MIN MAX."
            .into(),
    );
    desc_out.execution_time_ms = 4;
    desc_out.push_item(OutputItem::Notes(vec![
        ("Dataset".into(), "Sample_Survey_50".into()),
        ("Missing Handling".into(), "Listwise (Valid N = 48)".into()),
        ("TableLook".into(), "APA Style 7th Edition".into()),
    ]));
    if let Ok(mut desc_tbl) = PivotTable::new_simple_2d(
        "Descriptive Statistics",
        "Variable",
        vec![
            "Usia Responden (tahun)".into(),
            "Motivasi Belajar (X1)".into(),
            "Disiplin Kerja (X2)".into(),
            "Kinerja Akademik (Y)".into(),
        ],
        "Statistic",
        vec![
            "N".into(),
            "Min".into(),
            "Max".into(),
            "M".into(),
            "SD".into(),
        ],
        vec![
            vec![
                CellValue::Integer(48),
                CellValue::Number {
                    value: 18.0,
                    decimals: 0,
                },
                CellValue::Number {
                    value: 26.0,
                    decimals: 0,
                },
                CellValue::Number {
                    value: 21.42,
                    decimals: 2,
                },
                CellValue::Number {
                    value: 2.15,
                    decimals: 2,
                },
            ],
            vec![
                CellValue::Integer(50),
                CellValue::Number {
                    value: 42.0,
                    decimals: 1,
                },
                CellValue::Number {
                    value: 96.0,
                    decimals: 1,
                },
                CellValue::Number {
                    value: 74.86,
                    decimals: 2,
                },
                CellValue::Number {
                    value: 11.34,
                    decimals: 2,
                },
            ],
            vec![
                CellValue::Integer(50),
                CellValue::Number {
                    value: 45.0,
                    decimals: 1,
                },
                CellValue::Number {
                    value: 95.0,
                    decimals: 1,
                },
                CellValue::Number {
                    value: 72.18,
                    decimals: 2,
                },
                CellValue::Number {
                    value: 10.89,
                    decimals: 2,
                },
            ],
            vec![
                CellValue::Integer(50),
                CellValue::Number {
                    value: 50.0,
                    decimals: 1,
                },
                CellValue::Number {
                    value: 98.0,
                    decimals: 1,
                },
                CellValue::Number {
                    value: 78.64,
                    decimals: 2,
                },
                CellValue::Number {
                    value: 9.76,
                    decimals: 2,
                },
            ],
        ],
    ) {
        desc_tbl.style = TableStylePreset::ApaStyle;
        desc_tbl.caption =
            Some("Valid N (listwise) = 48. User-missing code 99 excluded on Usia.".into());
        desc_tbl.add_footnote(
            "a",
            "Two cases with user-missing code 99 on Usia were excluded.",
        );
        if let Some(cell) = desc_tbl.get_cell_mut(&[0, 0]) {
            cell.footnote_refs.push("a".into());
        }
        desc_out.push_item(OutputItem::PivotTable(desc_tbl));
    }
    doc.append_procedure_output(desc_out);

    // 3. 3D Crosstabulation (Layer: Wilayah [2], Row: Gender [2], Col: Pendidikan [3])
    let mut cross_out = ProcedureOutput::new("base.crosstabs", "Crosstabs (3D Layer Demo)");
    cross_out.syntax = Some("CROSSTABS /TABLES=gender BY pendidikan BY wilayah.".into());
    cross_out.execution_time_ms = 6;
    cross_out.push_item(OutputItem::PivotTable(build_sample_3d_crosstab()));
    doc.append_procedure_output(cross_out);

    // 4. One-Way ANOVA & Linear Regression Coefficients (with p-values < .001 and footnotes)
    let mut reg_out = ProcedureOutput::new("glm.linear_regression", "Linear Regression");
    reg_out.syntax =
        Some("REGRESSION\n  /DEPENDENT kinerja_y\n  /METHOD=ENTER motivasi_x1 disiplin_x2.".into());
    reg_out.execution_time_ms = 9;

    if let Ok(mut anova_tbl) = PivotTable::new_simple_2d(
        "ANOVA",
        "Model",
        vec!["Regression".into(), "Residual".into(), "Total".into()],
        "Statistic",
        vec![
            "Sum of Squares".into(),
            "df".into(),
            "Mean Square".into(),
            "F".into(),
            "Sig.".into(),
        ],
        vec![
            vec![
                CellValue::Number {
                    value: 3184.52,
                    decimals: 3,
                },
                CellValue::Integer(2),
                CellValue::Number {
                    value: 1592.26,
                    decimals: 3,
                },
                CellValue::Number {
                    value: 49.842,
                    decimals: 3,
                },
                CellValue::PValue(0.0001),
            ],
            vec![
                CellValue::Number {
                    value: 1501.48,
                    decimals: 3,
                },
                CellValue::Integer(47),
                CellValue::Number {
                    value: 31.946,
                    decimals: 3,
                },
                CellValue::Empty,
                CellValue::Empty,
            ],
            vec![
                CellValue::Number {
                    value: 4686.0,
                    decimals: 3,
                },
                CellValue::Integer(49),
                CellValue::Empty,
                CellValue::Empty,
                CellValue::Empty,
            ],
        ],
    ) {
        anova_tbl.style = TableStylePreset::ApaStyle;
        anova_tbl.add_footnote("a", "Dependent Variable: Kinerja Akademik (Y).");
        anova_tbl.add_footnote(
            "b",
            "Predictors: (Constant), Motivasi Belajar (X1), Disiplin Kerja (X2).",
        );
        if let Some(c) = anova_tbl.get_cell_mut(&[0, 4]) {
            c.footnote_refs.push("b".into());
        }
        reg_out.push_item(OutputItem::PivotTable(anova_tbl));
    }

    if let Ok(mut coef_tbl) = PivotTable::new_simple_2d(
        "Coefficients",
        "Predictor",
        vec![
            "(Constant)".into(),
            "Motivasi Belajar (X1)".into(),
            "Disiplin Kerja (X2)".into(),
        ],
        "Statistic",
        vec![
            "B".into(),
            "SE".into(),
            "Beta".into(),
            "t".into(),
            "p".into(),
        ],
        vec![
            vec![
                CellValue::Number {
                    value: 14.215,
                    decimals: 3,
                },
                CellValue::Number {
                    value: 6.412,
                    decimals: 3,
                },
                CellValue::Empty,
                CellValue::Number {
                    value: 2.217,
                    decimals: 3,
                },
                CellValue::PValue(0.031),
            ],
            vec![
                CellValue::Number {
                    value: 0.482,
                    decimals: 3,
                },
                CellValue::Number {
                    value: 0.084,
                    decimals: 3,
                },
                CellValue::Number {
                    value: 0.560,
                    decimals: 3,
                },
                CellValue::Number {
                    value: 5.738,
                    decimals: 3,
                },
                CellValue::PValue(0.00001),
            ],
            vec![
                CellValue::Number {
                    value: 0.391,
                    decimals: 3,
                },
                CellValue::Number {
                    value: 0.088,
                    decimals: 3,
                },
                CellValue::Number {
                    value: 0.436,
                    decimals: 3,
                },
                CellValue::Number {
                    value: 4.443,
                    decimals: 3,
                },
                CellValue::PValue(0.00005),
            ],
        ],
    ) {
        coef_tbl.style = TableStylePreset::ApaStyle;
        coef_tbl.add_footnote(
            "a",
            "Dependent Variable: Kinerja Akademik (Y). R² = .680, Adj. R² = .666.",
        );
        if let Some(c) = coef_tbl.get_cell_mut(&[1, 4]) {
            c.footnote_refs.push("a".into());
        }
        reg_out.push_item(OutputItem::PivotTable(coef_tbl));
    }

    reg_out.push_item(OutputItem::Chart(ChartSpec {
        id: Uuid::new_v4(),
        chart_type: ChartType::Scatter,
        title: "Scatterplot: Motivasi (X1) vs Kinerja Akademik (Y)".into(),
        subtitle: Some(
            "Linear Fit R² = 0.680 (Interactive ECharts renderer active in Stage 12)".into(),
        ),
        spec_json: serde_json::json!({
            "x": "motivasi_x1",
            "y": "kinerja_y",
            "r_squared": 0.680
        }),
    }));
    doc.append_procedure_output(reg_out);

    // 5. Workbook Interactive Syntax Cell
    doc.add_workbook_syntax(
        "* Jalankan sel ini langsung di Workbook Mode (Shift+Enter)!\n\
        TITLE 'Quick Check from Workbook Cell'.\n\
        COMPUTE indeks_gabungan = (motivasi_x1 + disiplin_x2) / 2.\n\
        EXECUTE."
            .into(),
        None,
    );

    doc.is_modified = false;
    doc
}

/// Builds a 3D [`PivotTable`] (`Layer: Wilayah [2]`, `Row: Gender [2]`, `Col: Pendidikan [3]`)
/// ideal for testing and demonstrating Pivoting Trays and Layer slicing.
pub fn build_sample_3d_crosstab() -> PivotTable {
    let layers = vec![PivotDimension::from_labels(
        "Wilayah",
        vec!["Jawa", "Luar Jawa"],
    )];
    let rows = vec![PivotDimension::from_labels(
        "Gender",
        vec!["Laki-laki", "Perempuan"],
    )];
    let cols = vec![PivotDimension::from_labels(
        "Pendidikan",
        vec!["SMA", "S1", "S2/S3"],
    )];

    // Exact 2 x 2 x 3 = 12 cells: [layer, row, col]
    let raw: [[[i64; 3]; 2]; 2] = [
        // Layer 0: Jawa
        [[6, 12, 5], [4, 14, 7]],
        // Layer 1: Luar Jawa
        [[3, 7, 2], [2, 8, 4]],
    ];

    let mut cells = Vec::with_capacity(12);
    for (l, l_slice) in raw.iter().enumerate() {
        for (r, r_slice) in l_slice.iter().enumerate() {
            for (c, &val) in r_slice.iter().enumerate() {
                let mut refs = Vec::new();
                if l == 0 && r == 1 && c == 1 {
                    refs.push("a".into());
                }
                cells.push(PivotCell {
                    coords: vec![l, r, c],
                    value: CellValue::Integer(val),
                    footnote_refs: refs,
                });
            }
        }
    }

    let mut footnotes = IndexMap::new();
    footnotes.insert(
        "a".into(),
        "Largest cell frequency in Wilayah = Jawa (Perempuan, S1).".into(),
    );

    PivotTable {
        id: Uuid::new_v4(),
        title: "Gender × Pendidikan Crosstabulation (by Wilayah)".into(),
        caption: Some(
            "Switch the Wilayah layer selector or open Pivot Table Editor to rearrange trays."
                .into(),
        ),
        style: TableStylePreset::ApaStyle,
        row_dimensions: rows,
        col_dimensions: cols,
        layer_dimensions: layers,
        cells,
        footnotes,
    }
}
