//! Stage 12 Offline NIST StRD Numerical Accuracy Suite, Global Edge-Case Sweep,
//! and 100,000 x 10 Performance Benchmark.

use std::time::Instant;

use indexmap::IndexMap;
use polars::prelude::*;
use rand::rngs::StdRng;
use rand::SeedableRng;
use rand_distr::{Distribution, Normal};
use stat_core::prelude::{
    CellValue, Dataset, DatasetParts, ExecutionContext, MeasureLevel, ParamValue, PivotTable,
    ProcedureOutput, ProcedureParams, SplitFileConfig, VariableMetadata,
};
use stat_transform::reshape::{sort_cases, SortKey};
use stat_validation::build_full_registry;

fn make_num_ds(name: &str, cols: Vec<(&str, Vec<f64>)>) -> Dataset {
    let nrows = cols.first().map(|(_, v)| v.len()).unwrap_or(0);
    let mut columns = Vec::with_capacity(cols.len());
    let mut variables = IndexMap::new();
    for (cname, vals) in cols {
        let opt: Vec<Option<f64>> = vals.into_iter().map(Some).collect();
        columns.push(Column::from(Series::new(PlSmallStr::from(cname), opt)));
        let mut m = VariableMetadata::new_numeric(cname).expect("valid num var");
        m.measure = MeasureLevel::Scale;
        variables.insert(cname.to_string(), m);
    }
    let df = DataFrame::new(nrows, columns).expect("valid df");
    Dataset::from_parts(DatasetParts {
        name: name.to_string(),
        file_path: None,
        df,
        variables,
        multiple_response_sets: IndexMap::new(),
        weight_variable: None,
        filter_variable: None,
        split_file: SplitFileConfig::Off,
        custom_attributes: IndexMap::new(),
    })
    .expect("valid ds")
}

fn find_table<'a>(out: &'a ProcedureOutput, needle: &str) -> &'a PivotTable {
    let nl = needle.to_ascii_lowercase();
    out.pivot_tables()
        .find(|t| t.title.to_ascii_lowercase().contains(&nl))
        .unwrap_or_else(|| {
            let titles: Vec<&str> = out.pivot_tables().map(|t| t.title.as_str()).collect();
            panic!("Table containing '{needle}' not found. Available: {titles:?}");
        })
}

fn cell_f64(tbl: &PivotTable, r: usize, c: usize) -> f64 {
    match tbl.get_cell(&[r, c]).map(|cell| &cell.value) {
        Some(CellValue::Number { value, .. }) => *value,
        Some(CellValue::Percent { value, .. }) => *value,
        Some(CellValue::PValue(p)) => *p,
        Some(CellValue::Integer(i)) => *i as f64,
        other => panic!(
            "Expected numeric cell at ({r},{c}) in '{}', got {other:?}",
            tbl.title
        ),
    }
}

fn col_idx(tbl: &PivotTable, needle: &str) -> usize {
    let nl = needle.to_ascii_lowercase();
    tbl.col_dimensions[0]
        .categories
        .iter()
        .position(|c| c.label.to_ascii_lowercase() == nl)
        .or_else(|| {
            tbl.col_dimensions[0]
                .categories
                .iter()
                .position(|c| c.label.to_ascii_lowercase().contains(&nl))
        })
        .unwrap_or_else(|| panic!("Column '{needle}' not found in '{}'", tbl.title))
}

fn row_idx(tbl: &PivotTable, needle: &str) -> usize {
    let nl = needle.to_ascii_lowercase();
    tbl.row_dimensions[0]
        .categories
        .iter()
        .position(|r| r.label.to_ascii_lowercase().contains(&nl))
        .unwrap_or_else(|| panic!("Row '{needle}' not found in '{}'", tbl.title))
}

fn rel_err(got: f64, expected: f64) -> f64 {
    if expected.abs() < 1e-15 {
        (got - expected).abs()
    } else {
        (got - expected).abs() / expected.abs()
    }
}

// ============================================================================
// 1. NIST StRD Univariate: NumAcc1, NumAcc2, NumAcc3, NumAcc4 & Michelso
// ============================================================================
#[test]
fn nist_strd_univariate_numacc_and_michelso() {
    let reg = build_full_registry();
    let ctx = ExecutionContext::default();

    let run_desc = |name: &str, vals: Vec<f64>| -> (f64, f64) {
        let mut ds = make_num_ds(name, vec![("x", vals)]);
        let out = reg
            .get("base.descriptives")
            .unwrap()
            .execute(
                &mut ds,
                &ProcedureParams::new()
                    .with_param("variables", ParamValue::StringList(vec!["x".into()])),
                &ctx,
            )
            .expect("descriptives");
        let tbl = find_table(&out, "Descriptive");
        let mean = cell_f64(tbl, 0, col_idx(tbl, "Mean"));
        let sd = cell_f64(tbl, 0, col_idx(tbl, "Std. Deviation"));
        (mean, sd)
    };

    // NumAcc1: exact mean = 10000002.0, SD = 1.0
    let (m1, s1) = run_desc("NumAcc1", vec![10000001.0, 10000003.0, 10000002.0]);
    assert!(rel_err(m1, 10000002.0) <= 1e-12, "NumAcc1 mean = {m1}");
    assert!(rel_err(s1, 1.0) <= 1e-10, "NumAcc1 sd = {s1}");

    // NumAcc2: 1001 values centered at 1.2, exact SD = 0.1
    let mut na2 = vec![1.2];
    for _ in 0..500 {
        na2.push(1.1);
        na2.push(1.3);
    }
    let (m2, s2) = run_desc("NumAcc2", na2);
    assert!(rel_err(m2, 1.2) <= 1e-10, "NumAcc2 mean = {m2}");
    assert!(rel_err(s2, 0.1) <= 1e-8, "NumAcc2 sd = {s2}");

    // NumAcc3: 1001 values centered at 1_000_000.2, exact SD = 0.1
    let mut na3 = vec![1_000_000.2];
    for _ in 0..500 {
        na3.push(1_000_000.1);
        na3.push(1_000_000.3);
    }
    let (m3, s3) = run_desc("NumAcc3", na3);
    assert!(rel_err(m3, 1_000_000.2) <= 1e-10, "NumAcc3 mean = {m3}");
    assert!(rel_err(s3, 0.1) <= 1e-7, "NumAcc3 sd = {s3}");

    // NumAcc4: 1001 values centered at 10_000_000.2, exact SD = 0.1 (extreme f64 offset)
    let mut na4 = vec![10_000_000.2];
    for _ in 0..500 {
        na4.push(10_000_000.1);
        na4.push(10_000_000.3);
    }
    let (m4, s4) = run_desc("NumAcc4", na4);
    assert!(rel_err(m4, 10_000_000.2) <= 1e-10, "NumAcc4 mean = {m4}");
    assert!(rel_err(s4, 0.1) <= 1e-6, "NumAcc4 sd = {s4}");

    // Michelso: 100 NIST Michelson speed-of-light measurements (+ 299,000 km/s)
    // Certified Mean = 299.8524, Certified SD = 0.0790105478190518
    let michelso_offsets: [f64; 100] = [
        850., 740., 900., 1070., 930., 850., 950., 980., 980., 880., 1000., 980., 930., 650., 760.,
        810., 1000., 1000., 960., 960., 960., 940., 960., 940., 880., 800., 850., 880., 900., 840.,
        830., 790., 810., 880., 880., 830., 800., 790., 760., 800., 880., 880., 880., 860., 720.,
        720., 620., 860., 970., 950., 880., 910., 850., 870., 840., 840., 850., 840., 840., 840.,
        890., 810., 810., 820., 800., 770., 760., 740., 750., 760., 910., 920., 890., 860., 880.,
        720., 840., 850., 850., 780., 890., 840., 780., 810., 760., 810., 790., 810., 820., 850.,
        870., 870., 810., 740., 810., 940., 950., 800., 810., 870.,
    ];
    let michelso: Vec<f64> = michelso_offsets
        .iter()
        .map(|&v| 299.0 + v / 1000.0)
        .collect();
    let (mm, sm) = run_desc("Michelso", michelso);
    assert!(rel_err(mm, 299.8524) <= 1e-10, "Michelso mean = {mm}");
    assert!(
        rel_err(sm, 0.0790105478190518) <= 1e-8,
        "Michelso sd = {sm}"
    );
}

// ============================================================================
// 2. NIST StRD Linear Regression: Norris, Pontius, Longley
// ============================================================================
#[test]
fn nist_strd_linear_regression_norris_pontius_longley() {
    let reg = build_full_registry();
    let ctx = ExecutionContext::default();

    // --- Norris (36 obs) ---
    let norris_x = vec![
        0.2, 337.4, 118.2, 884.6, 10.1, 226.5, 666.3, 996.3, 448.6, 777.0, 558.2, 0.4, 0.6, 775.5,
        666.9, 338.0, 447.5, 11.6, 556.0, 228.1, 995.8, 887.6, 120.2, 0.3, 0.3, 556.8, 339.1,
        887.2, 999.0, 779.0, 11.1, 118.3, 229.2, 669.1, 448.9, 0.5,
    ];
    let norris_y = vec![
        0.1, 338.8, 118.1, 888.0, 9.2, 228.1, 668.5, 998.5, 449.1, 778.9, 559.2, 0.3, 0.1, 778.1,
        668.8, 339.3, 448.9, 10.8, 557.7, 228.3, 998.0, 888.8, 119.6, 0.3, 0.6, 557.6, 339.3,
        888.0, 998.5, 778.9, 10.2, 117.6, 228.9, 668.4, 449.2, 0.2,
    ];
    let mut ds_nor = make_num_ds("Norris", vec![("x", norris_x), ("y", norris_y)]);
    let out_nor = reg
        .get("glm.linear_regression")
        .unwrap()
        .execute(
            &mut ds_nor,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("y".into()))
                .with_param("independent_vars", ParamValue::StringList(vec!["x".into()])),
            &ctx,
        )
        .expect("Norris OLS");
    let coef_nor = find_table(&out_nor, "Coefficients");
    let b0_nor = cell_f64(
        coef_nor,
        row_idx(coef_nor, "Constant"),
        col_idx(coef_nor, "B"),
    );
    let b1_nor = cell_f64(coef_nor, row_idx(coef_nor, "x"), col_idx(coef_nor, "B"));
    let se1_nor = cell_f64(
        coef_nor,
        row_idx(coef_nor, "x"),
        col_idx(coef_nor, "Std. Error"),
    );
    assert!(
        rel_err(b0_nor, -0.262323073774029) <= 1e-6,
        "Norris b0 = {b0_nor}"
    );
    assert!(
        rel_err(b1_nor, 1.00211681802045) <= 1e-6,
        "Norris b1 = {b1_nor}"
    );
    assert!(
        rel_err(se1_nor, 0.000429796848199937) <= 1e-6,
        "Norris SE(b1) = {se1_nor}"
    );

    let sum_nor = find_table(&out_nor, "Model Summary");
    let r2_nor = cell_f64(sum_nor, 0, col_idx(sum_nor, "R Square"));
    let rsd_nor = cell_f64(sum_nor, 0, col_idx(sum_nor, "Std. Error"));
    assert!(
        rel_err(r2_nor, 0.999993745883712) <= 1e-6,
        "Norris R2 = {r2_nor}"
    );
    assert!(
        rel_err(rsd_nor, 0.884796396144373) <= 1e-6,
        "Norris RSD = {rsd_nor}"
    );

    // --- Pontius (40 obs, quadratic) ---
    let pontius_x: Vec<f64> = vec![
        150000., 300000., 450000., 600000., 750000., 900000., 1050000., 1200000., 1350000.,
        1500000., 1650000., 1800000., 1950000., 2100000., 2250000., 2400000., 2550000., 2700000.,
        2850000., 3000000., 150000., 300000., 450000., 600000., 750000., 900000., 1050000.,
        1200000., 1350000., 1500000., 1650000., 1800000., 1950000., 2100000., 2250000., 2400000.,
        2550000., 2700000., 2850000., 3000000.,
    ];
    let pontius_x2: Vec<f64> = pontius_x.iter().map(|&v| v * v).collect();
    let pontius_y: Vec<f64> = vec![
        0.11019, 0.21956, 0.32949, 0.43899, 0.54803, 0.65694, 0.76562, 0.87487, 0.98292, 1.09146,
        1.20001, 1.30822, 1.41599, 1.52399, 1.63194, 1.73947, 1.84646, 1.95392, 2.06128, 2.16844,
        0.11052, 0.22018, 0.32939, 0.43886, 0.54798, 0.65739, 0.76596, 0.87474, 0.98300, 1.09150,
        1.20004, 1.30818, 1.41613, 1.52408, 1.63159, 1.73965, 1.84696, 1.95445, 2.06177, 2.16829,
    ];
    let mut ds_pon = make_num_ds(
        "Pontius",
        vec![("x", pontius_x), ("x2", pontius_x2), ("y", pontius_y)],
    );
    let out_pon = reg
        .get("glm.linear_regression")
        .unwrap()
        .execute(
            &mut ds_pon,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("y".into()))
                .with_param(
                    "independent_vars",
                    ParamValue::StringList(vec!["x".into(), "x2".into()]),
                ),
            &ctx,
        )
        .expect("Pontius OLS");
    let coef_pon = find_table(&out_pon, "Coefficients");
    let b1_pon = cell_f64(coef_pon, row_idx(coef_pon, "x"), col_idx(coef_pon, "B"));
    let b2_pon = cell_f64(coef_pon, row_idx(coef_pon, "x2"), col_idx(coef_pon, "B"));
    assert!(
        rel_err(b1_pon, 0.732059160401003e-6) <= 1e-5,
        "Pontius b1 = {b1_pon}"
    );
    assert!(
        rel_err(b2_pon, -0.316081871345029e-14) <= 1e-4,
        "Pontius b2 = {b2_pon}"
    );

    // --- Longley (16 obs, extreme collinearity) ---
    let longley_y = vec![
        60323., 61122., 60171., 61187., 63221., 63639., 64989., 63761., 66019., 67857., 68169.,
        66513., 68655., 69564., 69331., 70551.,
    ];
    let longley_x1 = vec![
        83.0, 88.5, 88.2, 89.5, 96.2, 98.1, 99.0, 100.0, 101.2, 104.6, 108.4, 110.8, 112.6, 114.2,
        115.7, 116.9,
    ];
    let longley_x2 = vec![
        234289., 259426., 258054., 284599., 328975., 346999., 365385., 363112., 397469., 419180.,
        442769., 444546., 482704., 502601., 518173., 554894.,
    ];
    let longley_x3 = vec![
        2356., 2325., 3682., 3351., 2099., 1932., 1870., 3578., 2904., 2822., 2936., 4681., 3813.,
        3931., 4806., 4007.,
    ];
    let longley_x4 = vec![
        1590., 1456., 1616., 1650., 3099., 3594., 3547., 3350., 3048., 2857., 2798., 2637., 2552.,
        2514., 2572., 2827.,
    ];
    let longley_x5 = vec![
        107608., 108632., 109773., 110929., 112075., 113270., 115094., 116219., 117388., 118734.,
        120445., 121950., 123366., 125368., 127852., 130081.,
    ];
    let longley_x6 = vec![
        1947., 1948., 1949., 1950., 1951., 1952., 1953., 1954., 1955., 1956., 1957., 1958., 1959.,
        1960., 1961., 1962.,
    ];
    let mut ds_lon = make_num_ds(
        "Longley",
        vec![
            ("y", longley_y),
            ("x1", longley_x1),
            ("x2", longley_x2),
            ("x3", longley_x3),
            ("x4", longley_x4),
            ("x5", longley_x5),
            ("x6", longley_x6),
        ],
    );
    let out_lon = reg
        .get("glm.linear_regression")
        .unwrap()
        .execute(
            &mut ds_lon,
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
            &ctx,
        )
        .expect("Longley OLS");
    let coef_lon = find_table(&out_lon, "Coefficients");
    let b0_lon = cell_f64(
        coef_lon,
        row_idx(coef_lon, "Constant"),
        col_idx(coef_lon, "B"),
    );
    let b6_lon = cell_f64(coef_lon, row_idx(coef_lon, "x6"), col_idx(coef_lon, "B"));
    let sum_lon = find_table(&out_lon, "Model Summary");
    let r2_lon = cell_f64(sum_lon, 0, col_idx(sum_lon, "R Square"));
    assert!(
        rel_err(b0_lon, -3482258.63459582) <= 1e-4,
        "Longley b0 = {b0_lon}"
    );
    assert!(
        rel_err(b6_lon, 1829.15146461355) <= 1e-4,
        "Longley b6 = {b6_lon}"
    );
    assert!(
        rel_err(r2_lon, 0.995479004577296) <= 1e-6,
        "Longley R2 = {r2_lon}"
    );
}

// ============================================================================
// 3. NIST StRD One-Way ANOVA (SmLs01, SmLs02, SmLs03 offset stability)
// ============================================================================
#[test]
fn nist_strd_oneway_anova_smls() {
    let reg = build_full_registry();
    let ctx = ExecutionContext::default();

    // Exact balanced ANOVA across 3 offset scales (10^0, 10^4, 10^7):
    // 9 groups x 10 obs, group g in 0..9 has 5 obs of (base + g - 1) and 5 obs of (base + g + 1)
    // Exact SS_between = 10 * sum_{g=0..8} (g-4)^2 = 10 * 60 = 600, df1 = 8 => MSB = 75.0
    // Exact SS_within = 90 * 1^2 = 90, df2 = 81 => MSW = 90/81 = 10/9, F = 75 / (10/9) = 67.5
    for (label, base) in [
        ("SmLs01", 0.0_f64),
        ("SmLs02", 1e4_f64),
        ("SmLs03", 1e7_f64),
    ] {
        let mut y = Vec::with_capacity(90);
        let mut grp = Vec::with_capacity(90);
        for g in 0..9 {
            for k in 0..10 {
                let delta = if k < 5 { -1.0 } else { 1.0 };
                y.push(base + (g as f64) + delta);
                grp.push((g + 1) as f64);
            }
        }
        let mut ds = make_num_ds(label, vec![("y", y), ("grp", grp)]);
        let out = reg
            .get("base.oneway_anova")
            .unwrap()
            .execute(
                &mut ds,
                &ProcedureParams::new()
                    .with_param("dependent_vars", ParamValue::StringList(vec!["y".into()]))
                    .with_param("factor_var", ParamValue::String("grp".into())),
                &ctx,
            )
            .expect("oneway_anova");
        let tbl = find_table(&out, "ANOVA");
        let msb = cell_f64(tbl, row_idx(tbl, "Between"), col_idx(tbl, "Mean Square"));
        let msw = cell_f64(tbl, row_idx(tbl, "Within"), col_idx(tbl, "Mean Square"));
        let f_stat = cell_f64(tbl, row_idx(tbl, "Between"), col_idx(tbl, "F"));
        assert!(rel_err(msb, 75.0) <= 1e-6, "{label} MSB = {msb}");
        assert!(rel_err(msw, 10.0 / 9.0) <= 1e-6, "{label} MSW = {msw}");
        assert!(rel_err(f_stat, 67.5) <= 1e-6, "{label} F = {f_stat}");
    }
}

// ============================================================================
// 4. NIST StRD Nonlinear Regression: Misra1a (Levenberg-Marquardt)
// ============================================================================
#[test]
fn nist_strd_nonlinear_misra1a() {
    let reg = build_full_registry();
    let ctx = ExecutionContext::default();

    let x = vec![
        77.6, 114.9, 141.1, 190.8, 239.9, 289.0, 332.8, 378.4, 434.8, 477.3, 536.8, 593.1, 689.1,
        760.0,
    ];
    let y = vec![
        10.07, 14.73, 17.94, 23.93, 29.61, 35.18, 40.02, 44.82, 50.76, 55.05, 61.01, 66.40, 75.47,
        81.78,
    ];
    let mut ds = make_num_ds("Misra1a", vec![("x", x), ("y", y)]);
    let out = reg
        .get("glm.nonlinear")
        .unwrap()
        .execute(
            &mut ds,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("y".into()))
                .with_param(
                    "model_expression",
                    ParamValue::String("b1 * (1 - EXP(-b2 * x))".into()),
                )
                .with_param(
                    "param_names",
                    ParamValue::StringList(vec!["b1".into(), "b2".into()]),
                )
                .with_param(
                    "initial_values",
                    ParamValue::StringList(vec!["250".into(), "0.0005".into()]),
                ),
            &ctx,
        )
        .expect("Misra1a nonlinear");
    let tbl = find_table(&out, "Parameter Estimates");
    let b1 = cell_f64(tbl, row_idx(tbl, "b1"), col_idx(tbl, "Estimate"));
    let b2 = cell_f64(tbl, row_idx(tbl, "b2"), col_idx(tbl, "Estimate"));
    assert!(rel_err(b1, 238.94212918) <= 1e-4, "Misra1a b1 = {b1}");
    assert!(rel_err(b2, 0.00055015643181) <= 1e-4, "Misra1a b2 = {b2}");
}

// ============================================================================
// 5. Global Edge-Case Sweep across ALL 95 Procedures (No Panic, No NaN/Inf leak)
// ============================================================================
#[test]
fn global_edge_case_sweep_all_95_procedures() {
    let reg = build_full_registry();
    assert_eq!(reg.len(), 95, "Expected all 95 procedures registered");
    let ctx = ExecutionContext {
        random_seed: Some(42),
        ..Default::default()
    };

    let empty_ds = Dataset::new("empty");
    let one_row_ds = make_num_ds(
        "one_row",
        vec![("x", vec![1.0]), ("y", vec![2.0]), ("g", vec![1.0])],
    );
    let const_ds = make_num_ds(
        "constant",
        vec![
            ("x", vec![5.0; 12]),
            ("y", vec![5.0; 12]),
            ("g", vec![1.0; 12]),
        ],
    );
    let all_null_df = DataFrame::new(
        10,
        vec![
            Column::from(Series::new("x".into(), vec![Option::<f64>::None; 10])),
            Column::from(Series::new("y".into(), vec![Option::<f64>::None; 10])),
            Column::from(Series::new("g".into(), vec![Option::<f64>::None; 10])),
        ],
    )
    .unwrap();
    let mut vars = IndexMap::new();
    for nm in ["x", "y", "g"] {
        vars.insert(nm.into(), VariableMetadata::new_numeric(nm).unwrap());
    }
    let null_ds = Dataset::from_parts(DatasetParts {
        name: "all_null".into(),
        file_path: None,
        df: all_null_df,
        variables: vars,
        multiple_response_sets: IndexMap::new(),
        weight_variable: None,
        filter_variable: None,
        split_file: SplitFileConfig::Off,
        custom_attributes: IndexMap::new(),
    })
    .unwrap();

    let params = ProcedureParams::new()
        .with_param(
            "variables",
            ParamValue::StringList(vec!["x".into(), "y".into()]),
        )
        .with_param("variable", ParamValue::String("x".into()))
        .with_param("dependent", ParamValue::String("y".into()))
        .with_param("dependent_var", ParamValue::String("y".into()))
        .with_param("dependents", ParamValue::StringList(vec!["y".into()]))
        .with_param("independents", ParamValue::StringList(vec!["x".into()]))
        .with_param("independent_vars", ParamValue::StringList(vec!["x".into()]))
        .with_param("covariates", ParamValue::StringList(vec!["x".into()]))
        .with_param("factor", ParamValue::String("g".into()))
        .with_param("factor_var", ParamValue::String("g".into()))
        .with_param("grouping_var", ParamValue::String("g".into()))
        .with_param("test_var", ParamValue::String("x".into()));

    for meta in reg.list_metadata() {
        let proc = reg.get(&meta.id).expect("registered proc");
        for template_ds in [&empty_ds, &one_row_ds, &const_ds, &null_ds] {
            let mut ds = template_ds.clone();
            if proc.validate(&ds, &params).is_ok() {
                if let Ok(out) = proc.execute(&mut ds, &params, &ctx) {
                    for tbl in out.pivot_tables() {
                        for cell in &tbl.cells {
                            if let CellValue::Number { value, .. } = cell.value {
                                assert!(
                                    value.is_finite(),
                                    "Procedure '{}' leaked non-finite cell ({value}) on dataset '{}'",
                                    meta.id,
                                    template_ds.name
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

// ============================================================================
// 6. Performance Benchmark: 100,000 rows x 10 columns
// ============================================================================
#[test]
fn performance_benchmark_100k_rows() {
    let n = 100_000usize;
    let mut rng = StdRng::seed_from_u64(12345);
    let normal = Normal::new(0.0, 1.0).unwrap();

    let mut cols: Vec<(&str, Vec<f64>)> = Vec::with_capacity(10);
    let names = ["x1", "x2", "x3", "x4", "x5", "x6", "x7", "x8", "x9", "y"];
    let mut x1 = Vec::with_capacity(n);
    let mut x2 = Vec::with_capacity(n);
    let mut y = Vec::with_capacity(n);
    for _ in 0..n {
        let a = normal.sample(&mut rng);
        let b = normal.sample(&mut rng);
        x1.push(a);
        x2.push(b);
        y.push(2.5 + 1.3 * a - 0.7 * b + 0.5 * normal.sample(&mut rng));
    }
    cols.push((names[0], x1));
    cols.push((names[1], x2));
    for nm in &names[2..9] {
        let v: Vec<f64> = (0..n).map(|_| normal.sample(&mut rng)).collect();
        cols.push((nm, v));
    }
    cols.push((names[9], y));

    let mut ds = make_num_ds("bench_100k", cols);
    let reg = build_full_registry();
    let ctx = ExecutionContext::default();

    // 1. slice_page (first 200 rows)
    let t0 = Instant::now();
    let page = ds.dataframe().slice(0, 200);
    let slice_ms = t0.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(page.height(), 200);

    // 2. sort_cases
    let t1 = Instant::now();
    sort_cases(
        &mut ds,
        &[SortKey {
            variable: "x1".into(),
            descending: false,
        }],
    )
    .expect("sort_cases 100k");
    let sort_ms = t1.elapsed().as_secs_f64() * 1000.0;

    // 3. base.descriptives (all 10 columns)
    let t2 = Instant::now();
    let desc_out = reg
        .get("base.descriptives")
        .unwrap()
        .execute(
            &mut ds,
            &ProcedureParams::new().with_param(
                "variables",
                ParamValue::StringList(names.iter().map(|s| (*s).to_string()).collect()),
            ),
            &ctx,
        )
        .expect("descriptives 100k");
    let desc_ms = t2.elapsed().as_secs_f64() * 1000.0;
    assert!(!desc_out.items.is_empty());

    // 4. glm.linear_regression (y ~ x1 + x2 + x3)
    let t3 = Instant::now();
    let reg_out = reg
        .get("glm.linear_regression")
        .unwrap()
        .execute(
            &mut ds,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("y".into()))
                .with_param(
                    "independent_vars",
                    ParamValue::StringList(vec!["x1".into(), "x2".into(), "x3".into()]),
                ),
            &ctx,
        )
        .expect("linear_regression 100k");
    let reg_ms = t3.elapsed().as_secs_f64() * 1000.0;
    assert!(!reg_out.items.is_empty());

    println!(
        "[BENCH 100k x 10] slice_page={slice_ms:.2}ms | sort_cases={sort_ms:.2}ms | descriptives={desc_ms:.2}ms | linear_regression={reg_ms:.2}ms"
    );
}
