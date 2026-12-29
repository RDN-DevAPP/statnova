//! Forecasting & Time Series procedures:
//! - `addons.ts_modeler` (ARIMA/ARIMAX, 7 Exponential Smoothing models, Expert Modeler)
//! - `addons.ts_decompose` (Classical Multiplicative/Additive Seasonal Decomposition)
//! - `addons.ts_acf_pacf` (ACF + Ljung-Box Q, PACF Durbin-Levinson, CCF)
//! - `addons.ts_spectral` (Pure-Rust DFT Periodogram & Spectral Density with 4 lag windows)
//! - `addons.ts_tcm` (Temporal Causal Modeling: VAR + Granger F-test + Outlier Detection)

use nalgebra::{DMatrix, DVector};
use serde_json::json;
use stat_base::common::{
    cell_int, cell_num, cell_p, check_cancelled, chi2_upper_p, extract_weights, f_upper_p,
    include_user_missing, partition_dataset, require_numeric_vars, title_with_split,
};
use stat_core::prelude::{
    CellValue, ChartType, Dataset, ExecutionContext, MeasureLevel, OutputItem, PivotTable,
    ProcedureCategory, ProcedureMetadata, ProcedureOutput, ProcedureParams, StatError, StatResult,
    StatisticalProcedure,
};

use crate::common::{
    make_chart, real_dft_spectrum, save_numeric_column, slice_mean, slice_var, solve_ridge, z_crit,
};

fn extract_series_indexed(
    dataset: &Dataset,
    var: &str,
    weights: &[f64],
    rows: &[usize],
    inc_um: bool,
) -> StatResult<(Vec<usize>, Vec<f64>)> {
    let col = dataset.extract_valid_f64(var, inc_um, false)?;
    let mut kept = Vec::new();
    let mut vals = Vec::new();
    for &r in rows {
        if weights.get(r).copied().unwrap_or(0.0) <= 0.0 {
            continue;
        }
        if let Some(Some(v)) = col.get(r) {
            if v.is_finite() {
                kept.push(r);
                vals.push(*v);
            }
        }
    }
    Ok((kept, vals))
}

fn difference_series(y: &[f64], d: usize, big_d: usize, s: usize) -> Vec<f64> {
    let mut cur = y.to_vec();
    for _ in 0..d {
        if cur.len() < 2 {
            break;
        }
        cur = cur.windows(2).map(|w| w[1] - w[0]).collect();
    }
    if s > 1 {
        for _ in 0..big_d {
            if cur.len() <= s {
                break;
            }
            cur = (s..cur.len()).map(|i| cur[i] - cur[i - s]).collect();
        }
    }
    cur
}

fn sample_acf(x: &[f64], max_lag: usize) -> Vec<f64> {
    let n = x.len();
    if n < 2 {
        return Vec::new();
    }
    let m = slice_mean(x);
    let c0: f64 = x.iter().map(|&v| (v - m).powi(2)).sum();
    if c0 <= 1e-15 {
        return vec![0.0; max_lag.min(n - 1)];
    }
    let lim = max_lag.min(n - 1);
    let mut out = Vec::with_capacity(lim);
    for lag in 1..=lim {
        let mut cov = 0.0_f64;
        for t in lag..n {
            cov += (x[t] - m) * (x[t - lag] - m);
        }
        out.push((cov / c0).clamp(-1.0, 1.0));
    }
    out
}

/// Durbin-Levinson recursion for exact PACF from ACF values `r[0..=max_lag-1]` (1-indexed lags).
fn pacf_from_acf(r: &[f64]) -> Vec<f64> {
    let m = r.len();
    if m == 0 {
        return Vec::new();
    }
    let mut pacf = vec![0.0_f64; m];
    let mut phi_prev = vec![0.0_f64; m + 1];
    pacf[0] = r[0];
    phi_prev[1] = r[0];
    for k in 2..=m {
        let mut num = r[k - 1];
        let mut den = 1.0_f64;
        for j in 1..k {
            num -= phi_prev[j] * r[k - 1 - j];
            den -= phi_prev[j] * r[j - 1];
        }
        let phi_kk = if den.abs() > 1e-12 {
            (num / den).clamp(-0.9999, 0.9999)
        } else {
            0.0
        };
        let mut phi_cur = vec![0.0_f64; m + 1];
        phi_cur[k] = phi_kk;
        for j in 1..k {
            phi_cur[j] = phi_prev[j] - phi_kk * phi_prev[k - j];
        }
        pacf[k - 1] = phi_kk;
        phi_prev = phi_cur;
    }
    pacf
}

fn ljung_box_q(resids: &[f64], max_lag: usize, n_params: usize) -> (f64, usize, f64) {
    let n = resids.len();
    if n < 5 {
        return (0.0, 1, 1.0);
    }
    let k = max_lag.min(n - 2).max(1);
    let acf = sample_acf(resids, k);
    let nf = n as f64;
    let mut q = 0.0_f64;
    for (idx, &rk) in acf.iter().enumerate() {
        let lag = (idx + 1) as f64;
        q += (rk * rk) / (nf - lag).max(1.0);
    }
    q *= nf * (nf + 2.0);
    let df = k.saturating_sub(n_params).max(1);
    (q, df, chi2_upper_p(q, df as f64))
}

// ===========================================================================
// 1. TIME SERIES MODELER (`addons.ts_modeler`)
// ===========================================================================

#[derive(Debug, Clone)]
struct TsFitResult {
    model_name: String,
    fitted: Vec<f64>,
    residuals: Vec<f64>,
    forecasts: Vec<f64>,
    lcl: Vec<f64>,
    ucl: Vec<f64>,
    params: Vec<(String, f64)>,
    n_params: usize,
    norm_bic: f64,
    rmse: f64,
    mape: f64,
    mae: f64,
    max_ape: f64,
    r2: f64,
    stat_r2: f64,
}

fn compute_fit_metrics(
    y: &[f64],
    fitted: &[f64],
    n_params: usize,
    diff_order: usize,
) -> (f64, f64, f64, f64, f64, f64, f64) {
    let n = y.len().max(1);
    let nf = n as f64;
    let ym = slice_mean(y);
    let mut sse = 0.0_f64;
    let mut tss = 0.0_f64;
    let mut sae = 0.0_f64;
    let mut mape_sum = 0.0_f64;
    let mut mape_cnt = 0usize;
    let mut max_ape = 0.0_f64;

    for i in 0..n {
        let err = y[i] - fitted[i];
        sse += err * err;
        sae += err.abs();
        tss += (y[i] - ym).powi(2);
        if y[i].abs() > 1e-9 {
            let ape = 100.0 * err.abs() / y[i].abs();
            mape_sum += ape;
            mape_cnt += 1;
            if ape > max_ape {
                max_ape = ape;
            }
        }
    }
    let mse = sse / nf;
    let rmse = mse.sqrt();
    let mae = sae / nf;
    let mape = if mape_cnt > 0 {
        mape_sum / (mape_cnt as f64)
    } else {
        0.0
    };
    let r2 = if tss > 1e-15 { 1.0 - sse / tss } else { 0.0 };
    // Stationary R^2: compare against simple differenced mean baseline
    let stat_r2 = if diff_order > 0 && n > diff_order + 1 {
        let dy = difference_series(y, diff_order, 0, 1);
        let dym = slice_mean(&dy);
        let dtss: f64 = dy.iter().map(|&v| (v - dym).powi(2)).sum();
        if dtss > 1e-15 {
            1.0 - sse / dtss
        } else {
            r2
        }
    } else {
        r2
    };
    let norm_bic = mse.max(1e-15).ln() + ((n_params as f64) * nf.ln()) / nf;
    (rmse, mape, mae, max_ape, r2, stat_r2, norm_bic)
}

/// Time Series Modeler: ARIMA / ARIMAX, 7 Exponential Smoothing models, Expert Modeler (`addons.ts_modeler`).
pub struct TsModelerProcedure;

impl StatisticalProcedure for TsModelerProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.ts_modeler".into(),
            name: "Time Series Modeler".into(),
            category: ProcedureCategory::Forecasting,
            description: "Expert Modeler, ARIMA/ARIMAX(p,d,q)(P,D,Q)s, and 7 Exponential Smoothing models with Ljung-Box Q and forecasts.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let dep = params.require_string("dependent_var")?;
        dataset.require_numeric(dep)?;
        if let Some(indeps) = params.get_string_list("independent_vars") {
            require_numeric_vars(dataset, indeps)?;
        }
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
            .get_string_list("independent_vars")
            .map(|s| s.to_vec())
            .unwrap_or_default();
        let method = params
            .get_string("method")
            .unwrap_or("expert")
            .to_ascii_lowercase();
        let es_model = params
            .get_string("es_model")
            .unwrap_or("simple")
            .to_ascii_lowercase();
        let p_ar = params.get_i64("p").unwrap_or(1).clamp(0, 6) as usize;
        let d_diff = params.get_i64("d").unwrap_or(0).clamp(0, 2) as usize;
        let q_ma = params.get_i64("q").unwrap_or(0).clamp(0, 6) as usize;
        let season_p = params.get_i64("seasonal_period").unwrap_or(1).clamp(1, 52) as usize;
        let horizon = params
            .get_i64("forecast_horizon")
            .unwrap_or(12)
            .clamp(1, 100) as usize;
        let save_fit = params.get_bool("save_fitted").unwrap_or(false);
        let save_err = params.get_bool("save_residuals").unwrap_or(false);
        let save_ci = params.get_bool("save_ci").unwrap_or(false);
        let zc = z_crit(ctx.confidence_level);

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;

        let mut x_cols = Vec::with_capacity(indeps.len());
        for v in &indeps {
            x_cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }

        let mut output = ProcedureOutput::new("addons.ts_modeler", "Time Series Modeler");
        let mut save_rows = Vec::new();
        let mut save_fits = Vec::new();
        let mut save_errs = Vec::new();
        let mut save_lcls = Vec::new();
        let mut save_ucls = Vec::new();

        for split in &partitions {
            check_cancelled(ctx)?;
            let (kept_rows, y) =
                extract_series_indexed(dataset, &dep, &weights_full, &split.row_indices, inc_um)?;
            let n = y.len();
            if n < 6 {
                output.warnings.push(format!(
                    "{}: need at least 6 observations for Time Series Modeler (found {n}).",
                    split.label
                ));
                continue;
            }
            // Align exogenous covariates
            let x_mat: Vec<Vec<f64>> = kept_rows
                .iter()
                .map(|&r| {
                    x_cols
                        .iter()
                        .map(|c| c.get(r).and_then(|v| *v).unwrap_or(0.0))
                        .collect()
                })
                .collect();

            let fit = if method == "arima" || method == "arimax" {
                fit_arima_css(&y, &x_mat, &indeps, p_ar, d_diff, q_ma, horizon, zc)
            } else if method == "exponential_smoothing" || method == "es" {
                fit_es_model(&y, &es_model, season_p, horizon, zc)
            } else {
                // Expert Modeler: evaluate candidate ES & ARIMA models, pick lowest Normalized BIC
                let mut candidates = vec![
                    fit_es_model(&y, "simple", season_p, horizon, zc),
                    fit_es_model(&y, "holt", season_p, horizon, zc),
                    fit_es_model(&y, "damped_trend", season_p, horizon, zc),
                    fit_arima_css(&y, &x_mat, &indeps, 1, 0, 0, horizon, zc),
                    fit_arima_css(&y, &x_mat, &indeps, 1, 1, 0, horizon, zc),
                    fit_arima_css(&y, &x_mat, &indeps, 1, 0, 1, horizon, zc),
                ];
                if season_p > 1 && n >= 2 * season_p {
                    candidates.push(fit_es_model(&y, "winters_additive", season_p, horizon, zc));
                    if y.iter().all(|&v| v > 0.0) {
                        candidates.push(fit_es_model(
                            &y,
                            "winters_multiplicative",
                            season_p,
                            horizon,
                            zc,
                        ));
                    }
                }
                candidates
                    .into_iter()
                    .min_by(|a, b| a.norm_bic.total_cmp(&b.norm_bic))
                    .unwrap_or_else(|| fit_es_model(&y, "simple", season_p, horizon, zc))
            };

            let (lb_q, lb_df, lb_p) = ljung_box_q(&fit.residuals, 18, fit.n_params);

            // 1. Model Description & Fit
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Model Fit", split),
                "Fit Statistic",
                vec![
                    "Model Type".into(),
                    "Stationary R-squared".into(),
                    "R-squared".into(),
                    "RMSE".into(),
                    "MAPE".into(),
                    "MAE".into(),
                    "MaxAPE".into(),
                    "Normalized BIC".into(),
                ],
                "Value",
                vec![dep.clone()],
                vec![
                    vec![CellValue::Text(fit.model_name.clone())],
                    vec![cell_num(fit.stat_r2, 4)],
                    vec![cell_num(fit.r2, 4)],
                    vec![cell_num(fit.rmse, 4)],
                    vec![cell_num(fit.mape, 2)],
                    vec![cell_num(fit.mae, 4)],
                    vec![cell_num(fit.max_ape, 2)],
                    vec![cell_num(fit.norm_bic, 4)],
                ],
            )?));

            // 2. Model Statistics (Ljung-Box Q)
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Model Statistics", split),
                "Model",
                vec![dep.clone()],
                "Ljung-Box Q(18)",
                vec!["Statistics".into(), "DF".into(), "Sig.".into()],
                vec![vec![
                    cell_num(lb_q, 3),
                    cell_int(lb_df as i64),
                    cell_p(lb_p),
                ]],
            )?));

            // 3. Parameters
            if !fit.params.is_empty() {
                let p_lbls: Vec<String> = fit.params.iter().map(|(k, _)| k.clone()).collect();
                let p_rows: Vec<Vec<CellValue>> = fit
                    .params
                    .iter()
                    .map(|(_, v)| vec![cell_num(*v, 4)])
                    .collect();
                output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                    title_with_split("Model Parameters", split),
                    "Parameter",
                    p_lbls,
                    "Estimate",
                    vec!["Estimate".into()],
                    p_rows,
                )?));
            }

            // 4. Forecast Table
            let f_lbls: Vec<String> = (1..=horizon).map(|h| format!("t + {h}")).collect();
            let f_rows: Vec<Vec<CellValue>> = (0..horizon)
                .map(|h| {
                    vec![
                        cell_num(fit.forecasts[h], 4),
                        cell_num(fit.lcl[h], 4),
                        cell_num(fit.ucl[h], 4),
                    ]
                })
                .collect();
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Forecast", split),
                "Period",
                f_lbls,
                "Forecast",
                vec!["Forecast".into(), "LCL (95%)".into(), "UCL (95%)".into()],
                f_rows,
            )?));

            // 5. Line Chart (Observed, Fit, Forecast + CI)
            let obs_pts: Vec<serde_json::Value> = (0..n)
                .map(|i| json!({"t": i + 1, "observed": y[i], "fit": fit.fitted[i]}))
                .collect();
            let fc_pts: Vec<serde_json::Value> = (0..horizon)
                .map(|h| {
                    json!({
                        "t": n + h + 1,
                        "forecast": fit.forecasts[h],
                        "lcl": fit.lcl[h],
                        "ucl": fit.ucl[h],
                    })
                })
                .collect();
            output.push_item(OutputItem::Chart(make_chart(
                ChartType::Line,
                title_with_split(&format!("Forecast: {dep}"), split),
                Some(fit.model_name.clone()),
                json!({"observed": obs_pts, "forecast": fc_pts}),
            )));

            if save_fit || save_err || save_ci {
                let half_w = zc * fit.rmse;
                save_rows.extend_from_slice(&kept_rows);
                save_fits.extend_from_slice(&fit.fitted);
                save_errs.extend_from_slice(&fit.residuals);
                save_lcls.extend(fit.fitted.iter().map(|&f| f - half_w));
                save_ucls.extend(fit.fitted.iter().map(|&f| f + half_w));
            }
        }

        let mut saved = Vec::new();
        if save_fit && !save_rows.is_empty() {
            saved.push(save_numeric_column(
                dataset,
                "FIT",
                "TS Modeler Fitted Values",
                &save_rows,
                &save_fits,
                4,
                MeasureLevel::Scale,
            )?);
        }
        if save_err && !save_rows.is_empty() {
            saved.push(save_numeric_column(
                dataset,
                "ERR",
                "TS Modeler Residuals",
                &save_rows,
                &save_errs,
                4,
                MeasureLevel::Scale,
            )?);
        }
        if save_ci && !save_rows.is_empty() {
            saved.push(save_numeric_column(
                dataset,
                "LCL",
                "TS Modeler Lower CI",
                &save_rows,
                &save_lcls,
                4,
                MeasureLevel::Scale,
            )?);
            saved.push(save_numeric_column(
                dataset,
                "UCL",
                "TS Modeler Upper CI",
                &save_rows,
                &save_ucls,
                4,
                MeasureLevel::Scale,
            )?);
        }
        if !saved.is_empty() {
            output.push_item(OutputItem::Notes(vec![(
                "Saved Variables".into(),
                saved.join(", "),
            )]));
        }

        Ok(output)
    }
}

#[allow(clippy::too_many_arguments)]
fn fit_arima_css(
    y: &[f64],
    x_mat: &[Vec<f64>],
    x_names: &[String],
    p: usize,
    d: usize,
    q: usize,
    horizon: usize,
    zc: f64,
) -> TsFitResult {
    let n = y.len();
    let dy = difference_series(y, d, 0, 1);
    let m = dy.len();
    let k_x = x_names.len();
    let start = p.max(1).min(m.saturating_sub(2));
    let n_obs = m.saturating_sub(start).max(1);

    // Step 1: Fit AR(p) + constant + exogenous via Ridge OLS
    let n_cols = 1 + p + k_x;
    let mut dm = DMatrix::<f64>::zeros(n_obs, n_cols);
    let mut yv = DVector::<f64>::zeros(n_obs);
    for row in 0..n_obs {
        let t = start + row;
        yv[row] = dy[t];
        dm[(row, 0)] = 1.0;
        for lag in 1..=p {
            dm[(row, lag)] = if t >= lag { dy[t - lag] } else { 0.0 };
        }
        for j in 0..k_x {
            let orig_t = (t + d).min(n - 1);
            dm[(row, 1 + p + j)] = x_mat[orig_t][j];
        }
    }
    let coef = solve_ridge(&dm, &yv, 1e-6).unwrap_or_else(|| DVector::zeros(n_cols));
    let c0 = coef[0];
    let ar: Vec<f64> = (0..p).map(|j| coef[1 + j].clamp(-0.99, 0.99)).collect();
    let exog: Vec<f64> = (0..k_x).map(|j| coef[1 + p + j]).collect();

    // Step 2: Estimate MA(q) via conditional sum-of-squares refinement (Hannan-Rissanen)
    let mut ma = vec![0.0_f64; q];
    if q > 0 && n_obs > q + 2 {
        let init_res: Vec<f64> = (0..n_obs)
            .map(|r| {
                let mut pred = c0;
                for j in 0..p {
                    pred += ar[j] * dm[(r, 1 + j)];
                }
                for j in 0..k_x {
                    pred += exog[j] * dm[(r, 1 + p + j)];
                }
                yv[r] - pred
            })
            .collect();
        let mut ma_x = DMatrix::<f64>::zeros(n_obs, q);
        let mut ma_y = DVector::<f64>::zeros(n_obs);
        for r in 0..n_obs {
            ma_y[r] = init_res[r];
            for j in 0..q {
                ma_x[(r, j)] = if r > j { init_res[r - 1 - j] } else { 0.0 };
            }
        }
        if let Some(th) = solve_ridge(&ma_x, &ma_y, 1e-4) {
            for j in 0..q {
                ma[j] = th[j].clamp(-0.95, 0.95);
            }
        }
    }

    // Reconstruct fitted values & residuals on original scale
    let mut dy_hat = vec![0.0_f64; m];
    let mut dy_err = vec![0.0_f64; m];
    for t in 0..m {
        let mut pred = c0;
        for j in 0..p {
            if t > j {
                pred += ar[j] * dy[t - 1 - j];
            }
        }
        for j in 0..q {
            if t > j {
                pred += ma[j] * dy_err[t - 1 - j];
            }
        }
        for j in 0..k_x {
            let orig_t = (t + d).min(n - 1);
            pred += exog[j] * x_mat[orig_t][j];
        }
        dy_hat[t] = pred;
        dy_err[t] = dy[t] - pred;
    }

    let mut fitted = y.to_vec();
    let mut residuals = vec![0.0_f64; n];
    if d == 0 {
        fitted = dy_hat.clone();
        residuals = dy_err.clone();
    } else if d == 1 {
        for t in 1..n {
            fitted[t] = y[t - 1] + dy_hat[t - 1];
            residuals[t] = y[t] - fitted[t];
        }
    } else {
        for t in 2..n {
            fitted[t] = 2.0 * y[t - 1] - y[t - 2] + dy_hat[t - 2];
            residuals[t] = y[t] - fitted[t];
        }
    }

    let n_params = 1 + p + q + k_x;
    let (rmse, mape, mae, max_ape, r2, stat_r2, norm_bic) =
        compute_fit_metrics(y, &fitted, n_params, d);

    // Multi-step forecast
    let mut dy_ext = dy.clone();
    let mut err_ext = dy_err.clone();
    let mut fc_dy = Vec::with_capacity(horizon);
    for _ in 0..horizon {
        let t = dy_ext.len();
        let mut pred = c0;
        for j in 0..p {
            if t > j {
                pred += ar[j] * dy_ext[t - 1 - j];
            }
        }
        for j in 0..q {
            if t > j {
                pred += ma[j] * err_ext[t - 1 - j];
            }
        }
        dy_ext.push(pred);
        err_ext.push(0.0);
        fc_dy.push(pred);
    }

    let mut forecasts = Vec::with_capacity(horizon);
    let mut last_y = y[n - 1];
    let mut prev_y = if n >= 2 { y[n - 2] } else { y[n - 1] };
    for &fdy in &fc_dy {
        let fy = if d == 0 {
            fdy
        } else if d == 1 {
            last_y + fdy
        } else {
            2.0 * last_y - prev_y + fdy
        };
        forecasts.push(fy);
        prev_y = last_y;
        last_y = fy;
    }

    let lcl: Vec<f64> = (0..horizon)
        .map(|h| forecasts[h] - zc * rmse * ((h + 1) as f64).sqrt())
        .collect();
    let ucl: Vec<f64> = (0..horizon)
        .map(|h| forecasts[h] + zc * rmse * ((h + 1) as f64).sqrt())
        .collect();

    let mut params = vec![("Constant".into(), c0)];
    for (j, &v) in ar.iter().enumerate() {
        params.push((format!("AR Lag {}", j + 1), v));
    }
    for (j, &v) in ma.iter().enumerate() {
        params.push((format!("MA Lag {}", j + 1), v));
    }
    for (j, name) in x_names.iter().enumerate() {
        params.push((format!("Exog: {name}"), exog[j]));
    }

    TsFitResult {
        model_name: format!("ARIMA({p},{d},{q})"),
        fitted,
        residuals,
        forecasts,
        lcl,
        ucl,
        params,
        n_params,
        norm_bic,
        rmse,
        mape,
        mae,
        max_ape,
        r2,
        stat_r2,
    }
}

fn fit_es_model(y: &[f64], kind: &str, s_raw: usize, horizon: usize, zc: f64) -> TsFitResult {
    let n = y.len();
    let s = s_raw.max(2);
    let is_seasonal = matches!(
        kind,
        "simple_seasonal" | "winters_additive" | "winters_multiplicative"
    ) && n >= 2 * s;

    // Grid search smoothing parameters (alpha, beta, gamma, phi) minimizing SSE
    let grid = [0.1, 0.3, 0.5, 0.7, 0.9];
    let mut best_sse = f64::INFINITY;
    let mut best_fit = vec![y[0]; n];
    let mut best_fc = vec![y[n - 1]; horizon];
    let mut best_params: Vec<(String, f64)> = Vec::new();
    let n_params: usize;

    let eval_es = |alpha: f64, beta: f64, gamma: f64, phi: f64| -> (f64, Vec<f64>, Vec<f64>) {
        let mut fitted = vec![0.0_f64; n];
        let mut level = y[0];
        let mut trend = if n > 1 { y[1] - y[0] } else { 0.0 };
        let mut season = vec![
            if kind == "winters_multiplicative" {
                1.0
            } else {
                0.0
            };
            s
        ];

        if is_seasonal {
            let init_m = slice_mean(&y[..s]);
            level = init_m;
            if kind == "winters_additive" || kind == "winters_multiplicative" {
                let next_m = slice_mean(&y[s..(2 * s).min(n)]);
                trend = (next_m - init_m) / (s as f64);
            } else {
                trend = 0.0;
            }
            for j in 0..s {
                season[j] = if kind == "winters_multiplicative" {
                    if init_m.abs() > 1e-12 {
                        y[j] / init_m
                    } else {
                        1.0
                    }
                } else {
                    y[j] - init_m
                };
            }
        }

        let mut sse = 0.0_f64;
        for t in 0..n {
            let st = season[t % s];
            let pred = match kind {
                "simple" => level,
                "holt" | "brown" => level + trend,
                "damped_trend" => level + phi * trend,
                "simple_seasonal" if is_seasonal => level + st,
                "winters_additive" if is_seasonal => level + trend + st,
                "winters_multiplicative" if is_seasonal => (level + trend) * st,
                _ => level,
            };
            fitted[t] = pred;
            let err = y[t] - pred;
            sse += err * err;

            let prev_l = level;
            match kind {
                "simple" => {
                    level = alpha * y[t] + (1.0 - alpha) * level;
                }
                "holt" => {
                    level = alpha * y[t] + (1.0 - alpha) * (level + trend);
                    trend = beta * (level - prev_l) + (1.0 - beta) * trend;
                }
                "brown" => {
                    level = alpha * y[t] + (1.0 - alpha) * (level + trend);
                    trend = alpha * (level - prev_l) + (1.0 - alpha) * trend;
                }
                "damped_trend" => {
                    level = alpha * y[t] + (1.0 - alpha) * (level + phi * trend);
                    trend = beta * (level - prev_l) + (1.0 - beta) * phi * trend;
                }
                "simple_seasonal" if is_seasonal => {
                    level = alpha * (y[t] - st) + (1.0 - alpha) * level;
                    season[t % s] = gamma * (y[t] - level) + (1.0 - gamma) * st;
                }
                "winters_additive" if is_seasonal => {
                    level = alpha * (y[t] - st) + (1.0 - alpha) * (level + trend);
                    trend = beta * (level - prev_l) + (1.0 - beta) * trend;
                    season[t % s] = gamma * (y[t] - level) + (1.0 - gamma) * st;
                }
                "winters_multiplicative" if is_seasonal => {
                    let denom_s = if st.abs() > 1e-9 { st } else { 1.0 };
                    level = alpha * (y[t] / denom_s) + (1.0 - alpha) * (level + trend);
                    trend = beta * (level - prev_l) + (1.0 - beta) * trend;
                    let denom_l = if level.abs() > 1e-9 { level } else { 1.0 };
                    season[t % s] = gamma * (y[t] / denom_l) + (1.0 - gamma) * st;
                }
                _ => {
                    level = alpha * y[t] + (1.0 - alpha) * level;
                }
            }
        }

        let mut fc = Vec::with_capacity(horizon);
        for h in 1..=horizon {
            let hf = h as f64;
            let st = season[(n + h - 1) % s];
            let f = match kind {
                "simple" => level,
                "holt" | "brown" => level + hf * trend,
                "damped_trend" => {
                    let damp: f64 = (1..=h).map(|k| phi.powi(k as i32)).sum();
                    level + damp * trend
                }
                "simple_seasonal" if is_seasonal => level + st,
                "winters_additive" if is_seasonal => level + hf * trend + st,
                "winters_multiplicative" if is_seasonal => (level + hf * trend) * st,
                _ => level,
            };
            fc.push(f);
        }
        (sse, fitted, fc)
    };

    match kind {
        "simple" | "brown" => {
            n_params = 1;
            for &a in &grid {
                let (sse, f, fc) = eval_es(a, a, 0.0, 1.0);
                if sse < best_sse {
                    best_sse = sse;
                    best_fit = f;
                    best_fc = fc;
                    best_params = vec![("Alpha (Level)".into(), a)];
                }
            }
        }
        "holt" => {
            n_params = 2;
            for &a in &grid {
                for &b in &grid {
                    let (sse, f, fc) = eval_es(a, b, 0.0, 1.0);
                    if sse < best_sse {
                        best_sse = sse;
                        best_fit = f;
                        best_fc = fc;
                        best_params =
                            vec![("Alpha (Level)".into(), a), ("Gamma (Trend)".into(), b)];
                    }
                }
            }
        }
        "damped_trend" => {
            n_params = 3;
            for &a in &[0.2, 0.5, 0.8] {
                for &b in &[0.1, 0.4, 0.7] {
                    for &p in &[0.8, 0.9, 0.98] {
                        let (sse, f, fc) = eval_es(a, b, 0.0, p);
                        if sse < best_sse {
                            best_sse = sse;
                            best_fit = f;
                            best_fc = fc;
                            best_params = vec![
                                ("Alpha (Level)".into(), a),
                                ("Gamma (Trend)".into(), b),
                                ("Phi (Trend Damp)".into(), p),
                            ];
                        }
                    }
                }
            }
        }
        "simple_seasonal" if is_seasonal => {
            n_params = 2;
            for &a in &grid {
                for &g in &grid {
                    let (sse, f, fc) = eval_es(a, 0.0, g, 1.0);
                    if sse < best_sse {
                        best_sse = sse;
                        best_fit = f;
                        best_fc = fc;
                        best_params =
                            vec![("Alpha (Level)".into(), a), ("Delta (Season)".into(), g)];
                    }
                }
            }
        }
        "winters_additive" | "winters_multiplicative" if is_seasonal => {
            n_params = 3;
            for &a in &[0.2, 0.5, 0.8] {
                for &b in &[0.1, 0.3, 0.6] {
                    for &g in &[0.2, 0.5, 0.8] {
                        let (sse, f, fc) = eval_es(a, b, g, 1.0);
                        if sse < best_sse {
                            best_sse = sse;
                            best_fit = f;
                            best_fc = fc;
                            best_params = vec![
                                ("Alpha (Level)".into(), a),
                                ("Gamma (Trend)".into(), b),
                                ("Delta (Season)".into(), g),
                            ];
                        }
                    }
                }
            }
        }
        _ => {
            n_params = 1;
            let (_, f, fc) = eval_es(0.3, 0.0, 0.0, 1.0);
            best_fit = f;
            best_fc = fc;
            best_params = vec![("Alpha (Level)".into(), 0.3)];
        }
    }

    let residuals: Vec<f64> = y.iter().zip(&best_fit).map(|(&yi, &fi)| yi - fi).collect();
    let (rmse, mape, mae, max_ape, r2, stat_r2, norm_bic) =
        compute_fit_metrics(y, &best_fit, n_params, 0);
    let lcl: Vec<f64> = (0..horizon)
        .map(|h| best_fc[h] - zc * rmse * ((h + 1) as f64).sqrt())
        .collect();
    let ucl: Vec<f64> = (0..horizon)
        .map(|h| best_fc[h] + zc * rmse * ((h + 1) as f64).sqrt())
        .collect();

    TsFitResult {
        model_name: format!("Exponential Smoothing ({kind})"),
        fitted: best_fit,
        residuals,
        forecasts: best_fc,
        lcl,
        ucl,
        params: best_params,
        n_params,
        norm_bic,
        rmse,
        mape,
        mae,
        max_ape,
        r2,
        stat_r2,
    }
}

// ===========================================================================
// 2. SEASONAL DECOMPOSITION (`addons.ts_decompose`)
// ===========================================================================

/// Classical Seasonal Decomposition (`addons.ts_decompose`).
pub struct TsDecomposeProcedure;

impl StatisticalProcedure for TsDecomposeProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.ts_decompose".into(),
            name: "Seasonal Decomposition".into(),
            category: ProcedureCategory::Forecasting,
            description: "Classical Multiplicative or Additive seasonal decomposition (Centered MA, Seasonal Factors, Trend-Cycle, Irregular).".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let var = params.require_string("variable")?;
        dataset.require_numeric(var)?;
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let var = params.require_string("variable")?.to_string();
        let period = params.get_i64("period").unwrap_or(12).clamp(2, 52) as usize;
        let additive = params
            .get_string("model_type")
            .map(|s| s.to_ascii_lowercase().starts_with("add"))
            .unwrap_or(false);
        let save_vars = params.get_bool("save_components").unwrap_or(true);

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;

        let mut output = ProcedureOutput::new("addons.ts_decompose", "Seasonal Decomposition");
        let mut save_rows = Vec::new();
        let mut save_sas = Vec::new();
        let mut save_stc = Vec::new();
        let mut save_err = Vec::new();

        for split in &partitions {
            check_cancelled(ctx)?;
            let (kept_rows, y) =
                extract_series_indexed(dataset, &var, &weights_full, &split.row_indices, inc_um)?;
            let n = y.len();
            if n < 2 * period {
                output.warnings.push(format!(
                    "{}: need at least {} observations for period {period}.",
                    split.label,
                    2 * period
                ));
                continue;
            }

            // 1. Centered Moving Average (2 x period if even, else period)
            let half = period / 2;
            let mut cma = vec![f64::NAN; n];
            for (t, slot) in cma
                .iter_mut()
                .enumerate()
                .take(n.saturating_sub(half))
                .skip(half)
            {
                if period.is_multiple_of(2) {
                    let mut s = 0.5 * y[t - half] + 0.5 * y[t + half];
                    for &yk in &y[(t - half + 1)..(t + half)] {
                        s += yk;
                    }
                    *slot = s / (period as f64);
                } else {
                    let s: f64 = y[(t - half)..=(t + half)].iter().sum();
                    *slot = s / (period as f64);
                }
            }

            // 2. Raw seasonal ratios/differences & normalized seasonal factors
            let mut sums = vec![0.0_f64; period];
            let mut cnts = vec![0usize; period];
            for t in 0..n {
                if cma[t].is_finite() {
                    let val = if additive {
                        y[t] - cma[t]
                    } else if cma[t].abs() > 1e-12 {
                        y[t] / cma[t]
                    } else {
                        1.0
                    };
                    sums[t % period] += val;
                    cnts[t % period] += 1;
                }
            }
            let mut sf: Vec<f64> = (0..period)
                .map(|j| {
                    if cnts[j] > 0 {
                        sums[j] / (cnts[j] as f64)
                    } else if additive {
                        0.0
                    } else {
                        1.0
                    }
                })
                .collect();
            let sf_mean = slice_mean(&sf);
            for v in &mut sf {
                if additive {
                    *v -= sf_mean;
                } else if sf_mean.abs() > 1e-12 {
                    *v /= sf_mean;
                }
            }

            // 3. Seasonally Adjusted Series (SAS), Trend-Cycle (STC), Irregular (ERR)
            let sas: Vec<f64> = (0..n)
                .map(|t| {
                    let f = sf[t % period];
                    if additive {
                        y[t] - f
                    } else if f.abs() > 1e-12 {
                        y[t] / f
                    } else {
                        y[t]
                    }
                })
                .collect();
            let mut stc = cma.clone();
            for t in 0..n {
                if !stc[t].is_finite() {
                    stc[t] = sas[t];
                }
            }
            let err: Vec<f64> = (0..n)
                .map(|t| {
                    if additive {
                        sas[t] - stc[t]
                    } else if stc[t].abs() > 1e-12 {
                        sas[t] / stc[t]
                    } else {
                        1.0
                    }
                })
                .collect();

            let p_lbls: Vec<String> = (1..=period).map(|j| format!("Period {j}")).collect();
            let sf_rows: Vec<Vec<CellValue>> = sf.iter().map(|&v| vec![cell_num(v, 4)]).collect();
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Seasonal Factors", split),
                "Period",
                p_lbls,
                "Factor",
                vec![if additive {
                    "Seasonal Factor (Additive)".into()
                } else {
                    "Seasonal Factor (Multiplicative)".into()
                }],
                sf_rows,
            )?));

            if save_vars {
                save_rows.extend_from_slice(&kept_rows);
                save_sas.extend(sas);
                save_stc.extend(stc);
                save_err.extend(err);
            }
        }

        if save_vars && !save_rows.is_empty() {
            let n1 = save_numeric_column(
                dataset,
                "SAS",
                "Seasonally Adjusted Series",
                &save_rows,
                &save_sas,
                4,
                MeasureLevel::Scale,
            )?;
            let n2 = save_numeric_column(
                dataset,
                "STC",
                "Smoothed Trend-Cycle",
                &save_rows,
                &save_stc,
                4,
                MeasureLevel::Scale,
            )?;
            let n3 = save_numeric_column(
                dataset,
                "ERR",
                "Irregular Component",
                &save_rows,
                &save_err,
                4,
                MeasureLevel::Scale,
            )?;
            output.push_item(OutputItem::Notes(vec![(
                "Saved Variables".into(),
                format!("{n1}, {n2}, {n3}"),
            )]));
        }

        Ok(output)
    }
}

// ===========================================================================
// 3. ACF / PACF / CCF (`addons.ts_acf_pacf`)
// ===========================================================================

/// Autocorrelations, Partial Autocorrelations & Cross-Correlations (`addons.ts_acf_pacf`).
pub struct TsAcfPacfProcedure;

impl StatisticalProcedure for TsAcfPacfProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.ts_acf_pacf".into(),
            name: "Autocorrelations & Cross-Correlations (ACF/PACF/CCF)".into(),
            category: ProcedureCategory::Forecasting,
            description: "Sample ACF with Bartlett SE and Box-Ljung Q, PACF via Durbin-Levinson, and 2-series CCF.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let vars = params.require_string_list("variables", true)?;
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
        let max_lag = params.get_i64("max_lag").unwrap_or(16).clamp(1, 100) as usize;
        let diff = params.get_i64("diff").unwrap_or(0).clamp(0, 2) as usize;
        let natural_log = params.get_bool("natural_log").unwrap_or(false);
        let ccf_mode = params.get_bool("ccf").unwrap_or(false) && vars.len() >= 2;

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;
        let mut output = ProcedureOutput::new("addons.ts_acf_pacf", "ACF / PACF / CCF");

        for split in &partitions {
            check_cancelled(ctx)?;
            if ccf_mode {
                let (_, mut x) = extract_series_indexed(
                    dataset,
                    &vars[0],
                    &weights_full,
                    &split.row_indices,
                    inc_um,
                )?;
                let (_, mut y) = extract_series_indexed(
                    dataset,
                    &vars[1],
                    &weights_full,
                    &split.row_indices,
                    inc_um,
                )?;
                if natural_log {
                    x = x.into_iter().map(|v| v.max(1e-12).ln()).collect();
                    y = y.into_iter().map(|v| v.max(1e-12).ln()).collect();
                }
                x = difference_series(&x, diff, 0, 1);
                y = difference_series(&y, diff, 0, 1);
                let n = x.len().min(y.len());
                if n < 4 {
                    continue;
                }
                let mx = slice_mean(&x[..n]);
                let my = slice_mean(&y[..n]);
                let sx = slice_var(&x[..n]).sqrt().max(1e-12);
                let sy = slice_var(&y[..n]).sqrt().max(1e-12);
                let lim = max_lag.min(n - 2) as i64;
                let mut r_lbls = Vec::new();
                let mut rows = Vec::new();
                let mut pts = Vec::new();
                for lag in -lim..=lim {
                    let mut cov = 0.0_f64;
                    let mut cnt = 0usize;
                    for (t, &xt) in x.iter().enumerate().take(n) {
                        let t2 = (t as i64) + lag;
                        if t2 >= 0 && (t2 as usize) < n {
                            cov += (xt - mx) * (y[t2 as usize] - my);
                            cnt += 1;
                        }
                    }
                    let ccf = (cov / (((n - 1) as f64) * sx * sy)).clamp(-1.0, 1.0);
                    let se = 1.0 / (cnt.max(1) as f64).sqrt();
                    r_lbls.push(format!("{lag}"));
                    rows.push(vec![cell_num(ccf, 4), cell_num(se, 4)]);
                    pts.push(json!({"lag": lag, "ccf": ccf, "se": se}));
                }
                output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                    title_with_split(
                        &format!("Cross Correlations ({} with {})", vars[0], vars[1]),
                        split,
                    ),
                    "Lag",
                    r_lbls,
                    "Statistics",
                    vec!["Cross Correlation".into(), "Std. Error".into()],
                    rows,
                )?));
                output.push_item(OutputItem::Chart(make_chart(
                    ChartType::AcfPacf,
                    title_with_split("CCF Correlogram", split),
                    None,
                    json!({"kind": "ccf", "points": pts}),
                )));
                continue;
            }

            for v in &vars {
                let (_, mut y) =
                    extract_series_indexed(dataset, v, &weights_full, &split.row_indices, inc_um)?;
                if natural_log {
                    y = y.into_iter().map(|val| val.max(1e-12).ln()).collect();
                }
                y = difference_series(&y, diff, 0, 1);
                let n = y.len();
                if n < 4 {
                    continue;
                }
                let acf = sample_acf(&y, max_lag);
                let pacf = pacf_from_acf(&acf);
                let nf = n as f64;
                let mut r_lbls = Vec::with_capacity(acf.len());
                let mut rows = Vec::with_capacity(acf.len());
                let mut pts = Vec::with_capacity(acf.len());
                let mut q_acc = 0.0_f64;
                let mut r2_sum = 0.0_f64;
                for (i, (&rk, &pk)) in acf.iter().zip(&pacf).enumerate() {
                    let lag = i + 1;
                    let se_bartlett = ((1.0 + 2.0 * r2_sum) / nf).sqrt();
                    r2_sum += rk * rk;
                    q_acc += (rk * rk) / (nf - (lag as f64)).max(1.0);
                    let q_val = nf * (nf + 2.0) * q_acc;
                    let q_p = chi2_upper_p(q_val, lag as f64);
                    r_lbls.push(format!("{lag}"));
                    rows.push(vec![
                        cell_num(rk, 4),
                        cell_num(se_bartlett, 4),
                        cell_num(pk, 4),
                        cell_num(1.0 / nf.sqrt(), 4),
                        cell_num(q_val, 3),
                        cell_int(lag as i64),
                        cell_p(q_p),
                    ]);
                    pts.push(json!({"lag": lag, "acf": rk, "pacf": pk, "se": se_bartlett}));
                }
                output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                    title_with_split(&format!("Autocorrelations & PACF: {v}"), split),
                    "Lag",
                    r_lbls,
                    "Statistics",
                    vec![
                        "Autocorrelation".into(),
                        "Std. Error".into(),
                        "Partial Autocorrelation".into(),
                        "PACF SE".into(),
                        "Box-Ljung Q".into(),
                        "df".into(),
                        "Sig.".into(),
                    ],
                    rows,
                )?));
                output.push_item(OutputItem::Chart(make_chart(
                    ChartType::AcfPacf,
                    title_with_split(&format!("ACF & PACF: {v}"), split),
                    None,
                    json!({"kind": "acf_pacf", "n": n, "points": pts}),
                )));
            }
        }

        Ok(output)
    }
}

// ===========================================================================
// 4. SPECTRAL ANALYSIS (`addons.ts_spectral`)
// ===========================================================================

/// Spectral Analysis (Periodogram & Spectral Density) (`addons.ts_spectral`).
pub struct TsSpectralProcedure;

impl StatisticalProcedure for TsSpectralProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.ts_spectral".into(),
            name: "Spectral Analysis".into(),
            category: ProcedureCategory::Forecasting,
            description: "Periodogram and smoothed Spectral Density (Tukey-Hamming, Parzen, Bartlett, Daniell) with dominant period detection.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let var = params.require_string("variable")?;
        dataset.require_numeric(var)?;
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let var = params.require_string("variable")?.to_string();
        let window = params
            .get_string("window")
            .unwrap_or("tukey_hamming")
            .to_ascii_lowercase();
        let span = params.get_i64("span").unwrap_or(5).clamp(3, 51) as usize;
        let half_w = span / 2;

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;
        let mut output = ProcedureOutput::new("addons.ts_spectral", "Spectral Analysis");

        for split in &partitions {
            check_cancelled(ctx)?;
            let (_, y) =
                extract_series_indexed(dataset, &var, &weights_full, &split.row_indices, inc_um)?;
            let n = y.len();
            if n < 6 {
                continue;
            }
            // Remove linear OLS trend (detrending also centers the mean) so seasonal peaks are not masked by ramp leakage
            let nf = n as f64;
            let tm = 0.5 * (nf - 1.0);
            let ym = slice_mean(&y);
            let mut sxx = 0.0_f64;
            let mut sxy = 0.0_f64;
            for (t, &v) in y.iter().enumerate() {
                let dt = (t as f64) - tm;
                sxx += dt * dt;
                sxy += dt * (v - ym);
            }
            let slope = if sxx > 1e-12 { sxy / sxx } else { 0.0 };
            let intercept = ym - slope * tm;
            let centered: Vec<f64> = y
                .iter()
                .enumerate()
                .map(|(t, &v)| v - (intercept + slope * (t as f64)))
                .collect();
            let dft = real_dft_spectrum(&centered);
            let periodogram: Vec<f64> = dft
                .iter()
                .map(|&(re, im)| (re * re + im * im) / nf)
                .collect();

            // Window weights
            let mut w_ker = Vec::with_capacity(2 * half_w + 1);
            let m = (half_w.max(1)) as f64;
            for offset in -(half_w as i64)..=(half_w as i64) {
                let u = (offset.abs() as f64) / (m + 1.0);
                let w = match window.as_str() {
                    "parzen" => {
                        if u <= 0.5 {
                            1.0 - 6.0 * u * u + 6.0 * u.powi(3)
                        } else {
                            2.0 * (1.0 - u).powi(3)
                        }
                    }
                    "bartlett" => (1.0 - u).max(0.0),
                    "daniell" => 1.0,
                    _ => 0.54 + 0.46 * (std::f64::consts::PI * u).cos(), // Tukey-Hamming
                };
                w_ker.push(w.max(0.0));
            }
            let w_sum: f64 = w_ker.iter().sum::<f64>().max(1e-12);
            for w in &mut w_ker {
                *w /= w_sum;
            }

            let n_freq = periodogram.len();
            let mut density = vec![0.0_f64; n_freq];
            for (k, slot) in density.iter_mut().enumerate() {
                let mut acc = 0.0_f64;
                for (wi, &wk) in w_ker.iter().enumerate() {
                    let idx = (k as i64 + wi as i64 - half_w as i64).clamp(0, (n_freq - 1) as i64)
                        as usize;
                    acc += wk * periodogram[idx];
                }
                *slot = acc / (2.0 * std::f64::consts::PI);
            }

            // Dominant peak (excluding DC k=0)
            let (peak_k, peak_p) = periodogram
                .iter()
                .enumerate()
                .skip(1)
                .max_by(|a, b| a.1.total_cmp(b.1))
                .map(|(k, &v)| (k, v))
                .unwrap_or((1, 0.0));
            let dom_freq = (peak_k as f64) / nf;
            let dom_period = if dom_freq > 1e-12 {
                1.0 / dom_freq
            } else {
                f64::NAN
            };

            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Dominant Frequency Summary", split),
                "Statistic",
                vec![
                    "Dominant Frequency (cycles/unit)".into(),
                    "Dominant Period".into(),
                    "Peak Periodogram".into(),
                ],
                "Value",
                vec![var.clone()],
                vec![
                    vec![cell_num(dom_freq, 6)],
                    vec![cell_num(dom_period, 3)],
                    vec![cell_num(peak_p, 4)],
                ],
            )?));

            let mut pts = Vec::with_capacity(n_freq);
            for k in 1..n_freq {
                let freq = (k as f64) / nf;
                pts.push(json!({
                    "frequency": freq,
                    "period": 1.0 / freq,
                    "periodogram": periodogram[k],
                    "spectral_density": density[k],
                }));
            }
            output.push_item(OutputItem::Chart(make_chart(
                ChartType::Line,
                title_with_split(&format!("Spectral Density & Periodogram: {var}"), split),
                Some(format!("Window: {window}")),
                json!({"x_label": "Frequency", "y_label": "Periodogram", "points": pts}),
            )));
        }

        Ok(output)
    }
}

// ===========================================================================
// 5. TEMPORAL CAUSAL MODELING (`addons.ts_tcm`)
// ===========================================================================

/// Temporal Causal Modeling (VAR + Granger F-Test) (`addons.ts_tcm`).
pub struct TsTcmProcedure;

impl StatisticalProcedure for TsTcmProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.ts_tcm".into(),
            name: "Temporal Causal Modeling (TCM)".into(),
            category: ProcedureCategory::Forecasting,
            description: "Multivariate Vector Autoregression (VAR) with Granger Causality F-tests, AIC/BIC lag selection, and outlier detection.".into(),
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
                reason: "Temporal Causal Modeling requires at least 2 numeric series".into(),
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
        let k = vars.len();
        let max_lag = params.get_i64("max_lag").unwrap_or(4).clamp(1, 12) as usize;
        let alpha = params.get_f64("alpha").unwrap_or(0.05).clamp(1e-4, 0.25);

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;

        let mut raw_cols = Vec::with_capacity(k);
        for v in &vars {
            raw_cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }

        let mut output = ProcedureOutput::new("addons.ts_tcm", "Temporal Causal Modeling");

        for split in &partitions {
            check_cancelled(ctx)?;
            // Extract listwise aligned multivariate series
            let mut series: Vec<Vec<f64>> = vec![Vec::new(); k];
            for &r in &split.row_indices {
                if weights_full.get(r).copied().unwrap_or(0.0) <= 0.0 {
                    continue;
                }
                let mut ok = true;
                let mut vals = Vec::with_capacity(k);
                for col in &raw_cols {
                    match col.get(r).and_then(|v| *v) {
                        Some(v) if v.is_finite() => vals.push(v),
                        _ => {
                            ok = false;
                            break;
                        }
                    }
                }
                if ok {
                    for (j, v) in vals.into_iter().enumerate() {
                        series[j].push(v);
                    }
                }
            }
            let n = series[0].len();
            let eff_max = max_lag.min((n.saturating_sub(4)) / (k + 1)).max(1);
            if n < eff_max + 5 {
                output.warnings.push(format!(
                    "{}: insufficient series length ({n}).",
                    split.label
                ));
                continue;
            }

            // Select optimal VAR lag L in 1..=eff_max minimizing total BIC
            let mut best_lag = 1usize;
            let mut best_bic = f64::INFINITY;
            for lag in 1..=eff_max {
                let n_obs = n - lag;
                let n_reg = 1 + k * lag;
                let mut bic_sum = 0.0;
                let x_full = build_var_design(&series, lag, None);
                for target_s in &series {
                    let yv = DVector::from_fn(n_obs, |r, _| target_s[lag + r]);
                    let beta =
                        solve_ridge(&x_full, &yv, 1e-8).unwrap_or_else(|| DVector::zeros(n_reg));
                    let res = &yv - &x_full * beta;
                    let rss = res.dot(&res);
                    let nf = n_obs as f64;
                    bic_sum += nf * (rss / nf).max(1e-15).ln() + (n_reg as f64) * nf.ln();
                }
                if bic_sum < best_bic {
                    best_bic = bic_sum;
                    best_lag = lag;
                }
            }

            // Pairwise Granger F-tests (full VAR vs restricted VAR omitting predictor's lags)
            let n_obs = n - best_lag;
            let x_full = build_var_design(&series, best_lag, None);
            let p_full = x_full.ncols();
            let df_resid = (n_obs as i64 - p_full as i64).max(1) as f64;

            let mut link_labels = Vec::new();
            let mut link_rows = Vec::new();
            let mut edges_json = Vec::new();
            let mut outlier_count = 0usize;

            for target in 0..k {
                let yv = DVector::from_fn(n_obs, |r, _| series[target][best_lag + r]);
                let b_full =
                    solve_ridge(&x_full, &yv, 1e-8).unwrap_or_else(|| DVector::zeros(p_full));
                let res_full = &yv - &x_full * b_full;
                let rss_full = res_full.dot(&res_full);
                let resid_sd = (rss_full / df_resid).sqrt().max(1e-12);
                outlier_count += res_full
                    .iter()
                    .filter(|&&e| e.abs() > 3.0 * resid_sd)
                    .count();

                for cause in 0..k {
                    if cause == target {
                        continue;
                    }
                    let x_rest = build_var_design(&series, best_lag, Some(cause));
                    let b_rest = solve_ridge(&x_rest, &yv, 1e-8)
                        .unwrap_or_else(|| DVector::zeros(x_rest.ncols()));
                    let res_rest = &yv - &x_rest * b_rest;
                    let rss_rest = res_rest.dot(&res_rest);
                    let f_stat = if rss_full > 1e-15 {
                        ((rss_rest - rss_full).max(0.0) / (best_lag as f64)) / (rss_full / df_resid)
                    } else {
                        0.0
                    };
                    let p_val = f_upper_p(f_stat, best_lag as f64, df_resid);
                    link_labels.push(format!("{} -> {}", vars[cause], vars[target]));
                    link_rows.push(vec![
                        cell_int(best_lag as i64),
                        cell_num(f_stat, 4),
                        cell_p(p_val),
                        CellValue::Text(if p_val < alpha {
                            "Yes".into()
                        } else {
                            "No".into()
                        }),
                    ]);
                    if p_val < alpha {
                        edges_json.push(json!({
                            "source": vars[cause],
                            "target": vars[target],
                            "f_stat": f_stat,
                            "p_value": p_val,
                        }));
                    }
                }
            }

            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Granger Causality Links (TCM)", split),
                "Causal Link",
                link_labels,
                "Statistics",
                vec![
                    "Lags".into(),
                    "F".into(),
                    "Sig.".into(),
                    "Significant".into(),
                ],
                link_rows,
            )?));

            output.push_item(OutputItem::Notes(vec![
                ("Selected VAR Lag (BIC)".into(), best_lag.to_string()),
                (
                    "Residual Outliers (>3 SD)".into(),
                    outlier_count.to_string(),
                ),
            ]));

            output.push_item(OutputItem::Chart(make_chart(
                ChartType::Custom,
                title_with_split("Overall Causal System", split),
                Some(format!("VAR({best_lag})")),
                json!({"kind": "causal_graph", "nodes": vars, "edges": edges_json}),
            )));
        }

        Ok(output)
    }
}

fn build_var_design(series: &[Vec<f64>], lag: usize, omit_var: Option<usize>) -> DMatrix<f64> {
    let k = series.len();
    let n = series[0].len();
    let n_obs = n - lag;
    let active_vars: Vec<usize> = (0..k).filter(|&v| Some(v) != omit_var).collect();
    let n_cols = 1 + active_vars.len() * lag;
    let mut x = DMatrix::<f64>::zeros(n_obs, n_cols);
    for r in 0..n_obs {
        let t = lag + r;
        x[(r, 0)] = 1.0;
        let mut c = 1usize;
        for &v in &active_vars {
            for l in 1..=lag {
                x[(r, c)] = series[v][t - l];
                c += 1;
            }
        }
    }
    x
}
