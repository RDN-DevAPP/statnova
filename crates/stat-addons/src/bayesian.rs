//! Bayesian Statistics procedures (100% Pure Rust, Gauss-Legendre quadrature):
//! - `addons.bayes_ttest` (One-Sample / Independent / Paired via JZS Cauchy prior)
//! - `addons.bayes_anova` (One-Way ANOVA via Rouder g-prior)
//! - `addons.bayes_regression` (Linear Regression via Zellner g-prior / JZS)
//! - `addons.bayes_corr` (Pearson Correlation via stretched Beta prior)
//! - `addons.bayes_counts` (Binomial Beta, Poisson Gamma, 2-way Dirichlet-Multinomial BF)

use indexmap::IndexMap;
use nalgebra::{DMatrix, DVector};
use stat_base::common::{
    cell_int, cell_num, check_cancelled, extract_category_column, extract_weights,
    include_user_missing, partition_dataset, require_numeric_vars, title_with_split,
    CategorySortKey,
};
use stat_core::prelude::{
    CellValue, Dataset, ExecutionContext, OutputItem, PivotTable, ProcedureCategory,
    ProcedureMetadata, ProcedureOutput, ProcedureParams, StatError, StatResult,
    StatisticalProcedure,
};
use statrs::distribution::{Beta, ContinuousCDF, Gamma, StudentsT};
use statrs::function::gamma::ln_gamma;

use crate::common::{
    gauss_legendre_0_inf, gauss_legendre_integrate, safe_inv, slice_mean, slice_var, solve_ridge,
};

fn jeffreys_label(bf10: f64) -> &'static str {
    if !bf10.is_finite() {
        return "Extreme evidence for H1";
    }
    if bf10 > 100.0 {
        "Extreme evidence for H1"
    } else if bf10 > 30.0 {
        "Very strong evidence for H1"
    } else if bf10 > 10.0 {
        "Strong evidence for H1"
    } else if bf10 > 3.0 {
        "Moderate evidence for H1"
    } else if bf10 > 1.0 {
        "Anecdotal evidence for H1"
    } else if (bf10 - 1.0).abs() <= 1e-12 {
        "No evidence"
    } else if bf10 > 1.0 / 3.0 {
        "Anecdotal evidence for H0"
    } else if bf10 > 1.0 / 10.0 {
        "Moderate evidence for H0"
    } else if bf10 > 1.0 / 30.0 {
        "Strong evidence for H0"
    } else {
        "Very strong/Extreme evidence for H0"
    }
}

/// Rouder et al. (2009) exact JZS Bayes Factor `BF_10` for t-statistic `t`, `df`, effective `n_eff`,
/// and Cauchy scale `r` (default `sqrt(2)/2`).
fn jzs_ttest_bf10(t: f64, df: f64, n_eff: f64, r: f64) -> f64 {
    let t2 = t * t;
    let r2 = r * r;
    let log_h0 = -0.5 * (df + 1.0) * (1.0 + t2 / df).ln();
    // Integral_0^inf (1 + n_eff * g)^(-1/2) * (1 + t^2 / ((1 + n_eff * g) * df))^(-(df+1)/2) * InvGamma(1/2, r^2/2) dg
    // InvGamma(1/2, r^2/2) density = (r / sqrt(2*pi)) * g^(-3/2) * exp(-r^2 / (2*g))
    let coeff = r / (2.0 * std::f64::consts::PI).sqrt();
    let integral = gauss_legendre_0_inf(16, |g| {
        if g <= 1e-15 {
            return 0.0;
        }
        let one_plus_ng = 1.0 + n_eff * g;
        let log_num = -0.5 * one_plus_ng.ln()
            - 0.5 * (df + 1.0) * (1.0 + t2 / (one_plus_ng * df)).ln()
            - 1.5 * g.ln()
            - r2 / (2.0 * g);
        (log_num - log_h0).clamp(-700.0, 700.0).exp()
    });
    (coeff * integral).max(1e-300)
}

// ===========================================================================
// 1. BAYESIAN T-TEST (`addons.bayes_ttest`)
// ===========================================================================

/// Bayesian T-Test (One-Sample, Independent, Paired) (`addons.bayes_ttest`).
pub struct BayesTTestProcedure;

impl StatisticalProcedure for BayesTTestProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.bayes_ttest".into(),
            name: "Bayesian T-Test".into(),
            category: ProcedureCategory::BayesianStatistics,
            description: "One-Sample, Independent, and Paired Bayesian T-Test using JZS Cauchy prior with exact Gauss-Legendre quadrature.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let mode = params
            .get_string("mode")
            .unwrap_or("one_sample")
            .to_ascii_lowercase();
        match mode.as_str() {
            "paired" => {
                dataset.require_numeric(params.require_string("var1")?)?;
                dataset.require_numeric(params.require_string("var2")?)?;
            }
            "independent" => {
                dataset.require_numeric(params.require_string("test_var")?)?;
                dataset.require_variable(params.require_string("grouping_var")?)?;
            }
            _ => {
                dataset.require_numeric(params.require_string("test_var")?)?;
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
        let mode = params
            .get_string("mode")
            .unwrap_or("one_sample")
            .to_ascii_lowercase();
        let r_scale = params
            .get_f64("prior_scale")
            .unwrap_or(std::f64::consts::FRAC_1_SQRT_2)
            .clamp(0.05, 5.0);
        let test_val = params.get_f64("test_value").unwrap_or(0.0);
        let alpha = 1.0 - ctx.confidence_level.clamp(0.5, 0.999);

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;
        let mut output = ProcedureOutput::new("addons.bayes_ttest", "Bayesian T-Test");

        for split in &partitions {
            check_cancelled(ctx)?;
            let (label, mean_diff, se_diff, t_stat, df, n_eff) = match mode.as_str() {
                "paired" => {
                    let v1 = params.require_string("var1")?;
                    let v2 = params.require_string("var2")?;
                    let c1 = dataset.extract_valid_f64(v1, inc_um, false)?;
                    let c2 = dataset.extract_valid_f64(v2, inc_um, false)?;
                    let mut diffs = Vec::new();
                    for &r in &split.row_indices {
                        if weights_full.get(r).copied().unwrap_or(0.0) <= 0.0 {
                            continue;
                        }
                        if let (Some(Some(a)), Some(Some(b))) = (c1.get(r), c2.get(r)) {
                            if a.is_finite() && b.is_finite() {
                                diffs.push(a - b);
                            }
                        }
                    }
                    let n = diffs.len();
                    if n < 2 {
                        continue;
                    }
                    let m = slice_mean(&diffs);
                    let se = (slice_var(&diffs) / (n as f64)).sqrt().max(1e-12);
                    (
                        format!("{v1} - {v2}"),
                        m,
                        se,
                        m / se,
                        (n - 1) as f64,
                        n as f64,
                    )
                }
                "independent" => {
                    let tv = params.require_string("test_var")?;
                    let gv = params.require_string("grouping_var")?;
                    let tc = dataset.extract_valid_f64(tv, inc_um, false)?;
                    let gc = extract_category_column(dataset, gv, inc_um)?;
                    let mut groups: IndexMap<CategorySortKey, Vec<f64>> = IndexMap::new();
                    for &r in &split.row_indices {
                        if weights_full.get(r).copied().unwrap_or(0.0) <= 0.0 {
                            continue;
                        }
                        if let (Some(Some(x)), Some(Some((gk, _)))) = (tc.get(r), gc.get(r)) {
                            if x.is_finite() {
                                groups.entry(gk.clone()).or_default().push(*x);
                            }
                        }
                    }
                    let mut keys: Vec<(CategorySortKey, Vec<f64>)> = groups.into_iter().collect();
                    keys.sort_by(|a, b| a.0.cmp(&b.0));
                    if keys.len() < 2 || keys[0].1.len() < 2 || keys[1].1.len() < 2 {
                        continue;
                    }
                    let g1 = &keys[0].1;
                    let g2 = &keys[1].1;
                    let n1 = g1.len() as f64;
                    let n2 = g2.len() as f64;
                    let m1 = slice_mean(g1);
                    let m2 = slice_mean(g2);
                    let v1 = slice_var(g1);
                    let v2 = slice_var(g2);
                    let df = n1 + n2 - 2.0;
                    let sp2 = (((n1 - 1.0) * v1 + (n2 - 1.0) * v2) / df).max(1e-15);
                    let se = (sp2 * (1.0 / n1 + 1.0 / n2)).sqrt();
                    let md = m1 - m2;
                    let ne = (n1 * n2) / (n1 + n2);
                    (format!("{tv} by {gv}"), md, se, md / se, df, ne)
                }
                _ => {
                    let tv = params.require_string("test_var")?;
                    let tc = dataset.extract_valid_f64(tv, inc_um, false)?;
                    let mut vals = Vec::new();
                    for &r in &split.row_indices {
                        if weights_full.get(r).copied().unwrap_or(0.0) <= 0.0 {
                            continue;
                        }
                        if let Some(Some(v)) = tc.get(r) {
                            if v.is_finite() {
                                vals.push(*v);
                            }
                        }
                    }
                    let n = vals.len();
                    if n < 2 {
                        continue;
                    }
                    let m = slice_mean(&vals) - test_val;
                    let se = (slice_var(&vals) / (n as f64)).sqrt().max(1e-12);
                    (tv.to_string(), m, se, m / se, (n - 1) as f64, n as f64)
                }
            };

            let bf10 = jzs_ttest_bf10(t_stat, df, n_eff, r_scale);
            let bf01 = 1.0 / bf10.max(1e-300);
            let t_crit = StudentsT::new(0.0, 1.0, df)
                .map(|d| d.inverse_cdf(1.0 - 0.5 * alpha))
                .unwrap_or(1.96);
            let ci_lo = mean_diff - t_crit * se_diff;
            let ci_hi = mean_diff + t_crit * se_diff;
            let post_var = if df > 2.0 {
                se_diff * se_diff * (df / (df - 2.0))
            } else {
                se_diff * se_diff
            };

            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Bayes Factor Inference (JZS)", split),
                "Comparison",
                vec![label.clone()],
                "Statistics",
                vec![
                    "Mean Diff".into(),
                    "t".into(),
                    "df".into(),
                    "BF10".into(),
                    "BF01".into(),
                    "Jeffreys Interpretation".into(),
                ],
                vec![vec![
                    cell_num(mean_diff, 4),
                    cell_num(t_stat, 4),
                    cell_num(df, 1),
                    cell_num(bf10, 4),
                    cell_num(bf01, 4),
                    CellValue::Text(jeffreys_label(bf10).into()),
                ]],
            )?));

            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Posterior Distribution Characterization", split),
                "Parameter",
                vec![label],
                "Posterior",
                vec![
                    "Mode".into(),
                    "Mean".into(),
                    "Variance".into(),
                    "95% CI Lower".into(),
                    "95% CI Upper".into(),
                ],
                vec![vec![
                    cell_num(mean_diff, 4),
                    cell_num(mean_diff, 4),
                    cell_num(post_var, 4),
                    cell_num(ci_lo, 4),
                    cell_num(ci_hi, 4),
                ]],
            )?));
        }

        Ok(output)
    }
}

// ===========================================================================
// 2. BAYESIAN ONE-WAY ANOVA (`addons.bayes_anova`)
// ===========================================================================

/// Bayesian One-Way ANOVA (Rouder g-prior) (`addons.bayes_anova`).
pub struct BayesAnovaProcedure;

impl StatisticalProcedure for BayesAnovaProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.bayes_anova".into(),
            name: "Bayesian One-Way ANOVA".into(),
            category: ProcedureCategory::BayesianStatistics,
            description:
                "Bayesian One-Way ANOVA via Rouder g-prior Bayes Factor and posterior group means."
                    .into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        dataset.require_numeric(params.require_string("dependent_var")?)?;
        dataset.require_variable(params.require_string("factor_var")?)?;
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let dep = params.require_string("dependent_var")?.to_string();
        let fac = params.require_string("factor_var")?.to_string();
        let r_scale = params
            .get_f64("prior_scale")
            .unwrap_or(0.5)
            .clamp(0.05, 5.0);
        let alpha = 1.0 - ctx.confidence_level.clamp(0.5, 0.999);

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;
        let y_col = dataset.extract_valid_f64(&dep, inc_um, false)?;
        let f_col = extract_category_column(dataset, &fac, inc_um)?;
        let mut output = ProcedureOutput::new("addons.bayes_anova", "Bayesian One-Way ANOVA");

        for split in &partitions {
            check_cancelled(ctx)?;
            let mut groups: IndexMap<CategorySortKey, (String, Vec<f64>)> = IndexMap::new();
            for &r in &split.row_indices {
                if weights_full.get(r).copied().unwrap_or(0.0) <= 0.0 {
                    continue;
                }
                if let (Some(Some(y)), Some(Some((fk, fl)))) = (y_col.get(r), f_col.get(r)) {
                    if y.is_finite() {
                        groups
                            .entry(fk.clone())
                            .or_insert_with(|| (fl.clone(), Vec::new()))
                            .1
                            .push(*y);
                    }
                }
            }
            let mut sorted: Vec<(CategorySortKey, (String, Vec<f64>))> =
                groups.into_iter().collect();
            sorted.sort_by(|a, b| a.0.cmp(&b.0));
            let k = sorted.len();
            let n: usize = sorted.iter().map(|(_, (_, v))| v.len()).sum();
            if k < 2 || n <= k + 1 {
                continue;
            }
            let all_y: Vec<f64> = sorted
                .iter()
                .flat_map(|(_, (_, v))| v.iter().copied())
                .collect();
            let gm = slice_mean(&all_y);
            let mut ss_b = 0.0_f64;
            let mut ss_w = 0.0_f64;
            for (_, (_, vals)) in &sorted {
                let m = slice_mean(vals);
                ss_b += (vals.len() as f64) * (m - gm).powi(2);
                ss_w += vals.iter().map(|&v| (v - m).powi(2)).sum::<f64>();
            }
            let df1 = (k - 1) as f64;
            let df2 = (n - k) as f64;
            let r2 = (ss_b / (ss_b + ss_w).max(1e-15)).clamp(0.0, 0.999_999);
            let f_stat = if ss_w > 1e-15 {
                (ss_b / df1) / (ss_w / df2)
            } else {
                1e6
            };

            // Zellner-Siow / Rouder g-prior Bayes Factor for R^2 with p = k - 1 predictors
            let bf10 = zellner_siow_r2_bf10(n as f64, df1, r2, r_scale);

            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Bayes Factor Model Comparison (ANOVA)", split),
                "Model",
                vec![format!("{dep} ~ {fac}")],
                "Statistics",
                vec![
                    "F".into(),
                    "df1".into(),
                    "df2".into(),
                    "BF10".into(),
                    "Evidence".into(),
                ],
                vec![vec![
                    cell_num(f_stat, 4),
                    cell_int(df1 as i64),
                    cell_int(df2 as i64),
                    cell_num(bf10, 4),
                    CellValue::Text(jeffreys_label(bf10).into()),
                ]],
            )?));

            let mse = ss_w / df2;
            let tc = StudentsT::new(0.0, 1.0, df2)
                .map(|d| d.inverse_cdf(1.0 - 0.5 * alpha))
                .unwrap_or(1.96);
            let mut g_lbls = Vec::with_capacity(k);
            let mut g_rows = Vec::with_capacity(k);
            for (_, (lbl, vals)) in &sorted {
                let m = slice_mean(vals);
                let se = (mse / (vals.len() as f64)).sqrt();
                g_lbls.push(lbl.clone());
                g_rows.push(vec![
                    cell_int(vals.len() as i64),
                    cell_num(m, 4),
                    cell_num(se * se, 4),
                    cell_num(m - tc * se, 4),
                    cell_num(m + tc * se, 4),
                ]);
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Posterior Estimates per Group", split),
                &fac,
                g_lbls,
                "Posterior",
                vec![
                    "N".into(),
                    "Mean".into(),
                    "Variance".into(),
                    "95% CI Lower".into(),
                    "95% CI Upper".into(),
                ],
                g_rows,
            )?));
        }
        Ok(output)
    }
}

/// Liang et al. (2008) / Rouder g-prior Bayes Factor `BF_10` for linear model with `p` predictors & `R^2`.
fn zellner_siow_r2_bf10(n: f64, p: f64, r2: f64, r_scale: f64) -> f64 {
    let r2_clamped = r2.clamp(0.0, 1.0 - 1e-12);
    let r2_s = r_scale * r_scale;
    // Prior on g: InvGamma(1/2, n * r_scale^2 / 2)
    let scale = (n * r2_s) * 0.5;
    let log_norm = 0.5 * scale.ln() - ln_gamma(0.5);
    let integral = gauss_legendre_0_inf(16, |g| {
        if g <= 1e-15 {
            return 0.0;
        }
        let log_bf_g = 0.5 * (n - p - 1.0) * (1.0 + g).ln()
            - 0.5 * (n - 1.0) * (1.0 + g * (1.0 - r2_clamped)).ln();
        let log_prior = log_norm - 1.5 * g.ln() - scale / g;
        (log_bf_g + log_prior).clamp(-700.0, 700.0).exp()
    });
    integral.max(1e-300)
}

// ===========================================================================
// 3. BAYESIAN LINEAR REGRESSION (`addons.bayes_regression`)
// ===========================================================================

/// Bayesian Linear Regression (Zellner g-prior / JZS) (`addons.bayes_regression`).
pub struct BayesRegressionProcedure;

impl StatisticalProcedure for BayesRegressionProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.bayes_regression".into(),
            name: "Bayesian Linear Regression".into(),
            category: ProcedureCategory::BayesianStatistics,
            description: "Bayesian Linear Regression using Zellner-Siow JZS g-prior with Bayes Factor ANOVA and posterior coefficients.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        dataset.require_numeric(params.require_string("dependent_var")?)?;
        let indeps = params.require_string_list("independent_vars", true)?;
        require_numeric_vars(dataset, indeps)?;
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let dep = params.require_string("dependent_var")?.to_string();
        let indeps = params
            .require_string_list("independent_vars", true)?
            .to_vec();
        let p = indeps.len();
        let r_scale = params
            .get_f64("prior_scale")
            .unwrap_or(0.354)
            .clamp(0.05, 5.0);
        let alpha = 1.0 - ctx.confidence_level.clamp(0.5, 0.999);

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;
        let y_col = dataset.extract_valid_f64(&dep, inc_um, false)?;
        let mut x_cols = Vec::with_capacity(p);
        for v in &indeps {
            x_cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }

        let mut output =
            ProcedureOutput::new("addons.bayes_regression", "Bayesian Linear Regression");

        for split in &partitions {
            check_cancelled(ctx)?;
            let mut y_vals = Vec::new();
            let mut x_rows = Vec::new();
            for &r in &split.row_indices {
                if weights_full.get(r).copied().unwrap_or(0.0) <= 0.0 {
                    continue;
                }
                let Some(Some(yv)) = y_col.get(r) else {
                    continue;
                };
                if !yv.is_finite() {
                    continue;
                }
                let mut rx = Vec::with_capacity(p + 1);
                rx.push(1.0);
                let mut ok = true;
                for c in &x_cols {
                    match c.get(r).and_then(|v| *v) {
                        Some(v) if v.is_finite() => rx.push(v),
                        _ => {
                            ok = false;
                            break;
                        }
                    }
                }
                if ok {
                    y_vals.push(*yv);
                    x_rows.push(rx);
                }
            }
            let n = y_vals.len();
            if n <= p + 2 {
                continue;
            }
            let x_mat = DMatrix::from_fn(n, p + 1, |i, j| x_rows[i][j]);
            let y_vec = DVector::from_column_slice(&y_vals);
            let beta = solve_ridge(&x_mat, &y_vec, 1e-10).unwrap_or_else(|| DVector::zeros(p + 1));
            let res = &y_vec - &x_mat * &beta;
            let rss = res.dot(&res);
            let ym = slice_mean(&y_vals);
            let tss: f64 = y_vals.iter().map(|&v| (v - ym).powi(2)).sum();
            let r2 = if tss > 1e-15 {
                (1.0 - rss / tss).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let df_res = (n - p - 1) as f64;
            let mse = rss / df_res;
            let f_stat = if mse > 1e-15 {
                ((tss - rss) / (p as f64)) / mse
            } else {
                0.0
            };
            let bf10 = zellner_siow_r2_bf10(n as f64, p as f64, r2, r_scale);

            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Bayes Factor ANOVA", split),
                "Model",
                vec![format!("{dep} ~ {}", indeps.join(" + "))],
                "Statistics",
                vec![
                    "R Square".into(),
                    "F".into(),
                    "BF10".into(),
                    "Evidence".into(),
                ],
                vec![vec![
                    cell_num(r2, 4),
                    cell_num(f_stat, 4),
                    cell_num(bf10, 4),
                    CellValue::Text(jeffreys_label(bf10).into()),
                ]],
            )?));

            let xtx_inv = safe_inv(&(x_mat.transpose() * &x_mat))
                .unwrap_or_else(|| DMatrix::identity(p + 1, p + 1));
            let tc = StudentsT::new(0.0, 1.0, df_res)
                .map(|d| d.inverse_cdf(1.0 - 0.5 * alpha))
                .unwrap_or(1.96);
            let mut c_lbls = vec!["(Intercept)".into()];
            c_lbls.extend(indeps.clone());
            let mut c_rows = Vec::with_capacity(p + 1);
            for j in 0..=p {
                let se = (mse * xtx_inv[(j, j)].max(0.0)).sqrt();
                c_rows.push(vec![
                    cell_num(beta[j], 4),
                    cell_num(beta[j], 4),
                    cell_num(se, 4),
                    cell_num(beta[j] - tc * se, 4),
                    cell_num(beta[j] + tc * se, 4),
                ]);
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Posterior Distribution of Coefficients", split),
                "Parameter",
                c_lbls,
                "Posterior",
                vec![
                    "Mode".into(),
                    "Mean".into(),
                    "SD".into(),
                    "95% CI Lower".into(),
                    "95% CI Upper".into(),
                ],
                c_rows,
            )?));
        }
        Ok(output)
    }
}

// ===========================================================================
// 4. BAYESIAN PEARSON CORRELATION (`addons.bayes_corr`)
// ===========================================================================

/// Bayesian Pearson Correlation (stretched Beta prior) (`addons.bayes_corr`).
pub struct BayesCorrProcedure;

impl StatisticalProcedure for BayesCorrProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.bayes_corr".into(),
            name: "Bayesian Pearson Correlation".into(),
            category: ProcedureCategory::BayesianStatistics,
            description: "Bayesian Pearson correlation matrix with stretched Beta prior Bayes Factors (BF10) and 95% Credible Intervals.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let vars = params.require_string_list("variables", true)?;
        if vars.len() < 2 {
            return Err(StatError::InvalidParameter {
                name: "variables".into(),
                reason: "Bayesian correlation requires at least 2 numeric variables".into(),
            });
        }
        require_numeric_vars(dataset, vars)?;
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let vars = params.require_string_list("variables", true)?.to_vec();
        let kappa = params.get_f64("kappa").unwrap_or(1.0).clamp(0.1, 10.0);
        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;

        let mut cols = Vec::with_capacity(vars.len());
        for v in &vars {
            cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }

        let mut output = ProcedureOutput::new("addons.bayes_corr", "Bayesian Pearson Correlation");
        for split in &partitions {
            check_cancelled(ctx)?;
            let mut p_labels = Vec::new();
            let mut p_rows = Vec::new();
            for a in 0..vars.len() {
                for b in (a + 1)..vars.len() {
                    let mut xs = Vec::new();
                    let mut ys = Vec::new();
                    for &r in &split.row_indices {
                        if weights_full.get(r).copied().unwrap_or(0.0) <= 0.0 {
                            continue;
                        }
                        if let (Some(Some(x)), Some(Some(y))) = (cols[a].get(r), cols[b].get(r)) {
                            if x.is_finite() && y.is_finite() {
                                xs.push(*x);
                                ys.push(*y);
                            }
                        }
                    }
                    let n = xs.len();
                    if n < 3 {
                        continue;
                    }
                    let mx = slice_mean(&xs);
                    let my = slice_mean(&ys);
                    let cov: f64 = xs.iter().zip(&ys).map(|(&x, &y)| (x - mx) * (y - my)).sum();
                    let vx: f64 = xs.iter().map(|&x| (x - mx).powi(2)).sum();
                    let vy: f64 = ys.iter().map(|&y| (y - my).powi(2)).sum();
                    let r_obs = if vx * vy > 1e-15 {
                        (cov / (vx * vy).sqrt()).clamp(-0.9999, 0.9999)
                    } else {
                        0.0
                    };
                    let bf10 = bayesian_corr_bf10(n as f64, r_obs, kappa);
                    // Fisher z approximate 95% credible interval
                    let z_r = 0.5 * ((1.0 + r_obs) / (1.0 - r_obs)).ln();
                    let se_z = 1.0 / ((n as f64 - 3.0).max(1.0)).sqrt();
                    let lo = (z_r - 1.96 * se_z).tanh();
                    let hi = (z_r + 1.96 * se_z).tanh();
                    p_labels.push(format!("{} - {}", vars[a], vars[b]));
                    p_rows.push(vec![
                        cell_int(n as i64),
                        cell_num(r_obs, 4),
                        cell_num(bf10, 4),
                        cell_num(lo, 4),
                        cell_num(hi, 4),
                        CellValue::Text(jeffreys_label(bf10).into()),
                    ]);
                }
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Bayesian Correlation Pairs", split),
                "Pair",
                p_labels,
                "Statistics",
                vec![
                    "N".into(),
                    "Pearson r".into(),
                    "BF10".into(),
                    "95% CI Lower".into(),
                    "95% CI Upper".into(),
                    "Evidence".into(),
                ],
                p_rows,
            )?));
        }
        Ok(output)
    }
}

/// Exact Ly, Verhagen & Wagenmakers (2016) stretched-Beta correlation Bayes Factor via Gauss-Legendre.
fn bayesian_corr_bf10(n: f64, r: f64, kappa: f64) -> f64 {
    let a = 1.0 / kappa;
    // Prior on rho in (-1, 1): p(rho) = 2^(1 - 2a) / B(a, a) * (1 - rho^2)^(a - 1)
    let log_prior_c = (1.0 - 2.0 * a) * 2.0_f64.ln() - (2.0 * ln_gamma(a) - ln_gamma(2.0 * a));
    // Jeffreys/Ly marginal likelihood ratio h(rho | n, r) ≈ (1 - rho^2)^((n-1)/2) / (1 - r*rho)^(n - 3/2)
    let num = gauss_legendre_integrate(-1.0 + 1e-6, 1.0 - 1e-6, 8, |rho| {
        let log_f = log_prior_c + (a - 1.0 + 0.5 * (n - 1.0)) * (1.0 - rho * rho).ln()
            - (n - 1.5) * (1.0 - r * rho).max(1e-12).ln();
        log_f.clamp(-700.0, 700.0).exp()
    });
    num.max(1e-300)
}

// ===========================================================================
// 5. BAYESIAN COUNTS (`addons.bayes_counts`)
// ===========================================================================

/// Bayesian Binomial, Poisson & 2-Way Contingency Independence (`addons.bayes_counts`).
pub struct BayesCountsProcedure;

impl StatisticalProcedure for BayesCountsProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.bayes_counts".into(),
            name: "Bayesian Counts (Binomial / Poisson / Contingency)".into(),
            category: ProcedureCategory::BayesianStatistics,
            description: "Bayesian Binomial (Beta prior), Poisson (Gamma prior), and 2-way Contingency Independence (Dirichlet-Multinomial BF).".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let mode = params
            .get_string("mode")
            .unwrap_or("binomial")
            .to_ascii_lowercase();
        match mode.as_str() {
            "contingency" | "loglinear" => {
                dataset.require_variable(params.require_string("row_var")?)?;
                dataset.require_variable(params.require_string("col_var")?)?;
            }
            "poisson" => {
                dataset.require_numeric(params.require_string("variable")?)?;
            }
            _ => {
                dataset.require_variable(params.require_string("variable")?)?;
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
        let mode = params
            .get_string("mode")
            .unwrap_or("binomial")
            .to_ascii_lowercase();
        let alpha_prior = params.get_f64("prior_a").unwrap_or(1.0).max(0.01);
        let beta_prior = params.get_f64("prior_b").unwrap_or(1.0).max(0.01);
        let null_val = params.get_f64("null_value").unwrap_or(0.5);
        let ci_alpha = 1.0 - ctx.confidence_level.clamp(0.5, 0.999);

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;
        let mut output =
            ProcedureOutput::new("addons.bayes_counts", "Bayesian Inference for Counts");

        for split in &partitions {
            check_cancelled(ctx)?;
            match mode.as_str() {
                "poisson" => {
                    let v = params.require_string("variable")?;
                    let col = dataset.extract_valid_f64(v, inc_um, false)?;
                    let mut sum_x = 0.0;
                    let mut n = 0.0;
                    for &r in &split.row_indices {
                        if weights_full.get(r).copied().unwrap_or(0.0) <= 0.0 {
                            continue;
                        }
                        if let Some(Some(x)) = col.get(r) {
                            if x.is_finite() && *x >= 0.0 {
                                sum_x += *x;
                                n += 1.0;
                            }
                        }
                    }
                    if n < 1.0 {
                        continue;
                    }
                    let post_a = alpha_prior + sum_x;
                    let post_b = beta_prior + n;
                    let post_mean = post_a / post_b;
                    let post_var = post_a / (post_b * post_b);
                    let (lo, hi) = Gamma::new(post_a, post_b)
                        .map(|g| {
                            (
                                g.inverse_cdf(0.5 * ci_alpha),
                                g.inverse_cdf(1.0 - 0.5 * ci_alpha),
                            )
                        })
                        .unwrap_or((f64::NAN, f64::NAN));
                    output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                        title_with_split("Bayesian Poisson Inference (Gamma Prior)", split),
                        "Variable",
                        vec![v.to_string()],
                        "Posterior",
                        vec![
                            "N".into(),
                            "Sum".into(),
                            "Posterior Mean".into(),
                            "Posterior Var".into(),
                            "95% CI Lower".into(),
                            "95% CI Upper".into(),
                        ],
                        vec![vec![
                            cell_num(n, 0),
                            cell_num(sum_x, 2),
                            cell_num(post_mean, 4),
                            cell_num(post_var, 4),
                            cell_num(lo, 4),
                            cell_num(hi, 4),
                        ]],
                    )?));
                }
                "contingency" | "loglinear" => {
                    let rv = params.require_string("row_var")?;
                    let cv = params.require_string("col_var")?;
                    let rc = extract_category_column(dataset, rv, inc_um)?;
                    let cc = extract_category_column(dataset, cv, inc_um)?;
                    let mut r_keys: IndexMap<CategorySortKey, usize> = IndexMap::new();
                    let mut c_keys: IndexMap<CategorySortKey, usize> = IndexMap::new();
                    let mut pairs = Vec::new();
                    for &r in &split.row_indices {
                        if weights_full.get(r).copied().unwrap_or(0.0) <= 0.0 {
                            continue;
                        }
                        if let (Some(Some((rk, _))), Some(Some((ck, _)))) = (rc.get(r), cc.get(r)) {
                            let ri = {
                                let next = r_keys.len();
                                *r_keys.entry(rk.clone()).or_insert(next)
                            };
                            let ci = {
                                let next = c_keys.len();
                                *c_keys.entry(ck.clone()).or_insert(next)
                            };
                            pairs.push((ri, ci));
                        }
                    }
                    let nr = r_keys.len();
                    let nc = c_keys.len();
                    if nr < 2 || nc < 2 {
                        continue;
                    }
                    let mut obs = vec![vec![0.0_f64; nc]; nr];
                    let mut r_sum = vec![0.0_f64; nr];
                    let mut c_sum = vec![0.0_f64; nc];
                    let mut n_tot = 0.0_f64;
                    for (ri, ci) in pairs {
                        obs[ri][ci] += 1.0;
                        r_sum[ri] += 1.0;
                        c_sum[ci] += 1.0;
                        n_tot += 1.0;
                    }
                    // Gunel & Dickey (1974) Dirichlet-Multinomial BF10 for independence (a = 1)
                    let a = alpha_prior;
                    let mut log_num = ln_gamma((nr * nc) as f64 * a)
                        - ln_gamma(n_tot + (nr * nc) as f64 * a)
                        - ((nr * nc) as f64) * ln_gamma(a);
                    for row in &obs {
                        for &o in row {
                            log_num += ln_gamma(o + a);
                        }
                    }
                    let log_r = ln_gamma((nr as f64) * a)
                        - ln_gamma(n_tot + (nr as f64) * a)
                        - (nr as f64) * ln_gamma(a)
                        + r_sum.iter().map(|&s| ln_gamma(s + a)).sum::<f64>();
                    let log_c = ln_gamma((nc as f64) * a)
                        - ln_gamma(n_tot + (nc as f64) * a)
                        - (nc as f64) * ln_gamma(a)
                        + c_sum.iter().map(|&s| ln_gamma(s + a)).sum::<f64>();
                    let bf10 = (log_num - (log_r + log_c)).clamp(-700.0, 700.0).exp();
                    output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                        title_with_split(
                            "Bayesian Independence Test (Dirichlet-Multinomial)",
                            split,
                        ),
                        "Table",
                        vec![format!("{rv} * {cv}")],
                        "Statistics",
                        vec!["N".into(), "BF10".into(), "BF01".into(), "Evidence".into()],
                        vec![vec![
                            cell_num(n_tot, 0),
                            cell_num(bf10, 4),
                            cell_num(1.0 / bf10.max(1e-300), 4),
                            CellValue::Text(jeffreys_label(bf10).into()),
                        ]],
                    )?));
                }
                _ => {
                    let v = params.require_string("variable")?;
                    let success_str = params.get_string("success_value").unwrap_or("1");
                    let success_num = success_str.trim().parse::<f64>().ok();
                    let col = extract_category_column(dataset, v, inc_um)?;
                    let mut k_succ = 0.0_f64;
                    let mut n = 0.0_f64;
                    for &r in &split.row_indices {
                        if weights_full.get(r).copied().unwrap_or(0.0) <= 0.0 {
                            continue;
                        }
                        if let Some(Some((sk, lbl))) = col.get(r) {
                            n += 1.0;
                            let hit = match sk {
                                CategorySortKey::Num(of) => {
                                    success_num.is_some_and(|sn| (of.0 - sn).abs() <= 1e-9)
                                }
                                CategorySortKey::Str(s) => {
                                    s.eq_ignore_ascii_case(success_str)
                                        || lbl.eq_ignore_ascii_case(success_str)
                                }
                            };
                            if hit {
                                k_succ += 1.0;
                            }
                        }
                    }
                    if n < 1.0 {
                        continue;
                    }
                    let post_a = alpha_prior + k_succ;
                    let post_b = beta_prior + (n - k_succ);
                    let post_mean = post_a / (post_a + post_b);
                    let p0 = null_val.clamp(1e-6, 1.0 - 1e-6);
                    // Exact BF10 = Beta(a+k, b+n-k) / (Beta(a,b) * p0^k * (1-p0)^(n-k))
                    let log_bf10 = (ln_gamma(post_a) + ln_gamma(post_b)
                        - ln_gamma(post_a + post_b))
                        - (ln_gamma(alpha_prior) + ln_gamma(beta_prior)
                            - ln_gamma(alpha_prior + beta_prior))
                        - k_succ * p0.ln()
                        - (n - k_succ) * (1.0 - p0).ln();
                    let bf10 = log_bf10.clamp(-700.0, 700.0).exp();
                    let (lo, hi) = Beta::new(post_a, post_b)
                        .map(|b| {
                            (
                                b.inverse_cdf(0.5 * ci_alpha),
                                b.inverse_cdf(1.0 - 0.5 * ci_alpha),
                            )
                        })
                        .unwrap_or((0.0, 1.0));
                    output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                        title_with_split("Bayesian Binomial Inference (Beta Prior)", split),
                        "Variable",
                        vec![v.to_string()],
                        "Statistics",
                        vec![
                            "Successes".into(),
                            "Trials".into(),
                            "Posterior Mean".into(),
                            "BF10".into(),
                            "95% CI Lower".into(),
                            "95% CI Upper".into(),
                        ],
                        vec![vec![
                            cell_num(k_succ, 0),
                            cell_num(n, 0),
                            cell_num(post_mean, 4),
                            cell_num(bf10, 4),
                            cell_num(lo, 4),
                            cell_num(hi, 4),
                        ]],
                    )?));
                }
            }
        }

        Ok(output)
    }
}
