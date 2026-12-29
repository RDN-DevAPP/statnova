use indexmap::IndexMap;
use polars::prelude::*;
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};
use rand_distr::{Distribution, Normal};
use stat_addons::missing_values::pool_rubins_rules;
use stat_core::prelude::{
    CellValue, ChartType, Dataset, DatasetParts, ExecutionContext, MeasureLevel, OutputItem,
    ParamValue, PivotTable, ProcedureOutput, ProcedureParams, ProcedureRegistry, SplitFileConfig,
    VariableMetadata,
};
use stat_syntax::{execute_script, SyntaxSession};

fn make_registry() -> ProcedureRegistry {
    let mut reg = ProcedureRegistry::new();
    let _ = stat_base::register_all(&mut reg);
    let _ = stat_addons::register_all(&mut reg);
    reg
}

fn make_ctx(seed: u64) -> ExecutionContext {
    ExecutionContext {
        random_seed: Some(seed),
        ..Default::default()
    }
}

fn make_dataset(name: &str, cols: Vec<Column>) -> Dataset {
    let mut metas = IndexMap::new();
    for c in &cols {
        let nm = c.name().to_string();
        let meta = match c.dtype() {
            DataType::String => VariableMetadata::new_string(&nm, 32).expect("valid str var"),
            _ => {
                let mut m = VariableMetadata::new_numeric(&nm).expect("valid num var");
                m.measure = MeasureLevel::Scale;
                m
            }
        };
        metas.insert(nm, meta);
    }
    let nrows = cols.first().map(|c| c.len()).unwrap_or(0);
    let df = DataFrame::new(nrows, cols).expect("valid test dataframe");
    Dataset::from_parts(DatasetParts {
        name: name.to_string(),
        file_path: None,
        df,
        variables: metas,
        weight_variable: None,
        filter_variable: None,
        split_file: SplitFileConfig::Off,
        multiple_response_sets: IndexMap::new(),
        custom_attributes: IndexMap::new(),
    })
    .expect("valid test dataset")
}

fn json_to_param(v: serde_json::Value) -> ParamValue {
    match v {
        serde_json::Value::Bool(b) => ParamValue::Bool(b),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                ParamValue::Int(i)
            } else {
                ParamValue::Float(n.as_f64().unwrap_or(0.0))
            }
        }
        serde_json::Value::String(s) => ParamValue::String(s),
        serde_json::Value::Array(arr) => ParamValue::StringList(
            arr.into_iter()
                .map(|x| match x {
                    serde_json::Value::String(s) => s,
                    other => other.to_string(),
                })
                .collect(),
        ),
        other => ParamValue::String(other.to_string()),
    }
}

fn params_from(pairs: Vec<(&str, serde_json::Value)>) -> ProcedureParams {
    let mut p = ProcedureParams::new();
    for (k, v) in pairs {
        p = p.with_param(k, json_to_param(v));
    }
    p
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

fn cell_f64(tbl: &PivotTable, r: usize, c: usize) -> Option<f64> {
    match tbl.get_cell(&[r, c]).map(|cell| &cell.value) {
        Some(CellValue::Number { value, .. }) => Some(*value),
        Some(CellValue::Percent { value, .. }) => Some(*value),
        Some(CellValue::PValue(p)) => Some(*p),
        Some(CellValue::Integer(i)) => Some(*i as f64),
        Some(CellValue::Text(s)) => s.trim().trim_end_matches('%').parse::<f64>().ok(),
        _ => None,
    }
}

fn cell_text(tbl: &PivotTable, r: usize, c: usize) -> String {
    match tbl.get_cell(&[r, c]).map(|cell| &cell.value) {
        Some(CellValue::Text(s)) => s.clone(),
        Some(CellValue::Number { value, .. }) => format!("{value:.4}"),
        Some(CellValue::Percent { value, .. }) => format!("{value:.2}%"),
        Some(CellValue::PValue(p)) => format!("{p:.4}"),
        Some(CellValue::Integer(v)) => v.to_string(),
        _ => String::new(),
    }
}

fn nrows(tbl: &PivotTable) -> usize {
    tbl.row_dimensions
        .first()
        .map(|d| d.categories.len())
        .unwrap_or(0)
}

fn ncols(tbl: &PivotTable) -> usize {
    tbl.col_dimensions
        .first()
        .map(|d| d.categories.len())
        .unwrap_or(0)
}

fn col_idx(tbl: &PivotTable, needle: &str) -> usize {
    let nl = needle.to_ascii_lowercase();
    let cats = &tbl.col_dimensions[0].categories;
    cats.iter()
        .position(|c| c.label.to_ascii_lowercase().contains(&nl))
        .unwrap_or_else(|| {
            panic!(
                "Column '{needle}' not found in '{}'. Cols: {cats:?}",
                tbl.title
            );
        })
}

fn row_idx(tbl: &PivotTable, needle: &str) -> usize {
    let nl = needle.to_ascii_lowercase();
    let cats = &tbl.row_dimensions[0].categories;
    cats.iter()
        .position(|r| r.label.to_ascii_lowercase().contains(&nl))
        .unwrap_or_else(|| {
            panic!(
                "Row '{needle}' not found in '{}'. Rows: {cats:?}",
                tbl.title
            );
        })
}

// ============================================================================
// 1. Survival Analysis: Gehan Leukemia (KM, Life Tables, Cox Regression)
// ============================================================================
#[test]
fn survival_gehan_leukemia() {
    let time: Vec<f64> = vec![
        6., 6., 6., 6., 7., 9., 10., 10., 11., 13., 16., 17., 19., 20., 22., 23., 25., 32., 32.,
        34., 35., 1., 1., 2., 2., 3., 4., 4., 5., 5., 8., 8., 8., 8., 11., 11., 12., 12., 15., 17.,
        22., 23.,
    ];
    let status: Vec<f64> = vec![
        1., 1., 1., 0., 1., 0., 1., 0., 0., 1., 1., 0., 0., 0., 1., 1., 0., 0., 0., 0., 0., 1., 1.,
        1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1.,
    ];
    let group: Vec<f64> = vec![
        1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 0., 0.,
        0., 0., 0., 0., 0., 0., 0., 0., 0., 0., 0., 0., 0., 0., 0., 0., 0., 0., 0.,
    ];

    let mut ds = make_dataset(
        "gehan",
        vec![
            Column::new("time".into(), time),
            Column::new("status".into(), status),
            Column::new("group".into(), group),
        ],
    );
    let reg = make_registry();
    let ctx = make_ctx(42);

    // Life Tables
    let lt_out = reg
        .get("addons.life_tables")
        .unwrap()
        .execute(
            &mut ds,
            &params_from(vec![
                ("time_var", serde_json::json!("time")),
                ("status_var", serde_json::json!("status")),
                ("factor_var", serde_json::json!("group")),
                ("interval_width", serde_json::json!(5.0)),
            ]),
            &ctx,
        )
        .expect("life_tables");
    assert!(!lt_out.items.is_empty());

    // Kaplan-Meier
    let km_out = reg
        .get("addons.kaplan_meier")
        .unwrap()
        .execute(
            &mut ds,
            &params_from(vec![
                ("time_var", serde_json::json!("time")),
                ("status_var", serde_json::json!("status")),
                ("factor_var", serde_json::json!("group")),
                ("event_value", serde_json::json!(1.0)),
            ]),
            &ctx,
        )
        .expect("kaplan_meier");

    let comp_tbl = find_table(&km_out, "Overall Comparisons");
    let lr_p = cell_f64(
        comp_tbl,
        row_idx(comp_tbl, "Log Rank"),
        col_idx(comp_tbl, "Sig"),
    )
    .expect("log rank p");
    assert!(lr_p < 0.001, "Expected Log-Rank p < 0.001, got {lr_p}");

    let med_tbl = find_table(&km_out, "Means and Medians");
    let med_c = col_idx(med_tbl, "Median");
    let med_ctrl = cell_f64(med_tbl, row_idx(med_tbl, "0"), med_c).expect("control median");
    let med_6mp = cell_f64(med_tbl, row_idx(med_tbl, "1"), med_c).expect("6mp median");
    assert!(
        (med_ctrl - 8.0).abs() <= 1e-4,
        "Control median = {med_ctrl}"
    );
    assert!((med_6mp - 23.0).abs() <= 1e-4, "6-MP median = {med_6mp}");
    assert!(km_out.items.iter().any(|i| matches!(
        i,
        OutputItem::Chart(c) if c.chart_type == ChartType::KaplanMeier
    )));

    // Cox Regression (Breslow ties): beta for group(1=6-MP) is -1.509188, HR = 0.221089
    let cox_out = reg
        .get("addons.cox_regression")
        .unwrap()
        .execute(
            &mut ds,
            &params_from(vec![
                ("time_var", serde_json::json!("time")),
                ("status_var", serde_json::json!("status")),
                ("covariates", serde_json::json!(["group"])),
                ("ties", serde_json::json!("breslow")),
                ("save_survival", serde_json::json!(true)),
                ("save_hazard", serde_json::json!(true)),
                ("save_xb", serde_json::json!(true)),
            ]),
            &ctx,
        )
        .expect("cox_regression");
    let eq_tbl = find_table(&cox_out, "Variables in the Equation");
    let hr = cell_f64(eq_tbl, row_idx(eq_tbl, "group"), col_idx(eq_tbl, "Exp(B)")).expect("Cox HR");
    let expected_hr = (-1.509188_f64).exp();
    assert!(
        (hr - expected_hr).abs() <= 1e-4,
        "Expected Cox Breslow HR ~ {expected_hr:.6}, got {hr:.6}"
    );
    assert!(ds.variables().contains_key("SUR_1"));
    assert!(ds.variables().contains_key("HAZ_1"));
    assert!(ds.variables().contains_key("XBE_1"));
}

// ============================================================================
// 2. Forecasting: Seasonal Decompose, Spectral, Winters, ARIMA(1,0,0), ACF, TCM
// ============================================================================
#[test]
fn forecasting_seasonal_arima_spectral_tcm() {
    let reg = make_registry();
    let ctx = make_ctx(101);
    let mut rng = StdRng::seed_from_u64(101);
    let noise = Normal::new(0.0, 0.5).unwrap();

    let n = 72usize;
    let seasonal: Vec<f64> = (0..n)
        .map(|t| {
            100.0
                + 0.8 * (t as f64)
                + 15.0 * (2.0 * std::f64::consts::PI * (t as f64) / 12.0).sin()
                + noise.sample(&mut rng)
        })
        .collect();
    let mut ds_seas = make_dataset("seasonal", vec![Column::new("y".into(), seasonal)]);

    // Seasonal Decomposition
    let dec_out = reg
        .get("addons.ts_decompose")
        .unwrap()
        .execute(
            &mut ds_seas,
            &params_from(vec![
                ("variable", serde_json::json!("y")),
                ("period", serde_json::json!(12)),
                ("model_type", serde_json::json!("additive")),
                ("save_components", serde_json::json!(true)),
            ]),
            &ctx,
        )
        .expect("ts_decompose");
    let sf_tbl = find_table(&dec_out, "Seasonal Factors");
    assert_eq!(nrows(sf_tbl), 12);
    assert!(ds_seas.variables().contains_key("SAS_1"));
    assert!(ds_seas.variables().contains_key("STC_1"));
    assert!(ds_seas.variables().contains_key("ERR_1"));

    // Spectral Analysis: dominant frequency ~ 1/12 = 0.0833
    let sp_out = reg
        .get("addons.ts_spectral")
        .unwrap()
        .execute(
            &mut ds_seas,
            &params_from(vec![
                ("variable", serde_json::json!("y")),
                ("window", serde_json::json!("tukey_hamming")),
            ]),
            &ctx,
        )
        .expect("ts_spectral");
    let dom_tbl = find_table(&sp_out, "Dominant");
    let top_freq = cell_f64(dom_tbl, row_idx(dom_tbl, "Freq"), 0).expect("dominant freq");
    assert!(
        (top_freq - (1.0 / 12.0)).abs() < 0.025,
        "Expected peak frequency ~ 1/12 (0.0833), got {top_freq}"
    );

    // Winters Additive: low MAPE
    let win_out = reg
        .get("addons.ts_modeler")
        .unwrap()
        .execute(
            &mut ds_seas,
            &params_from(vec![
                ("dependent_var", serde_json::json!("y")),
                ("method", serde_json::json!("winters_additive")),
                ("period", serde_json::json!(12)),
                ("horizon", serde_json::json!(6)),
            ]),
            &ctx,
        )
        .expect("winters_additive");
    let fit_tbl = find_table(&win_out, "Model Fit");
    let mape = cell_f64(fit_tbl, row_idx(fit_tbl, "MAPE"), 0).expect("MAPE");
    assert!(mape < 5.0, "Expected Winters MAPE < 5%, got {mape}");

    // ARIMA(1,0,0) with phi1 = 0.7 -> Ljung-Box p > 0.05
    let mut ar_series = Vec::with_capacity(120);
    let mut prev = 0.0;
    let eps = Normal::new(0.0, 1.0).unwrap();
    for _ in 0..120 {
        prev = 0.7 * prev + eps.sample(&mut rng);
        ar_series.push(prev);
    }
    let mut ds_ar = make_dataset("ar1", vec![Column::new("x".into(), ar_series)]);
    let ar_out = reg
        .get("addons.ts_modeler")
        .unwrap()
        .execute(
            &mut ds_ar,
            &params_from(vec![
                ("dependent_var", serde_json::json!("x")),
                ("method", serde_json::json!("arima")),
                ("p", serde_json::json!(1)),
                ("d", serde_json::json!(0)),
                ("q", serde_json::json!(0)),
                ("horizon", serde_json::json!(5)),
            ]),
            &ctx,
        )
        .expect("arima(1,0,0)");
    let ar_fit = find_table(&ar_out, "Model Statistics");
    let lb_p = cell_f64(ar_fit, 0, col_idx(ar_fit, "Sig")).expect("Ljung-Box Sig");
    assert!(
        lb_p > 0.05,
        "Expected Ljung-Box p > 0.05 for AR(1), got {lb_p}"
    );

    // ACF/PACF
    let acf_out = reg
        .get("addons.ts_acf_pacf")
        .unwrap()
        .execute(
            &mut ds_ar,
            &params_from(vec![
                ("variables", serde_json::json!(["x"])),
                ("max_lag", serde_json::json!(12)),
            ]),
            &ctx,
        )
        .expect("ts_acf_pacf");
    assert!(acf_out.items.iter().any(|i| matches!(
        i,
        OutputItem::Chart(c) if c.chart_type == ChartType::AcfPacf
    )));

    // TCM: X Granger-causes Y (Y_t = 0.85 * X_{t-1} + noise)
    let mut gx = Vec::with_capacity(100);
    let mut gy = Vec::with_capacity(100);
    for t in 0..100 {
        let xv = eps.sample(&mut rng);
        gx.push(xv);
        let yv = if t == 0 {
            eps.sample(&mut rng)
        } else {
            0.85 * gx[t - 1] + 0.3 * eps.sample(&mut rng)
        };
        gy.push(yv);
    }
    let mut ds_tcm = make_dataset(
        "tcm",
        vec![Column::new("x".into(), gx), Column::new("y".into(), gy)],
    );
    let tcm_out = reg
        .get("addons.ts_tcm")
        .unwrap()
        .execute(
            &mut ds_tcm,
            &params_from(vec![
                ("variables", serde_json::json!(["x", "y"])),
                ("max_lag", serde_json::json!(3)),
            ]),
            &ctx,
        )
        .expect("ts_tcm");
    let granger_tbl = find_table(&tcm_out, "Granger");
    let sig_c = col_idx(granger_tbl, "Sig");
    let xy_r = granger_tbl.row_dimensions[0]
        .categories
        .iter()
        .position(|lbl| {
            let l = lbl.label.to_ascii_lowercase();
            l.starts_with("x") && l.contains("y")
        })
        .expect("X -> Y Granger row");
    let gp = cell_f64(granger_tbl, xy_r, sig_c).expect("Granger p");
    assert!(gp < 0.01, "Expected Granger X -> Y p < 0.01, got {gp}");
}

// ============================================================================
// 3. Bayesian Statistics: Large effect BF10 > 10, Null BF10 < 1
// ============================================================================
#[test]
fn bayesian_ttest_and_models() {
    let reg = make_registry();
    let ctx = make_ctx(7);
    let mut rng = StdRng::seed_from_u64(7);
    let n0 = Normal::new(0.0, 1.0).unwrap();
    let n1 = Normal::new(1.5, 1.0).unwrap();

    let mut y_large = Vec::new();
    let mut y_null = Vec::new();
    let mut grp = Vec::new();
    for i in 0..40 {
        let base = n0.sample(&mut rng);
        if i < 20 {
            y_large.push(base);
            y_null.push((i % 10) as f64);
            grp.push(0.0);
        } else {
            y_large.push(n1.sample(&mut rng));
            y_null.push(((i - 20) % 10) as f64);
            grp.push(1.0);
        }
    }
    let mut ds = make_dataset(
        "bayes",
        vec![
            Column::new("y_large".into(), y_large),
            Column::new("y_null".into(), y_null),
            Column::new("grp".into(), grp),
        ],
    );

    let out_large = reg
        .get("addons.bayes_ttest")
        .unwrap()
        .execute(
            &mut ds,
            &params_from(vec![
                ("mode", serde_json::json!("independent")),
                ("test_var", serde_json::json!("y_large")),
                ("grouping_var", serde_json::json!("grp")),
            ]),
            &ctx,
        )
        .expect("bayes_ttest large");
    let bf_tbl = find_table(&out_large, "Bayes Factor");
    let bf_large = cell_f64(bf_tbl, 0, col_idx(bf_tbl, "BF10")).expect("BF10 large");
    assert!(
        bf_large > 10.0,
        "Expected BF10 > 10 for d~1.5, got {bf_large}"
    );

    let out_null = reg
        .get("addons.bayes_ttest")
        .unwrap()
        .execute(
            &mut ds,
            &params_from(vec![
                ("mode", serde_json::json!("independent")),
                ("test_var", serde_json::json!("y_null")),
                ("grouping_var", serde_json::json!("grp")),
            ]),
            &ctx,
        )
        .expect("bayes_ttest null");
    let bf_null_tbl = find_table(&out_null, "Bayes Factor");
    let bf_null = cell_f64(bf_null_tbl, 0, col_idx(bf_null_tbl, "BF10")).expect("BF10 null");
    assert!(
        bf_null < 1.0,
        "Expected BF10 < 1 for perfect null, got {bf_null}"
    );

    assert!(reg
        .get("addons.bayes_anova")
        .unwrap()
        .execute(
            &mut ds,
            &params_from(vec![
                ("dependent_var", serde_json::json!("y_large")),
                ("factor_var", serde_json::json!("grp")),
            ]),
            &ctx,
        )
        .is_ok());
    assert!(reg
        .get("addons.bayes_regression")
        .unwrap()
        .execute(
            &mut ds,
            &params_from(vec![
                ("dependent_var", serde_json::json!("y_large")),
                ("independent_vars", serde_json::json!(["grp"])),
            ]),
            &ctx,
        )
        .is_ok());
    assert!(reg
        .get("addons.bayes_corr")
        .unwrap()
        .execute(
            &mut ds,
            &params_from(vec![("variables", serde_json::json!(["y_large", "grp"]))]),
            &ctx,
        )
        .is_ok());
    assert!(reg
        .get("addons.bayes_counts")
        .unwrap()
        .execute(
            &mut ds,
            &params_from(vec![
                ("mode", serde_json::json!("binomial")),
                ("variable", serde_json::json!("grp")),
            ]),
            &ctx,
        )
        .is_ok());
}

// ============================================================================
// 4. Resampling: Bootstrap BCa & Exact/Monte Carlo Tests
// ============================================================================
#[test]
fn resampling_bootstrap_and_exact() {
    let reg = make_registry();
    let ctx = make_ctx(202);
    let mut rng = StdRng::seed_from_u64(202);
    let dist = Normal::new(50.0, 10.0).unwrap();
    let n = 60usize;
    let vals: Vec<f64> = (0..n).map(|_| dist.sample(&mut rng)).collect();
    let sample_mean = vals.iter().sum::<f64>() / (n as f64);
    let sample_sd =
        (vals.iter().map(|v| (v - sample_mean).powi(2)).sum::<f64>() / ((n - 1) as f64)).sqrt();
    let analytic_se = sample_sd / (n as f64).sqrt();

    let mut ds = make_dataset("boot", vec![Column::new("x".into(), vals)]);
    let b_out = reg
        .get("addons.bootstrap_runner")
        .unwrap()
        .execute(
            &mut ds,
            &params_from(vec![
                ("variables", serde_json::json!(["x"])),
                ("statistic", serde_json::json!("mean")),
                ("n_samples", serde_json::json!(600)),
                ("ci_method", serde_json::json!("bca")),
            ]),
            &ctx,
        )
        .expect("bootstrap_runner");
    let b_tbl = find_table(&b_out, "Bootstrap Results");
    let boot_se = cell_f64(b_tbl, 0, col_idx(b_tbl, "Std. Error")).expect("boot SE");
    let lo = cell_f64(b_tbl, 0, col_idx(b_tbl, "Lower")).expect("CI lower");
    let hi = cell_f64(b_tbl, 0, col_idx(b_tbl, "Upper")).expect("CI upper");
    assert!(
        (boot_se - analytic_se).abs() / analytic_se < 0.25,
        "Expected boot SE ~ {analytic_se:.3}, got {boot_se:.3}"
    );
    assert!(lo < sample_mean && sample_mean < hi);

    let mut row_v = Vec::new();
    let mut col_v = Vec::new();
    for _ in 0..18 {
        row_v.push(1.0);
        col_v.push(1.0);
    }
    for _ in 0..2 {
        row_v.push(1.0);
        col_v.push(2.0);
    }
    for _ in 0..1 {
        row_v.push(1.0);
        col_v.push(3.0);
    }
    for _ in 0..2 {
        row_v.push(2.0);
        col_v.push(1.0);
    }
    for _ in 0..12 {
        row_v.push(2.0);
        col_v.push(2.0);
    }
    for _ in 0..15 {
        row_v.push(2.0);
        col_v.push(3.0);
    }
    let mut ds_ex = make_dataset(
        "exact",
        vec![
            Column::new("r".into(), row_v),
            Column::new("c".into(), col_v),
        ],
    );
    let ex_out = reg
        .get("addons.exact_tests")
        .unwrap()
        .execute(
            &mut ds_ex,
            &params_from(vec![
                ("test", serde_json::json!("fisher_rc")),
                ("var1", serde_json::json!("r")),
                ("var2", serde_json::json!("c")),
                ("n_samples", serde_json::json!(2000)),
            ]),
            &ctx,
        )
        .expect("exact_tests");
    let ex_tbl = find_table(&ex_out, "Exact");
    let p_val = cell_f64(ex_tbl, 0, col_idx(ex_tbl, "Sig")).expect("exact p");
    assert!(p_val < 0.01, "Expected Exact 2x3 p < 0.01, got {p_val}");
}

// ============================================================================
// 5. Missing Values: Little's MCAR & Multiple Imputation FCS + Rubin Pooling
// ============================================================================
#[test]
fn missing_values_mva_and_mi_rubin() {
    let reg = make_registry();
    let ctx = make_ctx(42);
    let mut rng = StdRng::seed_from_u64(42);
    let nrm = Normal::new(0.0, 1.0).unwrap();

    let n = 200usize;
    let mut x1_mcar = Vec::with_capacity(n);
    let mut x2_mcar = Vec::with_capacity(n);
    for _ in 0..n {
        let a = nrm.sample(&mut rng);
        let b = 0.6 * a + nrm.sample(&mut rng);
        x1_mcar.push(if rng.random_range(0.0..1.0) < 0.15 {
            None
        } else {
            Some(a)
        });
        x2_mcar.push(if rng.random_range(0.0..1.0) < 0.15 {
            None
        } else {
            Some(b)
        });
    }
    let mut ds_mcar = make_dataset(
        "mcar",
        vec![
            Column::new("x1".into(), x1_mcar),
            Column::new("x2".into(), x2_mcar),
        ],
    );
    let out_mcar = reg
        .get("addons.mva")
        .unwrap()
        .execute(
            &mut ds_mcar,
            &params_from(vec![("variables", serde_json::json!(["x1", "x2"]))]),
            &ctx,
        )
        .expect("mva mcar");
    let lit_mcar = find_table(&out_mcar, "Little");
    let p_mcar = cell_f64(lit_mcar, 0, col_idx(lit_mcar, "Sig")).expect("MCAR p");
    assert!(p_mcar > 0.05, "Expected MCAR p > 0.05, got {p_mcar}");

    let mut x1_mar = Vec::with_capacity(n);
    let mut x2_mar = Vec::with_capacity(n);
    for _ in 0..n {
        let a = nrm.sample(&mut rng);
        let b = 0.8 * a + 0.5 * nrm.sample(&mut rng);
        x1_mar.push(Some(a));
        x2_mar.push(if a > 0.5 { None } else { Some(b) });
    }
    let mut ds_mar = make_dataset(
        "mar",
        vec![
            Column::new("x1".into(), x1_mar),
            Column::new("x2".into(), x2_mar),
        ],
    );
    let out_mar = reg
        .get("addons.mva")
        .unwrap()
        .execute(
            &mut ds_mar,
            &params_from(vec![("variables", serde_json::json!(["x1", "x2"]))]),
            &ctx,
        )
        .expect("mva mar");
    let lit_mar = find_table(&out_mar, "Little");
    let p_mar = cell_f64(lit_mar, 0, col_idx(lit_mar, "Sig")).expect("MAR p");
    assert!(p_mar < 0.05, "Expected extreme MAR p < 0.05, got {p_mar}");

    let _mi_out = reg
        .get("addons.multiple_imputation")
        .unwrap()
        .execute(
            &mut ds_mar,
            &params_from(vec![
                ("variables", serde_json::json!(["x1", "x2"])),
                ("imputations", serde_json::json!(5)),
                ("method", serde_json::json!("fcs")),
            ]),
            &ctx,
        )
        .expect("multiple_imputation");
    assert!(ds_mar.variables().contains_key("Imputation_"));
    assert_eq!(ds_mar.row_count(), n * 6);
    let imp_col = ds_mar
        .dataframe()
        .column("Imputation_")
        .unwrap()
        .f64()
        .unwrap();
    let x2_col = ds_mar.dataframe().column("x2").unwrap().f64().unwrap();
    for i in 0..ds_mar.row_count() {
        if imp_col.get(i).unwrap_or(0.0) >= 1.0 {
            assert!(
                x2_col.get(i).is_some(),
                "Imputed dataset row {i} still has null in x2"
            );
        }
    }

    let pooled = pool_rubins_rules(
        &[10.2, 10.5, 9.8, 10.1, 10.4],
        &[0.25, 0.28, 0.24, 0.26, 0.27],
        100.0,
    );
    assert!((pooled.pooled_estimate - 10.2).abs() < 1e-6);
    assert!(pooled.total_variance > pooled.within_variance);
    assert!(pooled.fmi >= 0.0 && pooled.fmi <= 1.0);
    assert!(pooled.df_barnard_rubin > 0.0);
}

// ============================================================================
// 6. Complex Samples: DEFF > 1.0 & Taylor SE > SRS SE
// ============================================================================
#[test]
fn complex_samples_deff_and_procedures() {
    let reg = make_registry();
    let ctx = make_ctx(404);
    let mut strata = Vec::new();
    let mut psu = Vec::new();
    let mut weight = Vec::new();
    let mut y = Vec::new();
    let mut cat = Vec::new();
    let mut x = Vec::new();
    let mut bin = Vec::new();

    for c in 0..10 {
        let cluster_mean = (c as f64) * 10.0;
        for j in 0..8 {
            strata.push(if c < 5 { 1.0 } else { 2.0 });
            psu.push((c + 1) as f64);
            weight.push(if c % 2 == 0 { 2.0 } else { 1.0 });
            y.push(cluster_mean + (j as f64) * 0.2);
            cat.push(if c % 2 == 0 { "A" } else { "B" });
            x.push((c as f64) + (j as f64) * 0.1);
            bin.push(if c >= 5 { 1.0 } else { 0.0 });
        }
    }
    let mut ds = make_dataset(
        "cs",
        vec![
            Column::new("strata".into(), strata),
            Column::new("psu".into(), psu),
            Column::new("wt".into(), weight),
            Column::new("y".into(), y),
            Column::new("cat".into(), cat),
            Column::new("x".into(), x),
            Column::new("bin".into(), bin),
        ],
    );
    let cs_out = reg
        .get("addons.cs_descriptives")
        .unwrap()
        .execute(
            &mut ds,
            &params_from(vec![
                ("variables", serde_json::json!(["y"])),
                ("strata_var", serde_json::json!("strata")),
                ("cluster_var", serde_json::json!("psu")),
                ("weight_var", serde_json::json!("wt")),
            ]),
            &ctx,
        )
        .expect("cs_descriptives");
    let tbl = find_table(&cs_out, "Univariate");
    let deff = cell_f64(tbl, 0, col_idx(tbl, "DEFF")).expect("DEFF");
    let deft = cell_f64(tbl, 0, col_idx(tbl, "DEFT")).expect("DEFT");
    assert!(
        deff > 1.0,
        "Expected DEFF > 1.0 for correlated clusters, got {deff}"
    );
    assert!(
        deft > 1.0,
        "Expected Taylor SE > SRS SE (DEFT > 1), got {deft}"
    );

    assert!(reg
        .get("addons.cs_frequencies")
        .unwrap()
        .execute(
            &mut ds,
            &params_from(vec![
                ("variables", serde_json::json!(["cat"])),
                ("strata_var", serde_json::json!("strata")),
                ("cluster_var", serde_json::json!("psu")),
                ("weight_var", serde_json::json!("wt")),
            ]),
            &ctx,
        )
        .is_ok());
    assert!(reg
        .get("addons.cs_crosstabs")
        .unwrap()
        .execute(
            &mut ds,
            &params_from(vec![
                ("row_var", serde_json::json!("cat")),
                ("col_var", serde_json::json!("bin")),
                ("strata_var", serde_json::json!("strata")),
                ("cluster_var", serde_json::json!("psu")),
                ("weight_var", serde_json::json!("wt")),
            ]),
            &ctx,
        )
        .is_ok());
    assert!(reg
        .get("addons.cs_glm")
        .unwrap()
        .execute(
            &mut ds,
            &params_from(vec![
                ("dependent_var", serde_json::json!("y")),
                ("covariates", serde_json::json!(["x"])),
                ("strata_var", serde_json::json!("strata")),
                ("cluster_var", serde_json::json!("psu")),
                ("weight_var", serde_json::json!("wt")),
            ]),
            &ctx,
        )
        .is_ok());
    assert!(reg
        .get("addons.cs_logistic")
        .unwrap()
        .execute(
            &mut ds,
            &params_from(vec![
                ("dependent_var", serde_json::json!("bin")),
                ("covariates", serde_json::json!(["x"])),
                ("strata_var", serde_json::json!("strata")),
                ("cluster_var", serde_json::json!("psu")),
                ("weight_var", serde_json::json!("wt")),
            ]),
            &ctx,
        )
        .is_ok());
}

// ============================================================================
// 7. Custom Tables: Nesting Wilayah > Gender + Column Proportions Z-Test (A/B)
// ============================================================================
#[test]
fn custom_tables_nesting_and_ztest() {
    let reg = make_registry();
    let ctx = make_ctx(505);
    let mut wilayah = Vec::new();
    let mut gender = Vec::new();
    let mut produk = Vec::new();
    for i in 0..80 {
        if i < 40 {
            wilayah.push("Barat");
            gender.push(if i < 32 { "Pria" } else { "Wanita" });
            produk.push(if i < 34 { "P1" } else { "P2" });
        } else {
            wilayah.push("Timur");
            gender.push(if i < 50 { "Pria" } else { "Wanita" });
            produk.push(if i < 46 { "P1" } else { "P2" });
        }
    }
    let mut ds = make_dataset(
        "ct",
        vec![
            Column::new("Wilayah".into(), wilayah),
            Column::new("Gender".into(), gender),
            Column::new("Produk".into(), produk),
        ],
    );
    let out = reg
        .get("addons.custom_tables")
        .unwrap()
        .execute(
            &mut ds,
            &params_from(vec![
                ("row_spec", serde_json::json!("Wilayah > Gender")),
                ("col_spec", serde_json::json!("Produk")),
                ("compare_columns", serde_json::json!(true)),
                ("show_totals", serde_json::json!(true)),
            ]),
            &ctx,
        )
        .expect("custom_tables");
    let z_tbl = find_table(&out, "Comparisons of Column");
    let mut has_marker = false;
    for r in 0..nrows(z_tbl) {
        for c in 0..ncols(z_tbl) {
            let t = cell_text(z_tbl, r, c);
            if t.contains('A') || t.contains('B') {
                has_marker = true;
            }
        }
    }
    assert!(
        has_marker,
        "Expected A/B column comparison markers in Z-test table"
    );
}

// ============================================================================
// 8. Meta-Analysis: Homogeneous I^2 ~ 0%, Heterogeneous I^2 > 75%, Forest/Funnel
// ============================================================================
#[test]
fn meta_analysis_homogeneous_heterogeneous() {
    let reg = make_registry();
    let ctx = make_ctx(606);

    let mut ds_hom = make_dataset(
        "meta_hom",
        vec![
            Column::new("es".into(), vec![0.50, 0.52, 0.48, 0.51, 0.49, 0.50]),
            Column::new("se".into(), vec![0.12, 0.14, 0.13, 0.11, 0.15, 0.12]),
        ],
    );
    let out_hom = reg
        .get("addons.meta_precalculated")
        .unwrap()
        .execute(
            &mut ds_hom,
            &params_from(vec![
                ("effect_var", serde_json::json!("es")),
                ("se_var", serde_json::json!("se")),
                ("estimator", serde_json::json!("dl")),
            ]),
            &ctx,
        )
        .expect("meta hom");
    let het_hom = find_table(&out_hom, "Heterogeneity");
    let i2_hom = cell_f64(het_hom, row_idx(het_hom, "I-squared"), 0).expect("I2 hom");
    assert!(i2_hom < 5.0, "Expected homogeneous I^2 ~ 0%, got {i2_hom}");

    let mut ds_het = make_dataset(
        "meta_het",
        vec![
            Column::new("es".into(), vec![-0.4, 0.1, 0.8, 1.5, 0.2, 1.9]),
            Column::new("se".into(), vec![0.10, 0.12, 0.11, 0.13, 0.10, 0.12]),
            Column::new("mod".into(), vec![1.0, 2.0, 3.0, 4.0, 2.0, 5.0]),
        ],
    );
    let out_het = reg
        .get("addons.meta_precalculated")
        .unwrap()
        .execute(
            &mut ds_het,
            &params_from(vec![
                ("effect_var", serde_json::json!("es")),
                ("se_var", serde_json::json!("se")),
                ("estimator", serde_json::json!("reml")),
                ("knapp_hartung", serde_json::json!(true)),
            ]),
            &ctx,
        )
        .expect("meta het");
    let het_tbl = find_table(&out_het, "Heterogeneity");
    let i2_het = cell_f64(het_tbl, row_idx(het_tbl, "I-squared"), 0).expect("I2 het");
    assert!(
        i2_het > 75.0,
        "Expected heterogeneous I^2 > 75%, got {i2_het}"
    );
    assert!(out_het
        .items
        .iter()
        .any(|i| matches!(i, OutputItem::Chart(c) if c.chart_type == ChartType::ForestPlot)));
    assert!(out_het
        .items
        .iter()
        .any(|i| matches!(i, OutputItem::Chart(c) if c.chart_type == ChartType::FunnelPlot)));

    assert!(reg
        .get("addons.meta_regression")
        .unwrap()
        .execute(
            &mut ds_het,
            &params_from(vec![
                ("effect_var", serde_json::json!("es")),
                ("se_var", serde_json::json!("se")),
                ("covariates", serde_json::json!(["mod"])),
            ]),
            &ctx,
        )
        .is_ok());
}

// ============================================================================
// 9. Loglinear, Simulation, RFM/Conjoint, Power Analysis, Geospatial
// ============================================================================
#[test]
fn loglinear_simulation_marketing_power_geospatial() {
    let reg = make_registry();
    let ctx = make_ctx(707);

    // Loglinear
    let mut a = Vec::new();
    let mut b = Vec::new();
    let mut c = Vec::new();
    let mut cnt = Vec::new();
    for av in ["A1", "A2"] {
        for bv in ["B1", "B2"] {
            for cv in ["C1", "C2"] {
                a.push(av);
                b.push(bv);
                c.push(cv);
                cnt.push(if av == bv { 40.0 } else { 10.0 });
            }
        }
    }
    let mut ds_ll = make_dataset(
        "ll",
        vec![
            Column::new("A".into(), a),
            Column::new("B".into(), b),
            Column::new("C".into(), c),
            Column::new("cnt".into(), cnt),
        ],
    );
    assert!(reg
        .get("addons.loglinear_general")
        .unwrap()
        .execute(
            &mut ds_ll,
            &params_from(vec![
                ("factors", serde_json::json!(["A", "B"])),
                ("count_var", serde_json::json!("cnt")),
            ]),
            &ctx,
        )
        .is_ok());
    assert!(reg
        .get("addons.loglinear_logit")
        .unwrap()
        .execute(
            &mut ds_ll,
            &params_from(vec![
                ("dependent_var", serde_json::json!("A")),
                ("factors", serde_json::json!(["B"])),
                ("count_var", serde_json::json!("cnt")),
            ]),
            &ctx,
        )
        .is_ok());
    let hi_out = reg
        .get("addons.loglinear_model_selection")
        .unwrap()
        .execute(
            &mut ds_ll,
            &params_from(vec![
                ("factors", serde_json::json!(["A", "B", "C"])),
                ("count_var", serde_json::json!("cnt")),
            ]),
            &ctx,
        )
        .expect("hiloglinear");
    assert!(!hi_out.items.is_empty());

    // Monte Carlo Simulation on 0-row dataset: X ~ Normal(100,10), Y = 2*X + 50 => Mean ~250, SD ~20
    let mut empty_ds = Dataset::new("empty");
    let sim_out = reg
        .get("addons.monte_carlo_sim")
        .unwrap()
        .execute(
            &mut empty_ds,
            &params_from(vec![
                (
                    "inputs_json",
                    serde_json::json!(
                        "[{\"name\":\"X\",\"distribution\":\"normal\",\"params\":[100,10]}]"
                    ),
                ),
                ("target_formula", serde_json::json!("2 * X + 50")),
                ("n_trials", serde_json::json!(5000)),
            ]),
            &ctx,
        )
        .expect("monte_carlo_sim");
    let sim_tbl = find_table(&sim_out, "Summary");
    let sim_mean = cell_f64(sim_tbl, row_idx(sim_tbl, "Mean"), 0).expect("sim mean");
    let sim_sd = cell_f64(sim_tbl, row_idx(sim_tbl, "Std"), 0).expect("sim sd");
    assert!(
        (sim_mean - 250.0).abs() < 2.0,
        "Expected sim mean ~250, got {sim_mean}"
    );
    assert!(
        (sim_sd - 20.0).abs() < 1.5,
        "Expected sim SD ~20, got {sim_sd}"
    );

    // Power Analysis on 0-row dataset: Ind T, alpha=0.05, d=0.50, power=0.80 => n ~ 64/group (N=128)
    let mut empty_ds2 = Dataset::new("empty2");
    let pw_out = reg
        .get("addons.power_analysis")
        .unwrap()
        .execute(
            &mut empty_ds2,
            &params_from(vec![
                ("test_type", serde_json::json!("independent_t")),
                ("goal", serde_json::json!("sample_size")),
                ("alpha", serde_json::json!(0.05)),
                ("effect_size", serde_json::json!(0.50)),
                ("power", serde_json::json!(0.80)),
            ]),
            &ctx,
        )
        .expect("power_analysis");
    let pw_tbl = find_table(&pw_out, "Power Analysis");
    let total_n = cell_f64(pw_tbl, row_idx(pw_tbl, "Total"), 0).expect("total N");
    assert!(
        (total_n - 128.0).abs() <= 4.0,
        "Expected total N ~ 128 (64/group), got {total_n}"
    );

    // Orthogonal Design (on 0-row dataset) -> Conjoint (R^2 > 0.95)
    let mut ortho_ds = Dataset::new("ortho");
    reg.get("addons.orthogonal_design")
        .unwrap()
        .execute(
            &mut ortho_ds,
            &params_from(vec![
                (
                    "factors_json",
                    serde_json::json!("[{\"name\":\"Price\",\"levels\":[\"Low\",\"High\"]},{\"name\":\"Brand\",\"levels\":[\"A\",\"B\"]},{\"name\":\"Speed\",\"levels\":[\"Fast\",\"Slow\"]}]"),
                ),
                ("holdout_count", serde_json::json!(0)),
            ]),
            &ctx,
        )
        .expect("orthogonal_design");
    assert!(ortho_ds.row_count() >= 4);
    let price_col = ortho_ds.dataframe().column("Price").unwrap().f64().unwrap();
    let brand_col = ortho_ds.dataframe().column("Brand").unwrap().f64().unwrap();
    let speed_col = ortho_ds.dataframe().column("Speed").unwrap().f64().unwrap();
    let scores: Vec<Option<f64>> = (0..ortho_ds.row_count())
        .map(|i| {
            let p = if price_col.get(i) == Some(1.0) {
                3.0
            } else {
                0.0
            };
            let br = if brand_col.get(i) == Some(1.0) {
                2.0
            } else {
                0.0
            };
            let sp = if speed_col.get(i) == Some(1.0) {
                1.5
            } else {
                0.0
            };
            Some(5.0 + p + br + sp)
        })
        .collect();
    ortho_ds
        .add_variable(
            Series::new("Score".into(), scores),
            VariableMetadata::new_numeric("Score").expect("score var"),
        )
        .expect("add score");
    let conj_out = reg
        .get("addons.conjoint")
        .unwrap()
        .execute(
            &mut ortho_ds,
            &params_from(vec![
                ("score_var", serde_json::json!("Score")),
                (
                    "factor_vars",
                    serde_json::json!(["Price", "Brand", "Speed"]),
                ),
            ]),
            &ctx,
        )
        .expect("conjoint");
    let corr_tbl = find_table(&conj_out, "Correlations");
    let r_val = cell_f64(corr_tbl, 0, 0).expect("Pearson r");
    assert!(
        r_val * r_val > 0.95,
        "Expected Conjoint R^2 > 0.95, got {}",
        r_val * r_val
    );

    // RFM
    let mut ds_rfm = make_dataset(
        "rfm",
        vec![
            Column::new(
                "rec".into(),
                vec![5.0, 10.0, 30.0, 60.0, 90.0, 120.0, 15.0, 45.0, 2.0, 80.0],
            ),
            Column::new(
                "freq".into(),
                vec![20.0, 15.0, 8.0, 3.0, 1.0, 1.0, 12.0, 5.0, 25.0, 2.0],
            ),
            Column::new(
                "mon".into(),
                vec![
                    500.0, 400.0, 200.0, 80.0, 30.0, 20.0, 350.0, 150.0, 700.0, 50.0,
                ],
            ),
        ],
    );
    reg.get("addons.rfm")
        .unwrap()
        .execute(
            &mut ds_rfm,
            &params_from(vec![
                ("recency_var", serde_json::json!("rec")),
                ("frequency_var", serde_json::json!("freq")),
                ("monetary_var", serde_json::json!("mon")),
                ("save_scores", serde_json::json!(true)),
            ]),
            &ctx,
        )
        .expect("rfm");
    assert!(ds_rfm
        .variables()
        .keys()
        .any(|k| k.starts_with("RFM_Score")));

    // Geospatial: 4x4 clustered GeoJSON grid
    let mut features = Vec::new();
    let mut ids = Vec::new();
    let mut vals = Vec::new();
    let mut x_pred = Vec::new();
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    for r in 0..4 {
        for c in 0..4 {
            let id = format!("cell_{r}_{c}");
            let x0 = c as f64;
            let y0 = r as f64;
            features.push(serde_json::json!({
                "type": "Feature",
                "properties": { "id": id },
                "geometry": {
                    "type": "Polygon",
                    "coordinates": [[[x0, y0], [x0 + 1.0, y0], [x0 + 1.0, y0 + 1.0], [x0, y0 + 1.0], [x0, y0]]]
                }
            }));
            ids.push(id);
            vals.push(if c < 2 {
                100.0 + (r as f64)
            } else {
                10.0 + (r as f64)
            });
            x_pred.push(if c < 2 {
                10.0 + (r as f64) * 0.5
            } else {
                1.0 + (r as f64) * 0.5
            });
            xs.push(x0 + 0.5);
            ys.push(y0 + 0.5);
        }
    }
    let geojson =
        serde_json::json!({ "type": "FeatureCollection", "features": features }).to_string();
    let mut ds_geo = make_dataset(
        "geo",
        vec![
            Column::new("id".into(), ids),
            Column::new("val".into(), vals),
            Column::new("x_pred".into(), x_pred),
            Column::new("cx".into(), xs),
            Column::new("cy".into(), ys),
        ],
    );
    let moran_out = reg
        .get("addons.spatial_moran")
        .unwrap()
        .execute(
            &mut ds_geo,
            &params_from(vec![
                ("variable", serde_json::json!("val")),
                ("id_var", serde_json::json!("id")),
                ("geojson", serde_json::json!(geojson)),
                ("weights_type", serde_json::json!("queen")),
                ("save_lisa", serde_json::json!(true)),
            ]),
            &ctx,
        )
        .expect("spatial_moran");
    let m_tbl = find_table(&moran_out, "Global Moran");
    let mi = cell_f64(m_tbl, row_idx(m_tbl, "Moran"), 0).expect("Moran I");
    let mp = cell_f64(m_tbl, row_idx(m_tbl, "Sig"), 0).expect("Moran p");
    assert!(mi > 0.5, "Expected Global Moran's I > 0.5, got {mi}");
    assert!(mp < 0.01, "Expected Global Moran's p < 0.01, got {mp}");
    let lisa_col_name = ds_geo
        .variables()
        .keys()
        .find(|k| k.starts_with("LISA_Cluster"))
        .cloned()
        .expect("LISA_Cluster saved");
    let clusters: Vec<&str> = ds_geo
        .dataframe()
        .column(&lisa_col_name)
        .unwrap()
        .str()
        .unwrap()
        .iter()
        .flatten()
        .collect();
    assert!(clusters.contains(&"HH") && clusters.contains(&"LL"));
    assert!(moran_out
        .items
        .iter()
        .any(|i| matches!(i, OutputItem::Chart(c) if c.chart_type == ChartType::GeoMap)));

    assert!(reg
        .get("addons.spatial_gwr")
        .unwrap()
        .execute(
            &mut ds_geo,
            &params_from(vec![
                ("dependent_var", serde_json::json!("val")),
                ("independent_vars", serde_json::json!(["x_pred"])),
                ("x_var", serde_json::json!("cx")),
                ("y_var", serde_json::json!("cy")),
            ]),
            &ctx,
        )
        .is_ok());
    assert!(reg
        .get("addons.spatiotemporal")
        .unwrap()
        .execute(
            &mut ds_geo,
            &params_from(vec![
                ("target_var", serde_json::json!("val")),
                ("x_var", serde_json::json!("cx")),
                ("y_var", serde_json::json!("cy")),
            ]),
            &ctx,
        )
        .is_ok());
}

// ============================================================================
// 10. Integration: .sps Script via stat-syntax (KM, COXREG, TSMODEL, META, POWER, CTABLES)
// ============================================================================
#[test]
fn syntax_integration_stage11_sps() {
    let mut session = SyntaxSession::new();
    let _ = stat_base::register_all(&mut session.registry);
    let _ = stat_addons::register_all(&mut session.registry);

    let script = r#"
DATA LIST FREE / time status grp y n1 m1 s1 n2 m2 s2 region (A4) prod (A4).
BEGIN DATA.
2 1 0 10 30 5.2 1.1 30 4.5 1.1 N A
4 1 0 12 40 5.5 1.2 40 4.7 1.2 N B
6 1 0 13 35 5.1 1.0 35 4.6 1.0 N A
8 0 0 15 50 5.4 1.1 50 4.8 1.1 N B
10 1 0 16 45 5.3 1.3 45 4.5 1.2 N A
12 1 0 18 38 5.6 1.0 38 4.7 1.1 N B
14 1 1 19 32 5.2 1.1 32 4.6 1.1 S A
16 0 1 21 41 5.4 1.2 41 4.7 1.2 S B
18 1 1 23 36 5.3 1.0 36 4.5 1.0 S A
20 1 1 24 48 5.5 1.1 48 4.8 1.1 S B
22 0 1 26 44 5.1 1.2 44 4.6 1.2 S A
24 1 1 28 39 5.4 1.1 39 4.7 1.1 S B
END DATA.

KM time BY grp /STATUS=status(1).
COXREG time /STATUS=status(1) /METHOD=ENTER grp.
TSMODEL /DEPENDENT=y /MODEL=HOLT.
META CONTINUOUS /N1=n1 /MEAN1=m1 /SD1=s1 /N2=n2 /MEAN2=m2 /SD2=s2.
POWER MEANS /TEST_TYPE=independent_t /EFFECT_SIZE=0.5 /POWER=0.8 /ALPHA=0.05.
CTABLES /TABLE=region BY prod.
"#;
    let rep = execute_script(&mut session, script).expect("stage11 sps script");
    assert_eq!(rep.failed, 0, "Expected 0 failed commands in .sps script");
    assert_eq!(rep.outputs.len(), 6, "Expected 6 procedure outputs");
}
