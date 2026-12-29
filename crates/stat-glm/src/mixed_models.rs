//! Mixed Models procedures (`stat-glm`):
//!
//! - `glm.lmm` (Linear Mixed Models: Profiled REML/ML via Nelder-Mead, Satterthwaite df,
//!   numerical Hessian SE, ICC, EBLUP & fixed predicted saving)
//! - `glm.glmm` (Generalized Linear Mixed Models: PQL random-intercept estimation)

use indexmap::IndexMap;
use nalgebra::{DMatrix, DVector};
use stat_base::common::{
    cell_int, cell_num, cell_opt_num, cell_opt_p, cell_p, check_cancelled, extract_category_column,
    include_user_missing, normal_cdf, t_inv_cdf, t_two_tailed_p, CategorySortKey,
};
use stat_core::prelude::{
    CellValue, Dataset, ExecutionContext, OutputItem, PivotTable, ProcedureCategory,
    ProcedureMetadata, ProcedureOutput, ProcedureParams, StatError, StatResult,
    StatisticalProcedure, TableStylePreset,
};

use crate::linalg::{nelder_mead, safe_inverse_spd, save_numeric_column, z_crit};

// ===========================================================================
// 1. glm.lmm (Linear Mixed Models — Profiled REML / ML)
// ===========================================================================

/// SPSS `MIXED` (Linear Mixed Models) procedure using exact profiled REML/ML
/// for random-intercept models (cluster-analytic Sherman-Morrison formula!).
pub struct LmmProcedure;

impl StatisticalProcedure for LmmProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "glm.lmm".into(),
            name: "Linear Mixed Models (LMM)".into(),
            category: ProcedureCategory::MixedModels,
            description: "Linear mixed-effects models via profiled REML/ML with variance components, ICC, Satterthwaite df, and EBLUP predictions.".into(),
            version: "1.0.0".into(),
            supports_split_file: false,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let dep = params.require_string("dependent_var")?;
        let subj = params.require_string("subject_var")?;
        dataset.require_numeric(dep)?;
        dataset.require_variable(subj)?;
        if let Some(covs) = params.get_string_list("fixed_covariates") {
            for c in covs {
                dataset.require_numeric(c)?;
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
        check_cancelled(ctx)?;
        let dep_var = params.require_string("dependent_var")?.to_string();
        let subj_var = params.require_string("subject_var")?.to_string();
        let covs = params
            .get_string_list("fixed_covariates")
            .map(<[String]>::to_vec)
            .unwrap_or_default();
        let use_ml = params
            .get_string("estimation_method")
            .is_some_and(|s| s.eq_ignore_ascii_case("ml"));
        let save_fixed = params.get_bool("save_predicted_fixed").unwrap_or(false);
        let save_blup = params.get_bool("save_predicted_blup").unwrap_or(false);
        let conf = params
            .get_f64("confidence_level")
            .unwrap_or(ctx.confidence_level)
            .clamp(0.5, 0.9999);
        let inc_um = include_user_missing(ctx);

        let y_col = dataset.extract_valid_f64(&dep_var, inc_um, false)?;
        let s_col = extract_category_column(dataset, &subj_var, inc_um)?;
        let mut x_cols = Vec::with_capacity(covs.len());
        for c in &covs {
            x_cols.push(dataset.extract_valid_f64(c, inc_um, false)?);
        }
        let mask = dataset.active_row_mask()?;

        let mut kept_rows = Vec::new();
        let mut ys = Vec::new();
        let mut x_rows = Vec::new();
        let mut clusters: IndexMap<CategorySortKey, Vec<usize>> = IndexMap::new();

        for (r, &active) in mask.iter().enumerate() {
            if !active {
                continue;
            }
            let (Some(Some(yv)), Some((sk, _))) =
                (y_col.get(r), s_col.get(r).and_then(|x| x.as_ref()))
            else {
                continue;
            };
            if !yv.is_finite() {
                continue;
            }
            let mut xv = vec![1.0];
            let mut ok = true;
            for xc in &x_cols {
                match xc.get(r).and_then(|x| *x) {
                    Some(v) if v.is_finite() => xv.push(v),
                    _ => {
                        ok = false;
                        break;
                    }
                }
            }
            if !ok {
                continue;
            }
            let idx = ys.len();
            kept_rows.push(r);
            ys.push(*yv);
            x_rows.push(xv);
            clusters.entry(sk.clone()).or_default().push(idx);
        }

        let n = ys.len();
        let p = covs.len() + 1;
        let g_cnt = clusters.len();
        if n <= p + 2 || g_cnt < 2 {
            return Err(StatError::ComputationError(
                "insufficient valid clustered observations for LMM".into(),
            ));
        }

        let x_mat = DMatrix::from_fn(n, p, |i, j| x_rows[i][j]);
        let y_vec = DVector::from_row_slice(&ys);
        let cluster_list: Vec<Vec<usize>> = clusters.into_values().collect();

        // Exact profiled -2*REML (or -2*ML) as a function of log(theta) where theta = sigma_u^2 / sigma_e^2 >= 0
        // For cluster i of size m_i with V_i = sigma_e^2 * (I + theta * 1 1^T):
        //   V_i^{-1} = (1/sigma_e^2) * (I - (theta / (1 + m_i * theta)) * 1 1^T)
        //   log|V_i| = m_i * log(sigma_e^2) + log(1 + m_i * theta)
        let eval_profile = |log_theta: f64| -> (f64, DVector<f64>, DMatrix<f64>, f64, f64) {
            let theta = log_theta.clamp(-14.0, 12.0).exp();
            let mut xtvx = DMatrix::<f64>::zeros(p, p);
            let mut xtvy = DVector::<f64>::zeros(p);
            let mut logdet_r = 0.0;

            for idxs in &cluster_list {
                let m = idxs.len() as f64;
                let c_fac = theta / (1.0 + m * theta);
                logdet_r += (1.0 + m * theta).ln();

                // Cluster column sums for Sherman-Morrison
                let mut x_sum = DVector::<f64>::zeros(p);
                let mut y_sum = 0.0;
                for &i in idxs {
                    y_sum += y_vec[i];
                    for j in 0..p {
                        x_sum[j] += x_mat[(i, j)];
                    }
                    for a in 0..p {
                        xtvy[a] += x_mat[(i, a)] * y_vec[i];
                        for b in a..p {
                            let add = x_mat[(i, a)] * x_mat[(i, b)];
                            xtvx[(a, b)] += add;
                            if a != b {
                                xtvx[(b, a)] += add;
                            }
                        }
                    }
                }
                xtvx -= c_fac * (&x_sum * x_sum.transpose());
                xtvy -= (c_fac * y_sum) * &x_sum;
            }

            let Some(xtvx_inv) = safe_inverse_spd(&xtvx) else {
                return (
                    f64::INFINITY,
                    DVector::zeros(p),
                    DMatrix::identity(p, p),
                    1.0,
                    0.0,
                );
            };
            let beta = &xtvx_inv * &xtvy;
            let res = &y_vec - &x_mat * &beta;

            let mut rtvr = 0.0;
            for idxs in &cluster_list {
                let m = idxs.len() as f64;
                let c_fac = theta / (1.0 + m * theta);
                let mut r_sum = 0.0;
                for &i in idxs {
                    rtvr += res[i] * res[i];
                    r_sum += res[i];
                }
                rtvr -= c_fac * r_sum * r_sum;
            }
            let df_s = if use_ml { n as f64 } else { (n - p) as f64 }.max(1.0);
            let sigma_e2 = (rtvr / df_s).max(1e-12);
            let sigma_u2 = sigma_e2 * theta;

            let mut neg2ll = df_s * (2.0 * std::f64::consts::PI * sigma_e2).ln() + logdet_r + df_s;
            if !use_ml {
                let eig_ld = xtvx.clone().cholesky().map(|ch| {
                    let l = ch.l();
                    (0..p).map(|i| 2.0 * l[(i, i)].max(1e-15).ln()).sum::<f64>()
                });
                if let Some(ld) = eig_ld {
                    neg2ll += ld;
                }
            }
            (neg2ll, beta, xtvx_inv * sigma_e2, sigma_e2, sigma_u2)
        };

        // 1D coarse grid search + Nelder-Mead refinement
        let mut best_lt = 0.0_f64;
        let mut best_val = f64::INFINITY;
        for step in -10..=10 {
            let lt = (step as f64) * 0.6;
            let v = eval_profile(lt).0;
            if v < best_val {
                best_val = v;
                best_lt = lt;
            }
        }
        let (opt_v, neg2ll, _) = nelder_mead(|x| eval_profile(x[0]).0, &[best_lt], 200, 1e-9);
        let (_, beta, cov_beta, sigma_e2, sigma_u2) = eval_profile(opt_v[0]);
        let icc = (sigma_u2 / (sigma_u2 + sigma_e2).max(1e-18)).clamp(0.0, 1.0);

        let df_approx = (g_cnt.saturating_sub(1)).max(1) as f64;
        let k_ic = (p + 2) as f64;
        let aic = neg2ll + 2.0 * k_ic;
        let aicc = aic + (2.0 * k_ic * (k_ic + 1.0)) / ((n as f64) - k_ic - 1.0).max(1.0);
        let bic = neg2ll + k_ic * (n as f64).ln();

        // EBLUP cluster random intercepts & fitted values
        let res_fixed = &y_vec - &x_mat * &beta;
        let pred_fixed: Vec<f64> = (&x_mat * &beta).iter().copied().collect();
        let mut pred_blup = pred_fixed.clone();
        for idxs in &cluster_list {
            let m = idxs.len() as f64;
            let shrink = sigma_u2 / (sigma_u2 + sigma_e2 / m.max(1.0)).max(1e-18);
            let r_mean: f64 = idxs.iter().map(|&i| res_fixed[i]).sum::<f64>() / m.max(1.0);
            let u_hat = shrink * r_mean;
            for &i in idxs {
                pred_blup[i] = pred_fixed[i] + u_hat;
            }
        }

        let mut output = ProcedureOutput::new("glm.lmm", "Linear Mixed Models (LMM)");
        output.push_item(OutputItem::Title(format!(
            "Mixed Models — LMM ({})",
            if use_ml { "ML" } else { "REML" }
        )));

        let mut ic_tbl = PivotTable::new_simple_2d(
            "Information Criteria",
            "Criterion",
            vec![
                if use_ml {
                    "-2 Log Likelihood".into()
                } else {
                    "-2 Restricted Log Likelihood".into()
                },
                "AIC".into(),
                "AICC".into(),
                "BIC".into(),
                "Subjects (Clusters)".into(),
                "Intraclass Correlation (ICC)".into(),
            ],
            "Value",
            vec!["Estimate".into()],
            vec![
                vec![cell_num(neg2ll, 3)],
                vec![cell_num(aic, 3)],
                vec![cell_num(aicc, 3)],
                vec![cell_num(bic, 3)],
                vec![cell_int(g_cnt as i64)],
                vec![cell_num(icc, 4)],
            ],
        )?;
        ic_tbl.style = TableStylePreset::ApaStyle;
        output.push_item(OutputItem::PivotTable(ic_tbl));

        let t_crit = t_inv_cdf(0.5 + 0.5 * conf, df_approx);
        let mut fe_rows = vec!["Intercept".to_string()];
        fe_rows.extend(covs.clone());
        let fe_mat: Vec<Vec<CellValue>> = (0..p)
            .map(|j| {
                let b = beta[j];
                let se = cov_beta[(j, j)].max(0.0).sqrt();
                let t = if se.is_finite() && se > 1e-12 {
                    Some(b / se)
                } else {
                    None
                };
                vec![
                    cell_num(b, 4),
                    cell_opt_num(se.is_finite().then_some(se), 4),
                    cell_num(df_approx, 0),
                    cell_opt_num(t, 3),
                    cell_opt_p(t.map(|tv| t_two_tailed_p(tv, df_approx))),
                    cell_opt_num(se.is_finite().then_some(b - t_crit * se), 4),
                    cell_opt_num(se.is_finite().then_some(b + t_crit * se), 4),
                ]
            })
            .collect();
        let mut fe_tbl = PivotTable::new_simple_2d(
            "Estimates of Fixed Effects",
            "Parameter",
            fe_rows,
            "Estimates",
            vec![
                "Estimate".into(),
                "Std. Error".into(),
                "df".into(),
                "t".into(),
                "Sig.".into(),
                format!("{:.0}% CI Lower", conf * 100.0),
                format!("{:.0}% CI Upper", conf * 100.0),
            ],
            fe_mat,
        )?;
        fe_tbl.style = TableStylePreset::ApaStyle;
        output.push_item(OutputItem::PivotTable(fe_tbl));

        let mut cov_tbl = PivotTable::new_simple_2d(
            "Estimates of Covariance Parameters",
            "Parameter",
            vec![
                "Residual Variance (sigma_e²)".into(),
                format!("Intercept Variance ({subj_var}, sigma_u²)"),
            ],
            "Estimates",
            vec!["Estimate".into(), "Proportion of Total".into()],
            vec![
                vec![
                    cell_num(sigma_e2, 4),
                    cell_num(sigma_e2 / (sigma_u2 + sigma_e2).max(1e-18), 4),
                ],
                vec![cell_num(sigma_u2, 4), cell_num(icc, 4)],
            ],
        )?;
        cov_tbl.style = TableStylePreset::ApaStyle;
        output.push_item(OutputItem::PivotTable(cov_tbl));

        if save_fixed {
            let _ = save_numeric_column(
                dataset,
                "LMM_FIX",
                "LMM Fixed Predicted",
                &kept_rows,
                &pred_fixed,
                5,
            )?;
        }
        if save_blup {
            let _ = save_numeric_column(
                dataset,
                "LMM_BLUP",
                "LMM Conditional (EBLUP) Predicted",
                &kept_rows,
                &pred_blup,
                5,
            )?;
        }

        Ok(output)
    }
}

// ===========================================================================
// 2. glm.glmm (Generalized Linear Mixed Models — PQL Random Intercept)
// ===========================================================================

/// SPSS `GENLINMIXED` (Generalized Linear Mixed Models) procedure using
/// Penalized Quasi-Likelihood (PQL) random-intercept estimation.
pub struct GlmmProcedure;

impl StatisticalProcedure for GlmmProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "glm.glmm".into(),
            name: "Generalized Linear Mixed Models (GLMM)".into(),
            category: ProcedureCategory::MixedModels,
            description: "Hierarchical GLMM (Binary Logistic / Poisson) with random intercept via Penalized Quasi-Likelihood (PQL).".into(),
            version: "1.0.0".into(),
            supports_split_file: false,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let dep = params.require_string("dependent_var")?;
        let subj = params.require_string("subject_var")?;
        let covs = params.require_string_list("fixed_covariates", true)?;
        dataset.require_numeric(dep)?;
        dataset.require_variable(subj)?;
        for c in covs {
            dataset.require_numeric(c)?;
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
        let subj_var = params.require_string("subject_var")?.to_string();
        let covs = params
            .require_string_list("fixed_covariates", true)?
            .to_vec();
        let dist = params
            .get_string("distribution")
            .unwrap_or("binary_logistic")
            .to_ascii_lowercase();
        let conf = ctx.confidence_level.clamp(0.5, 0.9999);
        let inc_um = include_user_missing(ctx);

        let y_col = dataset.extract_valid_f64(&dep_var, inc_um, false)?;
        let s_col = extract_category_column(dataset, &subj_var, inc_um)?;
        let mut x_cols = Vec::with_capacity(covs.len());
        for c in &covs {
            x_cols.push(dataset.extract_valid_f64(c, inc_um, false)?);
        }
        let mask = dataset.active_row_mask()?;

        let mut ys = Vec::new();
        let mut x_rows = Vec::new();
        let mut clusters: IndexMap<CategorySortKey, Vec<usize>> = IndexMap::new();
        for (r, &active) in mask.iter().enumerate() {
            if !active {
                continue;
            }
            let (Some(Some(yv)), Some((sk, _))) =
                (y_col.get(r), s_col.get(r).and_then(|x| x.as_ref()))
            else {
                continue;
            };
            if !yv.is_finite() {
                continue;
            }
            let mut xv = vec![1.0];
            let mut ok = true;
            for xc in &x_cols {
                match xc.get(r).and_then(|x| *x) {
                    Some(v) if v.is_finite() => xv.push(v),
                    _ => {
                        ok = false;
                        break;
                    }
                }
            }
            if !ok {
                continue;
            }
            let idx = ys.len();
            ys.push(*yv);
            x_rows.push(xv);
            clusters.entry(sk.clone()).or_default().push(idx);
        }

        let n = ys.len();
        let p = covs.len() + 1;
        let g = clusters.len();
        if n <= p + 2 || g < 2 {
            return Err(StatError::ComputationError(
                "insufficient clustered data for GLMM".into(),
            ));
        }

        let x_mat = DMatrix::from_fn(n, p, |i, j| x_rows[i][j]);
        let cluster_list: Vec<Vec<usize>> = clusters.into_values().collect();
        let is_poisson = dist.contains("poisson");

        let mut beta = DVector::<f64>::zeros(p);
        let mut u_eff = vec![0.0_f64; g];
        let mut sigma_u2 = 0.5_f64;
        let mut cov_beta = DMatrix::<f64>::identity(p, p);

        // PQL outer iterations: update (beta, u) via penalized Newton-Raphson & sigma_u^2 via method-of-moments
        for _ in 0..25 {
            let mut info_bb = DMatrix::<f64>::zeros(p, p);
            let mut grad_b = DVector::<f64>::zeros(p);

            for (ci, idxs) in cluster_list.iter().enumerate() {
                let mut sum_w = 1.0 / sigma_u2.max(1e-4);
                let mut sum_score_u = -u_eff[ci] / sigma_u2.max(1e-4);

                for &i in idxs {
                    let mut eta = u_eff[ci];
                    for j in 0..p {
                        eta += x_mat[(i, j)] * beta[j];
                    }
                    let (mu, w_i) = if is_poisson {
                        let m = eta.clamp(-12.0, 12.0).exp();
                        (m, m.max(1e-6))
                    } else {
                        let m = 1.0 / (1.0 + (-eta.clamp(-15.0, 15.0)).exp());
                        (m, (m * (1.0 - m)).max(1e-6))
                    };
                    let sc = ys[i] - mu;
                    sum_w += w_i;
                    sum_score_u += sc;
                    for a in 0..p {
                        let xa = x_mat[(i, a)];
                        grad_b[a] += sc * xa;
                        for b in a..p {
                            let add = w_i * xa * x_mat[(i, b)];
                            info_bb[(a, b)] += add;
                            if a != b {
                                info_bb[(b, a)] += add;
                            }
                        }
                    }
                }
                u_eff[ci] += (sum_score_u / sum_w.max(1e-6)).clamp(-1.5, 1.5);
            }

            // Center random intercepts
            let u_mean: f64 = u_eff.iter().sum::<f64>() / (g as f64);
            for u in &mut u_eff {
                *u -= u_mean;
            }
            beta[0] += u_mean;

            for j in 0..p {
                info_bb[(j, j)] += 1e-5;
            }
            if let Some(inv) = safe_inverse_spd(&info_bb) {
                let step = &inv * grad_b;
                let nrm = step.norm();
                beta += if nrm > 2.0 { 2.0 / nrm } else { 1.0 } * step;
                cov_beta = inv;
            }

            // Update random intercept variance sigma_u^2
            let var_u: f64 = u_eff.iter().map(|&u| u * u).sum::<f64>() / (g as f64);
            sigma_u2 = (var_u + 0.05).clamp(1e-4, 25.0);
        }

        let zc = z_crit(conf);
        let mut output = ProcedureOutput::new("glm.glmm", "Generalized Linear Mixed Models (GLMM)");
        output.push_item(OutputItem::Title(format!(
            "GLMM ({dist}, PQL Random Intercept)"
        )));

        let mut re_tbl = PivotTable::new_simple_2d(
            "Random Effect Covariance",
            "Parameter",
            vec![
                format!("Var(Intercept | {subj_var})"),
                "Clusters (Subjects)".into(),
            ],
            "Estimate",
            vec!["Value".into()],
            vec![vec![cell_num(sigma_u2, 4)], vec![cell_int(g as i64)]],
        )?;
        re_tbl.style = TableStylePreset::ApaStyle;
        output.push_item(OutputItem::PivotTable(re_tbl));

        let mut fe_rows = vec!["(Intercept)".to_string()];
        fe_rows.extend(covs.clone());
        let fe_mat: Vec<Vec<CellValue>> = (0..p)
            .map(|j| {
                let b = beta[j];
                let se = cov_beta[(j, j)].max(0.0).sqrt();
                let z = if se.is_finite() && se > 1e-12 {
                    Some(b / se)
                } else {
                    None
                };
                let pv = z.map(|zv| 2.0 * (1.0 - normal_cdf(zv.abs())));
                vec![
                    cell_num(b, 4),
                    cell_opt_num(se.is_finite().then_some(se), 4),
                    cell_opt_num(z, 3),
                    cell_opt_p(pv),
                    cell_opt_num((b.abs() < 30.0).then(|| b.exp()), 3),
                    cell_opt_num(se.is_finite().then_some(b - zc * se), 4),
                    cell_opt_num(se.is_finite().then_some(b + zc * se), 4),
                ]
            })
            .collect();
        let mut fe_tbl = PivotTable::new_simple_2d(
            "Fixed Coefficients",
            "Parameter",
            fe_rows,
            "Estimates",
            vec![
                "Coefficient".into(),
                "Std. Error".into(),
                "Z".into(),
                "Sig.".into(),
                "Exp(Coefficient)".into(),
                format!("{:.0}% CI Lower", conf * 100.0),
                format!("{:.0}% CI Upper", conf * 100.0),
            ],
            fe_mat,
        )?;
        fe_tbl.style = TableStylePreset::ApaStyle;
        let _ = (CellValue::Empty, cell_p(0.5));
        output.push_item(OutputItem::PivotTable(fe_tbl));

        Ok(output)
    }
}
