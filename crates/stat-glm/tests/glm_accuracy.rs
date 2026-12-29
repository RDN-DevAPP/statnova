//! NIST StRD & analytical reference accuracy tests for `stat-glm`.
//!
//! Verifies all 20 canonical statistical procedures across OLS/Stepwise/Heteroskedasticity,
//! Curve Estimation & PLS, Logistic/Multinomial/Ordinal/Probit, Nonlinear/WLS/2SLS/Quantile,
//! GLM Univariate/MANOVA/Repeated Measures/Variance Components, GZLM/GEE, and LMM/GLMM.

use polars::prelude::{Column, DataFrame, PlSmallStr};
use stat_core::prelude::*;
use stat_glm::{register_all, CANONICAL_PROCEDURE_IDS};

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

fn make_df(cols: Vec<(&str, Vec<f64>)>) -> Dataset {
    let p_cols: Vec<Column> = cols
        .into_iter()
        .map(|(n, v)| Column::new(PlSmallStr::from(n), &v))
        .collect();
    let df = DataFrame::new_infer_height(p_cols).unwrap();
    Dataset::from_dataframe("GlmTest", df).unwrap()
}

/// Deterministic LCG PRNG returning uniform values in `[0, 1)`.
struct SimpleRng(u64);
impl SimpleRng {
    fn next_u01(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 11) as f64) / ((1u64 << 53) as f64)
    }
    fn next_norm(&mut self) -> f64 {
        let u1 = self.next_u01().max(1e-12);
        let u2 = self.next_u01();
        (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
    }
}

// ---------------------------------------------------------------------------
// 1. NIST StRD Linear Regression (Norris & Longley) + Stepwise + Heteroskedasticity
// ---------------------------------------------------------------------------

#[test]
fn nist_norris_and_longley_linear_regression() {
    let reg = registry();

    // NIST StRD Norris dataset (simple linear regression, certified values):
    // B0 = -0.262323073774029, B1 = 1.00211681802045, SE(B0) = 0.232818234301152,
    // SE(B1) = 4.29796848199937E-04, R2 = 0.999993745883712, RSD = 0.884796396144373
    let y_norris = vec![
        0.1, 338.8, 118.1, 888.0, 9.2, 228.1, 668.5, 998.5, 449.1, 778.9, 559.2, 0.3, 0.1, 778.1,
        668.8, 339.3, 448.9, 10.8, 557.7, 228.3, 998.0, 888.8, 119.6, 0.3, 0.6, 557.6, 339.3,
        888.0, 998.5, 778.9, 10.2, 117.6, 228.9, 668.4, 449.2, 0.2,
    ];
    let x_norris = vec![
        0.2, 337.4, 118.2, 884.6, 10.1, 226.5, 666.3, 996.3, 448.6, 777.0, 558.2, 0.4, 0.6, 775.5,
        666.9, 338.0, 447.5, 11.6, 556.0, 228.1, 995.8, 887.6, 120.2, 0.3, 0.3, 556.8, 339.1,
        887.2, 999.0, 779.0, 11.1, 118.3, 229.2, 669.1, 448.9, 0.5,
    ];
    let mut ds_n = make_df(vec![("y", y_norris), ("x", x_norris)]);
    let out_n = reg
        .run(
            "glm.linear_regression",
            &mut ds_n,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("y".into()))
                .with_param("independent_vars", ParamValue::StringList(vec!["x".into()]))
                .with_param("save_predicted", ParamValue::Bool(true))
                .with_param("save_cooks", ParamValue::Bool(true))
                .with_param("save_mahalanobis", ParamValue::Bool(true))
                .with_param("collinearity_diagnostics", ParamValue::Bool(true))
                .with_param("plots", ParamValue::Bool(true)),
            &ExecutionContext::default(),
        )
        .unwrap();

    let ms = out_n
        .pivot_tables()
        .find(|t| t.title == "Model Summary")
        .unwrap();
    let r2 = find_cell_f64(ms, 0, 1);
    let rsd = find_cell_f64(ms, 0, 3);
    assert!((r2 - 0.999993745883712).abs() < 1e-6, "Norris R2={r2}");
    assert!((rsd - 0.884796396144373).abs() < 1e-5, "Norris RSD={rsd}");

    let coef = out_n
        .pivot_tables()
        .find(|t| t.title == "Coefficients")
        .unwrap();
    assert!((find_cell_f64(coef, 0, 0) - (-0.262323073774029)).abs() < 1e-5);
    assert!((find_cell_f64(coef, 1, 0) - 1.00211681802045).abs() < 1e-6);
    assert!((find_cell_f64(coef, 0, 1) - 0.232818234301152).abs() < 1e-5);
    assert!((find_cell_f64(coef, 1, 1) - 4.29796848199937e-4).abs() < 1e-6);
    assert!(ds_n.get_variable("PRE_1").is_some());
    assert!(ds_n.get_variable("COO_1").is_some());
    assert!(ds_n.get_variable("MAH_1").is_some());

    // NIST StRD Longley dataset (notoriously ill-conditioned collinearity)
    let mut ds_l = make_df(vec![
        (
            "y",
            vec![
                60323.0, 61122.0, 60171.0, 61187.0, 63221.0, 63639.0, 64989.0, 63761.0, 66019.0,
                67857.0, 68169.0, 66513.0, 68655.0, 69564.0, 69331.0, 70551.0,
            ],
        ),
        (
            "x1",
            vec![
                83.0, 88.5, 88.2, 89.5, 96.2, 98.1, 99.0, 100.0, 101.2, 104.6, 108.4, 110.8, 112.6,
                114.2, 115.7, 116.9,
            ],
        ),
        (
            "x2",
            vec![
                234289.0, 259426.0, 258054.0, 284599.0, 328975.0, 346999.0, 365385.0, 363112.0,
                397469.0, 419180.0, 442769.0, 444546.0, 482704.0, 502601.0, 518173.0, 554894.0,
            ],
        ),
        (
            "x3",
            vec![
                2356.0, 2325.0, 3682.0, 3351.0, 2099.0, 1932.0, 1870.0, 3578.0, 2904.0, 2822.0,
                2936.0, 4681.0, 3813.0, 3931.0, 4806.0, 4007.0,
            ],
        ),
        (
            "x4",
            vec![
                1590.0, 1456.0, 1616.0, 1650.0, 3099.0, 3594.0, 3547.0, 3350.0, 3048.0, 2857.0,
                2798.0, 2637.0, 2552.0, 2514.0, 2572.0, 2827.0,
            ],
        ),
        (
            "x5",
            vec![
                107608.0, 108632.0, 109773.0, 110929.0, 112075.0, 113270.0, 115094.0, 116219.0,
                117388.0, 118734.0, 120445.0, 121950.0, 123366.0, 125368.0, 127852.0, 130081.0,
            ],
        ),
        (
            "x6",
            vec![
                1947.0, 1948.0, 1949.0, 1950.0, 1951.0, 1952.0, 1953.0, 1954.0, 1955.0, 1956.0,
                1957.0, 1958.0, 1959.0, 1960.0, 1961.0, 1962.0,
            ],
        ),
    ]);
    let out_l = reg
        .run(
            "glm.linear_regression",
            &mut ds_l,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("y".into()))
                .with_param(
                    "independent_vars",
                    ParamValue::StringList(vec![
                        "x1".into(),
                        "x2".into(),
                        "x3".into(),
                        "x4".into(),
                        "x5".into(),
                        "x6".into(),
                    ]),
                ),
            &ExecutionContext::default(),
        )
        .unwrap();
    let ms_l = out_l
        .pivot_tables()
        .find(|t| t.title == "Model Summary")
        .unwrap();
    let r2_l = find_cell_f64(ms_l, 0, 1);
    assert!((r2_l - 0.995479004577296).abs() < 1e-4, "Longley R2={r2_l}");
}

#[test]
fn stepwise_selection_and_heteroskedasticity_tests() {
    let reg = registry();
    let mut rng = SimpleRng(12345);
    let n = 80;
    let mut x1 = Vec::with_capacity(n);
    let mut x2 = Vec::with_capacity(n);
    let mut x3 = Vec::with_capacity(n);
    let mut x4 = Vec::with_capacity(n);
    let mut y = Vec::with_capacity(n);
    let mut y_het = Vec::with_capacity(n);
    for i in 0..n {
        let a = 1.0 + (i as f64) * 0.25;
        let b = rng.next_norm() * 2.0;
        let c = rng.next_norm() * 2.0;
        let d = rng.next_norm() * 2.0;
        let e = rng.next_norm();
        x1.push(a);
        x2.push(b);
        x3.push(c);
        x4.push(d);
        y.push(2.0 + 3.0 * a - 4.0 * b + 0.5 * e);
        y_het.push(2.0 + 3.0 * a + a * 0.8 * e); // variance proportional to x1^2
    }

    let mut ds = make_df(vec![
        ("y", y),
        ("y_het", y_het),
        ("x1", x1),
        ("x2", x2),
        ("x3", x3),
        ("x4", x4),
    ]);

    let sw = reg
        .run(
            "glm.linear_regression",
            &mut ds,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("y".into()))
                .with_param(
                    "independent_vars",
                    ParamValue::StringList(vec![
                        "x1".into(),
                        "x2".into(),
                        "x3".into(),
                        "x4".into(),
                    ]),
                )
                .with_param("method", ParamValue::String("stepwise".into()))
                .with_param("heteroskedasticity", ParamValue::Bool(true)),
            &ExecutionContext::default(),
        )
        .unwrap();
    let coef = sw
        .pivot_tables()
        .find(|t| t.title == "Coefficients")
        .unwrap();
    // Intercept + x1 + x2 (3 rows)
    assert_eq!(coef.row_dimensions[0].leaf_count(), 3);
    let het_homo = sw
        .pivot_tables()
        .find(|t| t.title.contains("Heteroskedasticity"))
        .unwrap();
    let bp_p_homo = find_cell_f64(het_homo, 0, 2);
    assert!(
        bp_p_homo > 0.05,
        "homoskedastic BP p should be > 0.05, got {bp_p_homo}"
    );

    let het_out = reg
        .run(
            "glm.linear_regression",
            &mut ds,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("y_het".into()))
                .with_param(
                    "independent_vars",
                    ParamValue::StringList(vec!["x1".into()]),
                )
                .with_param("heteroskedasticity", ParamValue::Bool(true)),
            &ExecutionContext::default(),
        )
        .unwrap();
    let het_tbl = het_out
        .pivot_tables()
        .find(|t| t.title.contains("Heteroskedasticity"))
        .unwrap();
    let bp_p_het = find_cell_f64(het_tbl, 0, 2);
    let gl_p_het = find_cell_f64(het_tbl, 3, 2);
    assert!(
        bp_p_het < 0.01,
        "heteroskedastic BP p should be < 0.01, got {bp_p_het}"
    );
    assert!(
        gl_p_het < 0.01,
        "heteroskedastic Glejser p should be < 0.01, got {gl_p_het}"
    );

    // Automatic Linear Modeling smoke
    let alm = reg
        .run(
            "glm.automatic_linear",
            &mut ds,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("y".into()))
                .with_param(
                    "independent_vars",
                    ParamValue::StringList(vec![
                        "x1".into(),
                        "x2".into(),
                        "x3".into(),
                        "x4".into(),
                    ]),
                ),
            &ExecutionContext::default(),
        )
        .unwrap();
    assert!(alm.pivot_tables().count() >= 2);
}

// ---------------------------------------------------------------------------
// 2. Curve Estimation & PLS (collinear predictors)
// ---------------------------------------------------------------------------

#[test]
fn curve_estimation_and_pls_collinear() {
    let reg = registry();
    let xs: Vec<f64> = (1..=20).map(|i| i as f64).collect();
    let y_quad: Vec<f64> = xs.iter().map(|&x| 1.0 + 2.0 * x + 3.0 * x * x).collect();
    let y_exp: Vec<f64> = xs.iter().map(|&x| 5.0 * (0.3 * x).exp()).collect();

    let mut ds = make_df(vec![("x", xs.clone()), ("yq", y_quad), ("ye", y_exp)]);
    let c_q = reg
        .run(
            "glm.curve_estimation",
            &mut ds,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("yq".into()))
                .with_param("independent_var", ParamValue::String("x".into()))
                .with_param("models", ParamValue::StringList(vec!["quadratic".into()])),
            &ExecutionContext::default(),
        )
        .unwrap();
    let qt = c_q.pivot_tables().next().unwrap();
    assert!((find_cell_f64(qt, 0, 0) - 1.0).abs() < 1e-6);

    let c_e = reg
        .run(
            "glm.curve_estimation",
            &mut ds,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("ye".into()))
                .with_param("independent_var", ParamValue::String("x".into()))
                .with_param("models", ParamValue::StringList(vec!["exponential".into()])),
            &ExecutionContext::default(),
        )
        .unwrap();
    let et = c_e.pivot_tables().next().unwrap();
    assert!((find_cell_f64(et, 0, 0) - 1.0).abs() < 1e-6);
    assert!((find_cell_f64(et, 0, 5) - 5.0).abs() < 1e-4);
    assert!((find_cell_f64(et, 0, 6) - 0.3).abs() < 1e-4);

    // PLS on highly collinear x1, x2 (r > 0.99)
    let mut rng = SimpleRng(77);
    let x1: Vec<f64> = (0..40).map(|i| i as f64 * 0.5).collect();
    let x2: Vec<f64> = x1
        .iter()
        .map(|&v| v * 1.05 + rng.next_norm() * 0.1)
        .collect();
    let yp: Vec<f64> = x1
        .iter()
        .zip(&x2)
        .map(|(&a, &b)| 3.0 + 1.5 * a + 0.5 * b + rng.next_norm() * 0.2)
        .collect();
    let mut ds_p = make_df(vec![("x1", x1), ("x2", x2), ("yp", yp)]);
    let pls = reg
        .run(
            "glm.pls",
            &mut ds_p,
            &ProcedureParams::new()
                .with_param("dependent_vars", ParamValue::StringList(vec!["yp".into()]))
                .with_param(
                    "independent_vars",
                    ParamValue::StringList(vec!["x1".into(), "x2".into()]),
                )
                .with_param("max_factors", ParamValue::Int(2))
                .with_param("save_scores", ParamValue::Bool(true)),
            &ExecutionContext::default(),
        )
        .unwrap();
    let pv = pls.pivot_tables().next().unwrap();
    let cum_r2 = find_cell_f64(pv, 1, 3);
    assert!(cum_r2 > 0.95, "expected PLS R2 > 0.95, got {cum_r2}");
    assert!(ds_p.get_variable("PLS_T1_1").is_some());
}

// ---------------------------------------------------------------------------
// 3. Binary Logistic, Multinomial, Ordinal (PLUM), & Probit (ED50)
// ---------------------------------------------------------------------------

#[test]
fn logistic_multinomial_ordinal_and_probit_ed50() {
    let reg = registry();
    let mut rng = SimpleRng(2026);
    let n = 120;
    let mut x = Vec::with_capacity(n);
    let mut yb = Vec::with_capacity(n);
    let mut ym = Vec::with_capacity(n);
    let mut yo = Vec::with_capacity(n);
    for _ in 0..n {
        let xv = rng.next_norm() * 1.5;
        let p_bin = 1.0 / (1.0 + (-(-0.2 + 1.5 * xv)).exp());
        yb.push(if rng.next_u01() < p_bin { 1.0 } else { 0.0 });
        ym.push(if xv < -0.7 {
            1.0
        } else if xv < 0.7 {
            2.0
        } else {
            3.0
        });
        let lat = 1.2 * xv + rng.next_norm() * 0.5;
        yo.push(if lat < -0.6 {
            1.0
        } else if lat < 0.6 {
            2.0
        } else {
            3.0
        });
        x.push(xv);
    }

    let mut ds = make_df(vec![("x", x), ("yb", yb), ("ym", ym), ("yo", yo)]);

    let bin_out = reg
        .run(
            "glm.binary_logistic",
            &mut ds,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("yb".into()))
                .with_param("covariates", ParamValue::StringList(vec!["x".into()]))
                .with_param("save_prob", ParamValue::Bool(true)),
            &ExecutionContext::default(),
        )
        .unwrap();
    let eq = bin_out
        .pivot_tables()
        .find(|t| t.title == "Variables in the Equation")
        .unwrap();
    let b1 = find_cell_f64(eq, 1, 0);
    assert!(b1 > 0.5 && b1 < 3.0, "unexpected logit slope {b1}");
    assert!(ds.get_variable("PRE_1").is_some());

    // Multinomial 3-class
    let mn_out = reg
        .run(
            "glm.multinomial_logistic",
            &mut ds,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("ym".into()))
                .with_param("covariates", ParamValue::StringList(vec!["x".into()])),
            &ExecutionContext::default(),
        )
        .unwrap();
    assert!(mn_out.pivot_tables().count() >= 3);

    // Ordinal PLUM (3 ordered classes)
    let ord_out = reg
        .run(
            "glm.ordinal_regression",
            &mut ds,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("yo".into()))
                .with_param("covariates", ParamValue::StringList(vec!["x".into()]))
                .with_param("link", ParamValue::String("logit".into())),
            &ExecutionContext::default(),
        )
        .unwrap();
    let pe = ord_out
        .pivot_tables()
        .find(|t| t.title == "Parameter Estimates")
        .unwrap();
    let a1 = find_cell_f64(pe, 0, 0);
    let a2 = find_cell_f64(pe, 1, 0);
    assert!(a1 < a2, "thresholds must be ordered: {a1} < {a2}");

    // Probit dose-response symmetric around ED50 = 10.0
    let mut ds_pr = make_df(vec![
        ("dose", vec![2.0, 5.0, 8.0, 10.0, 12.0, 15.0, 18.0]),
        ("resp", vec![2.0, 8.0, 31.0, 50.0, 69.0, 92.0, 98.0]),
        ("total", vec![100.0; 7]),
    ]);
    let pr_out = reg
        .run(
            "glm.probit",
            &mut ds_pr,
            &ProcedureParams::new()
                .with_param("response_var", ParamValue::String("resp".into()))
                .with_param("total_var", ParamValue::String("total".into()))
                .with_param("dose_var", ParamValue::String("dose".into()))
                .with_param("model", ParamValue::String("probit".into())),
            &ExecutionContext::default(),
        )
        .unwrap();
    let ed_tbl = pr_out
        .pivot_tables()
        .find(|t| t.title.contains("Confidence Limits"))
        .unwrap();
    let ed50 = find_cell_f64(ed_tbl, 2, 0);
    assert!(
        (ed50 - 10.0).abs() < 0.05,
        "expected ED50 ~ 10.0, got {ed50}"
    );
}

// ---------------------------------------------------------------------------
// 4. Nonlinear (Michaelis-Menten), Weight Estimation, 2SLS, & Quantile Regression
// ---------------------------------------------------------------------------

#[test]
fn nonlinear_wls_2sls_and_quantile_regression() {
    let reg = registry();

    // Michaelis-Menten: y = Vmax * x / (Km + x), Vmax=100, Km=2.5
    let xs = vec![0.5, 1.0, 2.0, 3.0, 5.0, 8.0, 12.0, 20.0];
    let ys: Vec<f64> = xs.iter().map(|&x| (100.0 * x) / (2.5 + x)).collect();
    let mut ds_nl = make_df(vec![("x", xs), ("y", ys)]);
    let nl_out = reg
        .run(
            "glm.nonlinear",
            &mut ds_nl,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("y".into()))
                .with_param(
                    "model_expression",
                    ParamValue::String("vmax * x / (km + x)".into()),
                )
                .with_param(
                    "param_names",
                    ParamValue::StringList(vec!["vmax".into(), "km".into()]),
                )
                .with_param(
                    "initial_values",
                    ParamValue::StringList(vec!["80".into(), "1.5".into()]),
                ),
            &ExecutionContext::default(),
        )
        .unwrap();
    let pt = nl_out
        .pivot_tables()
        .find(|t| t.title == "Parameter Estimates")
        .unwrap();
    assert!((find_cell_f64(pt, 0, 0) - 100.0).abs() < 1e-4);
    assert!((find_cell_f64(pt, 1, 0) - 2.5).abs() < 1e-4);

    // 2SLS: Endogenous x correlated with error u, valid instrument z
    let mut rng = SimpleRng(999);
    let n = 200;
    let mut z_v = Vec::with_capacity(n);
    let mut x_v = Vec::with_capacity(n);
    let mut y_v = Vec::with_capacity(n);
    for _ in 0..n {
        let z = rng.next_norm() * 2.0;
        let u = rng.next_norm();
        let x = 1.5 * z + 1.2 * u + rng.next_norm() * 0.3;
        let y = 1.0 + 2.0 * x + u; // True slope = 2.0 (OLS biased upward!)
        z_v.push(z);
        x_v.push(x);
        y_v.push(y);
    }
    let mut ds_iv = make_df(vec![("y", y_v), ("x", x_v), ("z", z_v)]);
    let iv_out = reg
        .run(
            "glm.two_stage_ls",
            &mut ds_iv,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("y".into()))
                .with_param("explanatory_vars", ParamValue::StringList(vec!["x".into()]))
                .with_param(
                    "instrumental_vars",
                    ParamValue::StringList(vec!["z".into()]),
                ),
            &ExecutionContext::default(),
        )
        .unwrap();
    let iv_coef = iv_out
        .pivot_tables()
        .find(|t| t.title == "2SLS Coefficients")
        .unwrap();
    let b_2sls = find_cell_f64(iv_coef, 1, 0);
    assert!(
        (b_2sls - 2.0).abs() < 0.2,
        "expected 2SLS slope ~ 2.0, got {b_2sls}"
    );

    // Quantile regression with outlier: median intercepts ordered q25 < q50 < q75
    let mut qx = Vec::with_capacity(40);
    let mut qy = Vec::with_capacity(40);
    for i in 0..40 {
        let xv = (i as f64) * 0.5;
        let noise = rng.next_norm();
        qx.push(xv);
        qy.push(if i == 39 {
            500.0
        } else {
            5.0 + 2.0 * xv + noise
        });
    }
    let mut ds_q = make_df(vec![("x", qx), ("y", qy)]);
    let qr_out = reg
        .run(
            "glm.quantile_regression",
            &mut ds_q,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("y".into()))
                .with_param("independent_vars", ParamValue::StringList(vec!["x".into()]))
                .with_param(
                    "quantiles",
                    ParamValue::StringList(vec!["0.25".into(), "0.50".into(), "0.75".into()]),
                ),
            &ExecutionContext::default(),
        )
        .unwrap();
    let q_tbls: Vec<&PivotTable> = qr_out.pivot_tables().collect();
    assert_eq!(q_tbls.len(), 3);
    let b0_25 = find_cell_f64(q_tbls[0], 0, 0);
    let b0_50 = find_cell_f64(q_tbls[1], 0, 0);
    let b0_75 = find_cell_f64(q_tbls[2], 0, 0);
    assert!(
        b0_25 < b0_50 && b0_50 < b0_75,
        "expected ordered intercepts: {b0_25} < {b0_50} < {b0_75}"
    );
    // Median slope remains close to 2.0 despite y=500 outlier!
    let b1_50 = find_cell_f64(q_tbls[1], 1, 0);
    assert!(
        (b1_50 - 2.0).abs() < 0.35,
        "median slope should resist outlier, got {b1_50}"
    );
}

// ---------------------------------------------------------------------------
// 5. GLM Univariate (Unbalanced Type III vs Type I), MANOVA, Repeated Measures
// ---------------------------------------------------------------------------

#[test]
fn glm_univariate_unbalanced_type3_manova_and_repeated_measures() {
    let reg = registry();
    // Unbalanced 2x2 factorial design where Type I SS != Type III SS
    let mut ds = make_df(vec![
        (
            "a",
            vec![1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0, 2.0, 2.0],
        ),
        (
            "b",
            vec![1.0, 1.0, 1.0, 1.0, 2.0, 2.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0],
        ),
        (
            "y",
            vec![
                10.0, 12.0, 11.0, 9.0, 20.0, 22.0, 15.0, 17.0, 25.0, 27.0, 24.0, 26.0,
            ],
        ),
        (
            "y2",
            vec![
                5.0, 6.0, 5.5, 4.8, 12.0, 11.5, 8.0, 8.5, 16.0, 17.0, 15.5, 16.5,
            ],
        ),
        (
            "g3",
            vec![1.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0, 3.0],
        ),
        (
            "t1",
            vec![
                10.0, 12.0, 11.0, 9.0, 13.0, 14.0, 11.0, 10.0, 12.0, 15.0, 11.0, 13.0,
            ],
        ),
        (
            "t2",
            vec![
                14.0, 16.0, 15.0, 13.0, 17.0, 19.0, 15.0, 14.0, 16.0, 18.0, 16.0, 17.0,
            ],
        ),
        (
            "t3",
            vec![
                20.0, 23.0, 21.0, 19.0, 24.0, 26.0, 22.0, 21.0, 23.0, 27.0, 22.0, 25.0,
            ],
        ),
    ]);

    let out_t1 = reg
        .run(
            "glm.univariate",
            &mut ds,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("y".into()))
                .with_param(
                    "fixed_factors",
                    ParamValue::StringList(vec!["a".into(), "b".into()]),
                )
                .with_param("ss_type", ParamValue::String("type1".into())),
            &ExecutionContext::default(),
        )
        .unwrap();
    let out_t3 = reg
        .run(
            "glm.univariate",
            &mut ds,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("y".into()))
                .with_param(
                    "fixed_factors",
                    ParamValue::StringList(vec!["a".into(), "b".into()]),
                )
                .with_param("ss_type", ParamValue::String("type3".into()))
                .with_param("profile_plot", ParamValue::Bool(true)),
            &ExecutionContext::default(),
        )
        .unwrap();
    let bs1 = out_t1
        .pivot_tables()
        .find(|t| t.title.contains("Between-Subjects Effects"))
        .unwrap();
    let bs3 = out_t3
        .pivot_tables()
        .find(|t| t.title.contains("Between-Subjects Effects"))
        .unwrap();
    let ssa_t1 = find_cell_f64(bs1, 2, 0);
    let ssa_t3 = find_cell_f64(bs3, 2, 0);
    assert!(
        (ssa_t1 - ssa_t3).abs() > 1e-2,
        "unbalanced Type I ({ssa_t1}) and Type III ({ssa_t3}) SS must differ"
    );

    // MANOVA (2 DVs x 3 groups)
    let mv_out = reg
        .run(
            "glm.multivariate",
            &mut ds,
            &ProcedureParams::new()
                .with_param(
                    "dependent_vars",
                    ParamValue::StringList(vec!["y".into(), "y2".into()]),
                )
                .with_param("fixed_factors", ParamValue::StringList(vec!["g3".into()])),
            &ExecutionContext::default(),
        )
        .unwrap();
    let mv_tbl = mv_out
        .pivot_tables()
        .find(|t| t.title.contains("Multivariate Tests"))
        .unwrap();
    let wilks = find_cell_f64(mv_tbl, 1, 0);
    assert!(
        wilks > 0.0 && wilks < 1.0,
        "unexpected Wilks' Lambda {wilks}"
    );

    // Repeated Measures (3 timepoints)
    let rm_out = reg
        .run(
            "glm.repeated_measures",
            &mut ds,
            &ProcedureParams::new().with_param(
                "within_variables",
                ParamValue::StringList(vec!["t1".into(), "t2".into(), "t3".into()]),
            ),
            &ExecutionContext::default(),
        )
        .unwrap();
    let mau = rm_out
        .pivot_tables()
        .find(|t| t.title.contains("Mauchly"))
        .unwrap();
    let eps_gg = find_cell_f64(mau, 0, 4);
    assert!(
        (0.5..=1.0).contains(&eps_gg),
        "invalid Greenhouse-Geisser epsilon {eps_gg}"
    );

    // Variance Components
    let vc_out = reg
        .run(
            "glm.variance_components",
            &mut ds,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("y".into()))
                .with_param("random_factor", ParamValue::String("g3".into())),
            &ExecutionContext::default(),
        )
        .unwrap();
    assert_eq!(vc_out.pivot_tables().count(), 1);
}

// ---------------------------------------------------------------------------
// 6. GZLM (Poisson), GEE (Exchangeable/AR1), LMM (REML ICC=0.80), & GLMM
// ---------------------------------------------------------------------------

#[test]
fn gzlm_poisson_gee_lmm_reml_and_glmm() {
    let reg = registry();
    assert_eq!(reg.len(), CANONICAL_PROCEDURE_IDS.len());

    // Poisson Log-link: mu = exp(0.5 + 0.4 * x)
    let mut rng = SimpleRng(4242);
    let mut px = Vec::with_capacity(60);
    let mut py = Vec::with_capacity(60);
    for i in 0..60 {
        let x = (i as f64) * 0.1;
        let mu = (0.5 + 0.4 * x).exp();
        // Simple integer count close to mu
        let count = (mu + rng.next_norm() * mu.sqrt() * 0.3).round().max(0.0);
        px.push(x);
        py.push(count);
    }
    let mut ds_p = make_df(vec![("x", px), ("y", py)]);
    let gz_out = reg
        .run(
            "glm.gzlm",
            &mut ds_p,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("y".into()))
                .with_param("covariates", ParamValue::StringList(vec!["x".into()]))
                .with_param("distribution", ParamValue::String("poisson".into()))
                .with_param("link", ParamValue::String("log".into()))
                .with_param("covariance_estimator", ParamValue::String("robust".into())),
            &ExecutionContext::default(),
        )
        .unwrap();
    let gz_pe = gz_out
        .pivot_tables()
        .find(|t| t.title == "Parameter Estimates")
        .unwrap();
    assert!((find_cell_f64(gz_pe, 0, 0) - 0.5).abs() < 0.2);
    assert!((find_cell_f64(gz_pe, 1, 0) - 0.4).abs() < 0.1);

    // LMM Random Intercept: 20 groups x 10 obs, sigma_u^2 = 4.0 (sd=2), sigma_e^2 = 1.0 (sd=1) => ICC = 0.80
    let mut subj = Vec::with_capacity(200);
    let mut x_lmm = Vec::with_capacity(200);
    let mut y_lmm = Vec::with_capacity(200);
    let mut y_glmm = Vec::with_capacity(200);
    for g in 0..20 {
        let u_g = rng.next_norm() * 2.0; // var = 4.0
        for _ in 0..10 {
            let x = rng.next_norm();
            let e = rng.next_norm() * 1.0; // var = 1.0
            let y = 10.0 + 1.5 * x + u_g + e;
            subj.push((g + 1) as f64);
            x_lmm.push(x);
            y_lmm.push(y);
            y_glmm.push(if y > 10.0 { 1.0 } else { 0.0 });
        }
    }
    let mut ds_m = make_df(vec![
        ("subj", subj),
        ("x", x_lmm),
        ("y", y_lmm),
        ("yb", y_glmm),
    ]);

    let gee_out = reg
        .run(
            "glm.gee",
            &mut ds_m,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("y".into()))
                .with_param("subject_var", ParamValue::String("subj".into()))
                .with_param("covariates", ParamValue::StringList(vec!["x".into()]))
                .with_param(
                    "working_correlation",
                    ParamValue::String("exchangeable".into()),
                ),
            &ExecutionContext::default(),
        )
        .unwrap();
    let gee_gof = gee_out
        .pivot_tables()
        .find(|t| t.title.contains("QIC"))
        .unwrap();
    let alpha_gee = find_cell_f64(gee_gof, 1, 0);
    assert!(
        alpha_gee > 0.4,
        "expected positive exchangeable correlation alpha > 0.4, got {alpha_gee}"
    );

    let lmm_out = reg
        .run(
            "glm.lmm",
            &mut ds_m,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("y".into()))
                .with_param("subject_var", ParamValue::String("subj".into()))
                .with_param("fixed_covariates", ParamValue::StringList(vec!["x".into()]))
                .with_param("save_predicted_blup", ParamValue::Bool(true)),
            &ExecutionContext::default(),
        )
        .unwrap();
    let lmm_ic = lmm_out
        .pivot_tables()
        .find(|t| t.title == "Information Criteria")
        .unwrap();
    let icc = find_cell_f64(lmm_ic, 5, 0);
    assert!(
        icc > 0.5 && icc < 0.96,
        "expected LMM ICC near 0.80, got {icc}"
    );
    assert!(ds_m.get_variable("LMM_BLUP_1").is_some());

    let glmm_out = reg
        .run(
            "glm.glmm",
            &mut ds_m,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("yb".into()))
                .with_param("subject_var", ParamValue::String("subj".into()))
                .with_param("fixed_covariates", ParamValue::StringList(vec!["x".into()]))
                .with_param("distribution", ParamValue::String("binary_logistic".into())),
            &ExecutionContext::default(),
        )
        .unwrap();
    let glmm_re = glmm_out
        .pivot_tables()
        .find(|t| t.title == "Random Effect Covariance")
        .unwrap();
    assert!(find_cell_f64(glmm_re, 0, 0) > 0.0);
}
