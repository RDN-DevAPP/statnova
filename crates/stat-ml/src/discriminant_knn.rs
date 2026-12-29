//! Discriminant Analysis & K-Nearest Neighbors:
//! - `ml.discriminant` (LDA & QDA, Enter/Stepwise Wilks, Box's M, Canonical Functions, Fisher, LOO-CV)
//! - `ml.knn` (Classification & Regression, Min-Max norm, Auto-k V-Fold CV, LOO Predictor Importance, Peers)

use indexmap::IndexMap;
use nalgebra::{DMatrix, DVector};
use rand::seq::SliceRandom;
use serde_json::json;
use stat_base::common::{
    cell_int, cell_num, cell_p, cell_pct, check_cancelled, chi2_upper_p, extract_category_column,
    extract_weights, f_upper_p, include_user_missing, partition_dataset, require_numeric_vars,
    title_with_split, CategorySortKey,
};
use stat_core::prelude::{
    CellValue, ChartType, Dataset, ExecutionContext, MeasureLevel, OutputItem, PivotTable,
    ProcedureCategory, ProcedureMetadata, ProcedureOutput, ProcedureParams, StatError, StatResult,
    StatisticalProcedure,
};

use crate::common::{
    make_chart, make_rng, safe_inv_spd, safe_log_det, save_numeric_column, save_string_column,
    symmetric_eigen_sorted,
};

// ===========================================================================
// 1. DISCRIMINANT ANALYSIS (`ml.discriminant`)
// ===========================================================================

/// Discriminant Analysis (LDA & QDA) (`ml.discriminant`).
pub struct DiscriminantProcedure;

impl StatisticalProcedure for DiscriminantProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "ml.discriminant".into(),
            name: "Discriminant Analysis".into(),
            category: ProcedureCategory::Classify,
            description: "Linear (LDA) and Quadratic (QDA) Discriminant Analysis with Wilks' Lambda, Box's M, Canonical Functions, Fisher Functions, and LOO-CV.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let group_var = params.require_string("grouping_var")?;
        let indep_vars = params.require_string_list("independent_vars", true)?;
        dataset.require_variable(group_var)?;
        require_numeric_vars(dataset, indep_vars)?;
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let group_var = params.require_string("grouping_var")?.to_string();
        let all_indeps = params
            .require_string_list("independent_vars", true)?
            .to_vec();
        let use_qda = params
            .get_string("covariance_mode")
            .map(|s| {
                let l = s.to_ascii_lowercase();
                l == "separate" || l == "qda"
            })
            .unwrap_or(false);
        let use_stepwise = params
            .get_string("method")
            .map(|s| s.to_ascii_lowercase().contains("stepwise"))
            .unwrap_or(false);
        let equal_priors = params
            .get_string("priors")
            .map(|s| s.to_ascii_lowercase().contains("equal"))
            .unwrap_or(false);
        let do_loo = params.get_bool("leave_one_out").unwrap_or(true);
        let save_group = params.get_bool("save_predicted_group").unwrap_or(false);
        let save_scores = params.get_bool("save_scores").unwrap_or(false);
        let save_probs = params.get_bool("save_probabilities").unwrap_or(false);

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;

        let grp_col = extract_category_column(dataset, &group_var, inc_um)?;
        let mut x_cols = Vec::with_capacity(all_indeps.len());
        for v in &all_indeps {
            x_cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }

        let mut output = ProcedureOutput::new("ml.discriminant", "Discriminant Analysis");
        let mut save_rows_all = Vec::new();
        let mut save_grp_vals: Vec<String> = Vec::new();
        let mut save_scores_all: Vec<Vec<f64>> = Vec::new();
        let mut save_probs_all: Vec<Vec<f64>> = Vec::new();
        let mut max_funcs = 0usize;
        let mut max_groups = 0usize;

        for split in &partitions {
            check_cancelled(ctx)?;
            // Extract listwise valid cases
            let mut kept_rows = Vec::new();
            let mut raw_keys = Vec::new();
            let mut raw_x = Vec::new();
            let mut ws = Vec::new();

            for &r in &split.row_indices {
                let w = weights_full.get(r).copied().unwrap_or(0.0);
                if w <= 0.0 {
                    continue;
                }
                let Some(Some(gpair)) = grp_col.get(r) else {
                    continue;
                };
                let mut row_x = Vec::with_capacity(all_indeps.len());
                let mut ok = true;
                for col in &x_cols {
                    match col.get(r).and_then(|v| *v) {
                        Some(v) if v.is_finite() => row_x.push(v),
                        _ => {
                            ok = false;
                            break;
                        }
                    }
                }
                if ok {
                    kept_rows.push(r);
                    raw_keys.push(gpair.clone());
                    raw_x.push(row_x);
                    ws.push(w);
                }
            }

            let n = kept_rows.len();
            let mut distinct: IndexMap<CategorySortKey, String> = IndexMap::new();
            for (k, l) in &raw_keys {
                distinct.entry(k.clone()).or_insert_with(|| l.clone());
            }
            let mut sorted_g: Vec<(CategorySortKey, String)> = distinct.into_iter().collect();
            sorted_g.sort_by(|a, b| a.0.cmp(&b.0));
            let g_count = sorted_g.len();
            if g_count < 2 || n <= g_count + 1 {
                output.warnings.push(format!(
                    "{}: need at least 2 groups and sufficient cases (n={n}, groups={g_count}).",
                    split.label
                ));
                continue;
            }
            let g_labels: Vec<String> = sorted_g.iter().map(|(_, l)| l.clone()).collect();
            let y_idx: Vec<usize> = raw_keys
                .iter()
                .map(|(k, _)| sorted_g.iter().position(|(sk, _)| sk == k).unwrap_or(0))
                .collect();

            // Optional Stepwise Wilks' Lambda feature selection
            let selected_indices: Vec<usize> = if use_stepwise && all_indeps.len() > 1 {
                stepwise_wilks_select(&raw_x, &y_idx, &ws, g_count)
            } else {
                (0..all_indeps.len()).collect()
            };
            let indeps: Vec<String> = selected_indices
                .iter()
                .map(|&j| all_indeps[j].clone())
                .collect();
            let p = indeps.len();
            let x_data: Vec<Vec<f64>> = raw_x
                .iter()
                .map(|row| selected_indices.iter().map(|&j| row[j]).collect())
                .collect();

            // Compute group means, grand mean, W (within-groups SSCP), B (between-groups SSCP), group covs
            let stats = compute_discriminant_stats(&x_data, &y_idx, &ws, g_count, p);
            let w_sum = stats.w_sum;

            // 1. Group Statistics Table
            let mut gs_row_labels = Vec::new();
            let mut gs_rows = Vec::new();
            for g in 0..g_count {
                for j in 0..p {
                    gs_row_labels.push(format!("{} / {}", g_labels[g], indeps[j]));
                    let sd = stats.group_covs[g][(j, j)].max(0.0).sqrt();
                    gs_rows.push(vec![
                        cell_num(stats.group_means[g][j], 4),
                        cell_num(sd, 4),
                        cell_num(stats.group_w[g], 0),
                    ]);
                }
            }
            for j in 0..p {
                gs_row_labels.push(format!("Total / {}", indeps[j]));
                let sd = stats.total_cov[(j, j)].max(0.0).sqrt();
                gs_rows.push(vec![
                    cell_num(stats.grand_mean[j], 4),
                    cell_num(sd, 4),
                    cell_num(w_sum, 0),
                ]);
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Group Statistics", split),
                "Group / Variable",
                gs_row_labels,
                "Statistics",
                vec!["Mean".into(), "Std. Deviation".into(), "Valid N".into()],
                gs_rows,
            )?));

            // 2. Tests of Equality of Group Means (Wilks' Lambda, F)
            let df1 = (g_count - 1) as f64;
            let df2 = (w_sum - (g_count as f64)).max(1.0);
            let mut eq_rows = Vec::with_capacity(p);
            for j in 0..p {
                let w_jj = stats.w_sscp[(j, j)].max(0.0);
                let t_jj = (w_jj + stats.b_sscp[(j, j)]).max(1e-15);
                let lam = (w_jj / t_jj).clamp(0.0, 1.0);
                let f_val = if lam > 1e-15 {
                    ((1.0 - lam) / lam) * (df2 / df1)
                } else {
                    f64::NAN
                };
                let p_val = f_upper_p(f_val, df1, df2);
                eq_rows.push(vec![
                    cell_num(lam, 3),
                    cell_num(f_val, 3),
                    cell_int(df1 as i64),
                    cell_int(df2.round() as i64),
                    cell_p(p_val),
                ]);
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Tests of Equality of Group Means", split),
                "Variable",
                indeps.clone(),
                "Statistics",
                vec![
                    "Wilks' Lambda".into(),
                    "F".into(),
                    "df1".into(),
                    "df2".into(),
                    "Sig.".into(),
                ],
                eq_rows,
            )?));

            // 3. Box's Test of Equality of Covariance Matrices
            let (box_m, box_f, box_df1, box_df2, box_p) = compute_box_m(&stats, g_count, p);
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Box's Test of Equality of Covariance Matrices", split),
                "Statistic",
                vec![
                    "Box's M".into(),
                    "F Approx.".into(),
                    "df1".into(),
                    "df2".into(),
                    "Sig.".into(),
                ],
                "Value",
                vec!["Result".into()],
                vec![
                    vec![cell_num(box_m, 3)],
                    vec![cell_num(box_f, 3)],
                    vec![cell_num(box_df1, 1)],
                    vec![cell_num(box_df2, 1)],
                    vec![cell_p(box_p)],
                ],
            )?));

            // 4. Canonical Discriminant Functions: solve generalized eigenproblem B v = lambda W v
            // Transform via pooled within-group covariance S_p = W / (N - g):
            // Let S_p = U D U^T -> S_p^{-1/2} = U D^{-1/2} U^T
            let n_funcs = (g_count - 1).min(p).max(1);
            let (sp_eigs, sp_vecs) = symmetric_eigen_sorted(&stats.pooled_cov);
            let mut sp_inv_sqrt = DMatrix::<f64>::zeros(p, p);
            for k in 0..p {
                let s = 1.0 / sp_eigs[k].max(1e-6).sqrt();
                for i in 0..p {
                    for j in 0..p {
                        sp_inv_sqrt[(i, j)] += sp_vecs[(i, k)] * s * sp_vecs[(j, k)];
                    }
                }
            }
            let b_scaled = &stats.b_sscp / df2;
            let m_sym = &sp_inv_sqrt * &b_scaled * &sp_inv_sqrt;
            let (m_eigs, m_vecs) = symmetric_eigen_sorted(&m_sym);

            // Unstandardized canonical coefficients: A = S_p^{-1/2} * V_m (normalized so a^T S_p a = 1)
            let mut unstd_a = DMatrix::<f64>::zeros(p, n_funcs);
            let mut eig_vals = Vec::with_capacity(n_funcs);
            for k in 0..n_funcs {
                eig_vals.push(m_eigs[k].max(0.0));
                let v_k = m_vecs.column(k);
                let a_k = &sp_inv_sqrt * v_k;
                let norm = (a_k.transpose() * &stats.pooled_cov * &a_k)[(0, 0)]
                    .max(1e-12)
                    .sqrt();
                for i in 0..p {
                    unstd_a[(i, k)] = a_k[i] / norm;
                }
            }
            let constants: Vec<f64> = (0..n_funcs)
                .map(|k| {
                    -(0..p)
                        .map(|j| unstd_a[(j, k)] * stats.grand_mean[j])
                        .sum::<f64>()
                })
                .collect();

            // Eigenvalues Table
            let eig_sum: f64 = eig_vals.iter().sum::<f64>().max(1e-15);
            let mut eig_rows = Vec::with_capacity(n_funcs);
            let mut cum_pct = 0.0;
            let func_labels: Vec<String> = (1..=n_funcs).map(|k| k.to_string()).collect();
            for &ev in &eig_vals {
                let pct = 100.0 * ev / eig_sum;
                cum_pct += pct;
                let can_corr = (ev / (1.0 + ev)).sqrt();
                eig_rows.push(vec![
                    cell_num(ev, 3),
                    cell_pct(pct, 1),
                    cell_pct(cum_pct, 1),
                    cell_num(can_corr, 3),
                ]);
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Eigenvalues", split),
                "Function",
                func_labels.clone(),
                "Statistics",
                vec![
                    "Eigenvalue".into(),
                    "% of Variance".into(),
                    "Cumulative %".into(),
                    "Canonical Correlation".into(),
                ],
                eig_rows,
            )?));

            // Wilks' Lambda Table (Bartlett's chi-square)
            let mut wl_labels = Vec::with_capacity(n_funcs);
            let mut wl_rows = Vec::with_capacity(n_funcs);
            for k in 0..n_funcs {
                let lbl = if k + 1 == n_funcs {
                    format!("{}", k + 1)
                } else {
                    format!("{} through {}", k + 1, n_funcs)
                };
                wl_labels.push(lbl);
                let mut lam = 1.0_f64;
                for &ev in eig_vals.iter().skip(k) {
                    lam /= 1.0 + ev;
                }
                let chi2 = -((w_sum - 1.0) - 0.5 * ((p + g_count) as f64)) * lam.max(1e-300).ln();
                let df_wl = ((p - k) * (g_count - 1 - k)) as f64;
                let p_wl = chi2_upper_p(chi2.max(0.0), df_wl);
                wl_rows.push(vec![
                    cell_num(lam, 3),
                    cell_num(chi2.max(0.0), 3),
                    cell_int(df_wl as i64),
                    cell_p(p_wl),
                ]);
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Wilks' Lambda", split),
                "Test of Function(s)",
                wl_labels,
                "Statistics",
                vec![
                    "Wilks' Lambda".into(),
                    "Chi-square".into(),
                    "df".into(),
                    "Sig.".into(),
                ],
                wl_rows,
            )?));

            // Standardized Canonical Coefficients
            let mut std_rows = Vec::with_capacity(p);
            for j in 0..p {
                let sd_w = stats.pooled_cov[(j, j)].max(0.0).sqrt();
                std_rows.push(
                    (0..n_funcs)
                        .map(|k| cell_num(unstd_a[(j, k)] * sd_w, 3))
                        .collect(),
                );
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split(
                    "Standardized Canonical Discriminant Function Coefficients",
                    split,
                ),
                "Variable",
                indeps.clone(),
                "Function",
                func_labels.clone(),
                std_rows,
            )?));

            // Unstandardized Canonical Coefficients
            let mut unstd_labels = indeps.clone();
            unstd_labels.push("(Constant)".into());
            let mut unstd_rows = Vec::with_capacity(p + 1);
            for j in 0..p {
                unstd_rows.push((0..n_funcs).map(|k| cell_num(unstd_a[(j, k)], 3)).collect());
            }
            unstd_rows.push(constants.iter().map(|&c| cell_num(c, 3)).collect());
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Canonical Discriminant Function Coefficients", split),
                "Variable",
                unstd_labels,
                "Function",
                func_labels.clone(),
                unstd_rows,
            )?));

            // Structure Matrix: pooled within-group correlations between X and canonical scores
            let mut struct_rows = Vec::with_capacity(p);
            let sp_a = &stats.pooled_cov * &unstd_a;
            for j in 0..p {
                let sd_j = stats.pooled_cov[(j, j)].max(1e-12).sqrt();
                struct_rows.push(
                    (0..n_funcs)
                        .map(|k| cell_num((sp_a[(j, k)] / sd_j).clamp(-1.0, 1.0), 3))
                        .collect(),
                );
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Structure Matrix", split),
                "Variable",
                indeps.clone(),
                "Function",
                func_labels.clone(),
                struct_rows,
            )?));

            // Functions at Group Centroids
            let mut cent_rows = Vec::with_capacity(g_count);
            let mut centroids = vec![vec![0.0_f64; n_funcs]; g_count];
            for g in 0..g_count {
                let mut row = Vec::with_capacity(n_funcs);
                for k in 0..n_funcs {
                    let s = constants[k]
                        + (0..p)
                            .map(|j| unstd_a[(j, k)] * stats.group_means[g][j])
                            .sum::<f64>();
                    centroids[g][k] = s;
                    row.push(cell_num(s, 3));
                }
                cent_rows.push(row);
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Functions at Group Centroids", split),
                &group_var,
                g_labels.clone(),
                "Function",
                func_labels.clone(),
                cent_rows,
            )?));

            // Priors
            let priors: Vec<f64> = if equal_priors {
                vec![1.0 / (g_count as f64); g_count]
            } else {
                stats
                    .group_w
                    .iter()
                    .map(|&gw| (gw / w_sum).max(1e-12))
                    .collect()
            };

            // Fisher's Linear Classification Function Coefficients
            let sp_inv = safe_inv_spd(&stats.pooled_cov).unwrap_or_else(|| DMatrix::identity(p, p));
            let mut fisher_b = Vec::with_capacity(g_count);
            let mut fisher_c = Vec::with_capacity(g_count);
            for g in 0..g_count {
                let mu = DVector::from_column_slice(&stats.group_means[g]);
                let bg = &sp_inv * &mu;
                let cg = -0.5 * (mu.transpose() * &bg)[(0, 0)] + priors[g].ln();
                fisher_b.push(bg);
                fisher_c.push(cg);
            }
            let mut f_row_labels = indeps.clone();
            f_row_labels.push("(Constant)".into());
            let mut f_rows = Vec::with_capacity(p + 1);
            for j in 0..p {
                f_rows.push((0..g_count).map(|g| cell_num(fisher_b[g][j], 3)).collect());
            }
            f_rows.push(fisher_c.iter().map(|&c| cell_num(c, 3)).collect());
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split(
                    "Classification Function Coefficients (Fisher's Linear)",
                    split,
                ),
                "Variable",
                f_row_labels,
                &group_var,
                g_labels.clone(),
                f_rows,
            )?));

            // Original Classification (LDA or QDA) & Canonical Scores
            let qda_models: Vec<(DMatrix<f64>, f64)> = if use_qda {
                (0..g_count)
                    .map(|g| {
                        let reg = &stats.group_covs[g] + DMatrix::identity(p, p) * 1e-4;
                        let inv = safe_inv_spd(&reg).unwrap_or_else(|| sp_inv.clone());
                        let ld = safe_log_det(&reg).unwrap_or(0.0);
                        (inv, ld)
                    })
                    .collect()
            } else {
                Vec::new()
            };

            let mut orig_conf = vec![vec![0.0_f64; g_count]; g_count];
            let mut orig_correct = 0.0_f64;
            let mut case_scores = Vec::with_capacity(n);
            let mut case_probs = Vec::with_capacity(n);
            let mut case_preds = Vec::with_capacity(n);

            for i in 0..n {
                let xv = DVector::from_column_slice(&x_data[i]);
                let mut log_scores = vec![0.0_f64; g_count];
                for g in 0..g_count {
                    if use_qda {
                        let mu = DVector::from_column_slice(&stats.group_means[g]);
                        let diff = &xv - &mu;
                        let (ref inv, ld) = qda_models[g];
                        let quad = (diff.transpose() * inv * &diff)[(0, 0)];
                        log_scores[g] = -0.5 * ld - 0.5 * quad + priors[g].ln();
                    } else {
                        log_scores[g] = fisher_b[g].dot(&xv) + fisher_c[g];
                    }
                }
                let probs = softmax_probs(&log_scores);
                let pred = probs
                    .iter()
                    .enumerate()
                    .max_by(|a, b| a.1.total_cmp(b.1))
                    .map(|(idx, _)| idx)
                    .unwrap_or(0);
                orig_conf[y_idx[i]][pred] += ws[i];
                if pred == y_idx[i] {
                    orig_correct += ws[i];
                }

                // Canonical scores
                let mut sc = Vec::with_capacity(n_funcs);
                for k in 0..n_funcs {
                    let v =
                        constants[k] + (0..p).map(|j| unstd_a[(j, k)] * x_data[i][j]).sum::<f64>();
                    sc.push(v);
                }
                case_scores.push(sc);
                case_probs.push(probs);
                case_preds.push(g_labels[pred].clone());
            }
            let orig_acc = 100.0 * orig_correct / w_sum;

            // LOO-CV Classification
            let mut loo_conf = vec![vec![0.0_f64; g_count]; g_count];
            let mut loo_correct = 0.0_f64;
            if do_loo {
                for i in 0..n {
                    check_cancelled(ctx)?;
                    let g_i = y_idx[i];
                    let wi = ws[i];
                    // Downdate mean & pooled covariance for case i
                    let mut log_scores = vec![0.0_f64; g_count];
                    let mut loo_means = stats.group_means.clone();
                    let new_gw = (stats.group_w[g_i] - wi).max(1e-12);
                    for j in 0..p {
                        loo_means[g_i][j] = (stats.group_w[g_i] * stats.group_means[g_i][j]
                            - wi * x_data[i][j])
                            / new_gw;
                    }
                    // Downdate W_sscp: W_loo = W - (w_i * n_g / (n_g - w_i)) * (x - mu_g)(x - mu_g)^T
                    let scale = if stats.group_w[g_i] > wi + 1e-6 {
                        wi * stats.group_w[g_i] / (stats.group_w[g_i] - wi)
                    } else {
                        0.0
                    };
                    let mut w_loo = stats.w_sscp.clone();
                    let diff_i =
                        DVector::from_fn(p, |j, _| x_data[i][j] - stats.group_means[g_i][j]);
                    if scale > 0.0 {
                        w_loo -= (&diff_i * diff_i.transpose()) * scale;
                    }
                    let sp_loo = &w_loo / (df2 - wi).max(1.0);
                    let sp_loo_inv = safe_inv_spd(&sp_loo).unwrap_or_else(|| sp_inv.clone());
                    let xv = DVector::from_column_slice(&x_data[i]);

                    for g in 0..g_count {
                        let mu = DVector::from_column_slice(&loo_means[g]);
                        let d = &xv - &mu;
                        let quad = (d.transpose() * &sp_loo_inv * &d)[(0, 0)];
                        log_scores[g] = -0.5 * quad + priors[g].ln();
                    }
                    let pred = log_scores
                        .iter()
                        .enumerate()
                        .max_by(|a, b| a.1.total_cmp(b.1))
                        .map(|(idx, _)| idx)
                        .unwrap_or(0);
                    loo_conf[g_i][pred] += wi;
                    if pred == g_i {
                        loo_correct += wi;
                    }
                }
            }
            let loo_acc = 100.0 * loo_correct / w_sum;

            // Classification Results Table
            let mut cr_row_labels = Vec::new();
            let mut cr_rows = Vec::new();
            let mut cr_cols: Vec<String> = g_labels.iter().map(|l| format!("Pred {l}")).collect();
            cr_cols.push("Total".into());
            cr_cols.push("% Correct".into());

            for g in 0..g_count {
                cr_row_labels.push(format!("Original: {}", g_labels[g]));
                let rtot: f64 = orig_conf[g].iter().sum();
                let mut row: Vec<CellValue> =
                    orig_conf[g].iter().map(|&v| cell_num(v, 0)).collect();
                row.push(cell_num(rtot, 0));
                row.push(cell_pct(
                    if rtot > 0.0 {
                        100.0 * orig_conf[g][g] / rtot
                    } else {
                        0.0
                    },
                    1,
                ));
                cr_rows.push(row);
            }
            if do_loo {
                for g in 0..g_count {
                    cr_row_labels.push(format!("Cross-validated: {}", g_labels[g]));
                    let rtot: f64 = loo_conf[g].iter().sum();
                    let mut row: Vec<CellValue> =
                        loo_conf[g].iter().map(|&v| cell_num(v, 0)).collect();
                    row.push(cell_num(rtot, 0));
                    row.push(cell_pct(
                        if rtot > 0.0 {
                            100.0 * loo_conf[g][g] / rtot
                        } else {
                            0.0
                        },
                        1,
                    ));
                    cr_rows.push(row);
                }
            }
            let mut cr_tbl = PivotTable::new_simple_2d(
                title_with_split("Classification Results", split),
                &group_var,
                cr_row_labels,
                "Predicted Group Membership",
                cr_cols,
                cr_rows,
            )?;
            cr_tbl.add_footnote(
                "a",
                format!("{orig_acc:.1}% of original grouped cases correctly classified."),
            );
            if do_loo {
                cr_tbl.add_footnote(
                    "b",
                    format!("{loo_acc:.1}% of cross-validated grouped cases correctly classified."),
                );
            }
            output.push_item(OutputItem::PivotTable(cr_tbl));

            // Canonical Discriminant Functions Scatter Plot
            let pts: Vec<serde_json::Value> = (0..n.min(500))
                .map(|i| {
                    json!({
                        "group": g_labels[y_idx[i]],
                        "x": case_scores[i][0],
                        "y": if n_funcs > 1 { case_scores[i][1] } else { 0.0 },
                    })
                })
                .collect();
            let cent_pts: Vec<serde_json::Value> = (0..g_count)
                .map(|g| {
                    json!({
                        "group": g_labels[g],
                        "x": centroids[g][0],
                        "y": if n_funcs > 1 { centroids[g][1] } else { 0.0 },
                    })
                })
                .collect();
            output.push_item(OutputItem::Chart(make_chart(
                ChartType::Scatter,
                title_with_split("Canonical Discriminant Functions", split),
                Some(if use_qda {
                    "Separate-Groups (QDA)".into()
                } else {
                    "Within-Groups (LDA)".into()
                }),
                json!({
                    "x_label": "Function 1",
                    "y_label": if n_funcs > 1 { "Function 2" } else { "" },
                    "points": pts,
                    "centroids": cent_pts,
                }),
            )));

            if save_group || save_scores || save_probs {
                max_funcs = max_funcs.max(n_funcs);
                max_groups = max_groups.max(g_count);
                save_rows_all.extend_from_slice(&kept_rows);
                save_grp_vals.extend(case_preds);
                save_scores_all.extend(case_scores);
                save_probs_all.extend(case_probs);
            }
        }

        // Save variables
        let mut saved_names = Vec::new();
        if save_group && !save_rows_all.is_empty() {
            let name = save_string_column(
                dataset,
                "Dis",
                "Predicted Group for Analysis 1",
                &save_rows_all,
                &save_grp_vals,
            )?;
            saved_names.push(name);
        }
        if save_scores && !save_rows_all.is_empty() {
            for k in 0..max_funcs {
                let vals: Vec<f64> = save_scores_all
                    .iter()
                    .map(|row| row.get(k).copied().unwrap_or(f64::NAN))
                    .collect();
                let name = save_numeric_column(
                    dataset,
                    &format!("Dis{}", k + 1),
                    &format!("Discriminant Score Function {}", k + 1),
                    &save_rows_all,
                    &vals,
                    5,
                    MeasureLevel::Scale,
                )?;
                saved_names.push(name);
            }
        }
        if save_probs && !save_rows_all.is_empty() {
            for g in 0..max_groups {
                let vals: Vec<f64> = save_probs_all
                    .iter()
                    .map(|row| row.get(g).copied().unwrap_or(f64::NAN))
                    .collect();
                let name = save_numeric_column(
                    dataset,
                    &format!("Dis{}_P", g + 1),
                    &format!("Posterior Probability Group {}", g + 1),
                    &save_rows_all,
                    &vals,
                    5,
                    MeasureLevel::Scale,
                )?;
                saved_names.push(name);
            }
        }
        if !saved_names.is_empty() {
            output.push_item(OutputItem::Notes(vec![(
                "Saved Variables".into(),
                saved_names.join(", "),
            )]));
        }

        Ok(output)
    }
}

struct DiscrimStats {
    w_sum: f64,
    group_w: Vec<f64>,
    group_means: Vec<Vec<f64>>,
    grand_mean: Vec<f64>,
    w_sscp: DMatrix<f64>,
    b_sscp: DMatrix<f64>,
    pooled_cov: DMatrix<f64>,
    total_cov: DMatrix<f64>,
    group_covs: Vec<DMatrix<f64>>,
}

fn compute_discriminant_stats(
    x: &[Vec<f64>],
    y: &[usize],
    ws: &[f64],
    g_count: usize,
    p: usize,
) -> DiscrimStats {
    let n = x.len();
    let w_sum: f64 = ws.iter().sum();
    let mut group_w = vec![0.0_f64; g_count];
    let mut group_means = vec![vec![0.0_f64; p]; g_count];
    let mut grand_mean = vec![0.0_f64; p];

    for i in 0..n {
        let g = y[i];
        let w = ws[i];
        group_w[g] += w;
        for j in 0..p {
            group_means[g][j] += w * x[i][j];
            grand_mean[j] += w * x[i][j];
        }
    }
    for m in &mut grand_mean {
        *m /= w_sum.max(1e-12);
    }
    for (g, gm) in group_means.iter_mut().enumerate() {
        let gw = group_w[g].max(1e-12);
        for v in gm.iter_mut() {
            *v /= gw;
        }
    }

    let mut w_sscp = DMatrix::<f64>::zeros(p, p);
    let mut group_sscps = vec![DMatrix::<f64>::zeros(p, p); g_count];
    for i in 0..n {
        let g = y[i];
        let w = ws[i];
        for a in 0..p {
            let da = x[i][a] - group_means[g][a];
            for b in a..p {
                let db = x[i][b] - group_means[g][b];
                let val = w * da * db;
                w_sscp[(a, b)] += val;
                group_sscps[g][(a, b)] += val;
            }
        }
    }
    for a in 0..p {
        for b in (a + 1)..p {
            w_sscp[(b, a)] = w_sscp[(a, b)];
            for g_sscp in &mut group_sscps {
                g_sscp[(b, a)] = g_sscp[(a, b)];
            }
        }
    }

    let mut b_sscp = DMatrix::<f64>::zeros(p, p);
    for g in 0..g_count {
        for a in 0..p {
            let da = group_means[g][a] - grand_mean[a];
            for b in a..p {
                let db = group_means[g][b] - grand_mean[b];
                b_sscp[(a, b)] += group_w[g] * da * db;
            }
        }
    }
    for a in 0..p {
        for b in (a + 1)..p {
            b_sscp[(b, a)] = b_sscp[(a, b)];
        }
    }

    let df_w = (w_sum - (g_count as f64)).max(1.0);
    let pooled_cov = &w_sscp / df_w;
    let total_cov = (&w_sscp + &b_sscp) / (w_sum - 1.0).max(1.0);
    let group_covs: Vec<DMatrix<f64>> = (0..g_count)
        .map(|g| &group_sscps[g] / (group_w[g] - 1.0).max(1.0))
        .collect();

    DiscrimStats {
        w_sum,
        group_w,
        group_means,
        grand_mean,
        w_sscp,
        b_sscp,
        pooled_cov,
        total_cov,
        group_covs,
    }
}

fn compute_box_m(stats: &DiscrimStats, g_count: usize, p: usize) -> (f64, f64, f64, f64, f64) {
    let df_w = (stats.w_sum - (g_count as f64)).max(1.0);
    let Some(ld_pool) = safe_log_det(&stats.pooled_cov) else {
        return (f64::NAN, f64::NAN, f64::NAN, f64::NAN, f64::NAN);
    };
    let mut sum_g = 0.0_f64;
    let mut sum_inv_df = 0.0_f64;
    let mut sum_inv_df2 = 0.0_f64;
    for g in 0..g_count {
        let df_g = stats.group_w[g] - 1.0;
        if df_g <= (p as f64) {
            return (f64::NAN, f64::NAN, f64::NAN, f64::NAN, f64::NAN);
        }
        let Some(ld_g) = safe_log_det(&stats.group_covs[g]) else {
            return (f64::NAN, f64::NAN, f64::NAN, f64::NAN, f64::NAN);
        };
        sum_g += df_g * ld_g;
        sum_inv_df += 1.0 / df_g;
        sum_inv_df2 += 1.0 / (df_g * df_g);
    }
    let m_stat = (df_w * ld_pool - sum_g).max(0.0);
    let pf = p as f64;
    let gf = g_count as f64;
    let df1 = 0.5 * pf * (pf + 1.0) * (gf - 1.0);
    let c1 = (sum_inv_df - 1.0 / df_w) * (2.0 * pf * pf + 3.0 * pf - 1.0)
        / (6.0 * (pf + 1.0) * (gf - 1.0));
    let c2 = (sum_inv_df2 - 1.0 / (df_w * df_w)) * (pf - 1.0) * (pf + 2.0) / (6.0 * (gf - 1.0));
    if c2 > c1 * c1 {
        let df2 = (df1 + 2.0) / (c2 - c1 * c1);
        let b = (1.0 - c1 - df1 / df2) / df1;
        let f_val = m_stat * b;
        let p_val = f_upper_p(f_val, df1, df2);
        (m_stat, f_val, df1, df2, p_val)
    } else {
        let df2 = (df1 + 2.0) / (c1 * c1 - c2).max(1e-12);
        let b = (1.0 - c1 + 2.0 / df2) / df2;
        let f_val = (df2 * m_stat) / (df1 * (1.0 / b - m_stat).max(1e-12));
        let p_val = f_upper_p(f_val, df1, df2);
        (m_stat, f_val, df1, df2, p_val)
    }
}

fn stepwise_wilks_select(x: &[Vec<f64>], y: &[usize], ws: &[f64], g_count: usize) -> Vec<usize> {
    let p_all = x[0].len();
    let mut selected: Vec<usize> = Vec::new();
    let f_enter = 3.84_f64;
    let w_sum: f64 = ws.iter().sum();

    let eval_wilks = |cols: &[usize]| -> f64 {
        let sub_x: Vec<Vec<f64>> = x
            .iter()
            .map(|r| cols.iter().map(|&j| r[j]).collect())
            .collect();
        let st = compute_discriminant_stats(&sub_x, y, ws, g_count, cols.len());
        let t_sscp = &st.w_sscp + &st.b_sscp;
        match (safe_log_det(&st.w_sscp), safe_log_det(&t_sscp)) {
            (Some(lw), Some(lt)) => (lw - lt).exp().clamp(1e-15, 1.0),
            _ => 1.0,
        }
    };

    let mut cur_wilks = 1.0_f64;
    for _ in 0..p_all {
        let mut best_var = None;
        let mut best_f = 0.0_f64;
        let mut best_w = cur_wilks;
        for cand in 0..p_all {
            if selected.contains(&cand) {
                continue;
            }
            let mut trial = selected.clone();
            trial.push(cand);
            let w_new = eval_wilks(&trial);
            let df1 = (g_count - 1) as f64;
            let df2 = (w_sum - (g_count as f64) - (selected.len() as f64)).max(1.0);
            let f_val = if w_new > 1e-15 && cur_wilks > w_new {
                ((cur_wilks - w_new) / w_new) * (df2 / df1)
            } else {
                0.0
            };
            if f_val > best_f {
                best_f = f_val;
                best_var = Some(cand);
                best_w = w_new;
            }
        }
        if let Some(v) = best_var {
            if best_f >= f_enter || selected.is_empty() {
                selected.push(v);
                cur_wilks = best_w;
            } else {
                break;
            }
        } else {
            break;
        }
    }
    if selected.is_empty() {
        selected.push(0);
    }
    selected
}

fn softmax_probs(log_scores: &[f64]) -> Vec<f64> {
    let max_s = log_scores.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let exps: Vec<f64> = log_scores.iter().map(|&s| (s - max_s).exp()).collect();
    let sum: f64 = exps.iter().sum::<f64>().max(1e-15);
    exps.into_iter().map(|e| e / sum).collect()
}

// ===========================================================================
// 2. K-NEAREST NEIGHBORS (`ml.knn`)
// ===========================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KnnDistance {
    Euclidean,
    Manhattan,
}

/// Nearest Neighbor Analysis (`ml.knn`).
pub struct KnnProcedure;

impl StatisticalProcedure for KnnProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "ml.knn".into(),
            name: "Nearest Neighbor Analysis (KNN)".into(),
            category: ProcedureCategory::Classify,
            description: "K-Nearest Neighbors classification and regression with min-max normalization, auto-k V-Fold CV, and LOO Predictor Importance.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let target = params.require_string("target_var")?;
        let features = params.require_string_list("feature_vars", true)?;
        dataset.require_variable(target)?;
        require_numeric_vars(dataset, features)?;
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let target_var = params.require_string("target_var")?.to_string();
        let feature_vars = params.require_string_list("feature_vars", true)?.to_vec();
        let p = feature_vars.len();

        let target_meta = dataset.require_variable(&target_var)?;
        let is_regression = match params
            .get_string("task")
            .map(|s| s.to_ascii_lowercase())
            .as_deref()
        {
            Some("regression") => true,
            Some("classification") => false,
            _ => {
                target_meta.var_type.is_numeric()
                    && matches!(target_meta.measure, MeasureLevel::Scale)
            }
        };
        if is_regression && !target_meta.var_type.is_numeric() {
            return Err(StatError::InvalidParameter {
                name: "target_var".into(),
                reason: "KNN regression requires a numeric target variable".into(),
            });
        }

        let dist_metric = match params
            .get_string("distance")
            .map(|s| s.to_ascii_lowercase())
            .as_deref()
        {
            Some("manhattan") | Some("city_block") => KnnDistance::Manhattan,
            _ => KnnDistance::Euclidean,
        };
        let auto_k = params.get_bool("auto_k").unwrap_or(false);
        let k_fixed = params.get_i64("k").unwrap_or(3).clamp(1, 50) as usize;
        let k_min = params.get_i64("k_min").unwrap_or(3).clamp(1, 30) as usize;
        let k_max = params.get_i64("k_max").unwrap_or(9).clamp(k_min as i64, 50) as usize;
        let cv_folds = params.get_i64("cv_folds").unwrap_or(5).clamp(2, 10) as usize;
        let train_ratio = params
            .get_f64("train_ratio")
            .unwrap_or(0.70)
            .clamp(0.4, 0.95);
        let save_pred = params.get_bool("save_predicted").unwrap_or(false);

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;

        let target_num = if is_regression {
            Some(dataset.extract_valid_f64(&target_var, inc_um, false)?)
        } else {
            None
        };
        let target_cat = if !is_regression {
            Some(extract_category_column(dataset, &target_var, inc_um)?)
        } else {
            None
        };
        let mut x_cols = Vec::with_capacity(p);
        for v in &feature_vars {
            x_cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }

        let mut output = ProcedureOutput::new("ml.knn", "Nearest Neighbor Analysis (KNN)");
        let mut save_rows_all = Vec::new();
        let mut save_num_all = Vec::new();
        let mut save_str_all = Vec::new();

        for split in &partitions {
            check_cancelled(ctx)?;
            let mut kept_rows = Vec::new();
            let mut raw_x = Vec::new();
            let mut y_num = Vec::new();
            let mut y_cat_raw = Vec::new();

            for &r in &split.row_indices {
                if weights_full.get(r).copied().unwrap_or(0.0) <= 0.0 {
                    continue;
                }
                let mut rx = Vec::with_capacity(p);
                let mut ok = true;
                for col in &x_cols {
                    match col.get(r).and_then(|v| *v) {
                        Some(v) if v.is_finite() => rx.push(v),
                        _ => {
                            ok = false;
                            break;
                        }
                    }
                }
                if !ok {
                    continue;
                }
                if is_regression {
                    let Some(Some(yv)) = target_num.as_ref().and_then(|c| c.get(r)) else {
                        continue;
                    };
                    if !yv.is_finite() {
                        continue;
                    }
                    kept_rows.push(r);
                    raw_x.push(rx);
                    y_num.push(*yv);
                } else {
                    let Some(Some(pair)) = target_cat.as_ref().and_then(|c| c.get(r)) else {
                        continue;
                    };
                    kept_rows.push(r);
                    raw_x.push(rx);
                    y_cat_raw.push(pair.clone());
                }
            }

            let n = kept_rows.len();
            if n < 5 {
                output.warnings.push(format!(
                    "{}: insufficient cases ({n}) for KNN.",
                    split.label
                ));
                continue;
            }

            // Encode classes if classification
            let mut class_labels = Vec::new();
            let mut y_cls = Vec::new();
            if !is_regression {
                let mut distinct: IndexMap<CategorySortKey, String> = IndexMap::new();
                for (k, l) in &y_cat_raw {
                    distinct.entry(k.clone()).or_insert_with(|| l.clone());
                }
                let mut sorted: Vec<(CategorySortKey, String)> = distinct.into_iter().collect();
                sorted.sort_by(|a, b| a.0.cmp(&b.0));
                for (k, _) in &y_cat_raw {
                    y_cls.push(sorted.iter().position(|(sk, _)| sk == k).unwrap_or(0));
                }
                class_labels = sorted.into_iter().map(|(_, l)| l).collect();
            }

            // Deterministic train / holdout split
            let mut perm: Vec<usize> = (0..n).collect();
            let mut rng = make_rng(ctx.random_seed);
            perm.shuffle(&mut rng);
            let n_train = ((n as f64) * train_ratio)
                .round()
                .clamp(3.0, (n - 1) as f64) as usize;
            let train_idx = perm[..n_train].to_vec();
            let test_idx = perm[n_train..].to_vec();

            // Min-max normalization fitted on training set
            let mut f_min = vec![f64::INFINITY; p];
            let mut f_max = vec![f64::NEG_INFINITY; p];
            for &i in &train_idx {
                for j in 0..p {
                    f_min[j] = f_min[j].min(raw_x[i][j]);
                    f_max[j] = f_max[j].max(raw_x[i][j]);
                }
            }
            let x_norm: Vec<Vec<f64>> = (0..n)
                .map(|i| {
                    (0..p)
                        .map(|j| {
                            let span = f_max[j] - f_min[j];
                            if span > 1e-12 {
                                (raw_x[i][j] - f_min[j]) / span
                            } else {
                                0.0
                            }
                        })
                        .collect()
                })
                .collect();

            // Case Processing Summary
            let n_test = test_idx.len();
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Case Processing Summary", split),
                "Sample",
                vec!["Training".into(), "Holdout".into(), "Total".into()],
                "Summary",
                vec!["N".into(), "Percent".into()],
                vec![
                    vec![
                        cell_int(n_train as i64),
                        cell_pct(100.0 * (n_train as f64) / (n as f64), 1),
                    ],
                    vec![
                        cell_int(n_test as i64),
                        cell_pct(100.0 * (n_test as f64) / (n as f64), 1),
                    ],
                    vec![cell_int(n as i64), cell_pct(100.0, 1)],
                ],
            )?));

            // Select k (fixed or V-Fold CV on training set)
            let active_mask = vec![true; p];
            let best_k = if auto_k {
                let hi_k = k_max.min(n_train.saturating_sub(1)).max(1);
                let lo_k = k_min.min(hi_k);
                let mut best = lo_k;
                let mut best_err = f64::INFINITY;
                for cand_k in lo_k..=hi_k {
                    let err = knn_cv_error(
                        &x_norm,
                        &train_idx,
                        &y_cls,
                        &y_num,
                        class_labels.len(),
                        is_regression,
                        cand_k,
                        cv_folds,
                        dist_metric,
                        &active_mask,
                    );
                    if err < best_err {
                        best_err = err;
                        best = cand_k;
                    }
                }
                best
            } else {
                k_fixed.min(n_train.saturating_sub(1)).max(1)
            };

            // Predict on Training (leave-self-out) and Holdout
            let eval_set =
                |indices: &[usize], exclude_self: bool, mask: &[bool]| -> (Vec<usize>, Vec<f64>) {
                    let mut p_cls = Vec::with_capacity(indices.len());
                    let mut p_num = Vec::with_capacity(indices.len());
                    for &q in indices {
                        let nbrs = find_k_neighbors(
                            &x_norm,
                            &train_idx,
                            q,
                            best_k,
                            exclude_self,
                            dist_metric,
                            mask,
                        );
                        if is_regression {
                            let mean = nbrs.iter().map(|&(idx, _)| y_num[idx]).sum::<f64>()
                                / (nbrs.len().max(1) as f64);
                            p_num.push(mean);
                        } else {
                            let mut votes = vec![0usize; class_labels.len()];
                            for &(idx, _) in &nbrs {
                                votes[y_cls[idx]] += 1;
                            }
                            let pred = votes
                                .iter()
                                .enumerate()
                                .max_by_key(|&(_, &c)| c)
                                .map(|(idx, _)| idx)
                                .unwrap_or(0);
                            p_cls.push(pred);
                        }
                    }
                    (p_cls, p_num)
                };

            let (tr_cls, tr_num) = eval_set(&train_idx, true, &active_mask);
            let (te_cls, te_num) = eval_set(&test_idx, false, &active_mask);

            // Model Summary + Classification/Error Summary
            if is_regression {
                let (tr_sse, tr_mse, tr_rmse, tr_mae, tr_r2) =
                    reg_metrics(&train_idx, &y_num, &tr_num);
                let (te_sse, te_mse, te_rmse, te_mae, te_r2) =
                    reg_metrics(&test_idx, &y_num, &te_num);
                output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                    title_with_split("Model Summary", split),
                    "Property",
                    vec![
                        "Task".into(),
                        "Distance Metric".into(),
                        "Selected k".into(),
                        "Training RMSE".into(),
                        "Holdout RMSE".into(),
                    ],
                    "Value",
                    vec!["Result".into()],
                    vec![
                        vec![CellValue::Text("Regression".into())],
                        vec![CellValue::Text(format!("{dist_metric:?}"))],
                        vec![cell_int(best_k as i64)],
                        vec![cell_num(tr_rmse, 4)],
                        vec![cell_num(te_rmse, 4)],
                    ],
                )?));
                output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                    title_with_split("Error Summary", split),
                    "Sample",
                    vec!["Training".into(), "Holdout".into()],
                    "Metric",
                    vec![
                        "SSE".into(),
                        "MSE".into(),
                        "RMSE".into(),
                        "MAE".into(),
                        "R Square".into(),
                    ],
                    vec![
                        vec![
                            cell_num(tr_sse, 4),
                            cell_num(tr_mse, 4),
                            cell_num(tr_rmse, 4),
                            cell_num(tr_mae, 4),
                            cell_num(tr_r2, 4),
                        ],
                        vec![
                            cell_num(te_sse, 4),
                            cell_num(te_mse, 4),
                            cell_num(te_rmse, 4),
                            cell_num(te_mae, 4),
                            cell_num(te_r2, 4),
                        ],
                    ],
                )?));
            } else {
                let nc = class_labels.len();
                let mut tr_conf = vec![vec![0usize; nc]; nc];
                let mut tr_ok = 0usize;
                for (&idx, &pr) in train_idx.iter().zip(&tr_cls) {
                    tr_conf[y_cls[idx]][pr] += 1;
                    if y_cls[idx] == pr {
                        tr_ok += 1;
                    }
                }
                let mut te_conf = vec![vec![0usize; nc]; nc];
                let mut te_ok = 0usize;
                for (&idx, &pr) in test_idx.iter().zip(&te_cls) {
                    te_conf[y_cls[idx]][pr] += 1;
                    if y_cls[idx] == pr {
                        te_ok += 1;
                    }
                }
                let tr_acc = 100.0 * (tr_ok as f64) / (n_train.max(1) as f64);
                let te_acc = 100.0 * (te_ok as f64) / (n_test.max(1) as f64);

                output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                    title_with_split("Model Summary", split),
                    "Property",
                    vec![
                        "Task".into(),
                        "Distance Metric".into(),
                        "Selected k".into(),
                        "Training Accuracy".into(),
                        "Holdout Accuracy".into(),
                    ],
                    "Value",
                    vec!["Result".into()],
                    vec![
                        vec![CellValue::Text("Classification".into())],
                        vec![CellValue::Text(format!("{dist_metric:?}"))],
                        vec![cell_int(best_k as i64)],
                        vec![cell_pct(tr_acc, 1)],
                        vec![cell_pct(te_acc, 1)],
                    ],
                )?));

                let mut c_cols: Vec<String> =
                    class_labels.iter().map(|l| format!("Pred {l}")).collect();
                c_cols.push("% Correct".into());
                let mut c_row_labels = Vec::new();
                let mut c_rows = Vec::new();
                for (prefix, conf) in [("Training", &tr_conf), ("Holdout", &te_conf)] {
                    for g in 0..nc {
                        c_row_labels.push(format!("{prefix}: {}", class_labels[g]));
                        let rtot: usize = conf[g].iter().sum();
                        let mut row: Vec<CellValue> =
                            conf[g].iter().map(|&v| cell_int(v as i64)).collect();
                        row.push(cell_pct(
                            if rtot > 0 {
                                100.0 * (conf[g][g] as f64) / (rtot as f64)
                            } else {
                                0.0
                            },
                            1,
                        ));
                        c_rows.push(row);
                    }
                }
                output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                    title_with_split("Classification Table", split),
                    "Sample : Observed",
                    c_row_labels,
                    "Predicted",
                    c_cols,
                    c_rows,
                )?));
            }

            // Predictor Importance via Leave-One-Feature-Out (LOO)
            let base_err = if is_regression {
                reg_metrics(&test_idx, &y_num, &te_num).2
            } else {
                let wrong = test_idx
                    .iter()
                    .zip(&te_cls)
                    .filter(|&(&i, &pr)| y_cls[i] != pr)
                    .count();
                (wrong as f64) / (n_test.max(1) as f64)
            };
            let mut imp_scores = Vec::with_capacity(p);
            for j in 0..p {
                let mut mask = vec![true; p];
                if p > 1 {
                    mask[j] = false;
                }
                let (p_cls, p_num) = eval_set(&test_idx, false, &mask);
                let err_j = if is_regression {
                    reg_metrics(&test_idx, &y_num, &p_num).2
                } else {
                    let wrong = test_idx
                        .iter()
                        .zip(&p_cls)
                        .filter(|&(&i, &pr)| y_cls[i] != pr)
                        .count();
                    (wrong as f64) / (n_test.max(1) as f64)
                };
                imp_scores.push((feature_vars[j].clone(), (err_j - base_err).max(0.0)));
            }
            let sum_imp: f64 = imp_scores.iter().map(|(_, s)| *s).sum();
            imp_scores.sort_by(|a, b| b.1.total_cmp(&a.1));
            let imp_labels: Vec<String> = imp_scores.iter().map(|(v, _)| v.clone()).collect();
            let imp_rows: Vec<Vec<CellValue>> = imp_scores
                .iter()
                .map(|(_, s)| {
                    let norm = if sum_imp > 1e-12 {
                        s / sum_imp
                    } else {
                        1.0 / (p as f64)
                    };
                    vec![cell_num(norm, 3)]
                })
                .collect();
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Predictor Importance", split),
                "Predictor",
                imp_labels,
                "Importance",
                vec!["Relative Importance".into()],
                imp_rows,
            )?));

            // Peers / Focal Nearest Neighbors (first 5 holdout cases)
            let focal_count = test_idx.len().min(5);
            if focal_count > 0 {
                let mut peer_row_labels = Vec::with_capacity(focal_count);
                let mut peer_rows = Vec::with_capacity(focal_count);
                let k_show = best_k.min(5);
                let mut peer_cols = Vec::with_capacity(k_show * 2);
                for r_k in 1..=k_show {
                    peer_cols.push(format!("Neighbor {r_k}"));
                    peer_cols.push(format!("Distance {r_k}"));
                }
                for &q in test_idx.iter().take(focal_count) {
                    peer_row_labels.push(format!("Case {}", kept_rows[q] + 1));
                    let nbrs = find_k_neighbors(
                        &x_norm,
                        &train_idx,
                        q,
                        k_show,
                        false,
                        dist_metric,
                        &active_mask,
                    );
                    let mut row = Vec::with_capacity(k_show * 2);
                    for r_k in 0..k_show {
                        if let Some(&(ni, d)) = nbrs.get(r_k) {
                            row.push(cell_int((kept_rows[ni] + 1) as i64));
                            row.push(cell_num(d, 3));
                        } else {
                            row.push(CellValue::Empty);
                            row.push(CellValue::Empty);
                        }
                    }
                    peer_rows.push(row);
                }
                output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                    title_with_split("Nearest Neighbors and Distances (Focal Cases)", split),
                    "Focal Record",
                    peer_row_labels,
                    "Nearest Neighbors",
                    peer_cols,
                    peer_rows,
                )?));
            }

            // Predict all cases for saving
            if save_pred {
                let all_idx: Vec<usize> = (0..n).collect();
                let (all_cls, all_num) = eval_set(&all_idx, true, &active_mask);
                save_rows_all.extend_from_slice(&kept_rows);
                if is_regression {
                    save_num_all.extend(all_num);
                } else {
                    save_str_all.extend(all_cls.into_iter().map(|c| class_labels[c].clone()));
                }
            }
        }

        if save_pred && !save_rows_all.is_empty() {
            let name = if is_regression {
                save_numeric_column(
                    dataset,
                    "KNN_Predicted",
                    "KNN Predicted Value",
                    &save_rows_all,
                    &save_num_all,
                    4,
                    MeasureLevel::Scale,
                )?
            } else {
                save_string_column(
                    dataset,
                    "KNN_Predicted",
                    "KNN Predicted Class",
                    &save_rows_all,
                    &save_str_all,
                )?
            };
            output.push_item(OutputItem::Notes(vec![("Saved Variable".into(), name)]));
        }

        Ok(output)
    }
}

fn knn_dist(a: &[f64], b: &[f64], metric: KnnDistance, mask: &[bool]) -> f64 {
    match metric {
        KnnDistance::Euclidean => a
            .iter()
            .zip(b)
            .zip(mask)
            .filter(|&(_, &m)| m)
            .map(|((&x, &y), _)| (x - y) * (x - y))
            .sum::<f64>()
            .sqrt(),
        KnnDistance::Manhattan => a
            .iter()
            .zip(b)
            .zip(mask)
            .filter(|&(_, &m)| m)
            .map(|((&x, &y), _)| (x - y).abs())
            .sum::<f64>(),
    }
}

fn find_k_neighbors(
    x: &[Vec<f64>],
    train_idx: &[usize],
    query: usize,
    k: usize,
    exclude_self: bool,
    metric: KnnDistance,
    mask: &[bool],
) -> Vec<(usize, f64)> {
    let mut dists: Vec<(usize, f64)> = train_idx
        .iter()
        .copied()
        .filter(|&ti| !exclude_self || ti != query)
        .map(|ti| (ti, knn_dist(&x[query], &x[ti], metric, mask)))
        .collect();
    dists.sort_by(|a, b| a.1.total_cmp(&b.1));
    dists.truncate(k);
    dists
}

#[allow(clippy::too_many_arguments)]
fn knn_cv_error(
    x: &[Vec<f64>],
    train_idx: &[usize],
    y_cls: &[usize],
    y_num: &[f64],
    n_classes: usize,
    is_regression: bool,
    k: usize,
    folds: usize,
    metric: KnnDistance,
    mask: &[bool],
) -> f64 {
    let n = train_idx.len();
    let v = folds.min(n).max(2);
    let mut err_sum = 0.0_f64;
    for fold in 0..v {
        let mut tr = Vec::new();
        let mut va = Vec::new();
        for (pos, &idx) in train_idx.iter().enumerate() {
            if pos % v == fold {
                va.push(idx);
            } else {
                tr.push(idx);
            }
        }
        for &q in &va {
            let nbrs = find_k_neighbors(x, &tr, q, k, false, metric, mask);
            if is_regression {
                let pred =
                    nbrs.iter().map(|&(ni, _)| y_num[ni]).sum::<f64>() / (nbrs.len().max(1) as f64);
                err_sum += (y_num[q] - pred).powi(2);
            } else {
                let mut votes = vec![0usize; n_classes];
                for &(ni, _) in &nbrs {
                    votes[y_cls[ni]] += 1;
                }
                let pred = votes
                    .iter()
                    .enumerate()
                    .max_by_key(|&(_, &c)| c)
                    .map(|(idx, _)| idx)
                    .unwrap_or(0);
                if pred != y_cls[q] {
                    err_sum += 1.0;
                }
            }
        }
    }
    err_sum / (n.max(1) as f64)
}

fn reg_metrics(indices: &[usize], y_true: &[f64], y_pred: &[f64]) -> (f64, f64, f64, f64, f64) {
    let m = indices.len();
    if m == 0 {
        return (0.0, 0.0, 0.0, 0.0, 0.0);
    }
    let y_mean = indices.iter().map(|&i| y_true[i]).sum::<f64>() / (m as f64);
    let mut sse = 0.0;
    let mut tss = 0.0;
    let mut sae = 0.0;
    for (&i, &pr) in indices.iter().zip(y_pred) {
        let err = y_true[i] - pr;
        sse += err * err;
        sae += err.abs();
        tss += (y_true[i] - y_mean).powi(2);
    }
    let mse = sse / (m as f64);
    let rmse = mse.sqrt();
    let mae = sae / (m as f64);
    let r2 = if tss > 1e-15 { 1.0 - sse / tss } else { 0.0 };
    (sse, mse, rmse, mae, r2)
}
