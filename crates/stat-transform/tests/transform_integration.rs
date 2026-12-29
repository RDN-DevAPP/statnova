//! Comprehensive integration tests for `stat-transform` (Stage 5).

use ordered_float::OrderedFloat;
use polars::prelude::{Column, DataFrame, PlSmallStr};
use stat_core::prelude::{
    Dataset, MeasureLevel, MissingValues, SplitFileConfig, ValueKey, VariableMetadata,
};
use stat_transform::*;

fn build_sample_ds() -> Dataset {
    let df = DataFrame::new_infer_height(vec![
        Column::new(PlSmallStr::from("id"), &[1.0f64, 2.0, 3.0, 4.0, 5.0, 6.0]),
        Column::new(PlSmallStr::from("grp"), &[1.0f64, 1.0, 1.0, 2.0, 2.0, 2.0]),
        Column::new(
            PlSmallStr::from("x1"),
            &[
                Some(10.0),
                Some(20.0),
                None,
                Some(40.0),
                Some(50.0),
                Some(99.0),
            ],
        ),
        Column::new(
            PlSmallStr::from("x2"),
            &[
                Some(20.0),
                Some(20.0),
                Some(30.0),
                Some(40.0),
                None,
                Some(60.0),
            ],
        ),
        Column::new(
            PlSmallStr::from("city"),
            &[
                "Bandung", "Jakarta", "Bandung", "Surabaya", "Jakarta", "Medan",
            ],
        ),
    ])
    .unwrap();
    let mut ds = Dataset::from_dataframe("TestDS", df).unwrap();
    ds.update_metadata("x1", |m| {
        m.missing_values = MissingValues::DiscreteNumeric(vec![OrderedFloat(99.0)]);
        Ok(())
    })
    .unwrap();
    ds
}

#[test]
fn expr_precedence_three_valued_logic_functions_and_seed() {
    let ds = build_sample_ds();

    // Operator precedence: 2 + 3 * 4 ** 2 == 50
    let ast = parse_expression("2 + 3 * 4 ** 2").unwrap();
    let vals = evaluate_expression(&ds, &ast, None).unwrap();
    assert_eq!(vals[0], EvalValue::Number(50.0));

    // Three-valued logic
    let ast_and = parse_expression("FALSE AND SYSMIS").unwrap();
    assert_eq!(
        evaluate_expression(&ds, &ast_and, None).unwrap()[0],
        EvalValue::Bool(false)
    );
    let ast_or = parse_expression("TRUE OR SYSMIS").unwrap();
    assert_eq!(
        evaluate_expression(&ds, &ast_or, None).unwrap()[0],
        EvalValue::Bool(true)
    );
    let ast_tm = parse_expression("TRUE AND SYSMIS").unwrap();
    assert_eq!(
        evaluate_expression(&ds, &ast_tm, None).unwrap()[0],
        EvalValue::Missing
    );

    // Math functions
    let ast_math = parse_expression("SQRT(16) + MOD(17, 5) + RND(LN(EXP(3)))").unwrap();
    assert_eq!(
        evaluate_expression(&ds, &ast_math, None).unwrap()[0],
        EvalValue::Number(9.0)
    );

    // Row-wise MEAN.2 vs MEAN.3
    let ast_m2 = parse_expression("MEAN.2(10, 20, SYSMIS)").unwrap();
    assert_eq!(
        evaluate_expression(&ds, &ast_m2, None).unwrap()[0],
        EvalValue::Number(15.0)
    );
    let ast_m3 = parse_expression("MEAN.3(10, 20, SYSMIS)").unwrap();
    assert_eq!(
        evaluate_expression(&ds, &ast_m3, None).unwrap()[0],
        EvalValue::Missing
    );

    // 1-based SUBSTR & CONCAT
    let ast_str = parse_expression("CONCAT(SUBSTR('StatNova', 5, 4), '_v5')").unwrap();
    assert_eq!(
        evaluate_expression(&ds, &ast_str, None).unwrap()[0],
        EvalValue::String("Nova_v5".into())
    );

    // User-missing vs SYSMIS vs VALUE on row 5 (x1 = 99 is user-missing)
    let ast_sys = parse_expression("SYSMIS(x1)").unwrap();
    let ast_mis = parse_expression("MISSING(x1)").unwrap();
    let ast_val = parse_expression("VALUE(x1)").unwrap();
    assert_eq!(
        evaluate_expression(&ds, &ast_sys, None).unwrap()[5],
        EvalValue::Bool(false)
    );
    assert_eq!(
        evaluate_expression(&ds, &ast_mis, None).unwrap()[5],
        EvalValue::Bool(true)
    );
    assert_eq!(
        evaluate_expression(&ds, &ast_val, None).unwrap()[5],
        EvalValue::Number(99.0)
    );

    // Deterministic RV.NORMAL with same seed
    let ast_rv = parse_expression("RV.NORMAL(100, 15)").unwrap();
    let r1 = evaluate_expression(&ds, &ast_rv, Some(42)).unwrap();
    let r2 = evaluate_expression(&ds, &ast_rv, Some(42)).unwrap();
    assert_eq!(r1, r2);
}

#[test]
fn compute_count_shift_and_replace_missing() {
    let mut ds = build_sample_ds();

    // Compute with IF condition
    compute_variable(
        &mut ds,
        &ComputeConfig {
            target_variable: "total_x".into(),
            target_label: Some("Total X1+X2".into()),
            target_type: None,
            expression: "SUM(x1, x2)".into(),
            if_condition: Some("grp = 1".into()),
            random_seed: None,
        },
    )
    .unwrap();
    let tot = ds.extract_valid_f64("total_x", true, false).unwrap();
    assert_eq!(
        tot,
        vec![Some(30.0), Some(40.0), Some(30.0), None, None, None]
    );

    // Count Values within Cases
    count_values_within_cases(
        &mut ds,
        &CountValuesConfig {
            target_variable: "cnt_20_40".into(),
            target_label: None,
            source_variables: vec!["x1".into(), "x2".into()],
            criteria: vec![
                CountCriterion::Range {
                    low: 20.0,
                    high: 40.0,
                },
                CountCriterion::SysMis,
            ],
            if_condition: None,
        },
    )
    .unwrap();
    let cnt = ds.extract_valid_f64("cnt_20_40", true, false).unwrap();
    assert_eq!(cnt[0], Some(1.0)); // x2=20
    assert_eq!(cnt[1], Some(2.0)); // x1=20, x2=20
    assert_eq!(cnt[2], Some(2.0)); // x1=sysmis, x2=30

    // Shift Values: Lag(1) & Lead(1)
    shift_values(
        &mut ds,
        &ShiftValuesConfig {
            source_variable: "id".into(),
            target_variable: "id_lag1".into(),
            direction: ShiftDirection::Lag(1),
            target_label: None,
        },
    )
    .unwrap();
    shift_values(
        &mut ds,
        &ShiftValuesConfig {
            source_variable: "id".into(),
            target_variable: "id_lead1".into(),
            direction: ShiftDirection::Lead(1),
            target_label: None,
        },
    )
    .unwrap();
    assert_eq!(
        ds.extract_valid_f64("id_lag1", true, false).unwrap(),
        vec![None, Some(1.0), Some(2.0), Some(3.0), Some(4.0), Some(5.0)]
    );
    assert_eq!(
        ds.extract_valid_f64("id_lead1", true, false).unwrap(),
        vec![Some(2.0), Some(3.0), Some(4.0), Some(5.0), Some(6.0), None]
    );

    // Replace Missing Values: LinearInterpolation on [10, null, 30] -> 20
    let df_m = DataFrame::new_infer_height(vec![Column::new(
        PlSmallStr::from("y"),
        &[Some(10.0f64), None, Some(30.0)],
    )])
    .unwrap();
    let mut ds_m = Dataset::from_dataframe("Interp", df_m).unwrap();
    replace_missing_values(
        &mut ds_m,
        &ReplaceMissingConfig {
            entries: vec![
                ReplaceMissingEntry {
                    source_variable: "y".into(),
                    target_variable: Some("y_lint".into()),
                    method: ReplaceMissingMethod::LinearInterpolation,
                },
                ReplaceMissingEntry {
                    source_variable: "y".into(),
                    target_variable: Some("y_mean".into()),
                    method: ReplaceMissingMethod::SeriesMean,
                },
                ReplaceMissingEntry {
                    source_variable: "y".into(),
                    target_variable: Some("y_trend".into()),
                    method: ReplaceMissingMethod::LinearTrendAtPoint,
                },
            ],
        },
    )
    .unwrap();
    assert_eq!(
        ds_m.extract_valid_f64("y_lint", true, false).unwrap(),
        vec![Some(10.0), Some(20.0), Some(30.0)]
    );
    assert_eq!(
        ds_m.extract_valid_f64("y_mean", true, false).unwrap(),
        vec![Some(10.0), Some(20.0), Some(30.0)]
    );
    assert_eq!(
        ds_m.extract_valid_f64("y_trend", true, false).unwrap(),
        vec![Some(10.0), Some(20.0), Some(30.0)]
    );
}

#[test]
fn recode_auto_recode_dummies_visual_and_optimal_binning() {
    let mut ds = build_sample_ds();

    // Recode into Different
    recode_into_different(
        &mut ds,
        &RecodeDifferentConfig {
            mappings: vec![RecodeDiffMapping {
                source_variable: "x1".into(),
                target_variable: "x1_cat".into(),
                target_label: Some("X1 Grouped".into()),
            }],
            rules: vec![
                RecodeRule {
                    old: OldValueSpec::SystemMissing,
                    new: NewValueSpec::Value {
                        value: ValueKey::num(99.0),
                    },
                },
                RecodeRule {
                    old: OldValueSpec::LowestThru { high: 25.0 },
                    new: NewValueSpec::Value {
                        value: ValueKey::num(1.0),
                    },
                },
                RecodeRule {
                    old: OldValueSpec::ThruHighest { low: 26.0 },
                    new: NewValueSpec::Value {
                        value: ValueKey::num(2.0),
                    },
                },
                RecodeRule {
                    old: OldValueSpec::Else,
                    new: NewValueSpec::Value {
                        value: ValueKey::num(0.0),
                    },
                },
            ],
            output_type: None,
            if_condition: None,
        },
    )
    .unwrap();
    assert_eq!(
        ds.extract_valid_f64("x1_cat", true, false).unwrap(),
        vec![
            Some(1.0),
            Some(1.0),
            Some(99.0),
            Some(2.0),
            Some(2.0),
            Some(2.0)
        ]
    );

    // Recode into Same
    recode_into_same(
        &mut ds,
        &RecodeSameConfig {
            variables: vec!["x1_cat".into()],
            rules: vec![RecodeRule {
                old: OldValueSpec::Value {
                    value: ValueKey::num(99.0),
                },
                new: NewValueSpec::SystemMissing,
            }],
            if_condition: None,
        },
    )
    .unwrap();
    assert_eq!(
        ds.extract_valid_f64("x1_cat", true, false).unwrap()[2],
        None
    );

    // Automatic Recode on String column
    automatic_recode(
        &mut ds,
        &AutoRecodeConfig {
            mappings: vec![AutoRecodeMapping {
                source_variable: "city".into(),
                target_variable: "city_code".into(),
            }],
            order: AutoRecodeOrder::Ascending,
            treat_blank_string_as_missing: true,
            same_scheme_for_all_vars: false,
        },
    )
    .unwrap();
    let city_meta = ds.get_variable("city_code").unwrap();
    assert_eq!(city_meta.value_labels.get_f64(1.0), Some("Bandung"));
    assert_eq!(city_meta.value_labels.get_f64(2.0), Some("Jakarta"));
    assert_eq!(city_meta.value_labels.get_f64(3.0), Some("Medan"));
    assert_eq!(city_meta.value_labels.get_f64(4.0), Some("Surabaya"));

    // Dummy Variables (all vs drop_first_reference)
    let rep_all = create_dummy_variables(
        &mut ds,
        &DummyVarsConfig {
            variables: vec!["grp".into()],
            root_names: vec!["d_all".into()],
            drop_first_reference: false,
        },
    )
    .unwrap();
    assert_eq!(rep_all.created_variables.len(), 2);

    let rep_drop = create_dummy_variables(
        &mut ds,
        &DummyVarsConfig {
            variables: vec!["grp".into()],
            root_names: vec!["d_ref".into()],
            drop_first_reference: true,
        },
    )
    .unwrap();
    assert_eq!(rep_drop.created_variables.len(), 1);

    // Visual Binning (Custom Cutpoints + Value Labels)
    visual_binning(
        &mut ds,
        &VisualBinningConfig {
            source_variable: "x2".into(),
            target_variable: "x2_bin".into(),
            target_label: None,
            method: BinningMethod::CustomCutpoints {
                cutpoints: vec![25.0, 45.0],
            },
            upper_endpoint: UpperEndpointMode::UpperIncluded,
            reverse_order: false,
        },
    )
    .unwrap();
    let bin_meta = ds.get_variable("x2_bin").unwrap();
    assert_eq!(bin_meta.value_labels.len(), 3);
    assert_eq!(
        ds.extract_valid_f64("x2_bin", true, false).unwrap(),
        vec![Some(1.0), Some(1.0), Some(2.0), Some(2.0), None, Some(3.0)]
    );

    // Optimal Binning (MDLP separating two clear classes)
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    for i in 0..20 {
        xs.push(10.0 + i as f64);
        ys.push(0.0f64);
    }
    for i in 0..20 {
        xs.push(80.0 + i as f64);
        ys.push(1.0f64);
    }
    let df_opt = DataFrame::new_infer_height(vec![
        Column::new(PlSmallStr::from("feat"), &xs),
        Column::new(PlSmallStr::from("cls"), &ys),
    ])
    .unwrap();
    let mut ds_opt = Dataset::from_dataframe("OptBin", df_opt).unwrap();
    let opt_rep = optimal_binning(
        &mut ds_opt,
        &OptimalBinningConfig {
            source_variable: "feat".into(),
            guide_variable: "cls".into(),
            target_variable: "feat_opt".into(),
            target_label: None,
            min_bin_size: 5,
            max_bins: 5,
        },
    )
    .unwrap();
    let details = opt_rep.details.unwrap();
    assert_eq!(details["num_bins"].as_u64(), Some(2));
    let cps = details["cutpoints"].as_array().unwrap();
    let cp = cps[0].as_f64().unwrap();
    assert!(cp > 29.0 && cp < 80.0, "unexpected MDLP cutpoint {cp}");
}

#[test]
fn rank_cases_ties_ntiles_groups_and_blom_normal_scores() {
    let df = DataFrame::new_infer_height(vec![
        Column::new(PlSmallStr::from("g"), &[1.0f64, 1.0, 1.0, 1.0, 2.0, 2.0]),
        Column::new(
            PlSmallStr::from("v"),
            &[10.0f64, 20.0, 20.0, 40.0, 100.0, 50.0],
        ),
    ])
    .unwrap();
    let mut ds = Dataset::from_dataframe("RankTest", df).unwrap();

    rank_cases(
        &mut ds,
        &RankCasesConfig {
            variables: vec!["v".into()],
            by_variables: vec!["g".into()],
            direction: RankDirection::SmallestToLargest,
            ties: TieMethod::Mean,
            score_types: vec![
                RankScoreType::Rank,
                RankScoreType::Ntiles { groups: 4 },
                RankScoreType::NormalScores {
                    formula: ProportionFormula::Blom,
                },
            ],
        },
    )
    .unwrap();

    let rv = ds.extract_valid_f64("Rv", true, false).unwrap();
    assert_eq!(
        rv,
        vec![
            Some(1.0),
            Some(2.5),
            Some(2.5),
            Some(4.0),
            Some(2.0),
            Some(1.0)
        ]
    );

    // Verify Blom normal score accuracy for rank 1 of n=4: p = (1 - 0.375) / 4.25 = 0.1470588235 -> Phi^-1(p) ~= -1.04913
    let ns = ds.extract_valid_f64("NSv", true, false).unwrap();
    let p_expected = (1.0 - 0.375) / 4.25;
    let z_expected = norm_inv(p_expected).unwrap();
    assert!((ns[0].unwrap() - z_expected).abs() < 1e-8);
    assert!((ns[0].unwrap() - (-1.049_129_9)).abs() < 1e-4);
}

#[test]
fn sort_transpose_merge_restructure_and_aggregate() {
    let mut ds = build_sample_ds();

    // Sort Cases multi-key
    sort_cases(
        &mut ds,
        &[
            SortKey {
                variable: "grp".into(),
                descending: true,
            },
            SortKey {
                variable: "id".into(),
                descending: false,
            },
        ],
    )
    .unwrap();
    assert_eq!(
        ds.extract_valid_f64("id", true, false).unwrap(),
        vec![
            Some(4.0),
            Some(5.0),
            Some(6.0),
            Some(1.0),
            Some(2.0),
            Some(3.0)
        ]
    );

    // Sort Variables by name ascending
    sort_variables(&mut ds, SortVariableBy::Name, false).unwrap();
    assert_eq!(ds.variable_names(), vec!["city", "grp", "id", "x1", "x2"]);

    // Transpose 3x2 -> 2x3 + CASE_LBL
    let df_t = DataFrame::new_infer_height(vec![
        Column::new(PlSmallStr::from("a"), &[1.0f64, 2.0, 3.0]),
        Column::new(PlSmallStr::from("b"), &[4.0f64, 5.0, 6.0]),
    ])
    .unwrap();
    let ds_t = Dataset::from_dataframe("T", df_t).unwrap();
    let tr = transpose_dataset(
        &ds_t,
        &TransposeConfig {
            variables: vec!["a".into(), "b".into()],
            name_variable: None,
            new_dataset_name: Some("Transposed".into()),
        },
    )
    .unwrap();
    assert_eq!(tr.row_count(), 2);
    assert_eq!(tr.var_count(), 4); // CASE_LBL + VAR001..VAR003
    assert_eq!(
        tr.extract_valid_str("CASE_LBL", true, false).unwrap(),
        vec![Some("a".into()), Some("b".into())]
    );
    assert_eq!(
        tr.extract_valid_f64("VAR002", true, false).unwrap(),
        vec![Some(2.0), Some(5.0)]
    );

    // Merge Add Cases
    let df1 = DataFrame::new_infer_height(vec![
        Column::new(PlSmallStr::from("id"), &[1.0f64, 2.0]),
        Column::new(PlSmallStr::from("val"), &[10.0f64, 20.0]),
    ])
    .unwrap();
    let df2 = DataFrame::new_infer_height(vec![
        Column::new(PlSmallStr::from("id"), &[3.0f64]),
        Column::new(PlSmallStr::from("val"), &[30.0f64]),
        Column::new(PlSmallStr::from("extra"), &[99.0f64]),
    ])
    .unwrap();
    let d1 = Dataset::from_dataframe("D1", df1).unwrap();
    let d2 = Dataset::from_dataframe("D2", df2).unwrap();
    let added = merge_add_cases(
        &d1,
        &d2,
        &AddCasesConfig {
            include_unpaired: true,
            source_indicator_var: Some("src".into()),
            new_dataset_name: None,
        },
    )
    .unwrap();
    assert_eq!(added.row_count(), 3);
    assert_eq!(
        added.extract_valid_f64("extra", true, false).unwrap(),
        vec![None, None, Some(99.0)]
    );
    assert_eq!(
        added.extract_valid_f64("src", true, false).unwrap(),
        vec![Some(0.0), Some(0.0), Some(1.0)]
    );

    // Merge Add Variables (ManyToOne lookup table)
    let df_orders = DataFrame::new_infer_height(vec![
        Column::new(PlSmallStr::from("dept"), &[1.0f64, 2.0, 1.0]),
        Column::new(PlSmallStr::from("sales"), &[100.0f64, 200.0, 150.0]),
    ])
    .unwrap();
    let df_lookup = DataFrame::new_infer_height(vec![
        Column::new(PlSmallStr::from("dept"), &[1.0f64, 2.0]),
        Column::new(PlSmallStr::from("dept_name"), &["Alpha", "Beta"]),
    ])
    .unwrap();
    let orders = Dataset::from_dataframe("Orders", df_orders).unwrap();
    let lookup = Dataset::from_dataframe("Lookup", df_lookup).unwrap();
    let joined = merge_add_variables(
        &orders,
        &lookup,
        &AddVariablesConfig {
            mode: MergeJoinMode::ManyToOneSecondaryTable,
            key_variables: vec!["dept".into()],
            keep_primary_on_conflict: true,
            conflict_suffix: None,
            new_dataset_name: None,
        },
    )
    .unwrap();
    assert_eq!(
        joined.extract_valid_str("dept_name", true, false).unwrap(),
        vec![
            Some("Alpha".into()),
            Some("Beta".into()),
            Some("Alpha".into())
        ]
    );

    // Restructure Wide -> Long -> Wide roundtrip
    let df_wide = DataFrame::new_infer_height(vec![
        Column::new(PlSmallStr::from("subj"), &[1.0f64, 2.0]),
        Column::new(PlSmallStr::from("t1"), &[10.0f64, 20.0]),
        Column::new(PlSmallStr::from("t2"), &[15.0f64, 25.0]),
    ])
    .unwrap();
    let wide = Dataset::from_dataframe("Wide", df_wide).unwrap();
    let long = restructure_wide_to_long(
        &wide,
        &WideToLongConfig {
            id_variable: None,
            fixed_variables: vec!["subj".into()],
            groups: vec![WideToLongGroup {
                target_variable: "score".into(),
                source_variables: vec!["t1".into(), "t2".into()],
            }],
            index_variable: "time".into(),
            use_source_var_names_as_index: false,
            drop_empty_rows: false,
            new_dataset_name: None,
        },
    )
    .unwrap();
    assert_eq!(long.row_count(), 4);
    let back_wide = restructure_long_to_wide(
        &long,
        &LongToWideConfig {
            id_variables: vec!["subj".into()],
            index_variable: "time".into(),
            value_variables: vec!["score".into()],
            new_dataset_name: None,
        },
    )
    .unwrap();
    assert_eq!(back_wide.row_count(), 2);
    assert_eq!(
        back_wide.extract_valid_f64("score.1", true, false).unwrap(),
        vec![Some(10.0), Some(20.0)]
    );
    assert_eq!(
        back_wide.extract_valid_f64("score.2", true, false).unwrap(),
        vec![Some(15.0), Some(25.0)]
    );

    // Aggregate: AddToActiveDataset + CreateNewDataset
    let mut agg_ds = orders.clone();
    aggregate_dataset(
        &mut agg_ds,
        &AggregateConfig {
            break_variables: vec!["dept".into()],
            aggregations: vec![AggregateSpec {
                source_variable: "sales".into(),
                target_variable: "sales_mean".into(),
                func: AggregateFunc::Mean,
                target_label: None,
            }],
            output_mode: AggregateOutputMode::AddToActiveDataset,
        },
    )
    .unwrap();
    assert_eq!(
        agg_ds.extract_valid_f64("sales_mean", true, false).unwrap(),
        vec![Some(125.0), Some(200.0), Some(125.0)]
    );

    let agg_new = aggregate_dataset(
        &mut agg_ds,
        &AggregateConfig {
            break_variables: vec!["dept".into()],
            aggregations: vec![
                AggregateSpec {
                    source_variable: "sales".into(),
                    target_variable: "sales_sum".into(),
                    func: AggregateFunc::Sum,
                    target_label: None,
                },
                AggregateSpec {
                    source_variable: "sales".into(),
                    target_variable: "sales_n".into(),
                    func: AggregateFunc::ValidN,
                    target_label: None,
                },
            ],
            output_mode: AggregateOutputMode::CreateNewDataset {
                name: "DeptSummary".into(),
            },
        },
    )
    .unwrap();
    let sum_ds = agg_new.new_dataset.unwrap();
    assert_eq!(sum_ds.row_count(), 2);
    assert_eq!(
        sum_ds.extract_valid_f64("sales_sum", true, false).unwrap(),
        vec![Some(250.0), Some(200.0)]
    );
    assert_eq!(
        sum_ds.extract_valid_f64("sales_n", true, false).unwrap(),
        vec![Some(2.0), Some(1.0)]
    );
}

#[test]
fn cases_validation_and_adp_pipelines() {
    // 1. Split File, Select Cases, Weight Cases
    let mut ds = build_sample_ds();
    apply_split_file(
        &mut ds,
        SplitFileConfig::CompareGroups(vec!["grp".into()]),
        true,
    )
    .unwrap();
    assert_eq!(
        ds.split_file(),
        &SplitFileConfig::CompareGroups(vec!["grp".into()])
    );

    let sel_filter = apply_select_cases(
        &mut ds,
        &SelectCasesConfig {
            method: SelectionMethod::IfCondition {
                expression: "grp = 2".into(),
            },
            output: UnselectedBehavior::FilterOut,
        },
    )
    .unwrap();
    assert!(sel_filter.new_dataset.is_none());
    assert_eq!(ds.filter_variable(), Some("filter_$"));
    assert_eq!(
        ds.active_row_mask().unwrap(),
        vec![false, false, false, true, true, true]
    );
    let filter_meta = ds.get_variable("filter_$").unwrap();
    assert_eq!(filter_meta.value_labels.get_f64(1.0), Some("Selected"));

    let sel_copy = apply_select_cases(
        &mut ds,
        &SelectCasesConfig {
            method: SelectionMethod::IfCondition {
                expression: "id <= 2".into(),
            },
            output: UnselectedBehavior::CopyToNewDataset {
                name: "SubCopy".into(),
            },
        },
    )
    .unwrap();
    assert_eq!(sel_copy.new_dataset.unwrap().row_count(), 2);

    apply_weight_cases(&mut ds, Some("id".into())).unwrap();
    assert_eq!(ds.weight_variable(), Some("id"));

    // 2. Identify Duplicate Cases
    let mut dup_ds = build_sample_ds();
    let dup_rep = identify_duplicate_cases(
        &mut dup_ds,
        &DuplicateCasesConfig {
            match_variables: vec!["city".into()],
            sort_within_groups: vec![],
            primary_indicator_var: "PrimaryLast".into(),
            primary_is_last: true,
            match_sequence_var: Some("MatchSeq".into()),
            move_duplicates_to_top: false,
        },
    )
    .unwrap();
    assert_eq!(dup_rep.cases_affected, 2); // Bandung x2, Jakarta x2 -> 2 duplicates

    // 3. Identify Unusual Cases (30 normal cases + 1 extreme outlier)
    let mut a_vals: Vec<f64> = (0..30).map(|i| 50.0 + (i % 5) as f64).collect();
    let mut b_vals: Vec<f64> = (0..30).map(|i| 10.0 + (i % 3) as f64).collect();
    a_vals.push(500.0);
    b_vals.push(200.0);
    let df_anom = DataFrame::new_infer_height(vec![
        Column::new(PlSmallStr::from("a"), &a_vals),
        Column::new(PlSmallStr::from("b"), &b_vals),
    ])
    .unwrap();
    let mut ds_anom = Dataset::from_dataframe("Anom", df_anom).unwrap();
    identify_unusual_cases(
        &mut ds_anom,
        &UnusualCasesConfig {
            variables: vec!["a".into(), "b".into()],
            max_peer_groups: 2,
            anomaly_cutoff: 2.0,
            top_percent: None,
            seed: Some(123),
        },
    )
    .unwrap();
    let flags = ds_anom.extract_valid_f64("IsUnusual", true, false).unwrap();
    let indices = ds_anom
        .extract_valid_f64("AnomalyIndex", true, false)
        .unwrap();
    assert_eq!(flags[30], Some(1.0));
    let max_idx = indices.iter().flatten().copied().reduce(f64::max).unwrap();
    assert!((indices[30].unwrap() - max_idx).abs() < 1e-12);

    // 4. Data Validation (Single + Cross-Variable)
    let df_val = DataFrame::new_infer_height(vec![
        Column::new(PlSmallStr::from("usia"), &[15.0f64, 25.0, 150.0, 30.0]),
        Column::new(PlSmallStr::from("status_nikah"), &[1.0f64, 1.0, 0.0, 0.0]),
    ])
    .unwrap();
    let mut ds_val = Dataset::from_dataframe("Val", df_val).unwrap();
    let vrep = validate_data(
        &mut ds_val,
        &DataValidationConfig {
            id_variable: None,
            max_missing_pct_per_case: None,
            check_constant_vars: false,
            single_rules: vec![SingleVarRule {
                name: "Usia wajar".into(),
                variable: "usia".into(),
                kind: SingleVarRuleKind::NumericRange {
                    min: Some(0.0),
                    max: Some(120.0),
                },
            }],
            cross_rules: vec![CrossVarRule {
                name: "Menikah di bawah umur".into(),
                expression: "usia < 17 AND status_nikah = 1".into(),
            }],
            add_violation_count_var: Some("RuleViolations".into()),
        },
    )
    .unwrap();
    assert_eq!(vrep.total_violations, 2);
    assert_eq!(vrep.cases_with_violations, 2);
    assert_eq!(
        ds_val
            .extract_valid_f64("RuleViolations", true, false)
            .unwrap(),
        vec![Some(1.0), Some(0.0), Some(1.0), Some(0.0)]
    );

    // 5. Automated Data Preparation (ADP)
    let mut x_adp: Vec<Option<f64>> = (0..20).map(|i| Some(10.0 + (i % 4) as f64)).collect();
    x_adp[0] = None;
    x_adp[19] = Some(1000.0); // extreme outlier
    let const_col: Vec<f64> = vec![5.0; 20];
    let high_miss: Vec<Option<f64>> = (0..20)
        .map(|i| if i < 15 { None } else { Some(1.0) })
        .collect();
    let df_adp = DataFrame::new_infer_height(vec![
        Column::new(PlSmallStr::from("x"), &x_adp),
        Column::new(PlSmallStr::from("k"), &const_col),
        Column::new(PlSmallStr::from("hm"), &high_miss),
    ])
    .unwrap();
    let mut ds_adp = Dataset::from_dataframe("Adp", df_adp).unwrap();
    ds_adp
        .update_metadata("x", |m| {
            m.measure = MeasureLevel::Scale;
            Ok(())
        })
        .unwrap();
    let adp_out = automated_data_preparation(
        &mut ds_adp,
        &AdpConfig {
            variables: vec![],
            max_missing_pct: 50.0,
            drop_constant_vars: true,
            outlier_z_cutoff: 3.0,
            outlier_action: OutlierAction::TrimToCutoff,
            impute_numeric: ImputeNumericMethod::Median,
            impute_nominal_mode: true,
            rescale: RescaleMethod::ZScore,
            create_new_dataset: false,
            new_dataset_name: None,
        },
    )
    .unwrap();
    assert!(adp_out.report.excluded_variables.contains(&"k".to_string()));
    assert!(adp_out
        .report
        .excluded_variables
        .contains(&"hm".to_string()));
    assert!(adp_out
        .report
        .created_variables
        .contains(&"x_transformed".to_string()));
    let x_tr = ds_adp
        .extract_valid_f64("x_transformed", true, false)
        .unwrap();
    assert!(x_tr.iter().all(Option::is_some)); // missing imputed!
    let mean_z = x_tr.iter().flatten().sum::<f64>() / x_tr.len() as f64;
    assert!(
        mean_z.abs() < 1e-9,
        "Z-score mean expected ~0, got {mean_z}"
    );
    let _ = VariableMetadata::new_numeric("ok").unwrap();
}
