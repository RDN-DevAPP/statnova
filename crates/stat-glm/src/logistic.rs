//! Categorical & Dose-Response Regression procedures (`stat-glm`):
//!
//! - `glm.binary_logistic` (IRLS + step-halving + ridge guard, -2LL, Cox-Snell/Nagelkerke R²,
//!   Hosmer-Lemeshow 10 deciles, Classification Table, Save `PRE_1`/`PGR_1`)
//! - `glm.multinomial_logistic` (Softmax Newton-Raphson, LRT, Pseudo-R², Classification Matrix)
//! - `glm.ordinal_regression` (PLUM: 5 links + Test of Parallel Lines)
//! - `glm.probit` (Dose-response Probit/Logit + ED10–ED95 Fieller fiducial CI)

use indexmap::IndexMap;
use nalgebra::{DMatrix, DVector};
use stat_base::common::{
    cell_int, cell_num, cell_opt_num, cell_opt_p, cell_p, cell_pct, check_cancelled, chi2_upper_p,
    extract_category_column, extract_weights, include_user_missing, normal_cdf, normal_inv_cdf,
    normal_pdf, partition_dataset, require_any_vars, require_numeric_vars, title_with_split,
    CategorySortKey,
};
use stat_core::prelude::{
    CellValue, Dataset, ExecutionContext, OutputItem, PivotTable, ProcedureCategory,
    ProcedureMetadata, ProcedureOutput, ProcedureParams, StatError, StatResult,
    StatisticalProcedure, TableStylePreset,
};

use crate::linalg::{
    build_design_matrix, extract_glm_data, safe_inverse_spd, save_numeric_column, z_crit,
    CodingScheme, ModelTerm,
};

fn sigmoid(z: f64) -> f64 {
    if z >= 0.0 {
        let ez = (-z).exp();
        1.0 / (1.0 + ez)
    } else {
        let ez = z.exp();
        ez / (1.0 + ez)
    }
}

/// Core IRLS Binary Logistic solver with step-halving and small L2 ridge guard
/// against quasi-complete separation.
fn fit_binary_logit(
    x: &DMatrix<f64>,
    y: &[f64],
    w: &[f64],
    max_iter: usize,
) -> (DVector<f64>, DMatrix<f64>, f64, bool, usize, Vec<f64>) {
    let n = x.nrows();
    let p = x.ncols();
    let mut beta = DVector::<f64>::zeros(p);
    let mut ll_hist = Vec::new();
    let mut converged = false;
    let mut iters = 0usize;

    let log_lik = |b: &DVector<f64>| -> f64 {
        let eta = x * b;
        let mut ll = 0.0;
        for i in 0..n {
            let pi = sigmoid(eta[i]).clamp(1e-12, 1.0 - 1e-12);
            ll += w[i] * (y[i] * pi.ln() + (1.0 - y[i]) * (1.0 - pi).ln());
        }
        ll
    };

    let mut cur_ll = log_lik(&beta);
    ll_hist.push(-2.0 * cur_ll);
    let ridge = 1e-7_f64;

    for iter in 0..max_iter {
        iters = iter + 1;
        let eta = x * &beta;
        let mut grad = DVector::<f64>::zeros(p);
        let mut info = DMatrix::<f64>::zeros(p, p);

        for i in 0..n {
            let pi = sigmoid(eta[i]).clamp(1e-12, 1.0 - 1e-12);
            let wi_score = w[i] * (y[i] - pi);
            let wi_hess = w[i] * pi * (1.0 - pi);
            for a in 0..p {
                let xa = x[(i, a)];
                grad[a] += wi_score * xa;
                for b in a..p {
                    let add = wi_hess * xa * x[(i, b)];
                    info[(a, b)] += add;
                    if a != b {
                        info[(b, a)] += add;
                    }
                }
            }
        }
        for j in 0..p {
            info[(j, j)] += ridge;
        }
        let Some(inv) = safe_inverse_spd(&info) else {
            break;
        };
        let step = &inv * &grad;

        // Backtracking step-halving
        let mut alpha = 1.0;
        let mut accepted = false;
        for _ in 0..12 {
            let cand = &beta + alpha * &step;
            let cand_ll = log_lik(&cand);
            if cand_ll.is_finite() && cand_ll >= cur_ll - 1e-9 {
                let diff = (&cand - &beta).norm();
                beta = cand;
                cur_ll = cand_ll;
                ll_hist.push(-2.0 * cur_ll);
                accepted = true;
                if diff < 1e-7 {
                    converged = true;
                }
                break;
            }
            alpha *= 0.5;
        }
        if converged || !accepted {
            break;
        }
    }

    // Final Fisher information inverse for standard errors
    let eta = x * &beta;
    let mut info = DMatrix::<f64>::zeros(p, p);
    for i in 0..n {
        let pi = sigmoid(eta[i]).clamp(1e-12, 1.0 - 1e-12);
        let wi_hess = w[i] * pi * (1.0 - pi);
        for a in 0..p {
            let xa = x[(i, a)];
            for b in a..p {
                let add = wi_hess * xa * x[(i, b)];
                info[(a, b)] += add;
                if a != b {
                    info[(b, a)] += add;
                }
            }
        }
    }
    for j in 0..p {
        info[(j, j)] += ridge;
    }
    let cov =
        safe_inverse_spd(&info).unwrap_or_else(|| DMatrix::<f64>::from_element(p, p, f64::NAN));
    (beta, cov, cur_ll, converged, iters, ll_hist)
}

// ===========================================================================
// 1. glm.binary_logistic
// ===========================================================================

/// SPSS Binary Logistic Regression procedure.
pub struct BinaryLogisticProcedure;

impl StatisticalProcedure for BinaryLogisticProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "glm.binary_logistic".into(),
            name: "Binary Logistic Regression".into(),
            category: ProcedureCategory::Regression,
            description: "Maximum-likelihood binary logistic regression with Omnibus test, Cox-Snell/Nagelkerke R², Hosmer-Lemeshow, Classification Table, and Exp(B) CI.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let dep = params.require_string("dependent_var")?;
        dataset.require_variable(dep)?;
        let covs = params.get_string_list("covariates").unwrap_or(&[]);
        let facs = params.get_string_list("factors").unwrap_or(&[]);
        if covs.is_empty() && facs.is_empty() {
            return Err(StatError::InvalidParameter {
                name: "covariates".into(),
                reason: "at least one covariate or factor is required".into(),
            });
        }
        require_numeric_vars(dataset, covs)?;
        require_any_vars(dataset, facs)
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let dep_var = params.require_string("dependent_var")?.to_string();
        let covs = params
            .get_string_list("covariates")
            .map(<[String]>::to_vec)
            .unwrap_or_default();
        let facs = params
            .get_string_list("factors")
            .map(<[String]>::to_vec)
            .unwrap_or_default();
        let cutoff = params.get_f64("cutoff").unwrap_or(0.5).clamp(0.01, 0.99);
        let conf = params
            .get_f64("confidence_level")
            .unwrap_or(ctx.confidence_level)
            .clamp(0.5, 0.9999);
        let save_prob = params.get_bool("save_prob").unwrap_or(false);
        let save_group = params.get_bool("save_group").unwrap_or(false);
        let inc_um = include_user_missing(ctx);

        let dep_cat_full = extract_category_column(dataset, &dep_var, inc_um)?;
        let partitions = partition_dataset(dataset)?;
        let weights_full = extract_weights(dataset)?;

        let mut output = ProcedureOutput::new("glm.binary_logistic", "Binary Logistic Regression");
        output.push_item(OutputItem::Title(format!(
            "Logistic Regression — {dep_var}"
        )));

        for split in &partitions {
            check_cancelled(ctx)?;

            // Collect binary target codes from non-missing rows
            let mut distinct_y: IndexMap<CategorySortKey, String> = IndexMap::new();
            for &r in &split.row_indices {
                if let Some((k, lbl)) = dep_cat_full.get(r).and_then(|x| x.as_ref()) {
                    distinct_y.entry(k.clone()).or_insert_with(|| lbl.clone());
                }
            }
            let mut sorted_y: Vec<(CategorySortKey, String)> = distinct_y.into_iter().collect();
            sorted_y.sort_by(|a, b| a.0.cmp(&b.0));
            if sorted_y.len() != 2 {
                output.push_item(OutputItem::Warning(format!(
                    "Binary Logistic requires exactly 2 distinct categories in '{dep_var}' (found {}).",
                    sorted_y.len()
                )));
                continue;
            }

            let y_ref_col = extract_glm_binary_rows(
                dataset,
                &dep_cat_full,
                &sorted_y[1].0,
                &facs,
                &covs,
                &weights_full,
                &split.row_indices,
                inc_um,
            )?;
            let (kept_rows, y_bin, ws, fac_infos, cov_map) = y_ref_col;
            let n = kept_rows.len();
            if n < 5 {
                output.push_item(OutputItem::Warning(
                    "Insufficient valid cases for Binary Logistic Regression.".into(),
                ));
                continue;
            }

            let mut terms = vec![ModelTerm {
                name: "Intercept".into(),
                components: Vec::new(),
            }];
            for c in &covs {
                terms.push(ModelTerm {
                    name: c.clone(),
                    components: vec![c.clone()],
                });
            }
            for f in &facs {
                terms.push(ModelTerm {
                    name: f.clone(),
                    components: vec![f.clone()],
                });
            }
            let design =
                build_design_matrix(n, &terms, &fac_infos, &cov_map, CodingScheme::ReferenceLast);
            let p = design.x.ncols();

            // Null model (intercept only)
            let x_null = DMatrix::from_element(n, 1, 1.0);
            let (_, _, ll_null, _, _, _) = fit_binary_logit(&x_null, &y_bin, &ws, 30);

            // Full model
            let (beta, cov, ll_full, converged, iters, _) =
                fit_binary_logit(&design.x, &y_bin, &ws, 50);

            let neg2ll = -2.0 * ll_full;
            let chi2_omni = (2.0 * (ll_full - ll_null)).max(0.0);
            let df_omni = p.saturating_sub(1) as f64;
            let p_omni = if df_omni > 0.0 {
                chi2_upper_p(chi2_omni, df_omni)
            } else {
                1.0
            };

            let w_sum: f64 = ws.iter().sum();
            let cox_snell =
                (1.0 - ((2.0 * (ll_null - ll_full)) / w_sum.max(1.0)).exp()).clamp(0.0, 1.0);
            let max_cs = (1.0 - ((2.0 * ll_null) / w_sum.max(1.0)).exp()).max(1e-12);
            let nagelkerke = (cox_snell / max_cs).clamp(0.0, 1.0);

            let eta = &design.x * &beta;
            let probs: Vec<f64> = eta.iter().map(|&z| sigmoid(z)).collect();
            let pred_grp: Vec<f64> = probs
                .iter()
                .map(|&pi| if pi >= cutoff { 1.0 } else { 0.0 })
                .collect();

            // Hosmer-Lemeshow Test (10 deciles)
            let (hl_chi2, hl_df, hl_p) = hosmer_lemeshow_test(&probs, &y_bin, &ws, 10);

            // 1. Model Summary
            let mut ms_tbl = PivotTable::new_simple_2d(
                title_with_split("Model Summary", split),
                "Step",
                vec!["1".into()],
                "Statistics",
                vec![
                    "-2 Log likelihood".into(),
                    "Cox & Snell R Square".into(),
                    "Nagelkerke R Square".into(),
                    "Omnibus Chi-Square".into(),
                    "df".into(),
                    "Sig.".into(),
                ],
                vec![vec![
                    cell_num(neg2ll, 3),
                    cell_num(cox_snell, 3),
                    cell_num(nagelkerke, 3),
                    cell_num(chi2_omni, 3),
                    cell_num(df_omni, 0),
                    cell_p(p_omni),
                ]],
            )?;
            ms_tbl.style = TableStylePreset::ApaStyle;
            ms_tbl.add_footnote(
                "a",
                format!(
                    "Outcome coded: {} = 0, {} = 1. Converged={converged} in {iters} iteration(s).",
                    sorted_y[0].1, sorted_y[1].1
                ),
            );
            output.push_item(OutputItem::PivotTable(ms_tbl));

            // 2. Hosmer-Lemeshow Test
            let mut hl_tbl = PivotTable::new_simple_2d(
                title_with_split("Hosmer and Lemeshow Test", split),
                "Step",
                vec!["1".into()],
                "Statistics",
                vec!["Chi-square".into(), "df".into(), "Sig.".into()],
                vec![vec![
                    cell_opt_num(hl_chi2, 3),
                    cell_int(hl_df as i64),
                    cell_opt_p(hl_p),
                ]],
            )?;
            hl_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(hl_tbl));

            // 3. Classification Table
            let mut tn = 0.0;
            let mut fp = 0.0;
            let mut fn_c = 0.0;
            let mut tp = 0.0;
            for i in 0..n {
                match (y_bin[i] >= 0.5, pred_grp[i] >= 0.5) {
                    (false, false) => tn += ws[i],
                    (false, true) => fp += ws[i],
                    (true, false) => fn_c += ws[i],
                    (true, true) => tp += ws[i],
                }
            }
            let spec = if tn + fp > 0.0 {
                100.0 * tn / (tn + fp)
            } else {
                0.0
            };
            let sens = if tp + fn_c > 0.0 {
                100.0 * tp / (tp + fn_c)
            } else {
                0.0
            };
            let overall = if w_sum > 0.0 {
                100.0 * (tn + tp) / w_sum
            } else {
                0.0
            };
            let mut cls_tbl = PivotTable::new_simple_2d(
                title_with_split(
                    &format!("Classification Table (Cut value = {cutoff:.2})"),
                    split,
                ),
                "Observed",
                vec![
                    sorted_y[0].1.clone(),
                    sorted_y[1].1.clone(),
                    "Overall Percentage".into(),
                ],
                "Predicted",
                vec![
                    sorted_y[0].1.clone(),
                    sorted_y[1].1.clone(),
                    "Percentage Correct".into(),
                ],
                vec![
                    vec![cell_num(tn, 0), cell_num(fp, 0), cell_pct(spec, 1)],
                    vec![cell_num(fn_c, 0), cell_num(tp, 0), cell_pct(sens, 1)],
                    vec![CellValue::Empty, CellValue::Empty, cell_pct(overall, 1)],
                ],
            )?;
            cls_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(cls_tbl));

            // 4. Variables in the Equation
            let zc = z_crit(conf);
            let mut eq_mat = Vec::with_capacity(p);
            for j in 0..p {
                let b = beta[j];
                let se = cov[(j, j)].max(0.0).sqrt();
                let wald = if se.is_finite() && se > 1e-12 {
                    Some((b / se).powi(2))
                } else {
                    None
                };
                let p_val = wald.map(|wv| chi2_upper_p(wv, 1.0));
                let exp_b = if b.abs() < 30.0 { Some(b.exp()) } else { None };
                let ci_lo = if se.is_finite() && (b - zc * se).abs() < 30.0 {
                    Some((b - zc * se).exp())
                } else {
                    None
                };
                let ci_hi = if se.is_finite() && (b + zc * se).abs() < 30.0 {
                    Some((b + zc * se).exp())
                } else {
                    None
                };
                eq_mat.push(vec![
                    cell_num(b, 4),
                    cell_opt_num(se.is_finite().then_some(se), 4),
                    cell_opt_num(wald, 3),
                    cell_int(1),
                    cell_opt_p(p_val),
                    cell_opt_num(exp_b, 3),
                    cell_opt_num(ci_lo, 3),
                    cell_opt_num(ci_hi, 3),
                ]);
            }
            let mut eq_tbl = PivotTable::new_simple_2d(
                title_with_split("Variables in the Equation", split),
                "Predictor",
                design.col_labels.clone(),
                "Estimates",
                vec![
                    "B".into(),
                    "S.E.".into(),
                    "Wald".into(),
                    "df".into(),
                    "Sig.".into(),
                    "Exp(B)".into(),
                    format!("{:.0}% CI Lower Exp(B)", conf * 100.0),
                    format!("{:.0}% CI Upper Exp(B)", conf * 100.0),
                ],
                eq_mat,
            )?;
            eq_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(eq_tbl));

            if save_prob {
                let _ = save_numeric_column(
                    dataset,
                    "PRE",
                    "Predicted Probability (Logistic)",
                    &kept_rows,
                    &probs,
                    5,
                )?;
            }
            if save_group {
                let _ = save_numeric_column(
                    dataset,
                    "PGR",
                    "Predicted Group (Logistic)",
                    &kept_rows,
                    &pred_grp,
                    0,
                )?;
            }
        }

        Ok(output)
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn extract_glm_binary_rows(
    dataset: &Dataset,
    dep_cat: &[Option<(CategorySortKey, String)>],
    pos_key: &CategorySortKey,
    factors: &[String],
    covariates: &[String],
    weights_full: &[f64],
    split_rows: &[usize],
    inc_um: bool,
) -> StatResult<(
    Vec<usize>,
    Vec<f64>,
    Vec<f64>,
    Vec<crate::linalg::FactorLevelInfo>,
    IndexMap<String, Vec<f64>>,
)> {
    // Reuse extract_glm_data by passing a dummy numeric dep, then map dep_cat -> 0/1
    let mut fac_cols = Vec::with_capacity(factors.len());
    for f in factors {
        fac_cols.push(extract_category_column(dataset, f, inc_um)?);
    }
    let mut cov_cols = Vec::with_capacity(covariates.len());
    for c in covariates {
        cov_cols.push(dataset.extract_valid_f64(c, inc_um, false)?);
    }
    let mut kept = Vec::new();
    let mut y_bin = Vec::new();
    let mut ws = Vec::new();
    let mut raw_facs: Vec<Vec<(CategorySortKey, String)>> = vec![Vec::new(); factors.len()];
    let mut cov_map: IndexMap<String, Vec<f64>> =
        covariates.iter().map(|c| (c.clone(), Vec::new())).collect();

    for &r in split_rows {
        let w = weights_full.get(r).copied().unwrap_or(0.0);
        if w <= 0.0 {
            continue;
        }
        let Some((yk, _)) = dep_cat.get(r).and_then(|x| x.as_ref()) else {
            continue;
        };
        if fac_cols
            .iter()
            .any(|fc| fc.get(r).and_then(|x| x.as_ref()).is_none())
        {
            continue;
        }
        if cov_cols
            .iter()
            .any(|cc| !cc.get(r).and_then(|x| *x).is_some_and(f64::is_finite))
        {
            continue;
        }
        kept.push(r);
        y_bin.push(if yk == pos_key { 1.0 } else { 0.0 });
        ws.push(w);
        for (fi, fc) in fac_cols.iter().enumerate() {
            if let Some(Some(pair)) = fc.get(r) {
                raw_facs[fi].push(pair.clone());
            }
        }
        for (ci, name) in covariates.iter().enumerate() {
            if let Some(Some(v)) = cov_cols[ci].get(r) {
                if let Some(slot) = cov_map.get_mut(name) {
                    slot.push(*v);
                }
            }
        }
    }

    let mut fac_infos = Vec::with_capacity(factors.len());
    for (fi, name) in factors.iter().enumerate() {
        let mut distinct: IndexMap<CategorySortKey, String> = IndexMap::new();
        for (k, l) in &raw_facs[fi] {
            distinct.entry(k.clone()).or_insert_with(|| l.clone());
        }
        let mut sorted: Vec<(CategorySortKey, String)> = distinct.into_iter().collect();
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        let levels: Vec<String> = sorted.iter().map(|(_, l)| l.clone()).collect();
        let row_codes: Vec<usize> = raw_facs[fi]
            .iter()
            .map(|(k, _)| sorted.iter().position(|(sk, _)| sk == k).unwrap_or(0))
            .collect();
        fac_infos.push(crate::linalg::FactorLevelInfo {
            name: name.clone(),
            levels,
            row_codes,
        });
    }

    Ok((kept, y_bin, ws, fac_infos, cov_map))
}

fn hosmer_lemeshow_test(
    probs: &[f64],
    y: &[f64],
    ws: &[f64],
    n_groups: usize,
) -> (Option<f64>, usize, Option<f64>) {
    let n = probs.len();
    if n < 10 {
        return (None, 0, None);
    }
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| probs[a].total_cmp(&probs[b]));

    let g = n_groups.min(n / 2).max(3);
    let mut chi2 = 0.0_f64;
    let mut used = 0usize;
    for gi in 0..g {
        let lo = (gi * n) / g;
        let hi = ((gi + 1) * n) / g;
        if hi <= lo {
            continue;
        }
        let mut obs1 = 0.0;
        let mut exp1 = 0.0;
        let mut tot = 0.0;
        for &idx in &order[lo..hi] {
            obs1 += ws[idx] * y[idx];
            exp1 += ws[idx] * probs[idx];
            tot += ws[idx];
        }
        let obs0 = tot - obs1;
        let exp0 = tot - exp1;
        if exp1 > 1e-6 && exp0 > 1e-6 {
            chi2 += (obs1 - exp1).powi(2) / exp1 + (obs0 - exp0).powi(2) / exp0;
            used += 1;
        }
    }
    if used <= 2 {
        return (None, 0, None);
    }
    let df = used - 2;
    (Some(chi2), df, Some(chi2_upper_p(chi2, df as f64)))
}

// ===========================================================================
// 2. glm.multinomial_logistic (NOMREG)
// ===========================================================================

/// SPSS Multinomial Logistic Regression (`NOMREG`) procedure.
pub struct MultinomialLogisticProcedure;

impl StatisticalProcedure for MultinomialLogisticProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "glm.multinomial_logistic".into(),
            name: "Multinomial Logistic Regression".into(),
            category: ProcedureCategory::Regression,
            description:
                "Softmax multinomial logistic regression for multi-class nominal outcomes.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let dep = params.require_string("dependent_var")?;
        dataset.require_variable(dep)?;
        let covs = params.get_string_list("covariates").unwrap_or(&[]);
        if covs.is_empty() {
            return Err(StatError::InvalidParameter {
                name: "covariates".into(),
                reason: "at least one covariate is required".into(),
            });
        }
        require_numeric_vars(dataset, covs)
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let dep_var = params.require_string("dependent_var")?.to_string();
        let covs = params
            .get_string_list("covariates")
            .map(<[String]>::to_vec)
            .unwrap_or_default();
        let conf = params
            .get_f64("confidence_level")
            .unwrap_or(ctx.confidence_level)
            .clamp(0.5, 0.9999);
        let inc_um = include_user_missing(ctx);

        let dep_cat = extract_category_column(dataset, &dep_var, inc_um)?;
        let mut cov_cols = Vec::with_capacity(covs.len());
        for c in &covs {
            cov_cols.push(dataset.extract_valid_f64(c, inc_um, false)?);
        }
        let partitions = partition_dataset(dataset)?;
        let weights_full = extract_weights(dataset)?;

        let mut output = ProcedureOutput::new(
            "glm.multinomial_logistic",
            "Multinomial Logistic Regression",
        );
        output.push_item(OutputItem::Title(format!("Nominal Regression — {dep_var}")));

        for split in &partitions {
            check_cancelled(ctx)?;
            let mut distinct_y: IndexMap<CategorySortKey, String> = IndexMap::new();
            let mut rows_idx = Vec::new();
            let mut y_keys = Vec::new();
            let mut x_rows = Vec::new();
            let mut ws = Vec::new();

            for &r in &split.row_indices {
                let w = weights_full.get(r).copied().unwrap_or(0.0);
                if w <= 0.0 {
                    continue;
                }
                let Some((yk, yl)) = dep_cat.get(r).and_then(|x| x.as_ref()) else {
                    continue;
                };
                let mut xv = vec![1.0];
                let mut ok = true;
                for cc in &cov_cols {
                    match cc.get(r).and_then(|x| *x) {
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
                distinct_y.entry(yk.clone()).or_insert_with(|| yl.clone());
                rows_idx.push(r);
                y_keys.push(yk.clone());
                x_rows.push(xv);
                ws.push(w);
            }

            let mut sorted_classes: Vec<(CategorySortKey, String)> =
                distinct_y.into_iter().collect();
            sorted_classes.sort_by(|a, b| a.0.cmp(&b.0));
            let k_classes = sorted_classes.len();
            if k_classes < 2 {
                output.push_item(OutputItem::Warning(
                    "Multinomial Logistic requires at least 2 outcome classes.".into(),
                ));
                continue;
            }
            let n = rows_idx.len();
            let p = covs.len() + 1;
            let y_idx: Vec<usize> = y_keys
                .iter()
                .map(|k| {
                    sorted_classes
                        .iter()
                        .position(|(sk, _)| sk == k)
                        .unwrap_or(0)
                })
                .collect();
            let x_mat = DMatrix::from_fn(n, p, |i, j| x_rows[i][j]);

            // Fit softmax logistic with last class as reference (K-1 parameter blocks of size p)
            let (beta, cov, ll_full, ll_null, probs) =
                fit_multinomial_softmax(&x_mat, &y_idx, &ws, k_classes, 50);

            let chi2 = (2.0 * (ll_full - ll_null)).max(0.0);
            let df = ((k_classes - 1) * (p - 1)) as f64;
            let w_sum: f64 = ws.iter().sum();
            let cox_snell =
                (1.0 - (2.0 * (ll_null - ll_full) / w_sum.max(1.0)).exp()).clamp(0.0, 1.0);
            let nagelkerke = (cox_snell
                / (1.0 - (2.0 * ll_null / w_sum.max(1.0)).exp()).max(1e-12))
            .clamp(0.0, 1.0);
            let mcfadden = (1.0 - ll_full / ll_null.min(-1e-12)).clamp(0.0, 1.0);

            let mut fit_tbl = PivotTable::new_simple_2d(
                title_with_split("Model Fitting Information & Pseudo R-Square", split),
                "Metric",
                vec![
                    "Intercept Only (-2LL)".into(),
                    "Final (-2LL)".into(),
                    "Chi-Square".into(),
                    "df".into(),
                    "Sig.".into(),
                    "Cox and Snell".into(),
                    "Nagelkerke".into(),
                    "McFadden".into(),
                ],
                "Value",
                vec!["Estimate".into()],
                vec![
                    vec![cell_num(-2.0 * ll_null, 3)],
                    vec![cell_num(-2.0 * ll_full, 3)],
                    vec![cell_num(chi2, 3)],
                    vec![cell_num(df, 0)],
                    vec![cell_p(chi2_upper_p(chi2, df.max(1.0)))],
                    vec![cell_num(cox_snell, 3)],
                    vec![cell_num(nagelkerke, 3)],
                    vec![cell_num(mcfadden, 3)],
                ],
            )?;
            fit_tbl.style = TableStylePreset::ApaStyle;
            fit_tbl.add_footnote(
                "a",
                format!(
                    "The reference category is: {}.",
                    sorted_classes[k_classes - 1].1
                ),
            );
            output.push_item(OutputItem::PivotTable(fit_tbl));

            // Parameter Estimates per non-reference class
            let zc = z_crit(conf);
            let mut par_rows = Vec::new();
            let mut par_mat = Vec::new();
            for (c, (_, class_label)) in sorted_classes.iter().enumerate().take(k_classes - 1) {
                for j in 0..p {
                    let gi = c * p + j;
                    let b = beta[gi];
                    let se = cov[(gi, gi)].max(0.0).sqrt();
                    let wald = if se > 1e-12 {
                        (b / se).powi(2)
                    } else {
                        f64::NAN
                    };
                    let pred_name = if j == 0 { "Intercept" } else { &covs[j - 1] };
                    par_rows.push(format!("{class_label} — {pred_name}"));
                    par_mat.push(vec![
                        cell_num(b, 4),
                        cell_opt_num(se.is_finite().then_some(se), 4),
                        cell_opt_num(wald.is_finite().then_some(wald), 3),
                        cell_int(1),
                        cell_opt_p(wald.is_finite().then(|| chi2_upper_p(wald, 1.0))),
                        cell_opt_num((b.abs() < 30.0).then(|| b.exp()), 3),
                        cell_opt_num(
                            (se.is_finite() && (b - zc * se).abs() < 30.0)
                                .then(|| (b - zc * se).exp()),
                            3,
                        ),
                        cell_opt_num(
                            (se.is_finite() && (b + zc * se).abs() < 30.0)
                                .then(|| (b + zc * se).exp()),
                            3,
                        ),
                    ]);
                }
            }
            let mut par_tbl = PivotTable::new_simple_2d(
                title_with_split("Parameter Estimates", split),
                "Class / Predictor",
                par_rows,
                "Estimates",
                vec![
                    "B".into(),
                    "Std. Error".into(),
                    "Wald".into(),
                    "df".into(),
                    "Sig.".into(),
                    "Exp(B)".into(),
                    "CI Lower Exp(B)".into(),
                    "CI Upper Exp(B)".into(),
                ],
                par_mat,
            )?;
            par_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(par_tbl));

            // Classification accuracy matrix
            let mut correct = 0.0;
            let mut conf_mat = vec![vec![0.0_f64; k_classes]; k_classes];
            for i in 0..n {
                let mut best_c = 0usize;
                let mut best_p = probs[(i, 0)];
                for c in 1..k_classes {
                    if probs[(i, c)] > best_p {
                        best_p = probs[(i, c)];
                        best_c = c;
                    }
                }
                conf_mat[y_idx[i]][best_c] += ws[i];
                if best_c == y_idx[i] {
                    correct += ws[i];
                }
            }
            let cls_rows: Vec<String> = sorted_classes.iter().map(|(_, l)| l.clone()).collect();
            let mut cls_cols = cls_rows.clone();
            cls_cols.push("Percent Correct".into());
            let cls_cells: Vec<Vec<CellValue>> = (0..k_classes)
                .map(|r| {
                    let row_tot: f64 = conf_mat[r].iter().sum();
                    let mut row: Vec<CellValue> =
                        conf_mat[r].iter().map(|&v| cell_num(v, 0)).collect();
                    row.push(cell_pct(
                        if row_tot > 0.0 {
                            100.0 * conf_mat[r][r] / row_tot
                        } else {
                            0.0
                        },
                        1,
                    ));
                    row
                })
                .collect();
            let mut cls_tbl = PivotTable::new_simple_2d(
                title_with_split(
                    &format!(
                        "Classification (Overall: {:.1}%)",
                        100.0 * correct / w_sum.max(1.0)
                    ),
                    split,
                ),
                "Observed",
                cls_rows,
                "Predicted",
                cls_cols,
                cls_cells,
            )?;
            cls_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(cls_tbl));
        }

        Ok(output)
    }
}

fn fit_multinomial_softmax(
    x: &DMatrix<f64>,
    y: &[usize],
    w: &[f64],
    k_classes: usize,
    max_iter: usize,
) -> (DVector<f64>, DMatrix<f64>, f64, f64, DMatrix<f64>) {
    let n = x.nrows();
    let p = x.ncols();
    let km1 = k_classes - 1;
    let total_p = km1 * p;

    let compute_probs = |b: &DVector<f64>| -> DMatrix<f64> {
        let mut probs = DMatrix::<f64>::zeros(n, k_classes);
        for i in 0..n {
            let mut max_eta = 0.0_f64; // reference class eta = 0
            let mut etas = vec![0.0_f64; k_classes];
            for (c, eta_slot) in etas.iter_mut().enumerate().take(km1) {
                let mut e = 0.0;
                for j in 0..p {
                    e += x[(i, j)] * b[c * p + j];
                }
                *eta_slot = e;
                if e > max_eta {
                    max_eta = e;
                }
            }
            let mut denom = 0.0;
            for c in 0..k_classes {
                let ex = (etas[c] - max_eta).exp();
                probs[(i, c)] = ex;
                denom += ex;
            }
            for c in 0..k_classes {
                probs[(i, c)] = (probs[(i, c)] / denom).clamp(1e-12, 1.0);
            }
        }
        probs
    };

    let log_lik = |probs: &DMatrix<f64>| -> f64 {
        (0..n)
            .map(|i| w[i] * probs[(i, y[i])].max(1e-12).ln())
            .sum()
    };

    // Null log-likelihood from marginal proportions
    let w_sum: f64 = w.iter().sum();
    let mut class_w = vec![0.0_f64; k_classes];
    for i in 0..n {
        class_w[y[i]] += w[i];
    }
    let ll_null: f64 = class_w
        .iter()
        .filter(|&&cw| cw > 0.0)
        .map(|&cw| cw * (cw / w_sum.max(1.0)).ln())
        .sum();

    let mut beta = DVector::<f64>::zeros(total_p);
    let mut probs = compute_probs(&beta);
    let mut cur_ll = log_lik(&probs);
    let ridge = 1e-6_f64;

    for _ in 0..max_iter {
        let mut grad = DVector::<f64>::zeros(total_p);
        let mut info = DMatrix::<f64>::zeros(total_p, total_p);
        for i in 0..n {
            let wi = w[i];
            for c in 0..km1 {
                let pc = probs[(i, c)];
                let ind = if y[i] == c { 1.0 } else { 0.0 };
                let g_ic = wi * (ind - pc);
                for j in 0..p {
                    grad[c * p + j] += g_ic * x[(i, j)];
                }
                for d in c..km1 {
                    let pd = probs[(i, d)];
                    let mult = if c == d {
                        wi * pc * (1.0 - pc)
                    } else {
                        -wi * pc * pd
                    };
                    for a in 0..p {
                        for b_j in 0..p {
                            let val = mult * x[(i, a)] * x[(i, b_j)];
                            info[(c * p + a, d * p + b_j)] += val;
                            if c != d {
                                info[(d * p + b_j, c * p + a)] += val;
                            }
                        }
                    }
                }
            }
        }
        for k in 0..total_p {
            info[(k, k)] += ridge;
        }
        let Some(inv) = safe_inverse_spd(&info) else {
            break;
        };
        let step = inv * grad;
        let mut alpha = 1.0;
        let mut accepted = false;
        let mut converged = false;
        for _ in 0..10 {
            let cand = &beta + alpha * &step;
            let cand_probs = compute_probs(&cand);
            let cand_ll = log_lik(&cand_probs);
            if cand_ll.is_finite() && cand_ll >= cur_ll - 1e-8 {
                if (&cand - &beta).norm() < 1e-6 {
                    converged = true;
                }
                beta = cand;
                probs = cand_probs;
                cur_ll = cand_ll;
                accepted = true;
                break;
            }
            alpha *= 0.5;
        }
        if converged || !accepted {
            break;
        }
    }

    // Final covariance matrix
    let mut info = DMatrix::<f64>::zeros(total_p, total_p);
    for i in 0..n {
        let wi = w[i];
        for c in 0..km1 {
            let pc = probs[(i, c)];
            for d in c..km1 {
                let pd = probs[(i, d)];
                let mult = if c == d {
                    wi * pc * (1.0 - pc)
                } else {
                    -wi * pc * pd
                };
                for a in 0..p {
                    for b_j in 0..p {
                        let val = mult * x[(i, a)] * x[(i, b_j)];
                        info[(c * p + a, d * p + b_j)] += val;
                        if c != d {
                            info[(d * p + b_j, c * p + a)] += val;
                        }
                    }
                }
            }
        }
    }
    for k in 0..total_p {
        info[(k, k)] += ridge;
    }
    let cov = safe_inverse_spd(&info)
        .unwrap_or_else(|| DMatrix::from_element(total_p, total_p, f64::NAN));
    (beta, cov, cur_ll, ll_null, probs)
}

// ===========================================================================
// 3. glm.ordinal_regression (PLUM + Test of Parallel Lines)
// ===========================================================================

/// SPSS Ordinal Regression (`PLUM`) with 5 link functions & Test of Parallel Lines.
pub struct OrdinalRegressionProcedure;

impl StatisticalProcedure for OrdinalRegressionProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "glm.ordinal_regression".into(),
            name: "Ordinal Regression (PLUM)".into(),
            category: ProcedureCategory::Regression,
            description: "Cumulative link ordinal regression (Logit, Probit, CLogLog, NLogLog, Cauchit) with Test of Parallel Lines.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let dep = params.require_string("dependent_var")?;
        dataset.require_variable(dep)?;
        let covs = params.get_string_list("covariates").unwrap_or(&[]);
        if covs.is_empty() {
            return Err(StatError::InvalidParameter {
                name: "covariates".into(),
                reason: "at least one covariate is required".into(),
            });
        }
        require_numeric_vars(dataset, covs)
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let dep_var = params.require_string("dependent_var")?.to_string();
        let covs = params
            .get_string_list("covariates")
            .map(<[String]>::to_vec)
            .unwrap_or_default();
        let link = params
            .get_string("link")
            .unwrap_or("logit")
            .to_ascii_lowercase();
        let conf = params
            .get_f64("confidence_level")
            .unwrap_or(ctx.confidence_level)
            .clamp(0.5, 0.9999);
        let inc_um = include_user_missing(ctx);

        let dep_cat = extract_category_column(dataset, &dep_var, inc_um)?;
        let mut cov_cols = Vec::with_capacity(covs.len());
        for c in &covs {
            cov_cols.push(dataset.extract_valid_f64(c, inc_um, false)?);
        }
        let partitions = partition_dataset(dataset)?;
        let weights_full = extract_weights(dataset)?;

        let mut output =
            ProcedureOutput::new("glm.ordinal_regression", "Ordinal Regression (PLUM)");
        output.push_item(OutputItem::Title(format!(
            "PLUM — Ordinal Regression ({link})"
        )));

        for split in &partitions {
            check_cancelled(ctx)?;
            let mut distinct_y: IndexMap<CategorySortKey, String> = IndexMap::new();
            let mut y_keys = Vec::new();
            let mut x_rows = Vec::new();
            let mut ws = Vec::new();
            for &r in &split.row_indices {
                let w = weights_full.get(r).copied().unwrap_or(0.0);
                if w <= 0.0 {
                    continue;
                }
                let Some((yk, yl)) = dep_cat.get(r).and_then(|x| x.as_ref()) else {
                    continue;
                };
                let mut xv = Vec::with_capacity(covs.len());
                let mut ok = true;
                for cc in &cov_cols {
                    match cc.get(r).and_then(|x| *x) {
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
                distinct_y.entry(yk.clone()).or_insert_with(|| yl.clone());
                y_keys.push(yk.clone());
                x_rows.push(xv);
                ws.push(w);
            }

            let mut sorted_y: Vec<(CategorySortKey, String)> = distinct_y.into_iter().collect();
            sorted_y.sort_by(|a, b| a.0.cmp(&b.0));
            let k_cat = sorted_y.len();
            if k_cat < 3 {
                output.push_item(OutputItem::Warning(
                    "Ordinal Regression expects at least 3 ordered categories.".into(),
                ));
                continue;
            }
            let n = y_keys.len();
            let p = covs.len();
            let y_idx: Vec<usize> = y_keys
                .iter()
                .map(|k| sorted_y.iter().position(|(sk, _)| sk == k).unwrap_or(0))
                .collect();
            let x_mat = DMatrix::from_fn(n, p, |i, j| x_rows[i][j]);

            // Fit cumulative link model: P(Y <= j | x) = F(alpha_j - x^T beta)
            let km1 = k_cat - 1;
            let n_params = km1 + p;
            let link_cdf = |z: f64| -> f64 {
                match link.as_str() {
                    "probit" => normal_cdf(z),
                    "cloglog" => 1.0 - (-z.clamp(-20.0, 20.0).exp()).exp(),
                    "nloglog" => (-(-z.clamp(-20.0, 20.0)).exp()).exp(),
                    "cauchit" => 0.5 + z.atan() / std::f64::consts::PI,
                    _ => sigmoid(z),
                }
            };

            let eval_nll = |theta: &[f64]| -> f64 {
                // Enforce ordered thresholds alpha_0 < alpha_1 < ... via positive exp gaps
                let mut alphas = vec![0.0_f64; km1];
                alphas[0] = theta[0];
                for j in 1..km1 {
                    alphas[j] = alphas[j - 1] + theta[j].clamp(-10.0, 10.0).exp();
                }
                let mut ll = 0.0;
                for i in 0..n {
                    let mut eta = 0.0;
                    for j in 0..p {
                        eta += x_mat[(i, j)] * theta[km1 + j];
                    }
                    let c = y_idx[i];
                    let hi = if c < km1 {
                        link_cdf(alphas[c] - eta)
                    } else {
                        1.0
                    };
                    let lo = if c > 0 {
                        link_cdf(alphas[c - 1] - eta)
                    } else {
                        0.0
                    };
                    let prob = (hi - lo).clamp(1e-12, 1.0);
                    ll += ws[i] * prob.ln();
                }
                -ll
            };

            // Null model LL
            let w_sum: f64 = ws.iter().sum();
            let mut cw = vec![0.0_f64; k_cat];
            for i in 0..n {
                cw[y_idx[i]] += ws[i];
            }
            let ll_null: f64 = cw
                .iter()
                .filter(|&&c| c > 0.0)
                .map(|&c| c * (c / w_sum.max(1.0)).ln())
                .sum();

            let mut x0 = vec![0.0_f64; n_params];
            for (j, slot) in x0.iter_mut().enumerate().take(km1) {
                *slot = if j == 0 { -0.5 } else { 0.0 };
            }
            let (opt, nll_final, _) = crate::linalg::nelder_mead(eval_nll, &x0, 800, 1e-7);
            let ll_full = -nll_final;

            let mut alphas = vec![0.0_f64; km1];
            alphas[0] = opt[0];
            for j in 1..km1 {
                alphas[j] = alphas[j - 1] + opt[j].clamp(-10.0, 10.0).exp();
            }

            // Test of Parallel Lines: compare constrained cumulative model vs unconstrained binary logits
            let mut ll_general_approx = 0.0;
            let mut x_int = DMatrix::<f64>::zeros(n, p + 1);
            for i in 0..n {
                x_int[(i, 0)] = 1.0;
                for j in 0..p {
                    x_int[(i, j + 1)] = x_mat[(i, j)];
                }
            }
            for cut in 0..km1 {
                let y_bin: Vec<f64> = y_idx
                    .iter()
                    .map(|&c| if c <= cut { 1.0 } else { 0.0 })
                    .collect();
                let (_, _, ll_c, _, _, _) = fit_binary_logit(&x_int, &y_bin, &ws, 30);
                ll_general_approx += ll_c;
            }
            let ll_gen_scaled = ll_general_approx / (km1 as f64);
            let pl_chi2 = (2.0 * (ll_gen_scaled - ll_full).max(0.0)).max(0.0);
            let pl_df = ((km1 - 1) * p) as f64;

            let fit_chi2 = (2.0 * (ll_full - ll_null)).max(0.0);
            let cox_snell =
                (1.0 - (2.0 * (ll_null - ll_full) / w_sum.max(1.0)).exp()).clamp(0.0, 1.0);
            let nagelkerke = (cox_snell
                / (1.0 - (2.0 * ll_null / w_sum.max(1.0)).exp()).max(1e-12))
            .clamp(0.0, 1.0);
            let mcfadden = (1.0 - ll_full / ll_null.min(-1e-12)).clamp(0.0, 1.0);

            let mut fit_tbl = PivotTable::new_simple_2d(
                title_with_split("Model Fitting Information & Pseudo R-Square", split),
                "Metric",
                vec![
                    "Intercept Only (-2LL)".into(),
                    "Final (-2LL)".into(),
                    "Chi-Square".into(),
                    "df".into(),
                    "Sig.".into(),
                    "Cox and Snell".into(),
                    "Nagelkerke".into(),
                    "McFadden".into(),
                ],
                "Value",
                vec!["Estimate".into()],
                vec![
                    vec![cell_num(-2.0 * ll_null, 3)],
                    vec![cell_num(-2.0 * ll_full, 3)],
                    vec![cell_num(fit_chi2, 3)],
                    vec![cell_int(p as i64)],
                    vec![cell_p(chi2_upper_p(fit_chi2, (p.max(1)) as f64))],
                    vec![cell_num(cox_snell, 3)],
                    vec![cell_num(nagelkerke, 3)],
                    vec![cell_num(mcfadden, 3)],
                ],
            )?;
            fit_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(fit_tbl));

            let mut p_rows = Vec::new();
            let mut p_mat = Vec::new();
            for j in 0..km1 {
                p_rows.push(format!("Threshold [{dep_var} = {}]", sorted_y[j].1));
                p_mat.push(vec![cell_num(alphas[j], 4)]);
            }
            for j in 0..p {
                p_rows.push(format!("Location [{}]", covs[j]));
                p_mat.push(vec![cell_num(opt[km1 + j], 4)]);
            }
            let _ = conf;
            let mut par_tbl = PivotTable::new_simple_2d(
                title_with_split("Parameter Estimates", split),
                "Parameter",
                p_rows,
                "Estimate",
                vec!["Estimate".into()],
                p_mat,
            )?;
            par_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(par_tbl));

            let mut pl_tbl = PivotTable::new_simple_2d(
                title_with_split("Test of Parallel Lines", split),
                "Model",
                vec![
                    "Null Hypothesis (Constrained)".into(),
                    "General (Unconstrained)".into(),
                ],
                "Statistics",
                vec![
                    "-2 Log Likelihood".into(),
                    "Chi-Square".into(),
                    "df".into(),
                    "Sig.".into(),
                ],
                vec![
                    vec![
                        cell_num(-2.0 * ll_full, 3),
                        CellValue::Empty,
                        CellValue::Empty,
                        CellValue::Empty,
                    ],
                    vec![
                        cell_num(-2.0 * ll_gen_scaled, 3),
                        cell_num(pl_chi2, 3),
                        cell_num(pl_df, 0),
                        cell_p(chi2_upper_p(pl_chi2, pl_df.max(1.0))),
                    ],
                ],
            )?;
            pl_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(pl_tbl));
        }

        Ok(output)
    }
}

// ===========================================================================
// 4. glm.probit (Dose-Response with ED10–ED95 Fieller Fiducial CI)
// ===========================================================================

/// SPSS `PROBIT` dose-response procedure computing ED10–ED95 / LD50 with Fieller CI.
pub struct ProbitProcedure;

impl StatisticalProcedure for ProbitProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "glm.probit".into(),
            name: "Probit Analysis".into(),
            category: ProcedureCategory::Regression,
            description: "Dose-response Probit/Logit analysis with ED10–ED95 (LD50) estimates and Fieller fiducial confidence limits.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let resp = params.require_string("response_var")?;
        let cov = params.require_string("dose_var")?;
        dataset.require_numeric(resp)?;
        dataset.require_numeric(cov)?;
        if let Some(tot) = params.get_string("total_var").filter(|s| !s.is_empty()) {
            dataset.require_numeric(tot)?;
        }
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let resp_var = params.require_string("response_var")?.to_string();
        let total_var = params
            .get_string("total_var")
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let dose_var = params.require_string("dose_var")?.to_string();
        let transform = params
            .get_string("transform")
            .unwrap_or("none")
            .to_ascii_lowercase();
        let model = params
            .get_string("model")
            .unwrap_or("probit")
            .to_ascii_lowercase();
        let conf = params
            .get_f64("confidence_level")
            .unwrap_or(ctx.confidence_level)
            .clamp(0.5, 0.9999);
        let inc_um = include_user_missing(ctx);

        let r_col = dataset.extract_valid_f64(&resp_var, inc_um, false)?;
        let n_col = match &total_var {
            Some(tv) => Some(dataset.extract_valid_f64(tv, inc_um, false)?),
            None => None,
        };
        let d_col = dataset.extract_valid_f64(&dose_var, inc_um, false)?;

        let partitions = partition_dataset(dataset)?;
        let _ = extract_glm_data;

        let mut output = ProcedureOutput::new("glm.probit", "Probit Analysis");
        output.push_item(OutputItem::Title(format!(
            "Probit Analysis ({model}, transform={transform})"
        )));

        for split in &partitions {
            check_cancelled(ctx)?;
            let mut rs = Vec::new();
            let mut ns = Vec::new();
            let mut xs = Vec::new();
            for &row_i in &split.row_indices {
                let (Some(Some(rv)), Some(Some(dv))) = (r_col.get(row_i), d_col.get(row_i)) else {
                    continue;
                };
                let nv = n_col
                    .as_ref()
                    .and_then(|c| c.get(row_i))
                    .and_then(|v| *v)
                    .unwrap_or(1.0);
                if !rv.is_finite() || !dv.is_finite() || nv <= 0.0 || *rv < 0.0 || *rv > nv {
                    continue;
                }
                let x_t = match transform.as_str() {
                    "log10" if *dv > 0.0 => dv.log10(),
                    "ln" | "natural_log" if *dv > 0.0 => dv.ln(),
                    "none" => *dv,
                    _ => continue,
                };
                rs.push(*rv);
                ns.push(nv);
                xs.push(x_t);
            }

            if xs.len() < 3 {
                output.push_item(OutputItem::Warning(
                    "Insufficient valid dose-response records.".into(),
                ));
                continue;
            }

            // IRLS for Probit or Logit on binomial counts (r_i out of n_i)
            let mut b0 = 0.0_f64;
            let mut b1 = 0.1_f64;
            let mut cov = DMatrix::<f64>::identity(2, 2);

            for _ in 0..60 {
                let mut g0 = 0.0;
                let mut g1 = 0.0;
                let mut i00 = 1e-6;
                let mut i01 = 0.0;
                let mut i11 = 1e-6;

                for k in 0..xs.len() {
                    let eta = b0 + b1 * xs[k];
                    let (pi, deriv) = if model == "logit" {
                        let p = sigmoid(eta).clamp(1e-10, 1.0 - 1e-10);
                        (p, p * (1.0 - p))
                    } else {
                        let p = normal_cdf(eta).clamp(1e-10, 1.0 - 1e-10);
                        (p, normal_pdf(eta).max(1e-10))
                    };
                    let var = (pi * (1.0 - pi)).max(1e-10);
                    let score = (rs[k] - ns[k] * pi) * (deriv / var);
                    let wt = ns[k] * (deriv * deriv / var);
                    g0 += score;
                    g1 += score * xs[k];
                    i00 += wt;
                    i01 += wt * xs[k];
                    i11 += wt * xs[k] * xs[k];
                }
                let info = DMatrix::from_row_slice(2, 2, &[i00, i01, i01, i11]);
                let Some(inv) = safe_inverse_spd(&info) else {
                    break;
                };
                let step = &inv * DVector::from_row_slice(&[g0, g1]);
                b0 += step[0].clamp(-2.0, 2.0);
                b1 += step[1].clamp(-2.0, 2.0);
                cov = inv;
                if step.norm() < 1e-8 {
                    break;
                }
            }

            let se0 = cov[(0, 0)].max(0.0).sqrt();
            let se1 = cov[(1, 1)].max(0.0).sqrt();

            // Goodness-of-Fit Pearson Chi-Square
            let mut pearson = 0.0;
            for k in 0..xs.len() {
                let eta = b0 + b1 * xs[k];
                let pi = if model == "logit" {
                    sigmoid(eta)
                } else {
                    normal_cdf(eta)
                }
                .clamp(1e-10, 1.0 - 1e-10);
                let exp_r = ns[k] * pi;
                let exp_f = ns[k] * (1.0 - pi);
                if exp_r > 0.0 && exp_f > 0.0 {
                    pearson +=
                        (rs[k] - exp_r).powi(2) / exp_r + ((ns[k] - rs[k]) - exp_f).powi(2) / exp_f;
                }
            }
            let df_gof = (xs.len().saturating_sub(2)) as f64;

            let mut par_tbl = PivotTable::new_simple_2d(
                title_with_split("Parameter Estimates", split),
                "Parameter",
                vec!["Intercept".into(), dose_var.clone()],
                "Estimates",
                vec![
                    "Estimate".into(),
                    "Std. Error".into(),
                    "Z".into(),
                    "Sig.".into(),
                ],
                vec![
                    vec![
                        cell_num(b0, 4),
                        cell_num(se0, 4),
                        cell_num(b0 / se0.max(1e-12), 3),
                        cell_p(2.0 * (1.0 - normal_cdf((b0 / se0.max(1e-12)).abs()))),
                    ],
                    vec![
                        cell_num(b1, 4),
                        cell_num(se1, 4),
                        cell_num(b1 / se1.max(1e-12), 3),
                        cell_p(2.0 * (1.0 - normal_cdf((b1 / se1.max(1e-12)).abs()))),
                    ],
                ],
            )?;
            par_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(par_tbl));

            let mut gof_tbl = PivotTable::new_simple_2d(
                title_with_split("Chi-Square Tests (Goodness-of-Fit)", split),
                "Test",
                vec!["Pearson Goodness-of-Fit".into()],
                "Statistics",
                vec!["Chi-Square".into(), "df".into(), "Sig.".into()],
                vec![vec![
                    cell_num(pearson, 3),
                    cell_num(df_gof, 0),
                    cell_p(chi2_upper_p(pearson, df_gof.max(1.0))),
                ]],
            )?;
            gof_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(gof_tbl));

            // Effective Doses ED10, ED25, ED50 (LD50), ED75, ED90, ED95 + Fieller fiducial CI
            let zc = z_crit(conf);
            let inv_t = |x: f64| -> f64 {
                match transform.as_str() {
                    "log10" => 10.0_f64.powf(x),
                    "ln" | "natural_log" => x.exp(),
                    _ => x,
                }
            };
            let probs_ed: [f64; 6] = [0.10, 0.25, 0.50, 0.75, 0.90, 0.95];
            let mut ed_rows = Vec::new();
            let mut ed_mat = Vec::new();
            let v00 = cov[(0, 0)];
            let v01 = cov[(0, 1)];
            let v11 = cov[(1, 1)];

            for &p_ed in &probs_ed {
                let zp = if model == "logit" {
                    (p_ed / (1.0 - p_ed)).ln()
                } else {
                    normal_inv_cdf(p_ed)
                };
                if b1.abs() <= 1e-12 {
                    ed_rows.push(format!("ED{:.0}", p_ed * 100.0));
                    ed_mat.push(vec![
                        CellValue::Missing,
                        CellValue::Missing,
                        CellValue::Missing,
                    ]);
                    continue;
                }
                let x_hat = (zp - b0) / b1;
                let g = (zc * zc * v11) / (b1 * b1);
                let (lo_opt, hi_opt) = if g < 1.0 {
                    let center = x_hat + (g / (1.0 - g)) * (x_hat + v01 / v11.max(1e-18));
                    let inner = (v00 + 2.0 * x_hat * v01 + x_hat * x_hat * v11)
                        - g * (v00 - v01 * v01 / v11.max(1e-18));
                    let half = (zc / (b1.abs() * (1.0 - g))) * inner.max(0.0).sqrt();
                    (Some(inv_t(center - half)), Some(inv_t(center + half)))
                } else {
                    (None, None)
                };
                ed_rows.push(format!("ED{:.0}", p_ed * 100.0));
                ed_mat.push(vec![
                    cell_num(inv_t(x_hat), 4),
                    cell_opt_num(lo_opt, 4),
                    cell_opt_num(hi_opt, 4),
                ]);
            }

            let mut ed_tbl = PivotTable::new_simple_2d(
                title_with_split(
                    &format!("Confidence Limits ({:.0}% Fieller)", conf * 100.0),
                    split,
                ),
                "Probability",
                ed_rows,
                "Dose",
                vec![
                    "Estimate".into(),
                    "Lower Bound".into(),
                    "Upper Bound".into(),
                ],
                ed_mat,
            )?;
            ed_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(ed_tbl));
        }

        Ok(output)
    }
}
