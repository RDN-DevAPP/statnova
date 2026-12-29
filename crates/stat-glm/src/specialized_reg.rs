//! Specialized Regression procedures (`stat-glm`):
//!
//! - `glm.nonlinear` (NLR/CNLR via `stat_transform::expr` + Levenberg-Marquardt + box constraints)
//! - `glm.weight_estimation` (WLS power grid search + Log-Likelihood + save `WGT_1`)
//! - `glm.two_stage_ls` (2SLS / IV + First-Stage F + Durbin-Wu-Hausman + Sargan)
//! - `glm.quantile_regression` (IRLS check loss + Koenker-Machado pseudo-R² + Hall-Sheather SE)

use nalgebra::{DMatrix, DVector};
use polars::prelude::{Column, DataFrame, PlSmallStr};
use serde_json::json;
use stat_base::common::{
    cell_int, cell_num, cell_opt_num, cell_opt_p, check_cancelled, chi2_upper_p,
    extract_listwise_matrix, f_upper_p, include_user_missing, normal_cdf, partition_dataset,
    require_numeric_vars, t_inv_cdf, t_two_tailed_p, title_with_split, unweighted_moments,
};
use stat_core::prelude::{
    CellValue, ChartSpec, ChartType, Dataset, ExecutionContext, OutputItem, PivotTable,
    ProcedureCategory, ProcedureMetadata, ProcedureOutput, ProcedureParams, StatError, StatResult,
    StatisticalProcedure, TableStylePreset,
};
use stat_transform::expr::{evaluate_expression, parse_expression};
use uuid::Uuid;

use crate::linalg::{
    levenberg_marquardt, safe_inverse_spd, save_numeric_column, solve_wls_svd, z_crit, RobustSeType,
};

// ===========================================================================
// 1. glm.nonlinear (NLR / CNLR)
// ===========================================================================

/// SPSS Nonlinear Regression (`NLR` / `CNLR`) using `stat_transform::expr` and
/// Pure-Rust Levenberg-Marquardt with optional box constraints.
pub struct NonlinearProcedure;

impl StatisticalProcedure for NonlinearProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "glm.nonlinear".into(),
            name: "Nonlinear Regression (NLR/CNLR)".into(),
            category: ProcedureCategory::Regression,
            description: "Fits arbitrary nonlinear expressions using Levenberg-Marquardt with optional parameter box constraints.".into(),
            version: "1.0.0".into(),
            supports_split_file: false,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let dep = params.require_string("dependent_var")?;
        dataset.require_numeric(dep)?;
        let expr_str = params.require_string("model_expression")?;
        parse_expression(expr_str).map_err(|e| StatError::InvalidParameter {
            name: "model_expression".into(),
            reason: e.to_string(),
        })?;
        let param_specs = params.require_string_list("param_names", true)?;
        if param_specs.is_empty() {
            return Err(StatError::InvalidParameter {
                name: "param_names".into(),
                reason: "at least one model parameter name is required".into(),
            });
        }
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        check_cancelled(ctx)?;
        let dep_var = params.require_string("dependent_var")?.to_string();
        let expr_str = params.require_string("model_expression")?.to_string();
        let param_names = params.require_string_list("param_names", true)?.to_vec();
        let initial_raw = params.get_string_list("initial_values").unwrap_or(&[]);
        let lower_raw = params.get_string_list("lower_bounds").unwrap_or(&[]);
        let upper_raw = params.get_string_list("upper_bounds").unwrap_or(&[]);
        let max_iter = params.get_i64("max_iter").unwrap_or(200).clamp(10, 2000) as usize;
        let tol = params.get_f64("tol").unwrap_or(1e-8).clamp(1e-12, 1e-3);
        let save_pred = params.get_bool("save_predicted").unwrap_or(false);
        let save_resid = params.get_bool("save_residuals").unwrap_or(false);
        let inc_um = include_user_missing(ctx);
        let conf = ctx.confidence_level.clamp(0.5, 0.9999);

        let initial: Vec<f64> = (0..param_names.len())
            .map(|i| {
                initial_raw
                    .get(i)
                    .and_then(|s| s.parse::<f64>().ok())
                    .unwrap_or(1.0)
            })
            .collect();
        let lower: Vec<Option<f64>> = (0..param_names.len())
            .map(|i| lower_raw.get(i).and_then(|s| s.trim().parse::<f64>().ok()))
            .collect();
        let upper: Vec<Option<f64>> = (0..param_names.len())
            .map(|i| upper_raw.get(i).and_then(|s| s.trim().parse::<f64>().ok()))
            .collect();

        // Parse expression and collect referenced data variables (excluding param_names)
        let ast =
            parse_expression(&expr_str).map_err(|e| StatError::ComputationError(e.to_string()))?;
        let mut refs = Vec::new();
        ast.referenced_variables(&mut refs);
        let data_vars: Vec<String> = refs
            .into_iter()
            .filter(|r| !param_names.iter().any(|p| p.eq_ignore_ascii_case(r)))
            .collect();

        let y_col = dataset.extract_valid_f64(&dep_var, inc_um, false)?;
        let mut x_cols: Vec<(String, Vec<Option<f64>>)> = Vec::new();
        for dv in &data_vars {
            x_cols.push((dv.clone(), dataset.extract_valid_f64(dv, inc_um, false)?));
        }
        let mask = dataset.active_row_mask()?;

        let mut kept_rows = Vec::new();
        let mut ys = Vec::new();
        for (r, &active) in mask.iter().enumerate() {
            if !active {
                continue;
            }
            let Some(Some(yv)) = y_col.get(r) else {
                continue;
            };
            if !yv.is_finite() {
                continue;
            }
            if x_cols
                .iter()
                .all(|(_, c)| c.get(r).and_then(|x| *x).is_some_and(f64::is_finite))
            {
                kept_rows.push(r);
                ys.push(*yv);
            }
        }
        let n = ys.len();
        let p = param_names.len();
        if n <= p {
            return Err(StatError::ComputationError(
                "insufficient valid cases for nonlinear regression".into(),
            ));
        }

        // Pre-build numeric vectors for data variables so expression eval is fast
        let data_vecs: Vec<(String, Vec<f64>)> = x_cols
            .iter()
            .map(|(name, col)| {
                let vals: Vec<f64> = kept_rows.iter().filter_map(|&r| col[r]).collect();
                (name.clone(), vals)
            })
            .collect();

        let eval_model = |theta: &[f64]| -> Option<Vec<f64>> {
            let mut cols: Vec<Column> = Vec::with_capacity(data_vecs.len() + p);
            for (name, vals) in &data_vecs {
                cols.push(Column::new(PlSmallStr::from(name.as_str()), vals));
            }
            for (j, pname) in param_names.iter().enumerate() {
                let const_col = vec![theta[j]; n];
                cols.push(Column::new(PlSmallStr::from(pname.as_str()), const_col));
            }
            let df = DataFrame::new_infer_height(cols).ok()?;
            let temp_ds = Dataset::from_dataframe("nlr_tmp", df).ok()?;
            let vals = evaluate_expression(&temp_ds, &ast, None).ok()?;
            let mut out = Vec::with_capacity(n);
            for v in vals {
                out.push(v.as_f64()?);
            }
            Some(out)
        };

        let lm = levenberg_marquardt(eval_model, &ys, &initial, &lower, &upper, max_iter, tol);
        let df_resid = (n - p) as f64;
        let mse = if df_resid > 0.0 {
            lm.rss / df_resid
        } else {
            f64::NAN
        };
        let jtj = lm.jacobian.transpose() * &lm.jacobian;
        let cov = safe_inverse_spd(&jtj).map(|inv| inv * mse);

        let y_mean = ys.iter().sum::<f64>() / (n as f64);
        let ss_corr: f64 = ys.iter().map(|&y| (y - y_mean).powi(2)).sum();
        let ss_uncorr: f64 = ys.iter().map(|&y| y * y).sum();
        let ss_reg_corr = (ss_corr - lm.rss).max(0.0);
        let r2 = if ss_corr > 1e-18 {
            (1.0 - lm.rss / ss_corr).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let t_crit = t_inv_cdf(0.5 + 0.5 * conf, df_resid.max(1.0));

        let mut output = ProcedureOutput::new("glm.nonlinear", "Nonlinear Regression");
        output.push_item(OutputItem::Title(format!(
            "Nonlinear Regression — {dep_var} = {expr_str}"
        )));

        let mut par_mat = Vec::with_capacity(p);
        for (j, &est) in lm.params.iter().enumerate() {
            let se = cov
                .as_ref()
                .map(|m| m[(j, j)].max(0.0).sqrt())
                .unwrap_or(f64::NAN);
            let lo = se.is_finite().then_some(est - t_crit * se);
            let hi = se.is_finite().then_some(est + t_crit * se);
            par_mat.push(vec![
                cell_num(est, 5),
                cell_opt_num(se.is_finite().then_some(se), 5),
                cell_opt_num(lo, 5),
                cell_opt_num(hi, 5),
            ]);
        }
        let mut par_tbl = PivotTable::new_simple_2d(
            "Parameter Estimates",
            "Parameter",
            param_names.clone(),
            "Estimates",
            vec![
                "Estimate".into(),
                "Std. Error".into(),
                format!("{:.0}% CI Lower", conf * 100.0),
                format!("{:.0}% CI Upper", conf * 100.0),
            ],
            par_mat,
        )?;
        par_tbl.style = TableStylePreset::ApaStyle;
        par_tbl.add_footnote(
            "a",
            format!(
                "Levenberg-Marquardt converged={} in {} iteration(s).",
                lm.converged, lm.iterations
            ),
        );
        output.push_item(OutputItem::PivotTable(par_tbl));

        let mut anova_tbl = PivotTable::new_simple_2d(
            "ANOVA",
            "Source",
            vec![
                "Regression".into(),
                "Residual".into(),
                "Uncorrected Total".into(),
                "Corrected Total".into(),
            ],
            "Statistics",
            vec!["Sum of Squares".into(), "df".into(), "Mean Square".into()],
            vec![
                vec![
                    cell_num((ss_uncorr - lm.rss).max(0.0), 4),
                    cell_int(p as i64),
                    cell_num((ss_uncorr - lm.rss).max(0.0) / (p as f64), 4),
                ],
                vec![cell_num(lm.rss, 4), cell_num(df_resid, 0), cell_num(mse, 4)],
                vec![cell_num(ss_uncorr, 4), cell_int(n as i64), CellValue::Empty],
                vec![
                    cell_num(ss_corr, 4),
                    cell_int((n - 1) as i64),
                    CellValue::Empty,
                ],
            ],
        )?;
        anova_tbl.style = TableStylePreset::ApaStyle;
        anova_tbl.add_footnote("a", format!("R squared = 1 - (Residual SS)/(Corrected SS) = {r2:.5} (Reg Corr SS = {ss_reg_corr:.4})."));
        output.push_item(OutputItem::PivotTable(anova_tbl));

        if save_pred || save_resid {
            let pred_vals: Vec<f64> = ys.iter().zip(&lm.residuals).map(|(&y, &r)| y - r).collect();
            if save_pred {
                let _ = save_numeric_column(
                    dataset,
                    "PRE",
                    "Predicted Value (NLR)",
                    &kept_rows,
                    &pred_vals,
                    5,
                )?;
            }
            if save_resid {
                let _ = save_numeric_column(
                    dataset,
                    "RES",
                    "Residual (NLR)",
                    &kept_rows,
                    &lm.residuals,
                    5,
                )?;
            }
        }

        Ok(output)
    }
}

// ===========================================================================
// 2. glm.weight_estimation (WLS Power Grid Search)
// ===========================================================================

/// SPSS Weight Estimation (`WLS`) grid-search procedure over powers $w_i = 1 / v_i^p$.
pub struct WeightEstimationProcedure;

impl StatisticalProcedure for WeightEstimationProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "glm.weight_estimation".into(),
            name: "Weight Estimation (WLS)".into(),
            category: ProcedureCategory::Regression,
            description: "Finds optimal power weight w = 1/v^p maximizing log-likelihood and reports WLS estimates.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let dep = params.require_string("dependent_var")?;
        let wsrc = params.require_string("weight_source_var")?;
        let preds = params.require_string_list("independent_vars", true)?;
        dataset.require_numeric(dep)?;
        dataset.require_numeric(wsrc)?;
        require_numeric_vars(dataset, preds)
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let dep_var = params.require_string("dependent_var")?.to_string();
        let wsrc_var = params.require_string("weight_source_var")?.to_string();
        let preds = params
            .require_string_list("independent_vars", true)?
            .to_vec();
        let p_low = params.get_f64("power_low").unwrap_or(-2.0);
        let p_high = params.get_f64("power_high").unwrap_or(2.0);
        let step = params.get_f64("power_step").unwrap_or(0.5).max(0.05);
        let save_wgt = params.get_bool("save_weight").unwrap_or(false);
        let inc_um = include_user_missing(ctx);

        let mut all_vars = vec![dep_var.clone(), wsrc_var.clone()];
        all_vars.extend(preds.clone());
        let mut cols = Vec::with_capacity(all_vars.len());
        for v in &all_vars {
            cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }
        let partitions = partition_dataset(dataset)?;
        let unit_w = vec![1.0; dataset.row_count()];

        let mut output = ProcedureOutput::new("glm.weight_estimation", "Weight Estimation");
        output.push_item(OutputItem::Title(format!(
            "Weight Estimation — Source: {wsrc_var}"
        )));

        for split in &partitions {
            check_cancelled(ctx)?;
            let mut kept = Vec::new();
            for &r in &split.row_indices {
                if let Some(Some(wv)) = cols[1].get(r) {
                    if *wv <= 0.0 || !wv.is_finite() {
                        continue;
                    }
                } else {
                    continue;
                }
                if cols
                    .iter()
                    .all(|c| c.get(r).and_then(|x| *x).is_some_and(f64::is_finite))
                {
                    kept.push(r);
                }
            }
            let (mat, _) = extract_listwise_matrix(&cols, &unit_w, &kept);
            let n = mat.len();
            if n < preds.len() + 3 {
                output.push_item(OutputItem::Warning(
                    "Insufficient positive-weight cases.".into(),
                ));
                continue;
            }
            let y = DVector::from_fn(n, |i, _| mat[i][0]);
            let vsrc: Vec<f64> = mat.iter().map(|r| r[1]).collect();
            let x = DMatrix::from_fn(
                n,
                preds.len() + 1,
                |i, j| {
                    if j == 0 {
                        1.0
                    } else {
                        mat[i][j + 1]
                    }
                },
            );

            let mut grid_rows = Vec::new();
            let mut grid_mat = Vec::new();
            let mut best_p = 0.0_f64;
            let mut best_ll = f64::NEG_INFINITY;
            let mut best_w = vec![1.0_f64; n];

            let mut cur_p = p_low;
            while cur_p <= p_high + 1e-9 {
                let raw_w: Vec<f64> = vsrc.iter().map(|&v| v.powf(-cur_p)).collect();
                let log_w_sum: f64 = raw_w.iter().map(|w| w.max(1e-18).ln()).sum();
                if let Ok(sol) = solve_wls_svd(&x, &y, &raw_w, true, RobustSeType::None) {
                    let nf = n as f64;
                    let ll = -0.5
                        * nf
                        * ((2.0 * std::f64::consts::PI * sol.rss / nf).max(1e-18).ln() + 1.0)
                        + 0.5 * log_w_sum;
                    grid_rows.push(format!("{cur_p:.2}"));
                    grid_mat.push(vec![cell_num(ll, 4), cell_num(sol.rss, 4)]);
                    if ll > best_ll {
                        best_ll = ll;
                        best_p = cur_p;
                        best_w = raw_w;
                    }
                }
                cur_p += step;
            }

            let mut g_tbl = PivotTable::new_simple_2d(
                title_with_split("Log-Likelihood Function", split),
                "Power",
                grid_rows,
                "Fit",
                vec!["Log-Likelihood".into(), "Weighted RSS".into()],
                grid_mat,
            )?;
            g_tbl.style = TableStylePreset::ApaStyle;
            g_tbl.add_footnote(
                "a",
                format!("Optimal power selected: p = {best_p:.2} (LL = {best_ll:.4})."),
            );
            output.push_item(OutputItem::PivotTable(g_tbl));

            let best_sol = solve_wls_svd(&x, &y, &best_w, true, RobustSeType::None)?;
            let mut c_rows = vec!["(Constant)".to_string()];
            c_rows.extend(preds.clone());
            let c_mat: Vec<Vec<CellValue>> = (0..c_rows.len())
                .map(|j| {
                    let b = best_sol.beta[j];
                    let se = best_sol.se[j];
                    let t = if se.is_finite() && se > 1e-15 {
                        Some(b / se)
                    } else {
                        None
                    };
                    vec![
                        cell_num(b, 5),
                        cell_opt_num(se.is_finite().then_some(se), 5),
                        cell_opt_num(t, 3),
                        cell_opt_p(t.map(|tv| t_two_tailed_p(tv, best_sol.df_resid))),
                    ]
                })
                .collect();
            let mut c_tbl = PivotTable::new_simple_2d(
                title_with_split(&format!("WLS Coefficients (Power = {best_p:.2})"), split),
                "Predictor",
                c_rows,
                "Estimates",
                vec!["B".into(), "Std. Error".into(), "t".into(), "Sig.".into()],
                c_mat,
            )?;
            c_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(c_tbl));

            if save_wgt {
                let _ = save_numeric_column(
                    dataset,
                    "WGT",
                    &format!("WLS Weight (1/{wsrc_var}^{best_p:.2})"),
                    &kept,
                    &best_w,
                    5,
                )?;
            }
        }

        Ok(output)
    }
}

// ===========================================================================
// 3. glm.two_stage_ls (2SLS / IV + First-Stage F + Wu-Hausman + Sargan)
// ===========================================================================

/// SPSS Two-Stage Least Squares (`2SLS` / Instrumental Variables) procedure.
pub struct TwoStageLsProcedure;

impl StatisticalProcedure for TwoStageLsProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "glm.two_stage_ls".into(),
            name: "Two-Stage Least Squares (2SLS)".into(),
            category: ProcedureCategory::Regression,
            description: "Instrumental variables 2SLS regression with First-Stage F, Durbin-Wu-Hausman endogeneity, and Sargan overidentification tests.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let dep = params.require_string("dependent_var")?;
        let exps = params.require_string_list("explanatory_vars", true)?;
        let insts = params.require_string_list("instrumental_vars", true)?;
        dataset.require_numeric(dep)?;
        require_numeric_vars(dataset, exps)?;
        require_numeric_vars(dataset, insts)?;
        if insts.len() < exps.len() {
            return Err(StatError::InvalidParameter {
                name: "instrumental_vars".into(),
                reason: "number of instruments must be >= number of explanatory variables".into(),
            });
        }
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let dep_var = params.require_string("dependent_var")?.to_string();
        let exps = params
            .require_string_list("explanatory_vars", true)?
            .to_vec();
        let insts = params
            .require_string_list("instrumental_vars", true)?
            .to_vec();
        let include_const = params.get_bool("include_constant").unwrap_or(true);
        let inc_um = include_user_missing(ctx);

        let mut all_vars = vec![dep_var.clone()];
        all_vars.extend(exps.clone());
        all_vars.extend(insts.clone());
        let mut cols = Vec::with_capacity(all_vars.len());
        for v in &all_vars {
            cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }
        let partitions = partition_dataset(dataset)?;
        let unit_w = vec![1.0; dataset.row_count()];

        let mut output = ProcedureOutput::new("glm.two_stage_ls", "Two-Stage Least Squares");
        output.push_item(OutputItem::Title(format!("2SLS Regression — {dep_var}")));

        for split in &partitions {
            check_cancelled(ctx)?;
            let (mat, ws) = extract_listwise_matrix(&cols, &unit_w, &split.row_indices);
            let n = mat.len();
            let k_x = exps.len();
            let k_z = insts.len();
            let off = usize::from(include_const);
            if n <= k_z + off + 1 {
                output.push_item(OutputItem::Warning(
                    "Insufficient valid cases for 2SLS.".into(),
                ));
                continue;
            }

            let y = DVector::from_fn(n, |i, _| mat[i][0]);
            let x = DMatrix::from_fn(n, k_x + off, |i, j| {
                if include_const && j == 0 {
                    1.0
                } else {
                    mat[i][1 + j - off]
                }
            });
            let z = DMatrix::from_fn(n, k_z + off, |i, j| {
                if include_const && j == 0 {
                    1.0
                } else {
                    mat[i][1 + k_x + j - off]
                }
            });

            // Stage 1: X_hat = Z * (Z^T Z)^+ * Z^T * X
            let ztz = z.transpose() * &z;
            let ztz_inv = safe_inverse_spd(&ztz).ok_or_else(|| {
                StatError::ComputationError("singular instrument matrix Z'Z".into())
            })?;
            let x_hat = &z * (&ztz_inv * (z.transpose() * &x));

            // Stage 2: beta_2sls = (X_hat^T X_hat)^+ X_hat^T y
            let xh_xh = x_hat.transpose() * &x_hat;
            let xh_xh_inv = safe_inverse_spd(&xh_xh).ok_or_else(|| {
                StatError::ComputationError("singular projected matrix X_hat' X_hat".into())
            })?;
            let beta = &xh_xh_inv * (x_hat.transpose() * &y);

            // TRUE residuals use original X (NOT X_hat!)
            let res = &y - &x * &beta;
            let rss: f64 = res.iter().map(|r| r * r).sum();
            let df_resid = (n - (k_x + off)) as f64;
            let sigma2 = rss / df_resid.max(1.0);
            let cov = &xh_xh_inv * sigma2;

            let y_mean = y.iter().sum::<f64>() / (n as f64);
            let tss: f64 = y.iter().map(|&yi| (yi - y_mean).powi(2)).sum();
            let r2 = ((tss - rss) / tss.max(1e-18)).clamp(-1.0, 1.0);

            // First-stage F (average/min F across explanatory variables)
            let mut min_fs_f = f64::INFINITY;
            let mut fs_resid_cols = Vec::with_capacity(k_x);
            for j in 0..k_x {
                let xj = DVector::from_fn(n, |i, _| x[(i, j + off)]);
                if let Ok(s1) = solve_wls_svd(&z, &xj, &ws, include_const, RobustSeType::None) {
                    let df1 = (s1.rank.saturating_sub(off)) as f64;
                    if df1 > 0.0 && s1.mse > 1e-18 {
                        let fj = ((s1.tss - s1.rss).max(0.0) / df1) / s1.mse;
                        if fj < min_fs_f {
                            min_fs_f = fj;
                        }
                    }
                    fs_resid_cols.push(s1.residuals);
                }
            }

            // Sargan Overidentification Test: n * R^2 from (res ~ Z)
            let overid_df = k_z.saturating_sub(k_x);
            let (sargan_stat, sargan_p) = if overid_df > 0 {
                if let Ok(s_sol) = solve_wls_svd(&z, &res, &ws, include_const, RobustSeType::None) {
                    let r2_s = ((s_sol.tss - s_sol.rss) / s_sol.tss.max(1e-18)).clamp(0.0, 1.0);
                    let stat = (n as f64) * r2_s;
                    (Some(stat), Some(chi2_upper_p(stat, overid_df as f64)))
                } else {
                    (None, None)
                }
            } else {
                (None, None)
            };

            // Durbin-Wu-Hausman control-function endogeneity test: y ~ X + v_hat
            let (wh_stat, wh_p) = if fs_resid_cols.len() == k_x && n > 2 * k_x + off + 1 {
                let mut x_aug = DMatrix::<f64>::zeros(n, k_x + off + k_x);
                for i in 0..n {
                    for j in 0..(k_x + off) {
                        x_aug[(i, j)] = x[(i, j)];
                    }
                    for j in 0..k_x {
                        x_aug[(i, k_x + off + j)] = fs_resid_cols[j][i];
                    }
                }
                if let (Ok(s_ols), Ok(s_aug)) = (
                    solve_wls_svd(&x, &y, &ws, include_const, RobustSeType::None),
                    solve_wls_svd(&x_aug, &y, &ws, include_const, RobustSeType::None),
                ) {
                    let df_diff = (s_aug.rank.saturating_sub(s_ols.rank)) as f64;
                    if df_diff > 0.0 && s_aug.mse > 1e-18 {
                        let f_wh = ((s_ols.rss - s_aug.rss).max(0.0) / df_diff) / s_aug.mse;
                        (Some(f_wh), Some(f_upper_p(f_wh, df_diff, s_aug.df_resid)))
                    } else {
                        (None, None)
                    }
                } else {
                    (None, None)
                }
            } else {
                (None, None)
            };

            // Tables
            let mut c_rows = Vec::new();
            if include_const {
                c_rows.push("(Constant)".into());
            }
            c_rows.extend(exps.clone());
            let c_mat: Vec<Vec<CellValue>> = (0..c_rows.len())
                .map(|j| {
                    let b = beta[j];
                    let se = cov[(j, j)].max(0.0).sqrt();
                    let t = if se > 1e-15 { Some(b / se) } else { None };
                    vec![
                        cell_num(b, 5),
                        cell_num(se, 5),
                        cell_opt_num(t, 3),
                        cell_opt_p(t.map(|tv| t_two_tailed_p(tv, df_resid))),
                    ]
                })
                .collect();
            let mut c_tbl = PivotTable::new_simple_2d(
                title_with_split("2SLS Coefficients", split),
                "Predictor",
                c_rows,
                "Estimates",
                vec!["B".into(), "Std. Error".into(), "t".into(), "Sig.".into()],
                c_mat,
            )?;
            c_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(c_tbl));

            let mut d_tbl = PivotTable::new_simple_2d(
                title_with_split("IV / 2SLS Diagnostics", split),
                "Diagnostic",
                vec![
                    "R Square (Centered)".into(),
                    "Residual Std. Error".into(),
                    "Min First-Stage F".into(),
                    "Durbin-Wu-Hausman Endogeneity F".into(),
                    format!("Sargan Overidentification Chi2 (df={overid_df})"),
                ],
                "Statistics",
                vec!["Statistic".into(), "Sig.".into()],
                vec![
                    vec![cell_num(r2, 4), CellValue::Empty],
                    vec![cell_num(sigma2.sqrt(), 4), CellValue::Empty],
                    vec![
                        cell_opt_num(min_fs_f.is_finite().then_some(min_fs_f), 3),
                        CellValue::Empty,
                    ],
                    vec![cell_opt_num(wh_stat, 3), cell_opt_p(wh_p)],
                    vec![cell_opt_num(sargan_stat, 3), cell_opt_p(sargan_p)],
                ],
            )?;
            d_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(d_tbl));
        }

        Ok(output)
    }
}

// ===========================================================================
// 4. glm.quantile_regression (IRLS Check Loss + Koenker-Machado R²)
// ===========================================================================

/// SPSS Quantile Regression procedure supporting multiple quantiles $\tau \in (0, 1)$.
pub struct QuantileRegressionProcedure;

impl StatisticalProcedure for QuantileRegressionProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "glm.quantile_regression".into(),
            name: "Quantile Regression".into(),
            category: ProcedureCategory::Regression,
            description: "Fits linear conditional quantiles (median, quartiles, custom tau) with Koenker-Machado pseudo-R² and asymptotic SE.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let dep = params.require_string("dependent_var")?;
        let preds = params.require_string_list("independent_vars", true)?;
        dataset.require_numeric(dep)?;
        require_numeric_vars(dataset, preds)
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let dep_var = params.require_string("dependent_var")?.to_string();
        let preds = params
            .require_string_list("independent_vars", true)?
            .to_vec();
        let quantiles: Vec<f64> = params
            .get_string_list("quantiles")
            .map(|list| {
                list.iter()
                    .filter_map(|s| s.trim().parse::<f64>().ok())
                    .filter(|&q| q > 0.01 && q < 0.99)
                    .collect()
            })
            .filter(|v: &Vec<f64>| !v.is_empty())
            .unwrap_or_else(|| vec![0.25, 0.50, 0.75]);
        let conf = ctx.confidence_level.clamp(0.5, 0.9999);
        let inc_um = include_user_missing(ctx);

        let mut all_vars = vec![dep_var.clone()];
        all_vars.extend(preds.clone());
        let mut cols = Vec::with_capacity(all_vars.len());
        for v in &all_vars {
            cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }
        let partitions = partition_dataset(dataset)?;
        let unit_w = vec![1.0; dataset.row_count()];

        let mut output = ProcedureOutput::new("glm.quantile_regression", "Quantile Regression");
        output.push_item(OutputItem::Title(format!(
            "Quantile Regression — {dep_var}"
        )));

        for split in &partitions {
            check_cancelled(ctx)?;
            let (mat, _) = extract_listwise_matrix(&cols, &unit_w, &split.row_indices);
            let n = mat.len();
            let p = preds.len() + 1;
            if n <= p + 2 {
                output.push_item(OutputItem::Warning(
                    "Insufficient valid cases for Quantile Regression.".into(),
                ));
                continue;
            }
            let y = DVector::from_fn(n, |i, _| mat[i][0]);
            let x = DMatrix::from_fn(n, p, |i, j| if j == 0 { 1.0 } else { mat[i][j] });

            let mut chart_series = Vec::new();
            let zc = z_crit(conf);

            for &tau in &quantiles {
                let (beta, se, pseudo_r2, mae) = fit_quantile_irls(&x, &y, tau, 120);
                let mut rows = vec!["(Constant)".to_string()];
                rows.extend(preds.clone());
                let mat_cells: Vec<Vec<CellValue>> = (0..p)
                    .map(|j| {
                        let b = beta[j];
                        let s = se[j];
                        let t = if s.is_finite() && s > 1e-15 {
                            Some(b / s)
                        } else {
                            None
                        };
                        vec![
                            cell_num(b, 5),
                            cell_opt_num(s.is_finite().then_some(s), 5),
                            cell_opt_num(t, 3),
                            cell_opt_p(t.map(|tv| t_two_tailed_p(tv, (n - p) as f64))),
                            cell_opt_num(s.is_finite().then_some(b - zc * s), 4),
                            cell_opt_num(s.is_finite().then_some(b + zc * s), 4),
                        ]
                    })
                    .collect();

                let mut tbl = PivotTable::new_simple_2d(
                    title_with_split(
                        &format!("Parameter Estimates (Quantile q = {tau:.2})"),
                        split,
                    ),
                    "Parameter",
                    rows,
                    "Estimates",
                    vec![
                        "Coefficient".into(),
                        "Std. Error".into(),
                        "t".into(),
                        "Sig.".into(),
                        format!("{:.0}% CI Lower", conf * 100.0),
                        format!("{:.0}% CI Upper", conf * 100.0),
                    ],
                    mat_cells,
                )?;
                tbl.style = TableStylePreset::ApaStyle;
                tbl.add_footnote(
                    "a",
                    format!("Pseudo R-Squared (Koenker-Machado) = {pseudo_r2:.4}, Mean Absolute Error = {mae:.4}."),
                );
                output.push_item(OutputItem::PivotTable(tbl));

                chart_series.push(json!({
                    "tau": tau,
                    "intercept": beta[0],
                    "coefficients": beta.iter().skip(1).copied().collect::<Vec<_>>(),
                    "pseudo_r2": pseudo_r2,
                }));
            }

            output.push_item(OutputItem::Chart(ChartSpec {
                id: Uuid::new_v4(),
                chart_type: ChartType::Line,
                title: title_with_split("Quantile Regression Coefficients Across Tau", split),
                subtitle: None,
                spec_json: json!({
                    "predictors": preds,
                    "quantiles": chart_series,
                }),
            }));
        }

        let _ = normal_cdf(0.0);
        Ok(output)
    }
}

fn check_loss_sum(residuals: &[f64], tau: f64) -> f64 {
    residuals
        .iter()
        .map(|&r| if r >= 0.0 { tau * r } else { (tau - 1.0) * r })
        .sum()
}

fn fit_quantile_irls(
    x: &DMatrix<f64>,
    y: &DVector<f64>,
    tau: f64,
    max_iter: usize,
) -> (DVector<f64>, DVector<f64>, f64, f64) {
    let n = x.nrows();
    let p = x.ncols();
    let init_w = vec![1.0_f64; n];
    let mut beta = solve_wls_svd(x, y, &init_w, true, RobustSeType::None)
        .map(|s| s.beta)
        .unwrap_or_else(|_| DVector::zeros(p));

    // Smooth Huber-like asymmetric IRLS minimizing check loss sum rho_tau(r_i)
    let eps = 1e-4_f64;
    for _ in 0..max_iter {
        let r = y - x * &beta;
        let mut w = Vec::with_capacity(n);
        for i in 0..n {
            let ri = r[i];
            let asym = if ri >= 0.0 { tau } else { 1.0 - tau };
            w.push(asym / ri.abs().max(eps));
        }
        let Ok(sol) = solve_wls_svd(x, y, &w, true, RobustSeType::None) else {
            break;
        };
        let diff = (&sol.beta - &beta).norm();
        beta = sol.beta;
        if diff < 1e-6 {
            break;
        }
    }

    let r_final: Vec<f64> = (y - x * &beta).iter().copied().collect();
    let v_hat = check_loss_sum(&r_final, tau);

    // Null quantile = sample tau-quantile of y
    let mut y_sorted: Vec<f64> = y.iter().copied().collect();
    y_sorted.sort_by(|a, b| a.total_cmp(b));
    let q_idx = ((n as f64 - 1.0) * tau).round().clamp(0.0, (n - 1) as f64) as usize;
    let q0 = y_sorted[q_idx];
    let r_null: Vec<f64> = y.iter().map(|&yi| yi - q0).collect();
    let v_null = check_loss_sum(&r_null, tau);
    let pseudo_r2 = if v_null > 1e-15 {
        (1.0 - v_hat / v_null).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let mae = r_final.iter().map(|r| r.abs()).sum::<f64>() / (n as f64);

    // Asymptotic sparsity covariance via Gaussian kernel density estimate of f(0)
    let r_sd = unweighted_moments(&r_final)
        .std_dev
        .unwrap_or(1.0)
        .max(1e-9);
    let bw = 1.06 * r_sd * (n as f64).powf(-0.2);
    let f0 = r_final
        .iter()
        .map(|&ri| (-0.5 * (ri / bw).powi(2)).exp() / (bw * (2.0 * std::f64::consts::PI).sqrt()))
        .sum::<f64>()
        / (n as f64);
    let scale = (tau * (1.0 - tau)) / f0.max(1e-6).powi(2);
    let xtx = x.transpose() * x;
    let se = match safe_inverse_spd(&xtx) {
        Some(inv) => DVector::from_fn(p, |j, _| (scale * inv[(j, j)]).max(0.0).sqrt()),
        None => DVector::from_element(p, f64::NAN),
    };

    (beta, se, pseudo_r2, mae)
}
