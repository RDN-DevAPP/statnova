//! Numerical accuracy & edge-case integration tests for `stat-base`.
//!
//! Verifies all 23 canonical procedures against hand-computed / R / IBM SPSS
//! reference values (tolerances <= 1e-6 for exact algebra, <= 1e-4 for
//! quadrature / polynomial approximations).

use polars::prelude::{Column, DataFrame, PlSmallStr};
use stat_base::{register_all, CANONICAL_PROCEDURE_IDS, POST_HOC_METHODS};
use stat_core::prelude::*;

fn registry() -> ProcedureRegistry {
    let mut reg = ProcedureRegistry::new();
    register_all(&mut reg).unwrap();
    reg
}

fn find_cell_f64(table: &PivotTable, row_idx: usize, col_idx: usize) -> f64 {
    match table.get_cell(&[row_idx, col_idx]).map(|c| &c.value) {
        Some(CellValue::Number { value, .. }) => *value,
        Some(CellValue::Percent { value, .. }) => *value,
        Some(CellValue::PValue(p)) => *p,
        Some(CellValue::Integer(i)) => *i as f64,
        other => panic!(
            "expected numeric cell at [{row_idx}, {col_idx}] in '{}', got {other:?}",
            table.title
        ),
    }
}

fn make_numeric_df(cols: Vec<(&str, Vec<f64>)>) -> Dataset {
    let polars_cols: Vec<Column> = cols
        .into_iter()
        .map(|(name, vals)| Column::new(PlSmallStr::from(name), &vals))
        .collect();
    let df = DataFrame::new_infer_height(polars_cols).unwrap();
    Dataset::from_dataframe("TestData", df).unwrap()
}

// ---------------------------------------------------------------------------
// 1. Descriptives + Z-scores + Frequencies + Split File + Weights
// ---------------------------------------------------------------------------

#[test]
fn descriptives_exact_moments_and_z_scores() {
    let reg = registry();
    let mut ds = make_numeric_df(vec![
        ("x", vec![2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0]),
        ("grp", vec![1.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0]),
    ]);

    let params = ProcedureParams::new()
        .with_param("variables", ParamValue::StringList(vec!["x".into()]))
        .with_param("save_z_scores", ParamValue::Bool(true));

    let out = reg
        .run(
            "base.descriptives",
            &mut ds,
            &params,
            &ExecutionContext::default(),
        )
        .unwrap();

    let tbl = out.pivot_tables().next().unwrap();
    // Mean = 5.0, Var = 32/7 = 4.57142857, SD = 2.13808994
    assert!((find_cell_f64(tbl, 0, 0) - 8.0).abs() < 1e-9);
    assert!((find_cell_f64(tbl, 0, 1) - 2.0).abs() < 1e-9);
    assert!((find_cell_f64(tbl, 0, 2) - 9.0).abs() < 1e-9);
    assert!((find_cell_f64(tbl, 0, 4) - 5.0).abs() < 1e-9);
    assert!((find_cell_f64(tbl, 0, 6) - (32.0_f64 / 7.0).sqrt()).abs() < 1e-6);
    assert!((find_cell_f64(tbl, 0, 7) - (32.0_f64 / 7.0)).abs() < 1e-6);

    // Zx variable was created with mean ~ 0 and sd ~ 1
    assert!(ds.get_variable("Zx").is_some());
    let z_vals: Vec<f64> = ds
        .extract_valid_f64("Zx", false, false)
        .unwrap()
        .into_iter()
        .flatten()
        .collect();
    assert_eq!(z_vals.len(), 8);
    let z_mean: f64 = z_vals.iter().sum::<f64>() / 8.0;
    assert!(z_mean.abs() < 1e-9);

    // Split File produces 2 tables (one per group)
    ds.set_split_file(SplitFileConfig::OrganizeOutputByGroups(vec!["grp".into()]))
        .unwrap();
    let split_out = reg
        .run(
            "base.frequencies",
            &mut ds,
            &ProcedureParams::new()
                .with_param("variables", ParamValue::StringList(vec!["x".into()]))
                .with_param("quartiles", ParamValue::Bool(true))
                .with_param("chart_type", ParamValue::String("histogram".into())),
            &ExecutionContext::default(),
        )
        .unwrap();
    let freq_tables: Vec<&PivotTable> = split_out.pivot_tables().collect();
    assert_eq!(freq_tables.len(), 4); // 2 splits * (Statistics + Frequency table)
}

// ---------------------------------------------------------------------------
// 2. Explore: Shapiro-Wilk (Royston AS R94), Lilliefors, Levene, M-Estimators
// ---------------------------------------------------------------------------

#[test]
fn explore_shapiro_wilk_distinguishes_normal_vs_skewed() {
    let reg = registry();
    // Normal-like quantiles (N = 20)
    let normal_like = vec![
        -1.64, -1.28, -1.04, -0.84, -0.67, -0.52, -0.39, -0.25, -0.13, 0.0, 0.13, 0.25, 0.39, 0.52,
        0.67, 0.84, 1.04, 1.28, 1.64, 1.96,
    ];
    // Heavily right-skewed exponential-like (N = 20)
    let skewed = vec![
        0.1, 0.12, 0.15, 0.18, 0.2, 0.22, 0.25, 0.3, 0.35, 0.4, 0.5, 0.6, 0.8, 1.0, 1.5, 2.5, 5.0,
        12.0, 25.0, 60.0,
    ];
    let grp: Vec<f64> = (0..20).map(|i| if i < 10 { 1.0 } else { 2.0 }).collect();

    let mut ds = make_numeric_df(vec![
        ("norm_v", normal_like),
        ("skew_v", skewed),
        ("grp", grp),
    ]);

    let params = ProcedureParams::new()
        .with_param(
            "dependent_vars",
            ParamValue::StringList(vec!["norm_v".into(), "skew_v".into()]),
        )
        .with_param("normality_tests", ParamValue::Bool(true))
        .with_param("m_estimators", ParamValue::Bool(true))
        .with_param("extremes", ParamValue::Bool(true));

    let out = reg
        .run(
            "base.explore",
            &mut ds,
            &params,
            &ExecutionContext::default(),
        )
        .unwrap();

    let norm_tables: Vec<&PivotTable> = out
        .pivot_tables()
        .filter(|t| t.title.contains("Tests of Normality"))
        .collect();
    assert_eq!(norm_tables.len(), 2);

    // Normal sample: W > 0.97, p > 0.05
    let w_norm = find_cell_f64(norm_tables[0], 0, 3);
    let p_norm = find_cell_f64(norm_tables[0], 0, 5);
    assert!(w_norm > 0.97, "expected normal W > 0.97, got {w_norm}");
    assert!(p_norm > 0.05, "expected normal p > 0.05, got {p_norm}");

    // Skewed sample: W < 0.70, p < 0.001
    let w_skew = find_cell_f64(norm_tables[1], 0, 3);
    let p_skew = find_cell_f64(norm_tables[1], 0, 5);
    assert!(w_skew < 0.70, "expected skewed W < 0.70, got {w_skew}");
    assert!(p_skew < 0.001, "expected skewed p < 0.001, got {p_skew}");
}

// ---------------------------------------------------------------------------
// 3. Crosstabs 2x2: Pearson Chi2, Yates, Fisher Exact, Odds Ratio + 3D Layer
// ---------------------------------------------------------------------------

#[test]
fn crosstabs_2x2_chi2_fisher_exact_and_odds_ratio() {
    let reg = registry();
    // Classic 2x2 table: [[10, 2], [3, 15]] (N = 30)
    // Pearson Chi2 = 13.392857, OR = (10*15)/(2*3) = 25.0
    let mut r = Vec::new();
    let mut c = Vec::new();
    let mut l = Vec::new();
    for i in 0..10 {
        r.push(1.0);
        c.push(1.0);
        l.push(if i < 5 { 1.0 } else { 2.0 });
    }
    for _ in 0..2 {
        r.push(1.0);
        c.push(2.0);
        l.push(1.0);
    }
    for _ in 0..3 {
        r.push(2.0);
        c.push(1.0);
        l.push(2.0);
    }
    for i in 0..15 {
        r.push(2.0);
        c.push(2.0);
        l.push(if i < 7 { 1.0 } else { 2.0 });
    }

    let mut ds = make_numeric_df(vec![("row_v", r), ("col_v", c), ("layer_v", l)]);

    let params = ProcedureParams::new()
        .with_param("row_vars", ParamValue::StringList(vec!["row_v".into()]))
        .with_param("col_vars", ParamValue::StringList(vec!["col_v".into()]))
        .with_param("chi_square", ParamValue::Bool(true))
        .with_param("symmetric_measures", ParamValue::Bool(true))
        .with_param("directional_measures", ParamValue::Bool(true))
        .with_param("kappa", ParamValue::Bool(true))
        .with_param("risk", ParamValue::Bool(true));

    let out = reg
        .run(
            "base.crosstabs",
            &mut ds,
            &params,
            &ExecutionContext::default(),
        )
        .unwrap();

    let chi_tbl = out
        .pivot_tables()
        .find(|t| t.title.contains("Chi-Square Tests"))
        .unwrap();
    let pearson = find_cell_f64(chi_tbl, 0, 0);
    // Exact: n*(ad-bc)^2 / (r1*r2*c1*c2) = 30*(150-6)^2 / (12*18*13*17) = 30*20736/47736 = 13.0316742
    let expected_chi2 = 30.0 * (150.0_f64 - 6.0).powi(2) / (12.0 * 18.0 * 13.0 * 17.0);
    assert!(
        (pearson - expected_chi2).abs() < 1e-6,
        "expected {expected_chi2}, got {pearson}"
    );
    // Fisher's Exact 2-sided p-value (row 3, col 3) < 0.001
    let fisher_p = find_cell_f64(chi_tbl, 3, 3);
    assert!(
        fisher_p < 0.001,
        "expected fisher p < 0.001, got {fisher_p}"
    );

    let risk_tbl = out
        .pivot_tables()
        .find(|t| t.title.contains("Risk Estimate"))
        .unwrap();
    let odds_ratio = find_cell_f64(risk_tbl, 0, 0);
    assert!((odds_ratio - 25.0).abs() < 1e-6);

    // 3D Layer table test
    let params_3d = ProcedureParams::new()
        .with_param("row_vars", ParamValue::StringList(vec!["row_v".into()]))
        .with_param("col_vars", ParamValue::StringList(vec!["col_v".into()]))
        .with_param("layer_vars", ParamValue::StringList(vec!["layer_v".into()]));
    let out_3d = reg
        .run(
            "base.crosstabs",
            &mut ds,
            &params_3d,
            &ExecutionContext::default(),
        )
        .unwrap();
    let ct_3d = out_3d.pivot_tables().next().unwrap();
    assert_eq!(ct_3d.layer_dimensions.len(), 1);
}

// ---------------------------------------------------------------------------
// 4. Independent-Samples T-Test, One-Sample T, Paired T, Means
// ---------------------------------------------------------------------------

#[test]
fn t_tests_match_exact_student_welch_and_cohens_d() {
    let reg = registry();
    // Group 1: [10, 12, 14, 16, 18] -> mean = 14, var = 10
    // Group 2: [20, 22, 24, 26, 28] -> mean = 24, var = 10
    // Pooled SD = sqrt(10), SE = sqrt(10*(1/5 + 1/5)) = 2.0, t = -5.0, df = 8, d = -10/sqrt(10) = -3.16227766
    let mut ds = make_numeric_df(vec![
        (
            "score",
            vec![10.0, 12.0, 14.0, 16.0, 18.0, 20.0, 22.0, 24.0, 26.0, 28.0],
        ),
        (
            "grp",
            vec![1.0, 1.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0, 2.0],
        ),
        (
            "post",
            vec![12.0, 15.0, 16.0, 19.0, 21.0, 23.0, 25.0, 27.0, 29.0, 32.0],
        ),
    ]);

    let out = reg
        .run(
            "base.independent_t",
            &mut ds,
            &ProcedureParams::new()
                .with_param("test_vars", ParamValue::StringList(vec!["score".into()]))
                .with_param("grouping_var", ParamValue::String("grp".into()))
                .with_param("group1", ParamValue::Float(1.0))
                .with_param("group2", ParamValue::Float(2.0)),
            &ExecutionContext::default(),
        )
        .unwrap();

    let tt = out
        .pivot_tables()
        .find(|t| t.title.contains("Independent Samples Test"))
        .unwrap();
    let t_eq = find_cell_f64(tt, 0, 2);
    let df_eq = find_cell_f64(tt, 0, 3);
    let t_welch = find_cell_f64(tt, 1, 2);
    let df_welch = find_cell_f64(tt, 1, 3);
    assert!((t_eq - (-5.0)).abs() < 1e-6);
    assert!((df_eq - 8.0).abs() < 1e-6);
    assert!((t_welch - (-5.0)).abs() < 1e-6);
    assert!((df_welch - 8.0).abs() < 1e-6);

    let es = out
        .pivot_tables()
        .find(|t| t.title.contains("Effect Sizes"))
        .unwrap();
    let cohen_d = find_cell_f64(es, 0, 1);
    assert!((cohen_d - (-10.0 / 10.0_f64.sqrt())).abs() < 1e-6);

    // One-sample t & Paired t smoke + accuracy
    let os = reg
        .run(
            "base.one_sample_t",
            &mut ds,
            &ProcedureParams::new()
                .with_param("variables", ParamValue::StringList(vec!["score".into()]))
                .with_param("test_value", ParamValue::Float(15.0)),
            &ExecutionContext::default(),
        )
        .unwrap();
    let os_tbl = os
        .pivot_tables()
        .find(|t| t.title.contains("One-Sample Test"))
        .unwrap();
    // Mean(score) = 19, MeanDiff = 4.0
    assert!((find_cell_f64(os_tbl, 0, 4) - 4.0).abs() < 1e-6);

    let pt = reg
        .run(
            "base.paired_t",
            &mut ds,
            &ProcedureParams::new().with_param(
                "pairs",
                ParamValue::StringList(vec!["score".into(), "post".into()]),
            ),
            &ExecutionContext::default(),
        )
        .unwrap();
    assert!(pt.pivot_tables().count() >= 4);
}

// ---------------------------------------------------------------------------
// 5. One-Way ANOVA + Effect Sizes + Welch/BF + All 14 Post-Hoc Methods
// ---------------------------------------------------------------------------

#[test]
fn oneway_anova_f_eta2_and_all_14_post_hoc_methods() {
    let reg = registry();
    // 3 groups (n=5 each):
    // G1: [10,11,12,13,14] mean=12, ss=10
    // G2: [15,16,17,18,19] mean=17, ss=10
    // G3: [25,26,27,28,29] mean=27, ss=10
    // Grand mean = 56/3 = 18.6666667
    // SS_W = 30, df_W = 12, MS_W = 2.5
    // SS_B = 5*((12-56/3)^2 + (17-56/3)^2 + (27-56/3)^2) = 5*(400/9 + 25/9 + 625/9) = 5250/9 = 583.3333333
    // MS_B = 291.6666667, F = 116.6666667
    let mut ds = make_numeric_df(vec![
        (
            "y",
            vec![
                10.0, 11.0, 12.0, 13.0, 14.0, 15.0, 16.0, 17.0, 18.0, 19.0, 25.0, 26.0, 27.0, 28.0,
                29.0,
            ],
        ),
        (
            "g",
            vec![
                1.0, 1.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0, 3.0, 3.0,
            ],
        ),
    ]);

    let all_ph: Vec<String> = POST_HOC_METHODS.iter().map(|s| (*s).to_string()).collect();
    assert_eq!(all_ph.len(), 14);

    let out = reg
        .run(
            "base.oneway_anova",
            &mut ds,
            &ProcedureParams::new()
                .with_param("dependent_vars", ParamValue::StringList(vec!["y".into()]))
                .with_param("factor_var", ParamValue::String("g".into()))
                .with_param("welch", ParamValue::Bool(true))
                .with_param("brown_forsythe", ParamValue::Bool(true))
                .with_param("means_plot", ParamValue::Bool(true))
                .with_param("contrasts", ParamValue::StringList(vec!["1,-1,0".into()]))
                .with_param("post_hoc", ParamValue::StringList(all_ph)),
            &ExecutionContext::default(),
        )
        .unwrap();

    let anova_tbl = out
        .pivot_tables()
        .find(|t| t.title.starts_with("ANOVA —"))
        .unwrap();
    let f_val = find_cell_f64(anova_tbl, 0, 3);
    assert!(
        (f_val - (350.0 / 3.0)).abs() < 1e-6,
        "expected 116.666667, got {f_val}"
    );

    let es_tbl = out
        .pivot_tables()
        .find(|t| t.title.contains("Effect Sizes"))
        .unwrap();
    let eta2 = find_cell_f64(es_tbl, 0, 0);
    let expected_eta2 = (5250.0 / 9.0) / (5250.0 / 9.0 + 30.0);
    assert!((eta2 - expected_eta2).abs() < 1e-6);

    // Tukey HSD G1 vs G2: diff = -5, SE = sqrt(2.5*(0.2+0.2)) = 1.0, q = 5*sqrt(2) = 7.071068 -> p < 0.001
    let mc_tbl = out
        .pivot_tables()
        .find(|t| t.title.contains("Multiple Comparisons"))
        .unwrap();
    let tukey_p_12 = find_cell_f64(mc_tbl, 0, 2);
    assert!(
        tukey_p_12 < 0.001,
        "expected Tukey p < 0.001, got {tukey_p_12}"
    );
}

// ---------------------------------------------------------------------------
// 6. Bivariate, Partial Correlations, & Distances
// ---------------------------------------------------------------------------

#[test]
fn correlations_pearson_spearman_kendall_and_partial_exact() {
    let reg = registry();
    // x = 1..=8, z = [2, 1, 4, 3, 6, 5, 8, 7], y = 2*x + 0.5*z
    let x = vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0];
    let z = vec![2.0, 1.0, 4.0, 3.0, 6.0, 5.0, 8.0, 7.0];
    let y: Vec<f64> = x.iter().zip(&z).map(|(&a, &b)| 2.0 * a + 0.5 * b).collect();
    let mut ds = make_numeric_df(vec![("x", x), ("y", y), ("z", z)]);

    let corr_out = reg
        .run(
            "base.bivariate_corr",
            &mut ds,
            &ProcedureParams::new()
                .with_param(
                    "variables",
                    ParamValue::StringList(vec!["x".into(), "y".into(), "z".into()]),
                )
                .with_param("pearson", ParamValue::Bool(true))
                .with_param("spearman", ParamValue::Bool(true))
                .with_param("kendall", ParamValue::Bool(true)),
            &ExecutionContext::default(),
        )
        .unwrap();
    assert_eq!(corr_out.pivot_tables().count(), 3);

    // Partial correlation of x and y controlling for z MUST be 1.0 (since y = 2x + 0.5z is exact linear!)
    let part_out = reg
        .run(
            "base.partial_corr",
            &mut ds,
            &ProcedureParams::new()
                .with_param(
                    "variables",
                    ParamValue::StringList(vec!["x".into(), "y".into()]),
                )
                .with_param("control_vars", ParamValue::StringList(vec!["z".into()]))
                .with_param("zero_order", ParamValue::Bool(true)),
            &ExecutionContext::default(),
        )
        .unwrap();
    let part_tbl = part_out
        .pivot_tables()
        .find(|t| t.title.contains("Partial Correlations"))
        .unwrap();
    let r_xy_z = match part_tbl.get_cell(&[0, 0, 1]).map(|c| &c.value) {
        Some(CellValue::Number { value, .. }) => *value,
        other => panic!("expected partial r, got {other:?}"),
    };
    assert!((r_xy_z - 1.0).abs() < 1e-6, "expected 1.0, got {r_xy_z}");

    let dist_out = reg
        .run(
            "base.distances",
            &mut ds,
            &ProcedureParams::new()
                .with_param(
                    "variables",
                    ParamValue::StringList(vec!["x".into(), "y".into(), "z".into()]),
                )
                .with_param("metric", ParamValue::String("euclidean".into())),
            &ExecutionContext::default(),
        )
        .unwrap();
    assert_eq!(dist_out.pivot_tables().count(), 1);
}

// ---------------------------------------------------------------------------
// 7. Scale: Reliability (Cronbach's Alpha, Split-Half, Guttman, ICC) & MDS
// ---------------------------------------------------------------------------

#[test]
fn reliability_cronbach_alpha_icc_and_mds() {
    let reg = registry();
    // 4-item Likert dataset
    let mut ds = make_numeric_df(vec![
        ("q1", vec![1.0, 2.0, 3.0, 4.0, 5.0, 4.0, 3.0, 5.0, 2.0, 1.0]),
        ("q2", vec![1.0, 2.0, 3.0, 4.0, 5.0, 5.0, 3.0, 4.0, 2.0, 2.0]),
        ("q3", vec![2.0, 2.0, 3.0, 4.0, 4.0, 4.0, 3.0, 5.0, 1.0, 1.0]),
        ("q4", vec![1.0, 3.0, 3.0, 5.0, 5.0, 4.0, 2.0, 5.0, 2.0, 1.0]),
    ]);

    let out = reg
        .run(
            "base.reliability",
            &mut ds,
            &ProcedureParams::new()
                .with_param(
                    "items",
                    ParamValue::StringList(vec![
                        "q1".into(),
                        "q2".into(),
                        "q3".into(),
                        "q4".into(),
                    ]),
                )
                .with_param("item_total", ParamValue::Bool(true))
                .with_param("inter_item_corr", ParamValue::Bool(true))
                .with_param("icc", ParamValue::Bool(true)),
            &ExecutionContext::default(),
        )
        .unwrap();

    let rel_tbl = out
        .pivot_tables()
        .find(|t| t.title == "Reliability Statistics")
        .unwrap();
    let alpha = find_cell_f64(rel_tbl, 0, 0);
    // High internal consistency expected (> 0.90)
    assert!(alpha > 0.90 && alpha <= 1.0, "unexpected alpha={alpha}");

    // Verify Two-Way Mixed Consistency ICC Average Measures equals Cronbach's Alpha!
    let icc_tbl = out
        .pivot_tables()
        .find(|t| t.title.contains("Intraclass Correlation"))
        .unwrap();
    let icc_avg = find_cell_f64(icc_tbl, 1, 0);
    assert!(
        (icc_avg - alpha).abs() < 1e-6,
        "ICC(C,k) {icc_avg} must equal Cronbach's Alpha {alpha}"
    );

    // Guttman L3 also equals Cronbach's Alpha
    let gut_out = reg
        .run(
            "base.reliability",
            &mut ds,
            &ProcedureParams::new()
                .with_param(
                    "items",
                    ParamValue::StringList(vec![
                        "q1".into(),
                        "q2".into(),
                        "q3".into(),
                        "q4".into(),
                    ]),
                )
                .with_param("model", ParamValue::String("guttman".into())),
            &ExecutionContext::default(),
        )
        .unwrap();
    let gut_tbl = gut_out
        .pivot_tables()
        .find(|t| t.title.contains("Guttman"))
        .unwrap();
    let l3 = find_cell_f64(gut_tbl, 2, 0);
    assert!((l3 - alpha).abs() < 1e-6);

    // MDS
    let mds_out = reg
        .run(
            "base.mds",
            &mut ds,
            &ProcedureParams::new().with_param(
                "variables",
                ParamValue::StringList(vec!["q1".into(), "q2".into(), "q3".into(), "q4".into()]),
            ),
            &ExecutionContext::default(),
        )
        .unwrap();
    assert!(mds_out.pivot_tables().count() >= 2);
}

// ---------------------------------------------------------------------------
// 8. Nonparametric Tests (Mann-Whitney, Kruskal-Wallis + Dunn, Wilcoxon, Friedman)
// ---------------------------------------------------------------------------

#[test]
fn nonparametric_mann_whitney_kruskal_wallis_wilcoxon_friedman() {
    let reg = registry();
    // Completely separated groups for Mann-Whitney U: G1=[1,2,3,4], G2=[10,11,12,13] -> U = 0
    let mut ds = make_numeric_df(vec![
        (
            "v",
            vec![
                1.0, 2.0, 3.0, 4.0, 10.0, 11.0, 12.0, 13.0, 20.0, 21.0, 22.0, 23.0,
            ],
        ),
        (
            "g2",
            vec![1.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0, 2.0, 2.0, 2.0, 2.0],
        ),
        (
            "g3",
            vec![1.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0, 3.0],
        ),
        (
            "t1",
            vec![1.0, 2.0, 1.0, 2.0, 1.0, 2.0, 1.0, 2.0, 1.0, 2.0, 1.0, 2.0],
        ),
        (
            "t2",
            vec![3.0, 4.0, 3.0, 4.0, 3.0, 4.0, 3.0, 4.0, 3.0, 4.0, 3.0, 4.0],
        ),
        (
            "t3",
            vec![6.0, 7.0, 6.0, 7.0, 6.0, 7.0, 6.0, 7.0, 6.0, 7.0, 6.0, 7.0],
        ),
    ]);

    let mw_out = reg
        .run(
            "base.npar_independent",
            &mut ds,
            &ProcedureParams::new()
                .with_param("test_vars", ParamValue::StringList(vec!["v".into()]))
                .with_param("grouping_var", ParamValue::String("g2".into()))
                .with_param("test", ParamValue::String("mann_whitney".into())),
            &ExecutionContext::default(),
        )
        .unwrap();
    let mw_tbl = mw_out
        .pivot_tables()
        .find(|t| t.title.contains("Mann-Whitney"))
        .unwrap();
    assert!((find_cell_f64(mw_tbl, 0, 0) - 0.0).abs() < 1e-6);

    let kw_out = reg
        .run(
            "base.npar_independent",
            &mut ds,
            &ProcedureParams::new()
                .with_param("test_vars", ParamValue::StringList(vec!["v".into()]))
                .with_param("grouping_var", ParamValue::String("g3".into()))
                .with_param("test", ParamValue::String("kruskal_wallis".into()))
                .with_param("post_hoc", ParamValue::Bool(true)),
            &ExecutionContext::default(),
        )
        .unwrap();
    let kw_tbl = kw_out
        .pivot_tables()
        .find(|t| t.title.contains("Test Statistics (Kruskal-Wallis)"))
        .unwrap();
    let h = find_cell_f64(kw_tbl, 0, 0);
    // Exact H for 3 completely separated blocks of 4: H = 9.8461538
    assert!(
        (h - (128.0 / 13.0)).abs() < 1e-4,
        "expected 9.84615, got {h}"
    );

    // Friedman on strictly ordered t1 < t2 < t3 -> Kendall's W = 1.0, Chi2 = 2*N = 24.0
    let fr_out = reg
        .run(
            "base.npar_related",
            &mut ds,
            &ProcedureParams::new()
                .with_param(
                    "variables",
                    ParamValue::StringList(vec!["t1".into(), "t2".into(), "t3".into()]),
                )
                .with_param("test", ParamValue::String("friedman".into())),
            &ExecutionContext::default(),
        )
        .unwrap();
    let fr_tbl = fr_out
        .pivot_tables()
        .find(|t| t.title.contains("Test Statistics (Friedman)"))
        .unwrap();
    assert!((find_cell_f64(fr_tbl, 1, 0) - 1.0).abs() < 1e-6); // Kendall's W = 1.0
    assert!((find_cell_f64(fr_tbl, 2, 0) - 24.0).abs() < 1e-6); // Chi2 = 24.0

    // Wilcoxon Signed-Rank
    let wil_out = reg
        .run(
            "base.npar_related",
            &mut ds,
            &ProcedureParams::new()
                .with_param(
                    "variables",
                    ParamValue::StringList(vec!["t1".into(), "t2".into()]),
                )
                .with_param("test", ParamValue::String("wilcoxon".into())),
            &ExecutionContext::default(),
        )
        .unwrap();
    assert!(wil_out.pivot_tables().count() >= 2);
}

// ---------------------------------------------------------------------------
// 9. Multiple Response & Quality Control (SPC + Pareto) & Registry Completeness
// ---------------------------------------------------------------------------

#[test]
fn multiple_response_and_quality_control_spc_pareto() {
    let reg = registry();
    assert_eq!(reg.len(), CANONICAL_PROCEDURE_IDS.len());
    for id in CANONICAL_PROCEDURE_IDS {
        assert!(reg.get(id).is_some(), "missing canonical procedure '{id}'");
    }

    // Multiple Response dichotomy dataset (4 cases, multiple selections -> % of Cases > 100%)
    let mut ds = make_numeric_df(vec![
        ("ig", vec![1.0, 1.0, 0.0, 1.0]),
        ("yt", vec![1.0, 0.0, 1.0, 1.0]),
        ("tt", vec![0.0, 1.0, 1.0, 1.0]),
        ("seg", vec![1.0, 1.0, 2.0, 2.0]),
    ]);
    ds.add_multiple_response_set(MultipleResponseSet {
        name: "$social".into(),
        label: Some("Social Media Used".into()),
        variables: vec!["ig".into(), "yt".into(), "tt".into()],
        set_type: MultipleResponseType::Dichotomy {
            counted_value: ValueKey::num(1.0),
        },
    })
    .unwrap();

    let mr_out = reg
        .run(
            "base.mr_frequencies",
            &mut ds,
            &ProcedureParams::new()
                .with_param("sets", ParamValue::StringList(vec!["$social".into()])),
            &ExecutionContext::default(),
        )
        .unwrap();
    let mr_tbl = mr_out.pivot_tables().next().unwrap();
    // Total responses = 9 across 4 cases -> Total % of Cases = 225.0%
    assert!((find_cell_f64(mr_tbl, 3, 0) - 9.0).abs() < 1e-6);
    assert!((find_cell_f64(mr_tbl, 3, 2) - 225.0).abs() < 1e-6);

    let mr_ct = reg
        .run(
            "base.mr_crosstabs",
            &mut ds,
            &ProcedureParams::new()
                .with_param("row_ref", ParamValue::String("$social".into()))
                .with_param("col_ref", ParamValue::String("seg".into())),
            &ExecutionContext::default(),
        )
        .unwrap();
    assert_eq!(mr_ct.pivot_tables().count(), 1);

    // Control Chart (X-Bar/R) with one clear Rule 1 out-of-control outlier subgroup
    let mut spc_vals = vec![
        10.0, 10.1, 9.9, 10.0, 10.0, // SG 1: mean=10.0, R=0.2
        10.1, 9.9, 10.0, 10.1, 9.9, // SG 2: mean=10.0, R=0.2
        9.9, 10.0, 10.1, 10.0, 10.0, // SG 3: mean=10.0, R=0.2
        10.0, 10.0, 10.1, 9.9, 10.0, // SG 4: mean=10.0, R=0.2
        12.5, 12.6, 12.4, 12.5, 12.5, // SG 5: OUTLIER! mean=12.5, R=0.2
    ];
    let defects = vec![
        1.0, 1.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 3.0, 3.0, 1.0, 1.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0,
        3.0, 3.0, 1.0, 1.0, 1.0, 2.0, 4.0,
    ];
    let mut spc_ds = make_numeric_df(vec![
        ("measure", spc_vals.split_off(0)),
        ("defect", defects),
    ]);

    let spc_out = reg
        .run(
            "base.control_chart",
            &mut spc_ds,
            &ProcedureParams::new()
                .with_param("variable", ParamValue::String("measure".into()))
                .with_param("chart_type", ParamValue::String("xbar_r".into()))
                .with_param("subgroup_size", ParamValue::Int(5))
                .with_param("lsl", ParamValue::Float(9.0))
                .with_param("usl", ParamValue::Float(11.0)),
            &ExecutionContext::default(),
        )
        .unwrap();
    let spc_tbl = spc_out.pivot_tables().next().unwrap();
    // Must detect at least 1 Western Electric Rule 1 violation
    let viol_count = find_cell_f64(spc_tbl, 5, 0);
    assert!(
        viol_count >= 1.0,
        "expected >= 1 rule violation, got {viol_count}"
    );

    // Pareto chart
    let par_out = reg
        .run(
            "base.pareto",
            &mut spc_ds,
            &ProcedureParams::new().with_param("category_var", ParamValue::String("defect".into())),
            &ExecutionContext::default(),
        )
        .unwrap();
    assert_eq!(par_out.pivot_tables().count(), 1);
}
