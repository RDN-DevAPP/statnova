//! Clustering procedures:
//! - `ml.twostep_cluster` (CF-Tree + Agglomerative + Auto-k BIC/AIC + Silhouette + Importance)
//! - `ml.kmeans` (SPSS MaxMin / K-Means++ + Iteration History + ANOVA + Save QCL_1/QCL_2)
//! - `ml.hierarchical_cluster` (7 linkages, 7 distances, 4 standardizations, Dendrogram 0..25)

use indexmap::IndexMap;
use rand::RngExt;
use serde_json::json;
use stat_base::common::{
    cell_int, cell_num, cell_p, cell_pct, check_cancelled, chi2_upper_p, extract_category_column,
    extract_weights, f_upper_p, include_user_missing, partition_dataset, require_any_vars,
    require_numeric_vars, title_with_split, CategorySortKey,
};
use stat_core::prelude::{
    CellValue, ChartType, Dataset, ExecutionContext, MeasureLevel, OutputItem, PivotTable,
    ProcedureCategory, ProcedureMetadata, ProcedureOutput, ProcedureParams, StatError, StatResult,
    StatisticalProcedure,
};

use crate::common::{extract_listwise_indexed, make_chart, make_rng, save_numeric_column};

// ===========================================================================
// 1. TWOSTEP CLUSTER (`ml.twostep_cluster`)
// ===========================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TwoStepDistance {
    LogLikelihood,
    Euclidean,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InfoCriterion {
    Bic,
    Aic,
}

#[derive(Debug, Clone)]
struct CfEntry {
    weight: f64,
    cont_sum: Vec<f64>,
    cont_sum_sq: Vec<f64>,
    cat_counts: Vec<Vec<f64>>,
    member_indices: Vec<usize>,
}

impl CfEntry {
    fn new(n_cont: usize, cat_cardinalities: &[usize]) -> Self {
        Self {
            weight: 0.0,
            cont_sum: vec![0.0; n_cont],
            cont_sum_sq: vec![0.0; n_cont],
            cat_counts: cat_cardinalities.iter().map(|&c| vec![0.0; c]).collect(),
            member_indices: Vec::new(),
        }
    }

    fn add_point(&mut self, idx: usize, cont: &[f64], cats: &[usize], w: f64) {
        self.weight += w;
        for (j, &x) in cont.iter().enumerate() {
            self.cont_sum[j] += w * x;
            self.cont_sum_sq[j] += w * x * x;
        }
        for (j, &c) in cats.iter().enumerate() {
            if let Some(slot) = self.cat_counts[j].get_mut(c) {
                *slot += w;
            }
        }
        self.member_indices.push(idx);
    }

    fn merged(&self, other: &Self) -> Self {
        let mut out = self.clone();
        out.weight += other.weight;
        for j in 0..out.cont_sum.len() {
            out.cont_sum[j] += other.cont_sum[j];
            out.cont_sum_sq[j] += other.cont_sum_sq[j];
        }
        for j in 0..out.cat_counts.len() {
            for c in 0..out.cat_counts[j].len() {
                out.cat_counts[j][c] += other.cat_counts[j][c];
            }
        }
        out.member_indices.extend_from_slice(&other.member_indices);
        out
    }

    /// Negative log-likelihood contribution `-xi_v` (SPSS TwoStep definition).
    fn neg_log_lik(&self, global_var_floor: &[f64]) -> f64 {
        if self.weight <= 0.0 {
            return 0.0;
        }
        let n = self.weight;
        let mut cont_term = 0.0_f64;
        for j in 0..self.cont_sum.len() {
            let mean = self.cont_sum[j] / n;
            let var = ((self.cont_sum_sq[j] / n) - mean * mean).max(0.0);
            let reg_var = var + global_var_floor[j];
            cont_term += 0.5 * reg_var.max(1e-9).ln();
        }
        let mut cat_term = 0.0_f64;
        for counts in &self.cat_counts {
            for &cnt in counts {
                if cnt > 0.0 {
                    let p = (cnt / n).clamp(1e-12, 1.0);
                    cat_term -= p * p.ln();
                }
            }
        }
        n * (cont_term + cat_term)
    }

    fn cont_means(&self) -> Vec<f64> {
        let n = self.weight.max(1e-12);
        self.cont_sum.iter().map(|&s| s / n).collect()
    }
}

fn cf_distance(a: &CfEntry, b: &CfEntry, dist: TwoStepDistance, var_floor: &[f64]) -> f64 {
    match dist {
        TwoStepDistance::LogLikelihood => {
            let m = a.merged(b);
            (m.neg_log_lik(var_floor) - a.neg_log_lik(var_floor) - b.neg_log_lik(var_floor))
                .max(0.0)
        }
        TwoStepDistance::Euclidean => {
            let ma = a.cont_means();
            let mb = b.cont_means();
            let d2: f64 = ma.iter().zip(&mb).map(|(&x, &y)| (x - y) * (x - y)).sum();
            let factor = (a.weight * b.weight) / (a.weight + b.weight).max(1e-12);
            (factor * d2).max(0.0)
        }
    }
}

/// TwoStep Cluster Analysis (`ml.twostep_cluster`).
pub struct TwoStepClusterProcedure;

impl StatisticalProcedure for TwoStepClusterProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "ml.twostep_cluster".into(),
            name: "TwoStep Cluster Analysis".into(),
            category: ProcedureCategory::Classify,
            description: "Mixed continuous and categorical clustering via CF-Tree pre-clustering, agglomerative clustering, and BIC/AIC auto-k.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let (cont_vars, cat_vars) = resolve_twostep_vars(dataset, params)?;
        if cont_vars.is_empty() && cat_vars.is_empty() {
            return Err(StatError::InvalidParameter {
                name: "variables".into(),
                reason: "TwoStep cluster requires at least one continuous or categorical variable"
                    .into(),
            });
        }
        require_numeric_vars(dataset, &cont_vars)?;
        require_any_vars(dataset, &cat_vars)?;
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let (cont_vars, cat_vars) = resolve_twostep_vars(dataset, params)?;
        let distance = match params
            .get_string("distance")
            .map(|s| s.to_ascii_lowercase())
            .as_deref()
        {
            Some("euclidean") if cat_vars.is_empty() => TwoStepDistance::Euclidean,
            _ => TwoStepDistance::LogLikelihood,
        };
        let criterion = match params
            .get_string("criterion")
            .map(|s| s.to_ascii_lowercase())
            .as_deref()
        {
            Some("aic") => InfoCriterion::Aic,
            _ => InfoCriterion::Bic,
        };
        let fixed_clusters = params
            .get_i64("fixed_clusters")
            .filter(|&k| k >= 2)
            .map(|k| k as usize);
        let max_clusters = params.get_i64("max_clusters").unwrap_or(15).clamp(2, 50) as usize;
        let save_membership = params.get_bool("save_cluster_membership").unwrap_or(false);

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;

        let mut raw_cont = Vec::with_capacity(cont_vars.len());
        for v in &cont_vars {
            raw_cont.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }
        let mut raw_cat = Vec::with_capacity(cat_vars.len());
        for v in &cat_vars {
            raw_cat.push(extract_category_column(dataset, v, inc_um)?);
        }

        let mut output = ProcedureOutput::new("ml.twostep_cluster", "TwoStep Cluster Analysis");
        let mut saved_rows = Vec::new();
        let mut saved_vals = Vec::new();

        for split in &partitions {
            check_cancelled(ctx)?;
            // Extract listwise complete cases across both continuous and categorical vars
            let mut kept_rows = Vec::new();
            let mut cont_data: Vec<Vec<f64>> = Vec::new();
            let mut cat_raw_keys: Vec<Vec<(CategorySortKey, String)>> = Vec::new();
            let mut ws = Vec::new();

            for &r in &split.row_indices {
                let w = weights_full.get(r).copied().unwrap_or(0.0);
                if w <= 0.0 {
                    continue;
                }
                let mut c_row = Vec::with_capacity(cont_vars.len());
                let mut ok = true;
                for col in &raw_cont {
                    match col.get(r).and_then(|x| *x) {
                        Some(v) if v.is_finite() => c_row.push(v),
                        _ => {
                            ok = false;
                            break;
                        }
                    }
                }
                if !ok {
                    continue;
                }
                let mut k_row = Vec::with_capacity(cat_vars.len());
                for col in &raw_cat {
                    match col.get(r).and_then(|x| x.as_ref()) {
                        Some(pair) => k_row.push(pair.clone()),
                        None => {
                            ok = false;
                            break;
                        }
                    }
                }
                if !ok {
                    continue;
                }
                kept_rows.push(r);
                cont_data.push(c_row);
                cat_raw_keys.push(k_row);
                ws.push(w);
            }

            let n = kept_rows.len();
            if n < 3 {
                output.warnings.push(format!(
                    "{}: insufficient cases ({n}) for TwoStep clustering.",
                    split.label
                ));
                continue;
            }
            let w_sum: f64 = ws.iter().sum();
            let n_cont = cont_vars.len();
            let n_cat = cat_vars.len();

            // Standardize continuous variables
            let mut cont_means = vec![0.0_f64; n_cont];
            let mut cont_sds = vec![1.0_f64; n_cont];
            for j in 0..n_cont {
                let mean = (0..n).map(|i| ws[i] * cont_data[i][j]).sum::<f64>() / w_sum;
                let var = (0..n)
                    .map(|i| ws[i] * (cont_data[i][j] - mean).powi(2))
                    .sum::<f64>()
                    / (w_sum - 1.0).max(1.0);
                cont_means[j] = mean;
                cont_sds[j] = var.sqrt().max(1e-12);
            }
            let z_cont: Vec<Vec<f64>> = (0..n)
                .map(|i| {
                    (0..n_cont)
                        .map(|j| (cont_data[i][j] - cont_means[j]) / cont_sds[j])
                        .collect()
                })
                .collect();

            // Encode categorical variables
            let mut cat_labels_all: Vec<Vec<String>> = Vec::with_capacity(n_cat);
            let mut cat_cardinalities: Vec<usize> = Vec::with_capacity(n_cat);
            let mut cat_codes: Vec<Vec<usize>> = vec![vec![0; n_cat]; n];
            for j in 0..n_cat {
                let mut distinct: IndexMap<CategorySortKey, String> = IndexMap::new();
                for row in &cat_raw_keys {
                    distinct
                        .entry(row[j].0.clone())
                        .or_insert_with(|| row[j].1.clone());
                }
                let mut sorted: Vec<(CategorySortKey, String)> = distinct.into_iter().collect();
                sorted.sort_by(|a, b| a.0.cmp(&b.0));
                for (i, row) in cat_raw_keys.iter().enumerate() {
                    cat_codes[i][j] = sorted.iter().position(|(k, _)| k == &row[j].0).unwrap_or(0);
                }
                cat_cardinalities.push(sorted.len());
                cat_labels_all.push(sorted.into_iter().map(|(_, l)| l).collect());
            }

            // Regularization floor for log-likelihood variance (0.01 in z-space)
            let var_floor = vec![0.01_f64; n_cont];

            // Step 1: CF-Tree pre-clustering (cap at max_leaves = 48)
            let max_leaves = 48usize.min(n);
            let mut leaves: Vec<CfEntry> = Vec::new();
            let mut threshold = 0.0_f64;
            for i in 0..n {
                let mut single = CfEntry::new(n_cont, &cat_cardinalities);
                single.add_point(i, &z_cont[i], &cat_codes[i], ws[i]);
                if leaves.is_empty() {
                    leaves.push(single);
                    continue;
                }
                let mut best_idx = 0usize;
                let mut best_d = f64::INFINITY;
                for (li, leaf) in leaves.iter().enumerate() {
                    let d = cf_distance(leaf, &single, distance, &var_floor);
                    if d < best_d {
                        best_d = d;
                        best_idx = li;
                    }
                }
                if best_d <= threshold {
                    leaves[best_idx].add_point(i, &z_cont[i], &cat_codes[i], ws[i]);
                } else if leaves.len() < max_leaves {
                    leaves.push(single);
                } else {
                    // Merge the two closest leaves and raise threshold
                    let (mut ma, mut mb, mut md) = (0usize, 1usize, f64::INFINITY);
                    for a in 0..leaves.len() {
                        for b in (a + 1)..leaves.len() {
                            let d = cf_distance(&leaves[a], &leaves[b], distance, &var_floor);
                            if d < md {
                                md = d;
                                ma = a;
                                mb = b;
                            }
                        }
                    }
                    threshold = md.max(threshold * 1.1 + 1e-6);
                    let merged = leaves[ma].merged(&leaves[mb]);
                    leaves[ma] = merged;
                    leaves.remove(mb);
                    if best_d <= threshold && best_idx < leaves.len() {
                        leaves[best_idx].add_point(i, &z_cont[i], &cat_codes[i], ws[i]);
                    } else {
                        leaves.push(single);
                    }
                }
            }

            // Step 2: Agglomerative clustering over CF leaves down to k = 1
            let m_leaves = leaves.len();
            let k_max = max_clusters.min(m_leaves).max(1);
            let mut active = leaves;
            let mut snapshots: IndexMap<usize, Vec<CfEntry>> = IndexMap::new();
            let mut merge_dists: IndexMap<usize, f64> = IndexMap::new(); // min dist at k clusters (going k -> k-1)

            while active.len() > 1 {
                check_cancelled(ctx)?;
                let cur_k = active.len();
                if cur_k <= k_max {
                    snapshots.insert(cur_k, active.clone());
                }
                let mut best_a = 0usize;
                let mut best_b = 1usize;
                let mut best_d = f64::INFINITY;
                for a in 0..cur_k {
                    for b in (a + 1)..cur_k {
                        let d = cf_distance(&active[a], &active[b], distance, &var_floor);
                        if d < best_d {
                            best_d = d;
                            best_a = a;
                            best_b = b;
                        }
                    }
                }
                if cur_k <= k_max + 1 {
                    merge_dists.insert(cur_k, best_d);
                }
                let merged = active[best_a].merged(&active[best_b]);
                active[best_a] = merged;
                active.remove(best_b);
            }
            snapshots.insert(1, active);

            // Number of parameters per cluster: 2 * n_cont + sum(L_j - 1)
            let params_per_cluster: f64 = (2 * n_cont) as f64
                + cat_cardinalities
                    .iter()
                    .map(|&l| l.saturating_sub(1) as f64)
                    .sum::<f64>();

            // Compute BIC/AIC for k = 1..=k_max
            let mut ic_vals = vec![0.0_f64; k_max + 1];
            for (k, slot) in ic_vals.iter_mut().enumerate().take(k_max + 1).skip(1) {
                if let Some(clusters) = snapshots.get(&k) {
                    let neg_ll: f64 = clusters.iter().map(|c| c.neg_log_lik(&var_floor)).sum();
                    let m_k = (k as f64) * params_per_cluster;
                    *slot = match criterion {
                        InfoCriterion::Bic => 2.0 * neg_ll + m_k * w_sum.max(2.0).ln(),
                        InfoCriterion::Aic => 2.0 * neg_ll + 2.0 * m_k,
                    };
                }
            }

            // Auto-Clustering Table & optimal k selection (SPSS two-stage rule)
            let mut auto_rows = Vec::with_capacity(k_max);
            let mut auto_labels = Vec::with_capacity(k_max);
            let mut dist_ratios = vec![1.0_f64; k_max + 1];
            let ic_change_1 = if k_max >= 2 {
                (ic_vals[2] - ic_vals[1]).abs().max(1e-12)
            } else {
                1.0
            };

            for k in 1..=k_max {
                auto_labels.push(k.to_string());
                let ic_change = if k >= 2 {
                    Some(ic_vals[k] - ic_vals[k - 1])
                } else {
                    None
                };
                let ratio_change = ic_change.map(|c| c / ic_change_1);
                let d_prev = merge_dists.get(&k).copied();
                let d_next = merge_dists.get(&(k + 1)).copied();
                let ratio_dist = match (d_prev, d_next) {
                    (Some(dp), Some(dn)) if dn > 1e-12 => Some(dp / dn),
                    (Some(dp), Some(_)) if dp > 1e-12 => Some(10.0),
                    _ => None,
                };
                if let Some(rd) = ratio_dist {
                    dist_ratios[k] = rd;
                }
                auto_rows.push(vec![
                    cell_num(ic_vals[k], 3),
                    ic_change.map_or(CellValue::Empty, |v| cell_num(v, 3)),
                    ratio_change.map_or(CellValue::Empty, |v| cell_num(v, 3)),
                    ratio_dist.map_or(CellValue::Empty, |v| cell_num(v, 3)),
                ]);
            }

            let best_k = if let Some(fk) = fixed_clusters {
                fk.clamp(1, k_max)
            } else if k_max <= 1 {
                1
            } else {
                // Stage 1: find maximum k where IC still decreases significantly (ratio_change > 0.04)
                let mut candidate_max = 1usize;
                for k in 2..=k_max {
                    let change = ic_vals[k] - ic_vals[k - 1];
                    if change < 0.0 && (-change / ic_change_1) > 0.04 {
                        candidate_max = k;
                    } else if change >= 0.0 && candidate_max >= 2 {
                        break;
                    }
                }
                // Stage 2: among 2..=candidate_max.max(2), pick k maximizing distance ratio
                let hi = candidate_max.max(2).min(k_max);
                let mut best = 2usize.min(k_max);
                let mut best_score = -1.0_f64;
                for (k, &rd) in dist_ratios.iter().enumerate().take(hi + 1).skip(2) {
                    if rd > best_score {
                        best_score = rd;
                        best = k;
                    }
                }
                best
            };

            let chosen_clusters = snapshots.get(&best_k).cloned().unwrap_or_default();

            // Assign each case to cluster 0..best_k
            let mut labels = vec![0usize; n];
            for (ci, cf) in chosen_clusters.iter().enumerate() {
                for &idx in &cf.member_indices {
                    if idx < n {
                        labels[idx] = ci;
                    }
                }
            }

            // Compute Silhouette measure of cohesion and separation [-1, 1]
            let silhouette = compute_mixed_silhouette(&z_cont, &cat_codes, &labels, best_k);
            let sil_quality = if silhouette >= 0.5 {
                "Good"
            } else if silhouette >= 0.2 {
                "Fair"
            } else {
                "Poor"
            };

            // Model Summary Table
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Model Summary", split),
                "Property",
                vec![
                    "Algorithm".into(),
                    "Inputs".into(),
                    "Clusters".into(),
                    "Silhouette Measure of Cohesion and Separation".into(),
                    "Cluster Quality".into(),
                ],
                "Value",
                vec!["Result".into()],
                vec![
                    vec![CellValue::Text("TwoStep".into())],
                    vec![cell_int((n_cont + n_cat) as i64)],
                    vec![cell_int(best_k as i64)],
                    vec![cell_num(silhouette, 3)],
                    vec![CellValue::Text(sil_quality.into())],
                ],
            )?));

            // Auto-Clustering Table
            let ic_name = match criterion {
                InfoCriterion::Bic => "Schwarz's Bayesian Criterion (BIC)",
                InfoCriterion::Aic => "Akaike's Information Criterion (AIC)",
            };
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Auto-Clustering", split),
                "Number of Clusters",
                auto_labels,
                "Statistics",
                vec![
                    ic_name.into(),
                    "IC Change".into(),
                    "Ratio of IC Changes".into(),
                    "Ratio of Distance Measures".into(),
                ],
                auto_rows,
            )?));

            // Cluster Distribution / Sizes
            let mut size_rows = Vec::with_capacity(best_k + 1);
            let mut size_labels = Vec::with_capacity(best_k + 1);
            for (ci, cf) in chosen_clusters.iter().enumerate() {
                size_labels.push(format!("Cluster {}", ci + 1));
                size_rows.push(vec![
                    cell_num(cf.weight, 0),
                    cell_pct(100.0 * cf.weight / w_sum, 1),
                ]);
            }
            size_labels.push("Combined".into());
            size_rows.push(vec![cell_num(w_sum, 0), cell_pct(100.0, 1)]);
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Cluster Distribution", split),
                "Cluster",
                size_labels,
                "Statistics",
                vec!["N".into(), "% of Combined".into()],
                size_rows,
            )?));

            // Cluster Profiles Table
            let mut prof_row_labels = Vec::new();
            let mut prof_rows = Vec::new();
            let prof_cols: Vec<String> = (1..=best_k).map(|k| format!("Cluster {k}")).collect();
            for (j, v) in cont_vars.iter().enumerate() {
                prof_row_labels.push(format!("{v} (Mean)"));
                let mut row = Vec::with_capacity(best_k);
                for ci in 0..best_k {
                    let mut sw = 0.0;
                    let mut sx = 0.0;
                    for i in 0..n {
                        if labels[i] == ci {
                            sw += ws[i];
                            sx += ws[i] * cont_data[i][j];
                        }
                    }
                    row.push(cell_num(if sw > 0.0 { sx / sw } else { f64::NAN }, 3));
                }
                prof_rows.push(row);
            }
            for (j, v) in cat_vars.iter().enumerate() {
                prof_row_labels.push(format!("{v} (Mode %)"));
                let mut row = Vec::with_capacity(best_k);
                for ci in 0..best_k {
                    let mut counts = vec![0.0_f64; cat_cardinalities[j]];
                    let mut sw = 0.0;
                    for i in 0..n {
                        if labels[i] == ci {
                            counts[cat_codes[i][j]] += ws[i];
                            sw += ws[i];
                        }
                    }
                    let (best_c, best_cnt) = counts
                        .iter()
                        .enumerate()
                        .max_by(|a, b| a.1.total_cmp(b.1))
                        .map(|(idx, &cnt)| (idx, cnt))
                        .unwrap_or((0, 0.0));
                    let lbl = cat_labels_all[j].get(best_c).cloned().unwrap_or_default();
                    let pct = if sw > 0.0 { 100.0 * best_cnt / sw } else { 0.0 };
                    row.push(CellValue::Text(format!("{lbl} ({pct:.1}%)")));
                }
                prof_rows.push(row);
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Cluster Profiles", split),
                "Variable",
                prof_row_labels,
                "Cluster",
                prof_cols,
                prof_rows,
            )?));

            // Predictor Importance (0..1)
            let mut imp_raw: Vec<(String, f64)> = Vec::with_capacity(n_cont + n_cat);
            for (j, v) in cont_vars.iter().enumerate() {
                let pval = oneway_anova_p(&cont_data, j, &labels, &ws, best_k);
                let score = -pval.clamp(1e-300, 1.0).log10();
                imp_raw.push((v.clone(), score));
            }
            for (j, v) in cat_vars.iter().enumerate() {
                let pval =
                    chi2_cluster_p(&cat_codes, j, cat_cardinalities[j], &labels, &ws, best_k);
                let score = -pval.clamp(1e-300, 1.0).log10();
                imp_raw.push((v.clone(), score));
            }
            let max_imp = imp_raw
                .iter()
                .map(|(_, s)| *s)
                .fold(0.0_f64, f64::max)
                .max(1e-12);
            imp_raw.sort_by(|a, b| b.1.total_cmp(&a.1));
            let imp_labels: Vec<String> = imp_raw.iter().map(|(v, _)| v.clone()).collect();
            let imp_rows: Vec<Vec<CellValue>> = imp_raw
                .iter()
                .map(|(_, s)| vec![cell_num((s / max_imp).clamp(0.0, 1.0), 3)])
                .collect();
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Predictor Importance", split),
                "Predictor",
                imp_labels,
                "Importance",
                vec!["Importance (0-1)".into()],
                imp_rows,
            )?));

            if save_membership {
                saved_rows.extend_from_slice(&kept_rows);
                saved_vals.extend(labels.iter().map(|&c| (c + 1) as f64));
            }
        }

        if save_membership && !saved_rows.is_empty() {
            let name = save_numeric_column(
                dataset,
                "TSC",
                "TwoStep Cluster Number",
                &saved_rows,
                &saved_vals,
                0,
                MeasureLevel::Nominal,
            )?;
            output.push_item(OutputItem::Notes(vec![("Saved Variable".into(), name)]));
        }

        Ok(output)
    }
}

fn resolve_twostep_vars(
    dataset: &Dataset,
    params: &ProcedureParams,
) -> StatResult<(Vec<String>, Vec<String>)> {
    let explicit_cont = params
        .get_string_list("continuous_vars")
        .map(|s| s.to_vec());
    let explicit_cat = params
        .get_string_list("categorical_vars")
        .map(|s| s.to_vec());
    if explicit_cont.is_some() || explicit_cat.is_some() {
        return Ok((
            explicit_cont.unwrap_or_default(),
            explicit_cat.unwrap_or_default(),
        ));
    }
    let all = params.require_string_list("variables", true)?;
    let mut cont = Vec::new();
    let mut cat = Vec::new();
    for v in all {
        let meta = dataset.require_variable(v)?;
        if meta.var_type.is_string() || matches!(meta.measure, MeasureLevel::Nominal) {
            cat.push(v.clone());
        } else {
            cont.push(v.clone());
        }
    }
    Ok((cont, cat))
}

fn compute_mixed_silhouette(
    z_cont: &[Vec<f64>],
    cat_codes: &[Vec<usize>],
    labels: &[usize],
    k: usize,
) -> f64 {
    let n = labels.len();
    if k < 2 || n < 2 {
        return 0.0;
    }
    let n_cont = z_cont.first().map(Vec::len).unwrap_or(0);
    let n_cat = cat_codes.first().map(Vec::len).unwrap_or(0);
    // Cap exact pairwise computation at 400 sampled indices for performance on huge datasets
    let step = (n / 400).max(1);
    let sample_idx: Vec<usize> = (0..n).step_by(step).collect();
    let dist_fn = |a: usize, b: usize| -> f64 {
        let mut d2 = 0.0;
        for j in 0..n_cont {
            let diff = z_cont[a][j] - z_cont[b][j];
            d2 += diff * diff;
        }
        for j in 0..n_cat {
            if cat_codes[a][j] != cat_codes[b][j] {
                d2 += 1.0;
            }
        }
        d2.sqrt()
    };

    let mut sil_sum = 0.0;
    let mut sil_cnt = 0usize;
    for &i in &sample_idx {
        let ci = labels[i];
        let mut sum_by_c = vec![0.0_f64; k];
        let mut cnt_by_c = vec![0usize; k];
        for &j in &sample_idx {
            if i == j {
                continue;
            }
            let cj = labels[j];
            sum_by_c[cj] += dist_fn(i, j);
            cnt_by_c[cj] += 1;
        }
        let a_i = if cnt_by_c[ci] > 0 {
            sum_by_c[ci] / (cnt_by_c[ci] as f64)
        } else {
            0.0
        };
        let mut b_i = f64::INFINITY;
        for c in 0..k {
            if c != ci && cnt_by_c[c] > 0 {
                let m = sum_by_c[c] / (cnt_by_c[c] as f64);
                if m < b_i {
                    b_i = m;
                }
            }
        }
        if b_i.is_finite() {
            let denom = a_i.max(b_i);
            let s = if denom > 1e-12 {
                (b_i - a_i) / denom
            } else {
                0.0
            };
            sil_sum += s;
            sil_cnt += 1;
        }
    }
    if sil_cnt > 0 {
        (sil_sum / (sil_cnt as f64)).clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

fn oneway_anova_p(
    data: &[Vec<f64>],
    col: usize,
    labels: &[usize],
    weights: &[f64],
    k: usize,
) -> f64 {
    if k < 2 {
        return 1.0;
    }
    let n = data.len();
    let w_sum: f64 = weights.iter().sum();
    let grand_mean: f64 = (0..n).map(|i| weights[i] * data[i][col]).sum::<f64>() / w_sum.max(1e-12);
    let mut c_w = vec![0.0_f64; k];
    let mut c_s = vec![0.0_f64; k];
    for i in 0..n {
        let c = labels[i];
        c_w[c] += weights[i];
        c_s[c] += weights[i] * data[i][col];
    }
    let mut ss_b = 0.0;
    let mut ss_w = 0.0;
    let mut c_means = vec![0.0_f64; k];
    for c in 0..k {
        if c_w[c] > 0.0 {
            c_means[c] = c_s[c] / c_w[c];
            ss_b += c_w[c] * (c_means[c] - grand_mean).powi(2);
        }
    }
    for i in 0..n {
        ss_w += weights[i] * (data[i][col] - c_means[labels[i]]).powi(2);
    }
    let df1 = (k - 1) as f64;
    let df2 = (w_sum - (k as f64)).max(1.0);
    let ms_b = ss_b / df1;
    let ms_w = ss_w / df2;
    if ms_w <= 1e-15 {
        return if ms_b > 1e-15 { 1e-300 } else { 1.0 };
    }
    f_upper_p(ms_b / ms_w, df1, df2)
}

fn chi2_cluster_p(
    cat_codes: &[Vec<usize>],
    col: usize,
    n_cats: usize,
    labels: &[usize],
    weights: &[f64],
    k: usize,
) -> f64 {
    if k < 2 || n_cats < 2 {
        return 1.0;
    }
    let mut table = vec![vec![0.0_f64; n_cats]; k];
    let mut r_sum = vec![0.0_f64; k];
    let mut c_sum = vec![0.0_f64; n_cats];
    let mut total = 0.0;
    for i in 0..cat_codes.len() {
        let c = labels[i];
        let v = cat_codes[i][col];
        let w = weights[i];
        table[c][v] += w;
        r_sum[c] += w;
        c_sum[v] += w;
        total += w;
    }
    if total <= 0.0 {
        return 1.0;
    }
    let mut chi2 = 0.0;
    for c in 0..k {
        for v in 0..n_cats {
            let exp = r_sum[c] * c_sum[v] / total;
            if exp > 1e-12 {
                chi2 += (table[c][v] - exp).powi(2) / exp;
            }
        }
    }
    let df = ((k - 1) * (n_cats - 1)) as f64;
    chi2_upper_p(chi2, df)
}

// ===========================================================================
// 2. K-MEANS CLUSTER (`ml.kmeans`)
// ===========================================================================

/// K-Means Cluster Analysis (`ml.kmeans`).
pub struct KMeansProcedure;

impl StatisticalProcedure for KMeansProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "ml.kmeans".into(),
            name: "K-Means Cluster Analysis".into(),
            category: ProcedureCategory::Classify,
            description: "Quick Cluster (K-Means) with SPSS MaxMin or K-Means++ initialization, ANOVA, and QCL_1/QCL_2 saving.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let vars = params.require_string_list("variables", true)?;
        require_numeric_vars(dataset, vars)?;
        let k = params.get_i64("n_clusters").unwrap_or(2);
        if k < 2 {
            return Err(StatError::InvalidParameter {
                name: "n_clusters".into(),
                reason: "n_clusters must be at least 2".into(),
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
        let vars = params.require_string_list("variables", true)?.to_vec();
        let p = vars.len();
        let k = params.get_i64("n_clusters").unwrap_or(2).clamp(2, 100) as usize;
        let use_pp = params
            .get_string("init_method")
            .map(|s| {
                let l = s.to_ascii_lowercase();
                l.contains("plus") || l == "kmeans++" || l == "kmeans_plus_plus"
            })
            .unwrap_or(false);
        let standardize = params.get_bool("standardize").unwrap_or(false);
        let max_iter = params.get_i64("max_iter").unwrap_or(10).clamp(1, 500) as usize;
        let convergence = params.get_f64("convergence").unwrap_or(0.02).max(0.0);
        let save_cluster = params.get_bool("save_cluster_membership").unwrap_or(false);
        let save_dist = params.get_bool("save_distance").unwrap_or(false);
        let show_membership = params.get_bool("show_membership").unwrap_or(false);

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;

        let mut raw_cols = Vec::with_capacity(p);
        for v in &vars {
            raw_cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }

        let mut output = ProcedureOutput::new("ml.kmeans", "Quick Cluster (K-Means)");
        let mut saved_rows = Vec::new();
        let mut saved_clusters = Vec::new();
        let mut saved_dists = Vec::new();

        for split in &partitions {
            check_cancelled(ctx)?;
            let (kept_rows, raw_data, ws) =
                extract_listwise_indexed(&raw_cols, &weights_full, &split.row_indices);
            let n = raw_data.len();
            if n < k {
                output.warnings.push(format!(
                    "{}: fewer valid cases ({n}) than clusters ({k}); skipped.",
                    split.label
                ));
                continue;
            }
            let w_sum: f64 = ws.iter().sum();

            // Optionally standardize
            let data: Vec<Vec<f64>> = if standardize {
                let mut means = vec![0.0; p];
                let mut sds = vec![1.0; p];
                for j in 0..p {
                    let m = (0..n).map(|i| ws[i] * raw_data[i][j]).sum::<f64>() / w_sum;
                    let v = (0..n)
                        .map(|i| ws[i] * (raw_data[i][j] - m).powi(2))
                        .sum::<f64>()
                        / (w_sum - 1.0).max(1.0);
                    means[j] = m;
                    sds[j] = v.sqrt().max(1e-12);
                }
                (0..n)
                    .map(|i| {
                        (0..p)
                            .map(|j| (raw_data[i][j] - means[j]) / sds[j])
                            .collect()
                    })
                    .collect()
            } else {
                raw_data.clone()
            };

            let mut rng = make_rng(ctx.random_seed);
            let init_centers = if use_pp {
                kmeans_plus_plus_init(&data, k, &mut rng)
            } else {
                spss_maxmin_init(&data, k)
            };

            // Minimum distance between initial centers (for SPSS convergence criterion)
            let mut min_init_dist = f64::INFINITY;
            for a in 0..k {
                for b in (a + 1)..k {
                    let d = euclid_dist(&init_centers[a], &init_centers[b]);
                    if d < min_init_dist {
                        min_init_dist = d;
                    }
                }
            }
            let min_init_dist = if min_init_dist.is_finite() && min_init_dist > 1e-12 {
                min_init_dist
            } else {
                1.0
            };

            // Initial Cluster Centers Table
            let c_cols: Vec<String> = (1..=k).map(|c| format!("{c}")).collect();
            output.push_item(OutputItem::PivotTable(build_centers_table(
                &title_with_split("Initial Cluster Centers", split),
                &vars,
                &init_centers,
                &c_cols,
            )?));

            // Iterative Lloyd updates
            let mut centers = init_centers;
            let mut assign = vec![0usize; n];
            let mut dists = vec![0.0_f64; n];
            let mut iter_history: Vec<(usize, Vec<f64>)> = Vec::new();

            for iter in 1..=max_iter {
                check_cancelled(ctx)?;
                // Assignment step
                for i in 0..n {
                    let mut best_c = 0usize;
                    let mut best_d = f64::INFINITY;
                    for (c, center) in centers.iter().enumerate() {
                        let d = euclid_dist(&data[i], center);
                        if d < best_d {
                            best_d = d;
                            best_c = c;
                        }
                    }
                    assign[i] = best_c;
                    dists[i] = best_d;
                }

                // Update step with empty-cluster safeguard
                let mut new_centers = vec![vec![0.0_f64; p]; k];
                let mut c_weights = vec![0.0_f64; k];
                for i in 0..n {
                    let c = assign[i];
                    c_weights[c] += ws[i];
                    for j in 0..p {
                        new_centers[c][j] += ws[i] * data[i][j];
                    }
                }
                for c in 0..k {
                    if c_weights[c] > 0.0 {
                        for val in &mut new_centers[c] {
                            *val /= c_weights[c];
                        }
                    } else {
                        // Reassign farthest point from its center to empty cluster
                        if let Some((far_i, _)) =
                            dists.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))
                        {
                            new_centers[c] = data[far_i].clone();
                            assign[far_i] = c;
                            dists[far_i] = 0.0;
                        }
                    }
                }

                let changes: Vec<f64> = (0..k)
                    .map(|c| euclid_dist(&centers[c], &new_centers[c]))
                    .collect();
                let max_change = changes.iter().copied().fold(0.0_f64, f64::max);
                iter_history.push((iter, changes));
                centers = new_centers;
                if max_change <= convergence * min_init_dist {
                    break;
                }
            }

            // Final assignment pass
            for i in 0..n {
                let mut best_c = 0usize;
                let mut best_d = f64::INFINITY;
                for (c, center) in centers.iter().enumerate() {
                    let d = euclid_dist(&data[i], center);
                    if d < best_d {
                        best_d = d;
                        best_c = c;
                    }
                }
                assign[i] = best_c;
                dists[i] = best_d;
            }

            // Iteration History Table
            let iter_labels: Vec<String> =
                iter_history.iter().map(|(it, _)| it.to_string()).collect();
            let iter_rows: Vec<Vec<CellValue>> = iter_history
                .iter()
                .map(|(_, ch)| ch.iter().map(|&v| cell_num(v, 3)).collect())
                .collect();
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Iteration History", split),
                "Iteration",
                iter_labels,
                "Change in Cluster Centers",
                c_cols.clone(),
                iter_rows,
            )?));

            // Final Cluster Centers Table
            output.push_item(OutputItem::PivotTable(build_centers_table(
                &title_with_split("Final Cluster Centers", split),
                &vars,
                &centers,
                &c_cols,
            )?));

            // Distances between Final Cluster Centers
            let mut dist_rows = Vec::with_capacity(k);
            for a in 0..k {
                let mut row = Vec::with_capacity(k);
                for b in 0..k {
                    if a == b {
                        row.push(CellValue::Empty);
                    } else {
                        row.push(cell_num(euclid_dist(&centers[a], &centers[b]), 3));
                    }
                }
                dist_rows.push(row);
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Distances between Final Cluster Centers", split),
                "Cluster",
                c_cols.clone(),
                "Cluster",
                c_cols.clone(),
                dist_rows,
            )?));

            // ANOVA Table
            let mut anova_rows = Vec::with_capacity(p);
            let df1 = (k - 1) as f64;
            let df2 = (w_sum - (k as f64)).max(1.0);
            for j in 0..p {
                let grand_m = (0..n).map(|i| ws[i] * data[i][j]).sum::<f64>() / w_sum;
                let mut cw = vec![0.0_f64; k];
                for i in 0..n {
                    cw[assign[i]] += ws[i];
                }
                let ss_b: f64 = (0..k)
                    .map(|c| cw[c] * (centers[c][j] - grand_m).powi(2))
                    .sum();
                let ss_w: f64 = (0..n)
                    .map(|i| ws[i] * (data[i][j] - centers[assign[i]][j]).powi(2))
                    .sum();
                let ms_b = ss_b / df1;
                let ms_w = ss_w / df2;
                let f_val = if ms_w > 1e-15 { ms_b / ms_w } else { f64::NAN };
                let p_val = f_upper_p(f_val, df1, df2);
                anova_rows.push(vec![
                    cell_num(ms_b, 3),
                    cell_int(df1 as i64),
                    cell_num(ms_w, 3),
                    cell_int(df2.round() as i64),
                    cell_num(f_val, 3),
                    cell_p(p_val),
                ]);
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("ANOVA", split),
                "Variable",
                vars.clone(),
                "Statistics",
                vec![
                    "Cluster Mean Square".into(),
                    "Cluster df".into(),
                    "Error Mean Square".into(),
                    "Error df".into(),
                    "F".into(),
                    "Sig.".into(),
                ],
                anova_rows,
            )?));

            // Number of Cases in each Cluster
            let mut counts = vec![0.0_f64; k];
            for i in 0..n {
                counts[assign[i]] += ws[i];
            }
            let mut cnt_labels: Vec<String> = (1..=k).map(|c| format!("Cluster {c}")).collect();
            cnt_labels.push("Valid".into());
            let mut cnt_rows: Vec<Vec<CellValue>> =
                counts.iter().map(|&c| vec![cell_num(c, 0)]).collect();
            cnt_rows.push(vec![cell_num(w_sum, 0)]);
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Number of Cases in each Cluster", split),
                "Cluster",
                cnt_labels,
                "Count",
                vec!["N".into()],
                cnt_rows,
            )?));

            // Optional Cluster Membership Table
            if show_membership {
                let limit = n.min(200);
                let m_labels: Vec<String> = (0..limit)
                    .map(|i| format!("{}", kept_rows[i] + 1))
                    .collect();
                let m_rows: Vec<Vec<CellValue>> = (0..limit)
                    .map(|i| vec![cell_int((assign[i] + 1) as i64), cell_num(dists[i], 3)])
                    .collect();
                output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                    title_with_split("Cluster Membership", split),
                    "Case Number",
                    m_labels,
                    "Membership",
                    vec!["Cluster".into(), "Distance".into()],
                    m_rows,
                )?));
            }

            if save_cluster || save_dist {
                saved_rows.extend_from_slice(&kept_rows);
                saved_clusters.extend(assign.iter().map(|&c| (c + 1) as f64));
                saved_dists.extend_from_slice(&dists);
            }
        }

        let mut saved_names = Vec::new();
        if save_cluster && !saved_rows.is_empty() {
            let name = save_numeric_column(
                dataset,
                "QCL",
                "Cluster Number of Case",
                &saved_rows,
                &saved_clusters,
                0,
                MeasureLevel::Nominal,
            )?;
            saved_names.push(name);
        }
        if save_dist && !saved_rows.is_empty() {
            let name = save_numeric_column(
                dataset,
                "QCL",
                "Distance of Case from its Classification Cluster Center",
                &saved_rows,
                &saved_dists,
                5,
                MeasureLevel::Scale,
            )?;
            saved_names.push(name);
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

fn euclid_dist(a: &[f64], b: &[f64]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(&x, &y)| (x - y) * (x - y))
        .sum::<f64>()
        .sqrt()
}

fn spss_maxmin_init(data: &[Vec<f64>], k: usize) -> Vec<Vec<f64>> {
    let n = data.len();
    let mut centers: Vec<Vec<f64>> = Vec::with_capacity(k);
    // Start with first k points
    for row in data.iter().take(k) {
        centers.push(row.clone());
    }
    // SPSS Quick Cluster initial center refinement pass
    for x in data.iter().skip(k).take(n.saturating_sub(k)) {
        // Find smallest distance among existing centers
        let mut min_pair_d = f64::INFINITY;
        let mut pa = 0usize;
        let mut pb = 1usize;
        for a in 0..k {
            for b in (a + 1)..k {
                let d = euclid_dist(&centers[a], &centers[b]);
                if d < min_pair_d {
                    min_pair_d = d;
                    pa = a;
                    pb = b;
                }
            }
        }
        // Find closest and second-closest center to x
        let mut d1 = f64::INFINITY;
        let mut c1 = 0usize;
        let mut d2 = f64::INFINITY;
        for (c, ctr) in centers.iter().enumerate() {
            let d = euclid_dist(x, ctr);
            if d < d1 {
                d2 = d1;
                d1 = d;
                c1 = c;
            } else if d < d2 {
                d2 = d;
            }
        }
        if d1 > min_pair_d {
            // Replace whichever of pa, pb is closer to x
            if euclid_dist(x, &centers[pa]) < euclid_dist(x, &centers[pb]) {
                centers[pa] = x.clone();
            } else {
                centers[pb] = x.clone();
            }
        } else {
            // Check if x is farther from second-closest than c1 is from its closest neighbor
            let mut min_c1 = f64::INFINITY;
            for (c, ctr) in centers.iter().enumerate() {
                if c != c1 {
                    min_c1 = min_c1.min(euclid_dist(&centers[c1], ctr));
                }
            }
            if d2 > min_c1 {
                centers[c1] = x.clone();
            }
        }
    }
    centers
}

fn kmeans_plus_plus_init(
    data: &[Vec<f64>],
    k: usize,
    rng: &mut rand::rngs::StdRng,
) -> Vec<Vec<f64>> {
    let n = data.len();
    let mut centers = Vec::with_capacity(k);
    let first = rng.random_range(0..n);
    centers.push(data[first].clone());
    let mut min_d2 = vec![f64::INFINITY; n];

    for _ in 1..k {
        let last = &centers[centers.len() - 1];
        let mut sum_d2 = 0.0_f64;
        for i in 0..n {
            let d2: f64 = data[i]
                .iter()
                .zip(last)
                .map(|(&a, &b)| (a - b) * (a - b))
                .sum();
            if d2 < min_d2[i] {
                min_d2[i] = d2;
            }
            sum_d2 += min_d2[i];
        }
        if sum_d2 <= 1e-15 {
            centers.push(data[rng.random_range(0..n)].clone());
            continue;
        }
        let target: f64 = rng.random_range(0.0..sum_d2);
        let mut acc = 0.0_f64;
        let mut chosen = n - 1;
        for (i, &d2) in min_d2.iter().enumerate() {
            acc += d2;
            if acc >= target {
                chosen = i;
                break;
            }
        }
        centers.push(data[chosen].clone());
    }
    centers
}

fn build_centers_table(
    title: &str,
    vars: &[String],
    centers: &[Vec<f64>],
    col_labels: &[String],
) -> StatResult<PivotTable> {
    let p = vars.len();
    let k = centers.len();
    let mut rows = Vec::with_capacity(p);
    for j in 0..p {
        let mut row = Vec::with_capacity(k);
        for c in centers {
            row.push(cell_num(c[j], 3));
        }
        rows.push(row);
    }
    PivotTable::new_simple_2d(
        title,
        "Variable",
        vars.to_vec(),
        "Cluster",
        col_labels.to_vec(),
        rows,
    )
}

// ===========================================================================
// 3. HIERARCHICAL CLUSTER (`ml.hierarchical_cluster`)
// ===========================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LinkageMethod {
    BetweenGroups,
    WithinGroups,
    NearestNeighbor,
    FurthestNeighbor,
    Centroid,
    Median,
    Ward,
}

impl LinkageMethod {
    fn from_param(s: Option<&str>) -> Self {
        match s.map(|v| v.to_ascii_lowercase()).as_deref() {
            Some("within_groups") | Some("waverage") => Self::WithinGroups,
            Some("nearest_neighbor") | Some("single") => Self::NearestNeighbor,
            Some("furthest_neighbor") | Some("complete") => Self::FurthestNeighbor,
            Some("centroid") => Self::Centroid,
            Some("median") => Self::Median,
            Some("ward") => Self::Ward,
            _ => Self::BetweenGroups,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum DistanceMetric {
    SquaredEuclidean,
    Euclidean,
    Manhattan,
    Chebychev,
    Minkowski(f64),
    Cosine,
    PearsonCorrelation,
}

impl DistanceMetric {
    fn from_param(s: Option<&str>, minkowski_p: f64) -> Self {
        match s.map(|v| v.to_ascii_lowercase()).as_deref() {
            Some("euclidean") => Self::Euclidean,
            Some("manhattan") | Some("block") | Some("city_block") => Self::Manhattan,
            Some("chebychev") | Some("chebyshev") => Self::Chebychev,
            Some("minkowski") => Self::Minkowski(minkowski_p.max(1.0)),
            Some("cosine") => Self::Cosine,
            Some("pearson") | Some("pearson_correlation") | Some("correlation") => {
                Self::PearsonCorrelation
            }
            _ => Self::SquaredEuclidean,
        }
    }

    fn compute(self, a: &[f64], b: &[f64]) -> f64 {
        match self {
            Self::SquaredEuclidean => a.iter().zip(b).map(|(&x, &y)| (x - y).powi(2)).sum(),
            Self::Euclidean => a
                .iter()
                .zip(b)
                .map(|(&x, &y)| (x - y).powi(2))
                .sum::<f64>()
                .sqrt(),
            Self::Manhattan => a.iter().zip(b).map(|(&x, &y)| (x - y).abs()).sum(),
            Self::Chebychev => a
                .iter()
                .zip(b)
                .map(|(&x, &y)| (x - y).abs())
                .fold(0.0_f64, f64::max),
            Self::Minkowski(p) => a
                .iter()
                .zip(b)
                .map(|(&x, &y)| (x - y).abs().powf(p))
                .sum::<f64>()
                .powf(1.0 / p),
            Self::Cosine => {
                let dot: f64 = a.iter().zip(b).map(|(&x, &y)| x * y).sum();
                let na: f64 = a.iter().map(|&x| x * x).sum::<f64>().sqrt();
                let nb: f64 = b.iter().map(|&y| y * y).sum::<f64>().sqrt();
                if na > 1e-15 && nb > 1e-15 {
                    (1.0 - (dot / (na * nb)).clamp(-1.0, 1.0)).max(0.0)
                } else {
                    1.0
                }
            }
            Self::PearsonCorrelation => {
                let m = a.len() as f64;
                if m < 2.0 {
                    return 0.0;
                }
                let ma: f64 = a.iter().sum::<f64>() / m;
                let mb: f64 = b.iter().sum::<f64>() / m;
                let mut num = 0.0;
                let mut da = 0.0;
                let mut db = 0.0;
                for (&x, &y) in a.iter().zip(b) {
                    let dx = x - ma;
                    let dy = y - mb;
                    num += dx * dy;
                    da += dx * dx;
                    db += dy * dy;
                }
                let denom = (da * db).sqrt();
                if denom > 1e-15 {
                    (1.0 - (num / denom).clamp(-1.0, 1.0)).max(0.0)
                } else {
                    1.0
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StandMode {
    None,
    ZScore,
    RangeNeg1To1,
    Range0To1,
}

impl StandMode {
    fn from_param(s: Option<&str>) -> Self {
        match s.map(|v| v.to_ascii_lowercase()).as_deref() {
            Some("zscore") | Some("z_score") | Some("z") => Self::ZScore,
            Some("range_neg1_to_1") | Some("neg1_1") => Self::RangeNeg1To1,
            Some("range_0_to_1") | Some("0_1") => Self::Range0To1,
            _ => Self::None,
        }
    }
}

/// Hierarchical Cluster Analysis (`ml.hierarchical_cluster`).
pub struct HierarchicalClusterProcedure;

impl StatisticalProcedure for HierarchicalClusterProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "ml.hierarchical_cluster".into(),
            name: "Hierarchical Cluster Analysis".into(),
            category: ProcedureCategory::Classify,
            description: "Agglomerative hierarchical clustering with 7 linkage methods, 7 distance measures, standardization, and 0..25 Dendrogram.".into(),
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
        let p = vars.len();
        let linkage = LinkageMethod::from_param(params.get_string("linkage"));
        let minkowski_p = params.get_f64("minkowski_p").unwrap_or(2.0);
        let metric = DistanceMetric::from_param(params.get_string("distance"), minkowski_p);
        let stand = StandMode::from_param(params.get_string("standardize"));
        let show_proximity = params.get_bool("show_proximity").unwrap_or(false);

        // Save cluster membership: single `n_clusters` or range `[min_clusters, max_clusters]`
        let save_ks: Vec<usize> = if let (Some(lo), Some(hi)) = (
            params.get_i64("min_clusters"),
            params.get_i64("max_clusters"),
        ) {
            let a = lo.clamp(2, 50) as usize;
            let b = hi.clamp(a as i64, 50) as usize;
            (a..=b).collect()
        } else if let Some(k) = params.get_i64("save_n_clusters").or_else(|| {
            if params.get_bool("save_cluster_membership").unwrap_or(false) {
                params.get_i64("n_clusters")
            } else {
                None
            }
        }) {
            vec![k.clamp(2, 50) as usize]
        } else {
            Vec::new()
        };

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;

        let mut raw_cols = Vec::with_capacity(p);
        for v in &vars {
            raw_cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }

        let mut output =
            ProcedureOutput::new("ml.hierarchical_cluster", "Hierarchical Cluster Analysis");
        let mut save_buffers: IndexMap<usize, (Vec<usize>, Vec<f64>)> = save_ks
            .iter()
            .map(|&k| (k, (Vec::new(), Vec::new())))
            .collect();

        for split in &partitions {
            check_cancelled(ctx)?;
            let total_cases = split.row_indices.len();
            let (kept_rows, raw_data, _ws) =
                extract_listwise_indexed(&raw_cols, &weights_full, &split.row_indices);
            let n = raw_data.len();

            // Case Processing Summary
            let excluded = total_cases.saturating_sub(n);
            let pct_v = if total_cases > 0 {
                100.0 * (n as f64) / (total_cases as f64)
            } else {
                0.0
            };
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Case Processing Summary", split),
                "Cases",
                vec!["Valid".into(), "Missing".into(), "Total".into()],
                "Summary",
                vec!["N".into(), "Percent".into()],
                vec![
                    vec![cell_int(n as i64), cell_pct(pct_v, 1)],
                    vec![cell_int(excluded as i64), cell_pct(100.0 - pct_v, 1)],
                    vec![cell_int(total_cases as i64), cell_pct(100.0, 1)],
                ],
            )?));

            if n < 2 {
                output.warnings.push(format!(
                    "{}: fewer than 2 valid cases ({n}); skipped.",
                    split.label
                ));
                continue;
            }

            // Standardize data
            let data = standardize_matrix(&raw_data, stand);

            // Compute pairwise distance matrix (n x n)
            let mut d_orig = vec![vec![0.0_f64; n]; n];
            for i in 0..n {
                for j in (i + 1)..n {
                    let d = metric.compute(&data[i], &data[j]);
                    d_orig[i][j] = d;
                    d_orig[j][i] = d;
                }
            }

            // Optional Proximity Matrix (capped at 50x50 for table readability)
            if show_proximity {
                let lim = n.min(50);
                let p_lbls: Vec<String> =
                    (0..lim).map(|i| format!("{}", kept_rows[i] + 1)).collect();
                let mut p_rows = Vec::with_capacity(lim);
                for row_d in d_orig.iter().take(lim) {
                    p_rows.push(row_d.iter().take(lim).map(|&v| cell_num(v, 3)).collect());
                }
                output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                    title_with_split("Proximity Matrix", split),
                    "Case",
                    p_lbls.clone(),
                    "Case",
                    p_lbls,
                    p_rows,
                )?));
            }

            // Agglomerative clustering (n - 1 stages)
            let mut active: Vec<bool> = vec![true; n];
            let mut members: Vec<Vec<usize>> = (0..n).map(|i| vec![i]).collect();
            let mut rep_id: Vec<usize> = (0..n).map(|i| i + 1).collect(); // 1-based smallest case id
            let mut last_stage: Vec<usize> = vec![0; n]; // 0 means original case
            let mut d_mat = d_orig.clone();
            let mut within_ss = vec![0.0_f64; n]; // for Ward & WithinGroups

            #[derive(Clone)]
            struct StageRec {
                stage: usize,
                c1: usize,
                c2: usize,
                coeff: f64,
                first1: usize,
                first2: usize,
                next_stage: usize,
                merged_rep: usize,
            }
            let mut stages: Vec<StageRec> = Vec::with_capacity(n - 1);
            let mut memberships_at_k: IndexMap<usize, Vec<usize>> = IndexMap::new();

            for st in 1..n {
                check_cancelled(ctx)?;
                let cur_k = n - st + 1;
                if save_buffers.contains_key(&cur_k) {
                    memberships_at_k.insert(cur_k, extract_cluster_labels(&active, &members, n));
                }

                // Find pair (a, b) with minimum linkage distance
                let mut best_a = 0usize;
                let mut best_b = 0usize;
                let mut best_d = f64::INFINITY;
                for a in 0..n {
                    if !active[a] {
                        continue;
                    }
                    for b in (a + 1)..n {
                        if !active[b] {
                            continue;
                        }
                        if d_mat[a][b] < best_d {
                            best_d = d_mat[a][b];
                            best_a = a;
                            best_b = b;
                        }
                    }
                }

                // Order by representative id
                let (keep, drop) = if rep_id[best_a] <= rep_id[best_b] {
                    (best_a, best_b)
                } else {
                    (best_b, best_a)
                };

                let na = members[keep].len() as f64;
                let nb = members[drop].len() as f64;
                let coeff = match linkage {
                    LinkageMethod::Ward => within_ss[keep] + within_ss[drop] + best_d,
                    _ => best_d,
                };

                let first1 = last_stage[keep];
                let first2 = last_stage[drop];
                let c1 = rep_id[keep];
                let c2 = rep_id[drop];
                if first1 > 0 {
                    stages[first1 - 1].next_stage = st;
                }
                if first2 > 0 {
                    stages[first2 - 1].next_stage = st;
                }
                stages.push(StageRec {
                    stage: st,
                    c1,
                    c2,
                    coeff,
                    first1,
                    first2,
                    next_stage: 0,
                    merged_rep: c1.min(c2),
                });

                // Merge drop into keep
                let mut new_members = members[keep].clone();
                new_members.extend_from_slice(&members[drop]);
                let new_within = within_ss[keep] + within_ss[drop] + best_d;

                // Update distances from merged cluster to all other active clusters
                for k_idx in 0..n {
                    if !active[k_idx] || k_idx == keep || k_idx == drop {
                        continue;
                    }
                    let nk = members[k_idx].len() as f64;
                    let dak = d_mat[keep][k_idx];
                    let dbk = d_mat[drop][k_idx];
                    let dab = d_mat[keep][drop];
                    let d_new = match linkage {
                        LinkageMethod::NearestNeighbor => dak.min(dbk),
                        LinkageMethod::FurthestNeighbor => dak.max(dbk),
                        LinkageMethod::BetweenGroups => (na * dak + nb * dbk) / (na + nb),
                        LinkageMethod::WithinGroups => {
                            // Average pairwise distance across union (keep U drop U k_idx)
                            let mut union_idx = new_members.clone();
                            union_idx.extend_from_slice(&members[k_idx]);
                            let m = union_idx.len();
                            let mut sum = 0.0;
                            for i in 0..m {
                                for j in (i + 1)..m {
                                    sum += d_orig[union_idx[i]][union_idx[j]];
                                }
                            }
                            let pairs = (m * (m - 1)) as f64 / 2.0;
                            if pairs > 0.0 {
                                sum / pairs
                            } else {
                                0.0
                            }
                        }
                        LinkageMethod::Centroid => {
                            let v = (na * dak + nb * dbk) / (na + nb)
                                - (na * nb * dab) / ((na + nb) * (na + nb));
                            v.max(0.0)
                        }
                        LinkageMethod::Median => (0.5 * dak + 0.5 * dbk - 0.25 * dab).max(0.0),
                        LinkageMethod::Ward => {
                            let denom = na + nb + nk;
                            (((na + nk) * dak + (nb + nk) * dbk - nk * dab) / denom).max(0.0)
                        }
                    };
                    d_mat[keep][k_idx] = d_new;
                    d_mat[k_idx][keep] = d_new;
                }

                members[keep] = new_members;
                within_ss[keep] = new_within;
                rep_id[keep] = c1.min(c2);
                last_stage[keep] = st;
                active[drop] = false;
            }

            // Record saved memberships
            for (&k_req, (r_buf, v_buf)) in &mut save_buffers {
                if let Some(lbls) = memberships_at_k.get(&k_req) {
                    r_buf.extend_from_slice(&kept_rows);
                    v_buf.extend(lbls.iter().map(|&c| c as f64));
                }
            }

            // Agglomeration Schedule Table
            let st_labels: Vec<String> = stages.iter().map(|s| s.stage.to_string()).collect();
            let st_rows: Vec<Vec<CellValue>> = stages
                .iter()
                .map(|s| {
                    vec![
                        cell_int(s.c1 as i64),
                        cell_int(s.c2 as i64),
                        cell_num(s.coeff, 3),
                        cell_int(s.first1 as i64),
                        cell_int(s.first2 as i64),
                        cell_int(s.next_stage as i64),
                    ]
                })
                .collect();
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Agglomeration Schedule", split),
                "Stage",
                st_labels,
                "Schedule",
                vec![
                    "Cluster 1".into(),
                    "Cluster 2".into(),
                    "Coefficients".into(),
                    "Stage Cluster 1 First Appears".into(),
                    "Stage Cluster 2 First Appears".into(),
                    "Next Stage".into(),
                ],
                st_rows,
            )?));

            // Dendrogram ChartSpec (rescaled distance 0..25)
            let min_c = stages.iter().map(|s| s.coeff).fold(f64::INFINITY, f64::min);
            let max_c = stages
                .iter()
                .map(|s| s.coeff)
                .fold(f64::NEG_INFINITY, f64::max);
            let span = (max_c - min_c).max(1e-12);
            let merges_json: Vec<serde_json::Value> = stages
                .iter()
                .map(|s| {
                    let rescaled = if stages.len() == 1 {
                        25.0
                    } else {
                        ((s.coeff - min_c) / span * 25.0).clamp(0.0, 25.0)
                    };
                    json!({
                        "stage": s.stage,
                        "cluster1": s.c1,
                        "cluster2": s.c2,
                        "merged": s.merged_rep,
                        "coefficient": s.coeff,
                        "rescaled_distance": rescaled,
                    })
                })
                .collect();
            output.push_item(OutputItem::Chart(make_chart(
                ChartType::Dendrogram,
                title_with_split("Dendrogram", split),
                Some("Rescaled Distance Cluster Combine (0 - 25)".into()),
                json!({
                    "scale_min": 0.0,
                    "scale_max": 25.0,
                    "n_cases": n,
                    "merges": merges_json,
                }),
            )));
        }

        // Save requested cluster memberships
        let mut saved_names = Vec::new();
        for (k_req, (r_buf, v_buf)) in save_buffers {
            if !r_buf.is_empty() {
                let name = save_numeric_column(
                    dataset,
                    &format!("CLU{k_req}"),
                    &format!("Hierarchical Cluster Membership ({k_req} clusters)"),
                    &r_buf,
                    &v_buf,
                    0,
                    MeasureLevel::Nominal,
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

fn standardize_matrix(data: &[Vec<f64>], mode: StandMode) -> Vec<Vec<f64>> {
    let n = data.len();
    if n == 0 || mode == StandMode::None {
        return data.to_vec();
    }
    let p = data[0].len();
    let mut out = data.to_vec();
    for j in 0..p {
        match mode {
            StandMode::None => {}
            StandMode::ZScore => {
                let mean = (0..n).map(|i| data[i][j]).sum::<f64>() / (n as f64);
                let var = (0..n).map(|i| (data[i][j] - mean).powi(2)).sum::<f64>()
                    / ((n - 1).max(1) as f64);
                let sd = var.sqrt().max(1e-12);
                for row in &mut out {
                    row[j] = (row[j] - mean) / sd;
                }
            }
            StandMode::Range0To1 => {
                let lo = (0..n).map(|i| data[i][j]).fold(f64::INFINITY, f64::min);
                let hi = (0..n).map(|i| data[i][j]).fold(f64::NEG_INFINITY, f64::max);
                let span = (hi - lo).max(1e-12);
                for row in &mut out {
                    row[j] = (row[j] - lo) / span;
                }
            }
            StandMode::RangeNeg1To1 => {
                let lo = (0..n).map(|i| data[i][j]).fold(f64::INFINITY, f64::min);
                let hi = (0..n).map(|i| data[i][j]).fold(f64::NEG_INFINITY, f64::max);
                let span = (hi - lo).max(1e-12);
                for row in &mut out {
                    row[j] = 2.0 * (row[j] - lo) / span - 1.0;
                }
            }
        }
    }
    out
}

fn extract_cluster_labels(active: &[bool], members: &[Vec<usize>], n: usize) -> Vec<usize> {
    let mut labels = vec![0usize; n];
    let mut cid = 0usize;
    for (i, &is_act) in active.iter().enumerate() {
        if is_act {
            cid += 1;
            for &m in &members[i] {
                if m < n {
                    labels[m] = cid;
                }
            }
        }
    }
    labels
}
