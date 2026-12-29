//! Integration tests for `stat-core` covering all 7 mandatory Stage 1 scenarios,
//! plus compile-time `Send + Sync` assertions on domain types.

use std::sync::Arc;

use ordered_float::OrderedFloat;
use polars::prelude::{Column, DataFrame, NamedFrom, PlSmallStr, Series};
use stat_core::prelude::*;

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn domain_types_are_send_and_sync() {
    assert_send_sync::<Dataset>();
    assert_send_sync::<VariableMetadata>();
    assert_send_sync::<ProcedureOutput>();
    assert_send_sync::<PivotTable>();
    assert_send_sync::<StatError>();
    assert_send_sync::<SerializedStatError>();
    assert_send_sync::<ExecutionContext>();
    assert_send_sync::<ProcedureRegistry>();
}

// ---------------------------------------------------------------------------
// 1. SPSS variable name validation
// ---------------------------------------------------------------------------

#[test]
fn spss_variable_name_validation() {
    for valid in ["age", "Var_1", "@temp", "nilai.akhir", "Q1$a#2", "Ångström"] {
        assert!(
            validate_variable_name(valid).is_ok(),
            "{valid} should be valid"
        );
    }

    let too_long = "a".repeat(65);
    for invalid in [
        "",
        too_long.as_str(),
        "1var",
        "my var",
        "a-b",
        "a?b",
        "var.",
        "var_",
    ] {
        assert!(
            matches!(
                validate_variable_name(invalid),
                Err(StatError::InvalidVariableName { .. })
            ),
            "{invalid:?} should be rejected"
        );
    }

    for kw in SPSS_RESERVED_KEYWORDS {
        assert!(
            validate_variable_name(kw).is_err(),
            "keyword {kw} must be rejected"
        );
        assert!(
            validate_variable_name(&kw.to_lowercase()).is_err(),
            "lowercase keyword {kw} must be rejected"
        );
    }
}

// ---------------------------------------------------------------------------
// 2. Metadata & MissingValues rules
// ---------------------------------------------------------------------------

#[test]
fn metadata_and_missing_values_rules() {
    let num = VariableType::Numeric;
    let str8 = VariableType::String { max_bytes: 8 };

    assert!(MissingValues::DiscreteNumeric(vec![
        OrderedFloat(1.0),
        OrderedFloat(2.0),
        OrderedFloat(3.0),
        OrderedFloat(4.0),
    ])
    .validate(&num)
    .is_err());

    assert!(MissingValues::RangeNumeric {
        low: Some(OrderedFloat(10.0)),
        high: Some(OrderedFloat(5.0)),
        discrete: None,
    }
    .validate(&num)
    .is_err());

    assert!(MissingValues::RangeNumeric {
        low: None,
        high: None,
        discrete: None,
    }
    .validate(&num)
    .is_err());

    assert!(MissingValues::DiscreteString(vec!["NA".into()])
        .validate(&num)
        .is_err());
    assert!(MissingValues::DiscreteNumeric(vec![OrderedFloat(99.0)])
        .validate(&str8)
        .is_err());

    let discrete = MissingValues::DiscreteNumeric(vec![OrderedFloat(-9.0), OrderedFloat(99.0)]);
    assert!(discrete.is_user_missing_f64(-9.0));
    assert!(discrete.is_user_missing_f64(99.0));
    assert!(!discrete.is_user_missing_f64(1.0));
    assert!(!discrete.is_user_missing_f64(f64::NAN));

    let lo_thru = MissingValues::RangeNumeric {
        low: None,
        high: Some(OrderedFloat(-1.0)),
        discrete: None,
    };
    assert!(lo_thru.is_user_missing_f64(-1.0));
    assert!(lo_thru.is_user_missing_f64(-500.0));
    assert!(!lo_thru.is_user_missing_f64(0.0));
    assert!(!lo_thru.is_user_missing_f64(f64::NAN));

    let thru_hi = MissingValues::RangeNumeric {
        low: Some(OrderedFloat(99.0)),
        high: None,
        discrete: None,
    };
    assert!(thru_hi.is_user_missing_f64(99.0));
    assert!(thru_hi.is_user_missing_f64(1000.0));
    assert!(!thru_hi.is_user_missing_f64(98.0));

    let range_plus = MissingValues::RangeNumeric {
        low: Some(OrderedFloat(90.0)),
        high: Some(OrderedFloat(99.0)),
        discrete: Some(OrderedFloat(-9.0)),
    };
    assert!(range_plus.is_user_missing_f64(90.0));
    assert!(range_plus.is_user_missing_f64(95.0));
    assert!(range_plus.is_user_missing_f64(99.0));
    assert!(range_plus.is_user_missing_f64(-9.0));
    assert!(!range_plus.is_user_missing_f64(89.0));
    assert!(!range_plus.is_user_missing_f64(f64::NAN));
}

// ---------------------------------------------------------------------------
// 3. Dataset integrity & structural mutations
// ---------------------------------------------------------------------------

fn build_sample_dataset() -> Dataset {
    let df = DataFrame::new_infer_height(vec![
        Column::new(PlSmallStr::from("id"), &[1i64, 2, 3, 4, 5]),
        Column::new(
            PlSmallStr::from("score"),
            &[Some(10.0), Some(-9.0), None, Some(20.0), Some(30.0)],
        ),
        Column::new(PlSmallStr::from("grp"), &[1i64, 1, 2, 2, 2]),
        Column::new(PlSmallStr::from("wt"), &[1.0, 2.0, 0.0, -2.5, 1.5]),
        Column::new(
            PlSmallStr::from("flt"),
            &[Some(1.0), Some(0.0), None, Some(-5.0), Some(99.0)],
        ),
        Column::new(
            PlSmallStr::from("city"),
            &["Jakarta", "Bandung", "Medan", "Jakarta", "Surabaya"],
        ),
    ])
    .unwrap();
    Dataset::from_dataframe("Survey", df).unwrap()
}

#[test]
fn dataset_integrity_and_mutations() {
    let bad_df =
        DataFrame::new_infer_height(vec![Column::new(PlSmallStr::from("1bad"), &[1i64, 2])])
            .unwrap();
    assert!(matches!(
        Dataset::from_dataframe("Bad", bad_df),
        Err(StatError::InvalidVariableName { .. })
    ));

    let mut ds = build_sample_dataset();
    assert_eq!(
        ds.variable_names(),
        vec!["id", "score", "grp", "wt", "flt", "city"]
    );

    ds.set_weight(Some("wt".into())).unwrap();
    ds.set_filter(Some("flt".into())).unwrap();
    ds.set_split_file(SplitFileConfig::CompareGroups(vec!["grp".into()]))
        .unwrap();
    ds.add_multiple_response_set(MultipleResponseSet {
        name: "$items".into(),
        label: Some("Items".into()),
        set_type: MultipleResponseType::Dichotomy {
            counted_value: ValueKey::num(1.0),
        },
        variables: vec!["id".into(), "grp".into()],
    })
    .unwrap();

    // Rename `grp` -> `group_code` and check exact column order + cascade.
    ds.rename_variable("grp", "group_code").unwrap();
    assert_eq!(
        ds.variable_names(),
        vec!["id", "score", "group_code", "wt", "flt", "city"]
    );
    let df_cols: Vec<&str> = ds
        .dataframe()
        .get_column_names()
        .into_iter()
        .map(|s| s.as_str())
        .collect();
    assert_eq!(
        df_cols,
        vec!["id", "score", "group_code", "wt", "flt", "city"]
    );
    assert_eq!(
        ds.split_file(),
        &SplitFileConfig::CompareGroups(vec!["group_code".into()])
    );
    assert_eq!(
        ds.multiple_response_sets()["$items"].variables,
        vec!["id", "group_code"]
    );

    // Rename weight and filter too.
    ds.rename_variable("wt", "weight_col").unwrap();
    ds.rename_variable("flt", "filter_col").unwrap();
    assert_eq!(ds.weight_variable(), Some("weight_col"));
    assert_eq!(ds.filter_variable(), Some("filter_col"));

    // Add a variable.
    let extra = Series::new(PlSmallStr::from("extra"), &[1.0, 2.0, 3.0, 4.0, 5.0]);
    ds.add_variable(extra, VariableMetadata::new_numeric("extra").unwrap())
        .unwrap();
    assert_eq!(ds.var_count(), 7);

    // Remove variables and verify cascade cleanup.
    ds.remove_variable("weight_col").unwrap();
    assert_eq!(ds.weight_variable(), None);
    ds.remove_variable("filter_col").unwrap();
    assert_eq!(ds.filter_variable(), None);
    ds.remove_variable("group_code").unwrap();
    assert_eq!(ds.split_file(), &SplitFileConfig::Off);
    assert!(ds.multiple_response_sets().is_empty());

    // Reorder variables.
    let new_order = vec!["city".into(), "extra".into(), "score".into(), "id".into()];
    ds.reorder_variables(&new_order).unwrap();
    assert_eq!(ds.variable_names(), vec!["city", "extra", "score", "id"]);
    assert!(ds.reorder_variables(&["city".into()]).is_err());

    // update_metadata rejects direct rename and invalid metadata.
    assert!(ds
        .update_metadata("score", |m| {
            m.name = "renamed".into();
            Ok(())
        })
        .is_err());
    assert!(ds
        .update_metadata("score", |m| {
            m.width = 0;
            Ok(())
        })
        .is_err());
    ds.update_metadata("score", |m| {
        m.label = Some("Test score".into());
        Ok(())
    })
    .unwrap();
    assert_eq!(
        ds.get_variable("score").unwrap().label.as_deref(),
        Some("Test score")
    );
}

// ---------------------------------------------------------------------------
// 4. Data extraction with filter, weight & missing
// ---------------------------------------------------------------------------

#[test]
fn data_extraction_with_filter_weight_and_missing() {
    let mut ds = build_sample_dataset();
    ds.update_metadata("score", |m| {
        m.missing_values = MissingValues::DiscreteNumeric(vec![OrderedFloat(-9.0)]);
        Ok(())
    })
    .unwrap();
    ds.update_metadata("flt", |m| {
        m.missing_values = MissingValues::DiscreteNumeric(vec![OrderedFloat(99.0)]);
        Ok(())
    })
    .unwrap();
    ds.update_metadata("wt", |m| {
        m.missing_values = MissingValues::DiscreteNumeric(vec![OrderedFloat(1.5)]);
        Ok(())
    })
    .unwrap();

    ds.set_filter(Some("flt".into())).unwrap();
    ds.set_weight(Some("wt".into())).unwrap();

    // flt values: [1.0, 0.0, None, -5.0, 99.0(user-missing)]
    // active:     [true, false, false, true, false]
    let mask = ds.active_row_mask().unwrap();
    assert_eq!(mask, vec![true, false, false, true, false]);

    // score values: [10.0, -9.0(UM), None, 20.0, 30.0]
    assert_eq!(
        ds.extract_valid_f64("score", false, false).unwrap(),
        vec![Some(10.0), None, None, Some(20.0), Some(30.0)]
    );
    assert_eq!(
        ds.extract_valid_f64("score", true, false).unwrap(),
        vec![Some(10.0), Some(-9.0), None, Some(20.0), Some(30.0)]
    );
    assert_eq!(
        ds.extract_valid_f64("score", false, true).unwrap(),
        vec![Some(10.0), None, None, Some(20.0), None]
    );

    // wt values: [1.0, 2.0, 0.0(<=0), -2.5(<=0), 1.5(UM)]
    assert_eq!(
        ds.extract_weights(false).unwrap().unwrap(),
        vec![Some(1.0), Some(2.0), None, None, None]
    );
    assert_eq!(
        ds.extract_weights(true).unwrap().unwrap(),
        vec![Some(1.0), None, None, None, None]
    );
}

// ---------------------------------------------------------------------------
// 5. Virtual scrolling (slice_page)
// ---------------------------------------------------------------------------

#[test]
fn virtual_scrolling_slice_page() {
    let mut ds = build_sample_dataset();
    ds.update_metadata("score", |m| {
        m.missing_values = MissingValues::DiscreteNumeric(vec![OrderedFloat(-9.0)]);
        m.value_labels.insert(ValueKey::num(10.0), "Low");
        m.value_labels.insert(ValueKey::num(-9.0), "Refused");
        Ok(())
    })
    .unwrap();

    // Normal page
    let p1 = ds.slice_page(0, 3, false).unwrap();
    assert_eq!(p1.total_rows, 5);
    assert_eq!(p1.total_cols, 6);
    assert_eq!(p1.rows.len(), 3);
    assert!(matches!(
        &p1.rows[0][1],
        CellDisplayValue::Numeric {
            raw,
            is_user_missing: false,
            ..
        } if (*raw - 10.0).abs() < 1e-12
    ));
    assert!(matches!(
        &p1.rows[1][1],
        CellDisplayValue::Numeric {
            raw,
            is_user_missing: true,
            ..
        } if (*raw + 9.0).abs() < 1e-12
    ));
    assert_eq!(p1.rows[2][1], CellDisplayValue::SystemMissing);

    // Same page with value labels enabled
    let p1_lbl = ds.slice_page(0, 3, true).unwrap();
    assert_eq!(
        p1_lbl.rows[0][1],
        CellDisplayValue::Labeled {
            raw: ValueKey::num(10.0),
            label: "Low".into(),
            is_user_missing: false,
        }
    );
    assert_eq!(
        p1_lbl.rows[1][1],
        CellDisplayValue::Labeled {
            raw: ValueKey::num(-9.0),
            label: "Refused".into(),
            is_user_missing: true,
        }
    );

    // Partial last page
    let p2 = ds.slice_page(3, 4, false).unwrap();
    assert_eq!(p2.rows.len(), 2);

    // Out-of-bounds offset
    let p_oob = ds.slice_page(100, 10, false).unwrap();
    assert!(p_oob.rows.is_empty());
}

// ---------------------------------------------------------------------------
// 6. JSON roundtrip for ValueLabels, PivotTable & ProcedureOutput
// ---------------------------------------------------------------------------

#[test]
fn json_roundtrip_metadata_and_output() {
    let mut num_meta = VariableMetadata::new_numeric("satisfaction").unwrap();
    num_meta.value_labels.insert(ValueKey::num(1.0), "Low");
    num_meta.value_labels.insert(ValueKey::num(5.0), "High");
    let num_json = serde_json::to_string(&num_meta).unwrap();
    let num_back: VariableMetadata = serde_json::from_str(&num_json).unwrap();
    assert_eq!(num_back, num_meta);

    let mut str_meta = VariableMetadata::new_string("code", 4).unwrap();
    str_meta.value_labels.insert(ValueKey::str("Y"), "Yes");
    str_meta.value_labels.insert(ValueKey::str("N"), "No");
    let str_json = serde_json::to_string(&str_meta).unwrap();
    let str_back: VariableMetadata = serde_json::from_str(&str_json).unwrap();
    assert_eq!(str_back, str_meta);

    let mut table = PivotTable::new_simple_2d(
        "Descriptive Statistics",
        "Variable",
        vec!["score".into()],
        "Statistic",
        vec!["N".into(), "Mean".into()],
        vec![vec![
            CellValue::Integer(3),
            CellValue::Number {
                value: 20.0,
                decimals: 2,
            },
        ]],
    )
    .unwrap();
    table.add_footnote("a", "Listwise valid N");
    let ascii = table.to_plain_text();
    assert!(ascii.contains("Descriptive Statistics"));
    assert!(ascii.contains("20.00"));
    assert!(ascii.contains("Listwise valid N"));

    let mut out = ProcedureOutput::new("test.mean", "Mean Summary");
    out.push_item(OutputItem::Title("Mean Summary".into()));
    out.push_item(OutputItem::PivotTable(table));
    let out_json = serde_json::to_string(&out).unwrap();
    let out_back: ProcedureOutput = serde_json::from_str(&out_json).unwrap();
    assert_eq!(out_back, out);
}

// ---------------------------------------------------------------------------
// 7. Plugin trait & ProcedureRegistry
// ---------------------------------------------------------------------------

struct MeanSummaryProcedure;

impl StatisticalProcedure for MeanSummaryProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "test.mean_summary".into(),
            name: "Mean Summary".into(),
            category: ProcedureCategory::DescriptiveStatistics,
            description: "Computes N and arithmetic mean for numeric variables.".into(),
            version: "0.1.0".into(),
            supports_split_file: false,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let vars = params.require_string_list("variables", true)?;
        for v in vars {
            let meta = dataset
                .get_variable(v)
                .ok_or_else(|| StatError::VariableNotFound(v.clone()))?;
            if !meta.var_type.is_numeric() {
                return Err(StatError::TypeMismatch {
                    variable: v.clone(),
                    expected: "numeric".into(),
                    found: "string".into(),
                });
            }
        }
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let vars = params.require_string_list("variables", true)?;
        let include_um = ctx.missing_handling == MissingValueHandling::IncludeUserMissing;

        let mut rows = Vec::with_capacity(vars.len());
        for (i, v) in vars.iter().enumerate() {
            if ctx.is_cancelled() {
                return Err(StatError::Cancelled);
            }
            ctx.report_progress((i + 1) as f32 / vars.len() as f32, v);
            let vals: Vec<f64> = dataset
                .extract_valid_f64(v, include_um, true)?
                .into_iter()
                .flatten()
                .collect();
            let n = vals.len() as i64;
            let mean_cell = if vals.is_empty() {
                CellValue::Missing
            } else {
                let mean = vals.iter().sum::<f64>() / vals.len() as f64;
                CellValue::Number {
                    value: mean,
                    decimals: 2,
                }
            };
            rows.push(vec![CellValue::Integer(n), mean_cell]);
        }

        let table = PivotTable::new_simple_2d(
            "Mean Summary",
            "Variable",
            vars.to_vec(),
            "Statistic",
            vec!["N".into(), "Mean".into()],
            rows,
        )?;
        let mut out = ProcedureOutput::new("test.mean_summary", "Mean Summary");
        out.push_item(OutputItem::PivotTable(table));
        Ok(out)
    }
}

#[test]
fn procedure_registry_lifecycle() {
    let mut reg = ProcedureRegistry::new();
    reg.register(Arc::new(MeanSummaryProcedure)).unwrap();
    assert!(matches!(
        reg.register(Arc::new(MeanSummaryProcedure)),
        Err(StatError::DuplicateProcedureId(id)) if id == "test.mean_summary"
    ));

    assert_eq!(
        reg.list_by_category(ProcedureCategory::DescriptiveStatistics)
            .len(),
        1
    );
    assert!(reg
        .list_by_category(ProcedureCategory::BayesianStatistics)
        .is_empty());

    let mut ds = build_sample_dataset();
    ds.update_metadata("score", |m| {
        m.missing_values = MissingValues::DiscreteNumeric(vec![OrderedFloat(-9.0)]);
        Ok(())
    })
    .unwrap();

    let ctx = ExecutionContext::default();

    // Missing parameter -> InvalidParameter
    assert!(matches!(
        reg.run("test.mean_summary", &mut ds, &ProcedureParams::new(), &ctx),
        Err(StatError::InvalidParameter { .. })
    ));

    // Unknown procedure -> ProcedureNotFound
    assert!(matches!(
        reg.run("does.not.exist", &mut ds, &ProcedureParams::new(), &ctx),
        Err(StatError::ProcedureNotFound(_))
    ));

    // Cancelled -> Cancelled
    let cancelled = ExecutionContext::default();
    cancelled.cancel();
    let params = ProcedureParams::new()
        .with_param("variables", ParamValue::StringList(vec!["score".into()]));
    assert!(matches!(
        reg.run("test.mean_summary", &mut ds, &params, &cancelled),
        Err(StatError::Cancelled)
    ));

    // Successful run: valid `score` values are [10.0, 20.0, 30.0] -> N = 3, Mean = 20.00
    let out = reg
        .run("test.mean_summary", &mut ds, &params, &ctx)
        .unwrap();
    let table = out.pivot_tables().next().unwrap();
    assert_eq!(
        table.get_cell(&[0, 0]).unwrap().value,
        CellValue::Integer(3)
    );
    assert_eq!(
        table.get_cell(&[0, 1]).unwrap().value,
        CellValue::Number {
            value: 20.0,
            decimals: 2
        }
    );
}
