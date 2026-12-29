//! Integration tests for `stat-io` covering all Stage 2 formats and database connectors.

use std::fs;
use std::io::Write;

use byteorder::{LittleEndian, WriteBytesExt};
use ordered_float::OrderedFloat;
use polars::prelude::{Column, DataFrame, PlSmallStr};
use stat_core::prelude::*;
use stat_io::external_stats::SAS7BDAT_MAGIC;
use stat_io::*;
use tempfile::TempDir;

// ---------------------------------------------------------------------------
// 1. Variable name sanitization
// ---------------------------------------------------------------------------

#[test]
fn integration_sanitizes_headers_like_spss() {
    let dir = TempDir::new().unwrap();
    let csv_path = dir.path().join("dirty_headers.csv");
    fs::write(
        &csv_path,
        "Nama Lengkap,1st Score,AND,nilai.,Score,Score\nAlice,90,1,85,10,20\nBob,80,0,75,30,40\n",
    )
    .unwrap();

    let ds = read_dataset(&csv_path, ReadOptions::default()).unwrap();
    let names = ds.variable_names();
    assert_eq!(
        names,
        vec![
            "Nama_Lengkap",
            "V1st_Score",
            "AND_1",
            "nilai",
            "Score",
            "Score_1"
        ]
    );
    assert_eq!(
        ds.get_variable("Nama_Lengkap").unwrap().label.as_deref(),
        Some("Nama Lengkap")
    );
    assert_eq!(
        ds.get_variable("V1st_Score").unwrap().label.as_deref(),
        Some("1st Score")
    );
    assert_eq!(
        ds.get_variable("AND_1").unwrap().label.as_deref(),
        Some("AND")
    );
    assert_eq!(
        ds.get_variable("nilai").unwrap().label.as_deref(),
        Some("nilai.")
    );
    assert_eq!(ds.get_variable("Score").unwrap().label, None);
    assert_eq!(
        ds.get_variable("Score_1").unwrap().label.as_deref(),
        Some("Score")
    );
}

// ---------------------------------------------------------------------------
// 2. CSV / TSV roundtrip, delimiter detection, decimal comma & value labels
// ---------------------------------------------------------------------------

#[test]
fn integration_csv_tsv_and_value_labels() {
    let dir = TempDir::new().unwrap();

    // Auto-detect ';' with decimal comma & null values.
    let semi_path = dir.path().join("eu.csv");
    fs::write(&semi_path, "id;val;note\n1;12,75;ok\n2;NA;.\n3;;miss\n").unwrap();
    let mut ro = ReadOptions::default();
    ro.csv.decimal_comma = true;
    let ds = read_dataset(&semi_path, ro).unwrap();
    assert_eq!(ds.row_count(), 3);
    let vals = ds.extract_valid_f64("val", true, false).unwrap();
    assert_eq!(vals, vec![Some(12.75), None, None]);
    let notes = ds.extract_valid_str("note", true, false).unwrap();
    assert_eq!(notes, vec![Some("ok".into()), None, Some("miss".into())]);

    // Auto-detect TSV.
    let tsv_path = dir.path().join("tab.tsv");
    fs::write(&tsv_path, "a\tb\n10\t20\n30\t40\n").unwrap();
    let tsv_ds = read_dataset(&tsv_path, ReadOptions::default()).unwrap();
    assert_eq!(
        tsv_ds.extract_valid_f64("b", true, false).unwrap(),
        vec![Some(20.0), Some(40.0)]
    );

    // Write CSV with value labels.
    let df = DataFrame::new_infer_height(vec![
        Column::new(PlSmallStr::from("sex"), &[1i64, 2, 1]),
        Column::new(PlSmallStr::from("score"), &[88.5, 91.0, 77.25]),
    ])
    .unwrap();
    let mut coded_ds = Dataset::from_dataframe("Coded", df).unwrap();
    coded_ds
        .update_metadata("sex", |m| {
            m.value_labels.insert(ValueKey::num(1.0), "Male");
            m.value_labels.insert(ValueKey::num(2.0), "Female");
            Ok(())
        })
        .unwrap();

    let labeled_csv = dir.path().join("labeled.csv");
    let mut wo = WriteOptions::default();
    wo.csv.write_value_labels = true;
    write_dataset(&coded_ds, &labeled_csv, wo).unwrap();
    let content = fs::read_to_string(&labeled_csv).unwrap();
    assert!(content.contains("Male"));
    assert!(content.contains("Female"));
    assert!(!content.contains("\n1,"));
}

// ---------------------------------------------------------------------------
// 3. Excel (.xlsx) roundtrip + Variable_View + cell_range
// ---------------------------------------------------------------------------

#[test]
fn integration_excel_roundtrip_and_cell_range() {
    let dir = TempDir::new().unwrap();
    let xlsx_path = dir.path().join("survey.xlsx");

    let df = DataFrame::new_infer_height(vec![
        Column::new(PlSmallStr::from("id"), &[1i64, 2, 3, 4]),
        Column::new(
            PlSmallStr::from("income"),
            &[1500.5, 2200.0, 3100.25, 4500.0],
        ),
        Column::new(
            PlSmallStr::from("city"),
            &["Jakarta", "Bandung", "Medan", "Surabaya"],
        ),
        Column::new(PlSmallStr::from("active"), &[true, false, true, true]),
    ])
    .unwrap();
    let mut ds = Dataset::from_dataframe("Survey", df).unwrap();
    ds.update_metadata("income", |m| {
        m.label = Some("Monthly Income".into());
        m.decimals = 2;
        m.missing_values = MissingValues::DiscreteNumeric(vec![OrderedFloat(-9.0)]);
        Ok(())
    })
    .unwrap();

    let mut wo = WriteOptions::default();
    wo.excel.include_variable_view_sheet = true;
    write_dataset(&ds, &xlsx_path, wo).unwrap();

    let inspection = inspect_file(&xlsx_path).unwrap();
    assert_eq!(inspection.format, FileFormat::Xlsx);
    let sheets = inspection.sheets.unwrap();
    let sheet_names: Vec<&str> = sheets.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(sheet_names, vec!["Data", "Variable_View"]);
    assert_eq!(sheets[0].row_count, 5); // header + 4 rows

    // Read full Data sheet.
    let read_back = read_dataset(&xlsx_path, ReadOptions::default()).unwrap();
    assert_eq!(
        read_back.variable_names(),
        vec!["id", "income", "city", "active"]
    );
    assert_eq!(read_back.row_count(), 4);
    assert_eq!(
        read_back.extract_valid_f64("income", true, false).unwrap(),
        vec![Some(1500.5), Some(2200.0), Some(3100.25), Some(4500.0)]
    );

    // Read sub-range A1:C3 (header + first 2 rows, 3 columns).
    let mut range_opts = ReadOptions::default();
    range_opts.excel.cell_range = Some("A1:C3".into());
    let sub = read_dataset(&xlsx_path, range_opts).unwrap();
    assert_eq!(sub.variable_names(), vec!["id", "income", "city"]);
    assert_eq!(sub.row_count(), 2);
}

// ---------------------------------------------------------------------------
// 4. Native StatNova Project (.snv), Parquet & JSON / NDJSON roundtrips
// ---------------------------------------------------------------------------

#[test]
fn integration_snv_parquet_json_roundtrip() {
    let dir = TempDir::new().unwrap();

    let df = DataFrame::new_infer_height(vec![
        Column::new(PlSmallStr::from("id"), &[1i64, 2, 3, 4]),
        Column::new(
            PlSmallStr::from("score"),
            &[Some(10.5), Some(-1.0), None, Some(42.25)],
        ),
        Column::new(PlSmallStr::from("wt"), &[1.0, 1.5, 2.0, 1.0]),
        Column::new(PlSmallStr::from("flt"), &[1i64, 1, 0, 1]),
        Column::new(PlSmallStr::from("grp"), &[1i64, 2, 1, 2]),
        Column::new(PlSmallStr::from("item1"), &[1i64, 0, 1, 1]),
        Column::new(PlSmallStr::from("item2"), &[0i64, 1, 1, 0]),
        Column::new(
            PlSmallStr::from("comment"),
            &["Alpha", "Beta", "Gamma", "Delta"],
        ),
    ])
    .unwrap();

    let mut ds = Dataset::from_dataframe("MasterProject", df).unwrap();
    ds.update_metadata("score", |m| {
        m.label = Some("Exam Score".into());
        m.missing_values = MissingValues::RangeNumeric {
            low: None,
            high: Some(OrderedFloat(-1.0)),
            discrete: None,
        };
        m.value_labels.insert(ValueKey::num(42.25), "Top Score");
        m.custom_attributes
            .insert("source".into(), "midterm".into());
        Ok(())
    })
    .unwrap();
    ds.update_metadata("comment", |m| {
        m.value_labels.insert(ValueKey::str("Alpha"), "First");
        Ok(())
    })
    .unwrap();
    ds.set_weight(Some("wt".into())).unwrap();
    ds.set_filter(Some("flt".into())).unwrap();
    ds.set_split_file(SplitFileConfig::CompareGroups(vec!["grp".into()]))
        .unwrap();
    ds.add_multiple_response_set(MultipleResponseSet {
        name: "$choices".into(),
        label: Some("Choices".into()),
        set_type: MultipleResponseType::Dichotomy {
            counted_value: ValueKey::num(1.0),
        },
        variables: vec!["item1".into(), "item2".into()],
    })
    .unwrap();
    ds.custom_attributes
        .insert("project_note".into(), "2026 study".into());

    // .snv lossless roundtrip.
    let snv_path = dir.path().join("project.snv");
    write_dataset(&ds, &snv_path, WriteOptions::default()).unwrap();
    assert_eq!(
        detect_format(&snv_path).unwrap(),
        FileFormat::StatNovaProject
    );

    let back = read_dataset(&snv_path, ReadOptions::default()).unwrap();
    assert_eq!(back.name, ds.name);
    assert_eq!(back.variables(), ds.variables());
    assert_eq!(back.multiple_response_sets(), ds.multiple_response_sets());
    assert_eq!(back.weight_variable(), ds.weight_variable());
    assert_eq!(back.filter_variable(), ds.filter_variable());
    assert_eq!(back.split_file(), ds.split_file());
    assert_eq!(back.custom_attributes, ds.custom_attributes);
    assert!(back.dataframe().equals_missing(ds.dataframe()));

    // Parquet roundtrip.
    let pq_path = dir.path().join("data.parquet");
    write_dataset(&ds, &pq_path, WriteOptions::default()).unwrap();
    assert_eq!(detect_format(&pq_path).unwrap(), FileFormat::Parquet);
    let pq_back = read_dataset(&pq_path, ReadOptions::default()).unwrap();
    assert!(pq_back.dataframe().equals_missing(ds.dataframe()));

    // JSON & NDJSON roundtrips.
    let json_path = dir.path().join("data.json");
    write_dataset(&ds, &json_path, WriteOptions::default()).unwrap();
    let json_back = read_dataset(&json_path, ReadOptions::default()).unwrap();
    assert_eq!(json_back.row_count(), ds.row_count());
    assert_eq!(json_back.var_count(), ds.var_count());

    let ndjson_path = dir.path().join("data.ndjson");
    write_dataset(&ds, &ndjson_path, WriteOptions::default()).unwrap();
    let ndjson_back = read_dataset(&ndjson_path, ReadOptions::default()).unwrap();
    assert_eq!(ndjson_back.row_count(), ds.row_count());
}

// ---------------------------------------------------------------------------
// 5. SPSS .sav ($FL2) & .zsav ($FL3) roundtrips across all 3 compressions
// ---------------------------------------------------------------------------

#[test]
fn integration_sav_and_zsav_roundtrip_all_modes() {
    let dir = TempDir::new().unwrap();

    let very_long_a = "L".repeat(310);
    let very_long_b = format!("{}END", "X".repeat(260));
    let very_long_c = "Short inside VLS".to_string();

    let df = DataFrame::new_infer_height(vec![
        Column::new(
            PlSmallStr::from("small_int"),
            &[Some(0.0), Some(1.0), Some(-50.0), Some(151.0)],
        ),
        Column::new(
            PlSmallStr::from("skor_kepuasan_pelayanan_2026"),
            &[Some(7.123456789), Some(-9.0), None, Some(99.5)],
        ),
        Column::new(PlSmallStr::from("short_str"), &["A", "        ", "NA", "B"]),
        Column::new(
            PlSmallStr::from("med_str"),
            &[
                "Medium string value 1",
                "Medium string value 2",
                "Medium string value 3",
                "Medium string value 4",
            ],
        ),
        Column::new(
            PlSmallStr::from("vls_comment"),
            &[
                very_long_a.as_str(),
                very_long_b.as_str(),
                very_long_c.as_str(),
                "",
            ],
        ),
        Column::new(PlSmallStr::from("wt"), &[1.0, 2.0, 1.5, 1.0]),
        Column::new(PlSmallStr::from("mr_1"), &[1.0, 0.0, 1.0, 1.0]),
        Column::new(PlSmallStr::from("mr_2"), &[0.0, 1.0, 1.0, 0.0]),
        Column::new(
            PlSmallStr::from("range_mix"),
            &[Some(-10.0), Some(5.0), Some(95.0), Some(-99.0)],
        ),
    ])
    .unwrap();

    let mut ds = Dataset::from_dataframe("SPSSFull", df).unwrap();
    ds.update_metadata("small_int", |m| {
        m.missing_values = MissingValues::DiscreteNumeric(vec![
            OrderedFloat(-99.0),
            OrderedFloat(998.0),
            OrderedFloat(999.0),
        ]);
        m.value_labels.insert(ValueKey::num(1.0), "One");
        m.measure = MeasureLevel::Ordinal;
        m.align = Alignment::Center;
        m.columns = 12;
        Ok(())
    })
    .unwrap();

    ds.update_metadata("skor_kepuasan_pelayanan_2026", |m| {
        m.label = Some("Skor Kepuasan Layanan Publik".into());
        m.decimals = 4;
        m.width = 12;
        m.missing_values = MissingValues::RangeNumeric {
            low: None,
            high: Some(OrderedFloat(-1.0)),
            discrete: None,
        };
        Ok(())
    })
    .unwrap();

    ds.update_metadata("short_str", |m| {
        m.var_type = VariableType::String { max_bytes: 8 };
        m.width = 8;
        m.value_labels.insert(ValueKey::str("A"), "Grade A");
        m.missing_values = MissingValues::DiscreteString(vec!["NA".into()]);
        Ok(())
    })
    .unwrap();

    ds.update_metadata("med_str", |m| {
        m.var_type = VariableType::String { max_bytes: 32 };
        m.width = 32;
        m.value_labels
            .insert(ValueKey::str("Medium string value 1"), "First Med");
        Ok(())
    })
    .unwrap();

    ds.update_metadata("vls_comment", |m| {
        m.var_type = VariableType::String { max_bytes: 320 };
        m.width = 320;
        Ok(())
    })
    .unwrap();

    ds.update_metadata("range_mix", |m| {
        m.missing_values = MissingValues::RangeNumeric {
            low: Some(OrderedFloat(90.0)),
            high: Some(OrderedFloat(99.0)),
            discrete: Some(OrderedFloat(-99.0)),
        };
        Ok(())
    })
    .unwrap();

    ds.set_weight(Some("wt".into())).unwrap();
    ds.add_multiple_response_set(MultipleResponseSet {
        name: "$service".into(),
        label: Some("Service Usage".into()),
        set_type: MultipleResponseType::Dichotomy {
            counted_value: ValueKey::num(1.0),
        },
        variables: vec!["mr_1".into(), "mr_2".into()],
    })
    .unwrap();

    for (idx, compression) in [
        SavCompression::None,
        SavCompression::Bytecode,
        SavCompression::Zlib,
    ]
    .iter()
    .enumerate()
    {
        let ext = if *compression == SavCompression::Zlib {
            "zsav"
        } else {
            "sav"
        };
        let path = dir.path().join(format!("test_{idx}.{ext}"));
        let mut wo = WriteOptions::default();
        wo.sav.compression = *compression;
        write_dataset(&ds, &path, wo).unwrap();

        // Rename copy to `.bin` to verify magic-byte auto-detection.
        let disguised = dir.path().join(format!("disguised_{idx}.bin"));
        fs::copy(&path, &disguised).unwrap();
        let expected_fmt = if *compression == SavCompression::Zlib {
            FileFormat::Zsav
        } else {
            FileFormat::Sav
        };
        assert_eq!(detect_format(&disguised).unwrap(), expected_fmt);

        let back = read_dataset(&disguised, ReadOptions::default()).unwrap();
        assert_eq!(back.variable_names(), ds.variable_names());
        assert_eq!(back.row_count(), 4);
        assert_eq!(back.weight_variable(), Some("wt"));
        assert!(back.multiple_response_sets().contains_key("$service"));

        // Numeric precision & SYSMIS check.
        let skor = back
            .extract_valid_f64("skor_kepuasan_pelayanan_2026", true, false)
            .unwrap();
        assert!((skor[0].unwrap() - 7.123456789).abs() < 1e-12);
        assert_eq!(skor[1], Some(-9.0));
        assert_eq!(skor[2], None); // SYSMIS!
        assert_eq!(skor[3], Some(99.5));
        assert_eq!(
            back.extract_valid_f64("skor_kepuasan_pelayanan_2026", false, false)
                .unwrap(),
            vec![Some(7.123456789), None, None, Some(99.5)]
        );

        let small = back.extract_valid_f64("small_int", true, false).unwrap();
        assert_eq!(small, vec![Some(0.0), Some(1.0), Some(-50.0), Some(151.0)]);

        // Metadata checks.
        let m_small = back.get_variable("small_int").unwrap();
        assert_eq!(m_small.measure, MeasureLevel::Ordinal);
        assert_eq!(m_small.align, Alignment::Center);
        assert_eq!(m_small.columns, 12);
        assert_eq!(m_small.value_labels.get_f64(1.0), Some("One"));
        assert_eq!(
            m_small.missing_values,
            MissingValues::DiscreteNumeric(vec![
                OrderedFloat(-99.0),
                OrderedFloat(998.0),
                OrderedFloat(999.0),
            ])
        );

        let m_skor = back.get_variable("skor_kepuasan_pelayanan_2026").unwrap();
        assert_eq!(
            m_skor.label.as_deref(),
            Some("Skor Kepuasan Layanan Publik")
        );
        assert_eq!(
            m_skor.missing_values,
            MissingValues::RangeNumeric {
                low: None,
                high: Some(OrderedFloat(-1.0)),
                discrete: None,
            }
        );

        let m_range = back.get_variable("range_mix").unwrap();
        assert_eq!(
            m_range.missing_values,
            MissingValues::RangeNumeric {
                low: Some(OrderedFloat(90.0)),
                high: Some(OrderedFloat(99.0)),
                discrete: Some(OrderedFloat(-99.0)),
            }
        );

        // Short, medium & very long string checks.
        let ss = back.extract_valid_str("short_str", true, false).unwrap();
        assert_eq!(ss[0].as_deref(), Some("A"));
        assert_eq!(ss[1].as_deref(), Some("")); // all-spaces trimmed
        assert_eq!(ss[2].as_deref(), Some("NA"));
        assert_eq!(
            back.extract_valid_str("short_str", false, false).unwrap()[2],
            None
        );
        assert_eq!(
            back.get_variable("short_str")
                .unwrap()
                .value_labels
                .get_str("A"),
            Some("Grade A")
        );

        assert_eq!(
            back.get_variable("med_str")
                .unwrap()
                .value_labels
                .get_str("Medium string value 1"),
            Some("First Med")
        );

        let vls = back.extract_valid_str("vls_comment", true, false).unwrap();
        assert_eq!(vls[0].as_deref(), Some(very_long_a.as_str()));
        assert_eq!(vls[1].as_deref(), Some(very_long_b.as_str()));
        assert_eq!(vls[2].as_deref(), Some(very_long_c.as_str()));
        assert_eq!(vls[3].as_deref(), Some(""));
    }
}

// ---------------------------------------------------------------------------
// 6. SPSS Portable (.por) & Stata (.dta) roundtrips
// ---------------------------------------------------------------------------

#[test]
fn integration_por_and_dta_roundtrip() {
    let dir = TempDir::new().unwrap();

    let df = DataFrame::new_infer_height(vec![
        Column::new(
            PlSmallStr::from("x"),
            &[Some(1.0), Some(2.5), None, Some(-9.0)],
        ),
        Column::new(PlSmallStr::from("grp"), &[1i64, 2, 1, 2]),
        Column::new(
            PlSmallStr::from("tag"),
            &["alpha", "beta", "gamma", "delta"],
        ),
    ])
    .unwrap();

    let mut ds = Dataset::from_dataframe("PortStata", df).unwrap();
    ds.update_metadata("x", |m| {
        m.label = Some("Measurement X".into());
        m.missing_values = MissingValues::DiscreteNumeric(vec![OrderedFloat(-9.0)]);
        m.value_labels.insert(ValueKey::num(1.0), "Baseline");
        Ok(())
    })
    .unwrap();
    ds.update_metadata("grp", |m| {
        m.value_labels.insert(ValueKey::num(1.0), "Control");
        m.value_labels.insert(ValueKey::num(2.0), "Treatment");
        Ok(())
    })
    .unwrap();

    // .por roundtrip
    let por_path = dir.path().join("export.por");
    write_dataset(&ds, &por_path, WriteOptions::default()).unwrap();
    assert_eq!(detect_format(&por_path).unwrap(), FileFormat::Por);
    let por_back = read_dataset(&por_path, ReadOptions::default()).unwrap();
    assert_eq!(por_back.variable_names(), vec!["x", "grp", "tag"]);
    assert_eq!(
        por_back.extract_valid_f64("x", true, false).unwrap(),
        vec![Some(1.0), Some(2.5), None, Some(-9.0)]
    );
    assert_eq!(
        por_back.extract_valid_f64("x", false, false).unwrap(),
        vec![Some(1.0), Some(2.5), None, None]
    );
    assert_eq!(
        por_back.extract_valid_str("tag", true, false).unwrap(),
        vec![
            Some("alpha".into()),
            Some("beta".into()),
            Some("gamma".into()),
            Some("delta".into()),
        ]
    );
    assert_eq!(
        por_back.get_variable("x").unwrap().label.as_deref(),
        Some("Measurement X")
    );
    assert_eq!(
        por_back
            .get_variable("grp")
            .unwrap()
            .value_labels
            .get_f64(2.0),
        Some("Treatment")
    );

    // .dta roundtrip (release 118)
    let dta_path = dir.path().join("export.dta");
    write_dataset(&ds, &dta_path, WriteOptions::default()).unwrap();
    assert_eq!(detect_format(&dta_path).unwrap(), FileFormat::Dta);
    let dta_back = read_dataset(&dta_path, ReadOptions::default()).unwrap();
    assert_eq!(dta_back.variable_names(), vec!["x", "grp", "tag"]);
    assert_eq!(
        dta_back.extract_valid_f64("x", true, false).unwrap(),
        vec![Some(1.0), Some(2.5), None, Some(-9.0)]
    );
    assert_eq!(
        dta_back.extract_valid_str("tag", true, false).unwrap(),
        vec![
            Some("alpha".into()),
            Some("beta".into()),
            Some("gamma".into()),
            Some("delta".into()),
        ]
    );
    assert_eq!(
        dta_back.get_variable("x").unwrap().label.as_deref(),
        Some("Measurement X")
    );
    assert_eq!(
        dta_back
            .get_variable("grp")
            .unwrap()
            .value_labels
            .get_f64(1.0),
        Some("Control")
    );
}

// ---------------------------------------------------------------------------
// 7. SAS .sas7bdat parser validation & synthetic fixture test
// ---------------------------------------------------------------------------

/// Builds a minimal valid 32-bit little-endian uncompressed `.sas7bdat` binary
/// with 2 columns (`num_col`: f64, `str_col`: 6-byte string) and 2 rows.
fn build_minimal_sas7bdat_fixture() -> Vec<u8> {
    let header_size = 1024usize;
    let page_size = 4096usize;
    let mut buf = vec![0u8; header_size + page_size * 2];

    // Header
    buf[..32].copy_from_slice(&SAS7BDAT_MAGIC);
    buf[32] = b'2'; // 32-bit
    buf[35] = b'2'; // align2 = 0
    buf[37] = 1; // little-endian
    (&mut buf[196..200])
        .write_u32::<LittleEndian>(header_size as u32)
        .unwrap();
    (&mut buf[200..204])
        .write_u32::<LittleEndian>(page_size as u32)
        .unwrap();
    (&mut buf[204..208]).write_u32::<LittleEndian>(2).unwrap();

    // Page 0: META (page_type = 0) with subheaders ROW_SIZE, COL_TEXT, COL_ATTR, COL_NAME
    let p0 = header_size;
    (&mut buf[p0 + 16..p0 + 18])
        .write_u16::<LittleEndian>(0)
        .unwrap();
    (&mut buf[p0 + 18..p0 + 20])
        .write_u16::<LittleEndian>(4)
        .unwrap();
    (&mut buf[p0 + 20..p0 + 22])
        .write_u16::<LittleEndian>(4)
        .unwrap();

    // Subheader 1: ROW_SIZE (sig 0xF7F7F7F7, row_length = 16, row_count = 2)
    let mut row_size_sh = vec![0u8; 40];
    (&mut row_size_sh[0..4])
        .write_u32::<LittleEndian>(0xF7F7_F7F7)
        .unwrap();
    // base = 4; row_length at 4 + 20 = 24; row_count at 4 + 24 = 28
    (&mut row_size_sh[24..28])
        .write_u32::<LittleEndian>(16)
        .unwrap();
    (&mut row_size_sh[28..32])
        .write_u32::<LittleEndian>(2)
        .unwrap();

    // Subheader 2: COL_TEXT (sig 0xFFFFFFFD + "num_colstr_col")
    let mut col_text_sh = vec![0u8; 4 + 14];
    (&mut col_text_sh[0..4])
        .write_u32::<LittleEndian>(0xFFFF_FFFD)
        .unwrap();
    col_text_sh[4..11].copy_from_slice(b"num_col");
    col_text_sh[11..18].copy_from_slice(b"str_col");

    // Subheader 3: COL_ATTR (sig 0xFFFFFFFC, 2 entries * 12 bytes)
    let mut col_attr_sh = vec![0u8; 8 + 24];
    (&mut col_attr_sh[0..4])
        .write_u32::<LittleEndian>(0xFFFF_FFFC)
        .unwrap();
    // Col 0: offset=0, width=8, type=1 (numeric)
    (&mut col_attr_sh[8..12])
        .write_u32::<LittleEndian>(0)
        .unwrap();
    (&mut col_attr_sh[12..16])
        .write_u32::<LittleEndian>(8)
        .unwrap();
    col_attr_sh[18] = 1;
    // Col 1: offset=8, width=6, type=2 (char)
    (&mut col_attr_sh[20..24])
        .write_u32::<LittleEndian>(8)
        .unwrap();
    (&mut col_attr_sh[24..28])
        .write_u32::<LittleEndian>(6)
        .unwrap();
    col_attr_sh[30] = 2;

    // Subheader 4: COL_NAME (sig 0xFFFFFFFF, 2 entries * 8 bytes)
    let mut col_name_sh = vec![0u8; 8 + 16];
    (&mut col_name_sh[0..4])
        .write_u32::<LittleEndian>(0xFFFF_FFFF)
        .unwrap();
    // Col 0: idx=0, ofs=0, len=7
    (&mut col_name_sh[8..10])
        .write_u16::<LittleEndian>(0)
        .unwrap();
    (&mut col_name_sh[10..12])
        .write_u16::<LittleEndian>(0)
        .unwrap();
    (&mut col_name_sh[12..14])
        .write_u16::<LittleEndian>(7)
        .unwrap();
    // Col 1: idx=0, ofs=7, len=7
    (&mut col_name_sh[16..18])
        .write_u16::<LittleEndian>(0)
        .unwrap();
    (&mut col_name_sh[18..20])
        .write_u16::<LittleEndian>(7)
        .unwrap();
    (&mut col_name_sh[20..22])
        .write_u16::<LittleEndian>(7)
        .unwrap();

    // Place subheaders at end of Page 0.
    let subheaders = [&row_size_sh, &col_text_sh, &col_attr_sh, &col_name_sh];
    let mut cursor = page_size;
    for (i, sh) in subheaders.iter().enumerate() {
        cursor -= sh.len();
        buf[p0 + cursor..p0 + cursor + sh.len()].copy_from_slice(sh);
        let ptr_ofs = p0 + 24 + i * 12;
        (&mut buf[ptr_ofs..ptr_ofs + 4])
            .write_u32::<LittleEndian>(cursor as u32)
            .unwrap();
        (&mut buf[ptr_ofs + 4..ptr_ofs + 8])
            .write_u32::<LittleEndian>(sh.len() as u32)
            .unwrap();
    }

    // Page 1: DATA (page_type = 0x0100)
    let p1 = header_size + page_size;
    (&mut buf[p1 + 16..p1 + 18])
        .write_u16::<LittleEndian>(0x0100)
        .unwrap();
    (&mut buf[p1 + 18..p1 + 20])
        .write_u16::<LittleEndian>(2)
        .unwrap();
    // Row 0 at p1 + 24: 12.5, "HELLO "
    (&mut buf[p1 + 24..p1 + 32])
        .write_f64::<LittleEndian>(12.5)
        .unwrap();
    buf[p1 + 32..p1 + 38].copy_from_slice(b"HELLO ");
    // Row 1 at p1 + 40: NaN (SAS missing), "WORLD "
    (&mut buf[p1 + 40..p1 + 48])
        .write_f64::<LittleEndian>(f64::NAN)
        .unwrap();
    buf[p1 + 48..p1 + 54].copy_from_slice(b"WORLD ");

    buf
}

#[test]
fn integration_sas7bdat_reader_and_error_handling() {
    let dir = TempDir::new().unwrap();

    // Corrupted file returns structured CorruptedFile error.
    let bad_path = dir.path().join("corrupt.sas7bdat");
    fs::write(&bad_path, b"not a sas file").unwrap();
    assert!(matches!(
        read_dataset(&bad_path, ReadOptions::default()),
        Err(IoError::CorruptedFile { .. })
    ));

    // Valid fixture parses columns & rows cleanly.
    let sas_path = dir.path().join("valid.sas7bdat");
    let mut f = fs::File::create(&sas_path).unwrap();
    f.write_all(&build_minimal_sas7bdat_fixture()).unwrap();
    drop(f);

    assert_eq!(detect_format(&sas_path).unwrap(), FileFormat::Sas7bdat);
    let ds = read_dataset(&sas_path, ReadOptions::default()).unwrap();
    assert_eq!(ds.variable_names(), vec!["num_col", "str_col"]);
    assert_eq!(
        ds.extract_valid_f64("num_col", true, false).unwrap(),
        vec![Some(12.5), None]
    );
    assert_eq!(
        ds.extract_valid_str("str_col", true, false).unwrap(),
        vec![Some("HELLO".into()), Some("WORLD".into())]
    );
}

// ---------------------------------------------------------------------------
// 8. Database Wizard (SqliteConnector + feature-gated OdbcConnector)
// ---------------------------------------------------------------------------

#[test]
fn integration_database_sqlite_and_odbc_feature_gate() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("wizard.sqlite");

    let conn = connect_database(&DatabaseConfig::Sqlite {
        path: db_path.clone(),
    })
    .unwrap();
    conn.test_connection().unwrap();

    let df = DataFrame::new_infer_height(vec![
        Column::new(PlSmallStr::from("id"), &[1.0, 2.0, 3.0]),
        Column::new(PlSmallStr::from("score"), &[Some(85.0), None, Some(95.5)]),
        Column::new(PlSmallStr::from("dept"), &["Eng", "Sales", "Eng"]),
    ])
    .unwrap();
    let ds = Dataset::from_dataframe("Employees", df).unwrap();

    // Replace creates table and inserts rows.
    conn.export_table(&ds, "employees", ExportTableMode::Replace)
        .unwrap();

    // FailIfExists rejects existing table.
    assert!(matches!(
        conn.export_table(&ds, "employees", ExportTableMode::FailIfExists),
        Err(IoError::DatabaseError(_))
    ));

    // SQL injection attempt in table identifier is rejected.
    assert!(matches!(
        conn.export_table(&ds, "bad; DROP TABLE employees", ExportTableMode::Replace),
        Err(IoError::DatabaseError(_))
    ));

    let tables = conn.list_tables().unwrap();
    assert_eq!(tables.len(), 1);
    assert_eq!(tables[0].name, "employees");

    let cols = conn.describe_table("employees").unwrap();
    let col_names: Vec<&str> = cols.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(col_names, vec!["id", "score", "dept"]);

    let preview = conn
        .preview_query("SELECT id, score, dept FROM employees ORDER BY id", 2)
        .unwrap();
    assert_eq!(preview.row_count(), 2);

    let filtered = conn
        .import_query(
            "SELECT id, score, dept FROM employees WHERE dept = 'Eng' ORDER BY id",
            "EngOnly",
        )
        .unwrap();
    assert_eq!(filtered.row_count(), 2);
    assert_eq!(
        filtered.extract_valid_f64("score", true, false).unwrap(),
        vec![Some(85.0), Some(95.5)]
    );

    // Append doubles the row count.
    conn.export_table(&ds, "employees", ExportTableMode::Append)
        .unwrap();
    let all = conn
        .import_query("SELECT * FROM employees", "AllEmployees")
        .unwrap();
    assert_eq!(all.row_count(), 6);

    // Verify OdbcConnector returns FeatureNotEnabled when `odbc` feature is off.
    #[cfg(not(feature = "odbc"))]
    {
        let res = connect_database(&DatabaseConfig::Odbc {
            connection_string: "DSN=Test".into(),
        });
        assert!(matches!(
            res,
            Err(IoError::FeatureNotEnabled { ref feature, .. }) if feature == "odbc"
        ));
    }
}
