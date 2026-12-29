//! Missing Value Analysis & Multiple Imputation:
//! - `addons.mva` (Univariate Stats, Separate Variance t-Tests, Tabulated Patterns, EM Mean/Cov, Little's MCAR Test)
//! - `addons.multiple_imputation` (FCS/MICE PMM+Linear & Monotone, m=5, `Imputation_` variable)
//! - `pool_rubins_rules` (Pooled Q-bar, Within/Between/Total Var, FMI, RVI, Barnard-Rubin df)

use indexmap::IndexMap;
use nalgebra::{DMatrix, DVector};
use polars::prelude::{Column, DataFrame, NamedFrom, PlSmallStr, Series};
use rand::RngExt;
use rand_distr::{Distribution, Normal};
use stat_base::common::{
    cell_int, cell_num, cell_p, cell_pct, check_cancelled, chi2_upper_p, extract_weights,
    include_user_missing, partition_dataset, require_numeric_vars, t_two_tailed_p,
    title_with_split,
};
use stat_core::prelude::{
    CellValue, Dataset, DatasetParts, ExecutionContext, MeasureLevel, OutputItem, PivotTable,
    ProcedureCategory, ProcedureMetadata, ProcedureOutput, ProcedureParams, SplitFileConfig,
    StatError, StatResult, StatisticalProcedure, VariableMetadata,
};

use crate::common::{make_rng, safe_inv, slice_mean, slice_var, solve_ridge};

// ===========================================================================
// Rubin's Rules Pooling Helper
// ===========================================================================

/// Pooled parameter summary computed via Rubin's Rules (with Barnard-Rubin df).
#[derive(Debug, Clone)]
pub struct RubinPoolResult {
    /// Pooled estimate $\bar{Q} = \frac{1}{m}\sum Q_i$.
    pub pooled_estimate: f64,
    /// Within-imputation variance $\bar{U} = \frac{1}{m}\sum U_i$.
    pub within_variance: f64,
    /// Between-imputation variance $B = \frac{1}{m-1}\sum (Q_i - \bar{Q})^2$.
    pub between_variance: f64,
    /// Total variance $T = \bar{U} + (1 + 1/m) B$.
    pub total_variance: f64,
    /// Pooled standard error $\sqrt{T}$.
    pub pooled_se: f64,
    /// Relative Increase in Variance (RVI).
    pub rvi: f64,
    /// Fraction of Missing Information (FMI).
    pub fmi: f64,
    /// Barnard-Rubin adjusted degrees of freedom.
    pub df_barnard_rubin: f64,
}

/// Pools `m` imputed parameter estimates `estimates` and their sampling variances `variances`
/// using Rubin's Rules and Barnard-Rubin (1999) finite-sample degrees of freedom.
pub fn pool_rubins_rules(
    estimates: &[f64],
    variances: &[f64],
    complete_df: f64,
) -> RubinPoolResult {
    let m = estimates.len().min(variances.len()).max(1);
    let mf = m as f64;
    let q_bar = estimates.iter().take(m).sum::<f64>() / mf;
    let u_bar = variances.iter().take(m).sum::<f64>() / mf;
    let b = if m > 1 {
        estimates
            .iter()
            .take(m)
            .map(|&q| (q - q_bar).powi(2))
            .sum::<f64>()
            / (mf - 1.0)
    } else {
        0.0
    };
    let t_var = (u_bar + (1.0 + 1.0 / mf) * b).max(0.0);
    let rvi = if u_bar > 1e-15 {
        ((1.0 + 1.0 / mf) * b) / u_bar
    } else {
        0.0
    };
    let df_old = if m > 1 && rvi > 1e-12 {
        (mf - 1.0) * (1.0 + 1.0 / rvi).powi(2)
    } else {
        1e6
    };
    let df_com = complete_df.max(1.0);
    let lambda = if t_var > 1e-15 {
        ((1.0 + 1.0 / mf) * b) / t_var
    } else {
        0.0
    };
    let df_obs = ((df_com + 1.0) / (df_com + 3.0)) * df_com * (1.0 - lambda).max(1e-6);
    let df_br = (df_old * df_obs) / (df_old + df_obs).max(1e-12);
    let fmi = (rvi + 2.0 / (df_br + 3.0)) / (rvi + 1.0);

    RubinPoolResult {
        pooled_estimate: q_bar,
        within_variance: u_bar,
        between_variance: b,
        total_variance: t_var,
        pooled_se: t_var.sqrt(),
        rvi,
        fmi: fmi.clamp(0.0, 1.0),
        df_barnard_rubin: df_br,
    }
}

// ===========================================================================
// 1. MISSING VALUE ANALYSIS (`addons.mva`)
// ===========================================================================

/// Missing Value Analysis (`addons.mva`).
pub struct MvaProcedure;

impl StatisticalProcedure for MvaProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.mva".into(),
            name: "Missing Value Analysis (MVA)".into(),
            category: ProcedureCategory::MissingValueAnalysis,
            description: "Univariate missingness, separate variance t-tests, tabulated patterns, EM estimation, and Little's MCAR test.".into(),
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
                reason: "MVA requires at least 2 numeric variables".into(),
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
        let p = vars.len();
        let max_iter = params.get_i64("max_iter").unwrap_or(100).clamp(10, 500) as usize;

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;

        let mut cols = Vec::with_capacity(p);
        for v in &vars {
            cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }

        let mut output = ProcedureOutput::new("addons.mva", "Missing Value Analysis");

        for split in &partitions {
            check_cancelled(ctx)?;
            let mut rows_mat: Vec<Vec<Option<f64>>> = Vec::new();
            for &r in &split.row_indices {
                if weights_full.get(r).copied().unwrap_or(0.0) <= 0.0 {
                    continue;
                }
                let row: Vec<Option<f64>> = cols
                    .iter()
                    .map(|c| c.get(r).and_then(|v| *v).filter(|v| v.is_finite()))
                    .collect();
                if row.iter().any(Option::is_some) {
                    rows_mat.push(row);
                }
            }
            let n = rows_mat.len();
            if n < 3 {
                continue;
            }

            // 1. Univariate Statistics
            let mut uni_rows = Vec::with_capacity(p);
            for j in 0..p {
                let valid: Vec<f64> = rows_mat.iter().filter_map(|r| r[j]).collect();
                let n_val = valid.len();
                let n_mis = n - n_val;
                uni_rows.push(vec![
                    cell_int(n_val as i64),
                    cell_num(slice_mean(&valid), 4),
                    cell_num(slice_var(&valid).sqrt(), 4),
                    cell_int(n_mis as i64),
                    cell_pct(100.0 * (n_mis as f64) / (n as f64), 1),
                ]);
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Univariate Statistics", split),
                "Variable",
                vars.clone(),
                "Statistics",
                vec![
                    "Valid N".into(),
                    "Mean".into(),
                    "Std. Deviation".into(),
                    "Missing Count".into(),
                    "Missing %".into(),
                ],
                uni_rows,
            )?));

            // 2. Separate Variance t-Tests (for variables with >= 2 missing & >= 2 present)
            let mut sv_labels = Vec::new();
            let mut sv_rows = Vec::new();
            for mis_j in 0..p {
                let n_mis = rows_mat.iter().filter(|r| r[mis_j].is_none()).count();
                if n_mis < 2 || (n - n_mis) < 2 {
                    continue;
                }
                for obs_k in 0..p {
                    if obs_k == mis_j {
                        continue;
                    }
                    let present_vals: Vec<f64> = rows_mat
                        .iter()
                        .filter(|r| r[mis_j].is_some())
                        .filter_map(|r| r[obs_k])
                        .collect();
                    let missing_vals: Vec<f64> = rows_mat
                        .iter()
                        .filter(|r| r[mis_j].is_none())
                        .filter_map(|r| r[obs_k])
                        .collect();
                    if present_vals.len() < 2 || missing_vals.len() < 2 {
                        continue;
                    }
                    let m1 = slice_mean(&present_vals);
                    let m2 = slice_mean(&missing_vals);
                    let v1 = slice_var(&present_vals);
                    let v2 = slice_var(&missing_vals);
                    let n1 = present_vals.len() as f64;
                    let n2 = missing_vals.len() as f64;
                    let se = (v1 / n1 + v2 / n2).sqrt().max(1e-12);
                    let t = (m1 - m2) / se;
                    let df_num = (v1 / n1 + v2 / n2).powi(2);
                    let df_den = ((v1 / n1).powi(2) / (n1 - 1.0) + (v2 / n2).powi(2) / (n2 - 1.0))
                        .max(1e-12);
                    let df = (df_num / df_den).max(1.0);
                    let pval = t_two_tailed_p(t, df);
                    sv_labels.push(format!("{} missing -> {}", vars[mis_j], vars[obs_k]));
                    sv_rows.push(vec![
                        cell_num(m1, 3),
                        cell_num(m2, 3),
                        cell_num(t, 3),
                        cell_num(df, 1),
                        cell_p(pval),
                    ]);
                }
            }
            if !sv_rows.is_empty() {
                output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                    title_with_split("Separate Variance t Tests", split),
                    "Missing Indicator -> Target",
                    sv_labels,
                    "Statistics",
                    vec![
                        "Mean (Present)".into(),
                        "Mean (Missing)".into(),
                        "t".into(),
                        "df".into(),
                        "Sig. (2-tailed)".into(),
                    ],
                    sv_rows,
                )?));
            }

            // 3. Tabulated Patterns
            let mut pat_counts: IndexMap<Vec<bool>, usize> = IndexMap::new();
            for row in &rows_mat {
                let pat: Vec<bool> = row.iter().map(Option::is_some).collect();
                *pat_counts.entry(pat).or_insert(0) += 1;
            }
            let mut pat_list: Vec<(Vec<bool>, usize)> = pat_counts.into_iter().collect();
            pat_list.sort_by_key(|a| std::cmp::Reverse(a.1));
            let mut pat_lbls = Vec::new();
            let mut pat_rows = Vec::new();
            for (idx, (pat, cnt)) in pat_list.iter().take(20).enumerate() {
                pat_lbls.push(format!("Pattern {}", idx + 1));
                let mut r: Vec<CellValue> = pat
                    .iter()
                    .map(|&ok| {
                        CellValue::Text(if ok {
                            "Present".into()
                        } else {
                            "Missing".into()
                        })
                    })
                    .collect();
                r.push(cell_int(*cnt as i64));
                pat_rows.push(r);
            }
            let mut pat_cols = vars.clone();
            pat_cols.push("Cases".into());
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Tabulated Patterns", split),
                "Pattern",
                pat_lbls,
                "Variables",
                pat_cols,
                pat_rows,
            )?));

            // 4. EM Algorithm for Multivariate Normal Mean & Covariance
            let (em_mu, em_sigma) = run_mvn_em(&rows_mat, max_iter, ctx)?;

            let mu_rows: Vec<Vec<CellValue>> =
                (0..p).map(|j| vec![cell_num(em_mu[j], 4)]).collect();
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("EM Means", split),
                "Variable",
                vars.clone(),
                "EM",
                vec!["Mean".into()],
                mu_rows,
            )?));

            let mut cov_rows = Vec::with_capacity(p);
            for i in 0..p {
                cov_rows.push((0..p).map(|j| cell_num(em_sigma[(i, j)], 4)).collect());
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("EM Covariances", split),
                "Variable",
                vars.clone(),
                "Variable",
                vars.clone(),
                cov_rows,
            )?));

            // 5. Little's MCAR Test: d^2 = sum_j n_j (ybar_j - mu_j)^T Sigma_j^{-1} (ybar_j - mu_j)
            let mut pattern_rows: IndexMap<Vec<usize>, Vec<usize>> = IndexMap::new();
            for (i, row) in rows_mat.iter().enumerate() {
                let obs_idx: Vec<usize> = (0..p).filter(|&j| row[j].is_some()).collect();
                if !obs_idx.is_empty() {
                    pattern_rows.entry(obs_idx).or_default().push(i);
                }
            }
            let mut d2 = 0.0_f64;
            let mut sum_pj = 0usize;
            for (obs_idx, r_idxs) in &pattern_rows {
                let pj = obs_idx.len();
                let nj = r_idxs.len() as f64;
                sum_pj += pj;
                let mut diff = DVector::<f64>::zeros(pj);
                for (a, &col_a) in obs_idx.iter().enumerate() {
                    let mean_a = r_idxs
                        .iter()
                        .filter_map(|&ri| rows_mat[ri][col_a])
                        .sum::<f64>()
                        / nj;
                    diff[a] = mean_a - em_mu[col_a];
                }
                let sig_j = DMatrix::from_fn(pj, pj, |a, b| em_sigma[(obs_idx[a], obs_idx[b])]);
                if let Some(inv_j) = safe_inv(&sig_j) {
                    let q = (diff.transpose() * inv_j * &diff)[(0, 0)];
                    if q.is_finite() && q > 0.0 {
                        d2 += nj * q;
                    }
                }
            }
            let df_mcar = sum_pj.saturating_sub(p);
            let p_mcar = if df_mcar > 0 {
                chi2_upper_p(d2, df_mcar as f64)
            } else {
                1.0
            };

            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Little's MCAR Test", split),
                "Test",
                vec!["Little's MCAR Test".into()],
                "Statistics",
                vec!["Chi-Square".into(), "DF".into(), "Sig.".into()],
                vec![vec![
                    cell_num(d2, 3),
                    cell_int(df_mcar as i64),
                    cell_p(p_mcar),
                ]],
            )?));
        }

        Ok(output)
    }
}

fn run_mvn_em(
    rows: &[Vec<Option<f64>>],
    max_iter: usize,
    ctx: &ExecutionContext,
) -> StatResult<(DVector<f64>, DMatrix<f64>)> {
    let n = rows.len();
    let p = rows[0].len();
    // Initialize with available-case means and diagonal variances
    let mut mu = DVector::<f64>::zeros(p);
    let mut sigma = DMatrix::<f64>::identity(p, p);
    for j in 0..p {
        let vals: Vec<f64> = rows.iter().filter_map(|r| r[j]).collect();
        mu[j] = slice_mean(&vals);
        sigma[(j, j)] = slice_var(&vals).max(1e-4);
    }

    let nf = n as f64;
    for _ in 0..max_iter {
        check_cancelled(ctx)?;
        let mut sum_x = DVector::<f64>::zeros(p);
        let mut sum_xx = DMatrix::<f64>::zeros(p, p);

        for row in rows {
            let obs: Vec<usize> = (0..p).filter(|&j| row[j].is_some()).collect();
            let mis: Vec<usize> = (0..p).filter(|&j| row[j].is_none()).collect();
            let mut x_hat = mu.clone();
            for &j in &obs {
                if let Some(v) = row[j] {
                    x_hat[j] = v;
                }
            }
            let mut cond_cov = DMatrix::<f64>::zeros(p, p);
            if !mis.is_empty() && !obs.is_empty() {
                let s_oo = DMatrix::from_fn(obs.len(), obs.len(), |a, b| sigma[(obs[a], obs[b])]);
                let s_mo = DMatrix::from_fn(mis.len(), obs.len(), |a, b| sigma[(mis[a], obs[b])]);
                let s_mm = DMatrix::from_fn(mis.len(), mis.len(), |a, b| sigma[(mis[a], mis[b])]);
                let diff_o = DVector::from_fn(obs.len(), |a, _| x_hat[obs[a]] - mu[obs[a]]);
                if let Some(s_oo_inv) = safe_inv(&s_oo) {
                    let gain = &s_mo * &s_oo_inv;
                    let delta = &gain * diff_o;
                    for (a, &mj) in mis.iter().enumerate() {
                        x_hat[mj] = mu[mj] + delta[a];
                    }
                    let c_mm = &s_mm - &gain * s_mo.transpose();
                    for (a, &ma) in mis.iter().enumerate() {
                        for (b, &mb) in mis.iter().enumerate() {
                            cond_cov[(ma, mb)] = c_mm[(a, b)];
                        }
                    }
                }
            } else if !mis.is_empty() {
                for &ma in &mis {
                    for &mb in &mis {
                        cond_cov[(ma, mb)] = sigma[(ma, mb)];
                    }
                }
            }
            sum_x += &x_hat;
            sum_xx += &x_hat * x_hat.transpose() + cond_cov;
        }

        let new_mu = sum_x / nf;
        let mut new_sigma = (sum_xx / nf) - &new_mu * new_mu.transpose();
        // Ensure symmetric positive definite floor
        new_sigma = (&new_sigma + new_sigma.transpose()) * 0.5;
        for j in 0..p {
            new_sigma[(j, j)] = new_sigma[(j, j)].max(1e-6);
        }

        let diff = (&new_mu - &mu).norm() + (&new_sigma - &sigma).norm();
        mu = new_mu;
        sigma = new_sigma;
        if diff < 1e-6 {
            break;
        }
    }

    Ok((mu, sigma))
}

// ===========================================================================
// 2. MULTIPLE IMPUTATION (`addons.multiple_imputation`)
// ===========================================================================

/// Multiple Imputation (FCS / MICE & Monotone) (`addons.multiple_imputation`).
pub struct MultipleImputationProcedure;

impl StatisticalProcedure for MultipleImputationProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.multiple_imputation".into(),
            name: "Multiple Imputation (FCS / MICE)".into(),
            category: ProcedureCategory::MultipleImputation,
            description: "Fully Conditional Specification (MICE) & Monotone multiple imputation creating Imputation_ (0..m) and Rubin's Rules pooled summary.".into(),
            version: "1.0.0".into(),
            supports_split_file: false,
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
        let p = vars.len();
        let m_imp = params.get_i64("n_imputations").unwrap_or(5).clamp(1, 20) as usize;
        let max_iter = params.get_i64("max_iter").unwrap_or(10).clamp(1, 50) as usize;
        let use_pmm = params.get_bool("pmm").unwrap_or(true);
        let method = params
            .get_string("method")
            .unwrap_or("fcs")
            .to_ascii_lowercase();
        let replace_active = params.get_bool("replace_active").unwrap_or(true);

        let inc_um = include_user_missing(ctx);
        let n = dataset.row_count();
        if n < 3 {
            return Err(StatError::EmptyDataset);
        }

        let mut raw_cols = Vec::with_capacity(p);
        for v in &vars {
            raw_cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }

        let mut rng = make_rng(ctx.random_seed);
        let std_norm =
            Normal::new(0.0, 1.0).map_err(|e| StatError::ComputationError(e.to_string()))?;

        // Track observed indices and missing indices per variable
        let mut obs_mask: Vec<Vec<bool>> = vec![vec![false; n]; p];
        let mut init_means = vec![0.0_f64; p];
        let mut init_sds = vec![1.0_f64; p];
        for j in 0..p {
            let mut vals = Vec::new();
            for i in 0..n {
                if let Some(v) = raw_cols[j][i].filter(|v| v.is_finite()) {
                    obs_mask[j][i] = true;
                    vals.push(v);
                }
            }
            init_means[j] = slice_mean(&vals);
            init_sds[j] = slice_var(&vals).sqrt().max(1e-6);
        }

        // Order variables by increasing missingness for Monotone / FCS stability
        let mut var_order: Vec<usize> = (0..p).collect();
        var_order.sort_by_key(|&j| obs_mask[j].iter().filter(|&&o| !o).count());

        let mut imputed_sets: Vec<Vec<Vec<f64>>> = Vec::with_capacity(m_imp);
        let n_sweeps = if method == "monotone" { 1 } else { max_iter };

        for _imp in 0..m_imp {
            check_cancelled(ctx)?;
            // Initialize missing cells by random draw from observed values
            let mut mat = vec![vec![0.0_f64; n]; p];
            for j in 0..p {
                let obs_vals: Vec<f64> = (0..n)
                    .filter(|&i| obs_mask[j][i])
                    .filter_map(|i| raw_cols[j][i])
                    .collect();
                for i in 0..n {
                    if obs_mask[j][i] {
                        mat[j][i] = raw_cols[j][i].unwrap_or(init_means[j]);
                    } else if !obs_vals.is_empty() {
                        mat[j][i] = obs_vals[rng.random_range(0..obs_vals.len())];
                    } else {
                        mat[j][i] = init_means[j];
                    }
                }
            }

            // FCS / Monotone sweeps
            for _sweep in 0..n_sweeps {
                for &target in &var_order {
                    let obs_i: Vec<usize> = (0..n).filter(|&i| obs_mask[target][i]).collect();
                    let mis_i: Vec<usize> = (0..n).filter(|&i| !obs_mask[target][i]).collect();
                    if mis_i.is_empty() || obs_i.len() < 3 {
                        continue;
                    }
                    let preds: Vec<usize> = (0..p).filter(|&j| j != target).collect();
                    let k = preds.len();
                    let x_obs = DMatrix::from_fn(obs_i.len(), k + 1, |r, c| {
                        if c == 0 {
                            1.0
                        } else {
                            mat[preds[c - 1]][obs_i[r]]
                        }
                    });
                    let y_obs = DVector::from_fn(obs_i.len(), |r, _| mat[target][obs_i[r]]);
                    let beta = solve_ridge(&x_obs, &y_obs, 1e-4)
                        .unwrap_or_else(|| DVector::from_element(k + 1, init_means[target]));
                    let fitted_obs = &x_obs * &beta;
                    let res_obs = &y_obs - &fitted_obs;
                    let df = (obs_i.len().saturating_sub(k + 1)).max(1) as f64;
                    let resid_sd = (res_obs.dot(&res_obs) / df).sqrt();

                    for &mi in &mis_i {
                        let mut pred = beta[0];
                        for (c, &pj) in preds.iter().enumerate() {
                            pred += beta[c + 1] * mat[pj][mi];
                        }
                        if use_pmm {
                            // Predictive Mean Matching: pick randomly among 5 closest observed fitted values
                            let mut dists: Vec<(f64, usize)> = obs_i
                                .iter()
                                .enumerate()
                                .map(|(pos, &oi)| ((fitted_obs[pos] - pred).abs(), oi))
                                .collect();
                            dists.sort_by(|a, b| a.0.total_cmp(&b.0));
                            let donor_k = dists.len().min(5);
                            let chosen = dists[rng.random_range(0..donor_k)].1;
                            mat[target][mi] = mat[target][chosen];
                        } else {
                            mat[target][mi] = pred + resid_sd * std_norm.sample(&mut rng);
                        }
                    }
                }
            }
            imputed_sets.push(mat);
        }

        // Pool means across m imputations using Rubin's Rules
        let mut pool_rows = Vec::with_capacity(p);
        for j in 0..p {
            let ests: Vec<f64> = imputed_sets.iter().map(|s| slice_mean(&s[j])).collect();
            let vars_s: Vec<f64> = imputed_sets
                .iter()
                .map(|s| slice_var(&s[j]) / (n as f64))
                .collect();
            let pooled = pool_rubins_rules(&ests, &vars_s, (n - 1) as f64);
            let n_mis = obs_mask[j].iter().filter(|&&o| !o).count();
            pool_rows.push(vec![
                cell_int(n_mis as i64),
                cell_num(pooled.pooled_estimate, 4),
                cell_num(pooled.pooled_se, 4),
                cell_num(pooled.within_variance, 5),
                cell_num(pooled.between_variance, 5),
                cell_num(pooled.fmi, 4),
                cell_num(pooled.rvi, 4),
                cell_num(pooled.df_barnard_rubin, 1),
            ]);
        }

        let mut output = ProcedureOutput::new("addons.multiple_imputation", "Multiple Imputation");
        output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
            "Imputation Specifications",
            "Property",
            vec![
                "Method".into(),
                "Imputations (m)".into(),
                "Model Type".into(),
            ],
            "Value",
            vec!["Setting".into()],
            vec![
                vec![CellValue::Text(if method == "monotone" {
                    "Monotone".into()
                } else {
                    "Fully Conditional Specification (MICE)".into()
                })],
                vec![cell_int(m_imp as i64)],
                vec![CellValue::Text(if use_pmm {
                    "Predictive Mean Matching (PMM)".into()
                } else {
                    "Linear Regression".into()
                })],
            ],
        )?));

        output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
            "Pooled Summary (Rubin's Rules)",
            "Variable",
            vars.clone(),
            "Pooled Statistics",
            vec![
                "Imputed Values".into(),
                "Pooled Mean".into(),
                "Pooled SE".into(),
                "Within Var".into(),
                "Between Var".into(),
                "FMI".into(),
                "RVI".into(),
                "Barnard-Rubin df".into(),
            ],
            pool_rows,
        )?));

        // Build stacked dataset with `Imputation_` = 0 (Original), 1..=m (Imputed)
        if replace_active {
            let total_rows = n * (m_imp + 1);
            let mut imp_col: Vec<Option<f64>> = Vec::with_capacity(total_rows);
            for imp_id in 0..=m_imp {
                for _ in 0..n {
                    imp_col.push(Some(imp_id as f64));
                }
            }
            let mut cols: Vec<Column> = vec![Column::from(Series::new(
                PlSmallStr::from("Imputation_"),
                imp_col,
            ))];
            let mut meta_map: IndexMap<String, VariableMetadata> = IndexMap::new();
            let mut imp_meta = VariableMetadata::new_numeric("Imputation_")?;
            imp_meta.decimals = 0;
            imp_meta.label = Some("Imputation Number".into());
            imp_meta.measure = MeasureLevel::Nominal;
            meta_map.insert("Imputation_".into(), imp_meta);

            for (j, v) in vars.iter().enumerate() {
                let mut stacked: Vec<Option<f64>> = Vec::with_capacity(total_rows);
                // Imputation 0: original data
                stacked.extend_from_slice(&raw_cols[j]);
                // Imputations 1..=m: 100% filled
                for set in &imputed_sets {
                    for &val in &set[j] {
                        stacked.push(Some(val));
                    }
                }
                cols.push(Column::from(Series::new(
                    PlSmallStr::from(v.as_str()),
                    stacked,
                )));
                let meta = match dataset.get_variable(v).cloned() {
                    Some(m) => m,
                    None => VariableMetadata::new_numeric(v)?,
                };
                meta_map.insert(v.clone(), meta);
            }
            let df = DataFrame::new(total_rows, cols)?;
            let stacked_ds = Dataset::from_parts(DatasetParts {
                name: dataset.name.clone(),
                file_path: dataset.file_path.clone(),
                df,
                variables: meta_map,
                multiple_response_sets: IndexMap::new(),
                weight_variable: None,
                filter_variable: None,
                split_file: SplitFileConfig::Off,
                custom_attributes: IndexMap::new(),
            })?;
            *dataset = stacked_ds;
            output.push_item(OutputItem::Notes(vec![(
                "Output Dataset".into(),
                format!("Stacked {m_imp} imputations with Imputation_ (0..{m_imp}), total {total_rows} rows."),
            )]));
        }

        Ok(output)
    }
}
