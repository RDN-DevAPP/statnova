//! ROC Curve & Precision-Recall Analysis (`ml.roc_curve`):
//! - Exact trapezoidal AUC (handling ties)
//! - Exact DeLong SE & Pairwise DeLong Test (for >= 2 test variables)
//! - Hanley-McNeil SE option
//! - Coordinates of the Curve + Youden's J optimal cutoff
//! - Gini Index, Overall Model Quality, PR-AUC, and `ChartType::ROC`

use serde_json::json;
use stat_base::common::{
    cell_int, cell_num, cell_p, check_cancelled, extract_category_column, extract_weights,
    include_user_missing, normal_cdf, normal_inv_cdf, partition_dataset, require_numeric_vars,
    title_with_split, CategorySortKey,
};
use stat_core::prelude::{
    ChartType, Dataset, ExecutionContext, OutputItem, PivotTable, ProcedureCategory,
    ProcedureMetadata, ProcedureOutput, ProcedureParams, StatResult, StatisticalProcedure,
};

use crate::common::make_chart;

/// ROC Curve & Pairwise DeLong Analysis (`ml.roc_curve`).
pub struct RocCurveProcedure;

impl StatisticalProcedure for RocCurveProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "ml.roc_curve".into(),
            name: "ROC Analysis".into(),
            category: ProcedureCategory::Classify,
            description: "ROC Curve, Exact AUC, DeLong / Hanley-McNeil SE, Pairwise DeLong Test, Youden's J optimal cutoff, and PR-AUC.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let test_vars = params.require_string_list("test_vars", true)?;
        let state_var = params.require_string("state_var")?;
        require_numeric_vars(dataset, test_vars)?;
        dataset.require_variable(state_var)?;
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let test_vars = params.require_string_list("test_vars", true)?.to_vec();
        let state_var = params.require_string("state_var")?.to_string();
        let state_val_str = params
            .get_string("state_value")
            .map(str::to_string)
            .or_else(|| params.get_f64("state_value").map(|v| format!("{v}")))
            .or_else(|| params.get_i64("state_value").map(|v| format!("{v}")))
            .unwrap_or_else(|| "1".into());
        let state_val_num = state_val_str.trim().parse::<f64>().ok();
        let smaller_is_pos = params
            .get_string("direction")
            .map(|s| s.to_ascii_lowercase().starts_with("smaller"))
            .unwrap_or(false);
        let use_hanley = params
            .get_string("se_method")
            .map(|s| s.to_ascii_lowercase().contains("hanley"))
            .unwrap_or(false);
        let z_crit = normal_inv_cdf(0.5 + 0.5 * ctx.confidence_level.clamp(0.5, 0.9999));

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;

        let state_col = extract_category_column(dataset, &state_var, inc_um)?;
        let mut t_cols = Vec::with_capacity(test_vars.len());
        for v in &test_vars {
            t_cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }

        let mut output = ProcedureOutput::new("ml.roc_curve", "ROC Curve Analysis");

        for split in &partitions {
            check_cancelled(ctx)?;
            // Listwise complete across state_var and all test_vars so Pairwise DeLong is paired
            let mut is_pos: Vec<bool> = Vec::new();
            let mut scores: Vec<Vec<f64>> = vec![Vec::new(); test_vars.len()];

            for &r in &split.row_indices {
                if weights_full.get(r).copied().unwrap_or(0.0) <= 0.0 {
                    continue;
                }
                let Some(Some((sk, slbl))) = state_col.get(r) else {
                    continue;
                };
                let mut row_vals = Vec::with_capacity(test_vars.len());
                let mut ok = true;
                for col in &t_cols {
                    match col.get(r).and_then(|v| *v) {
                        Some(v) if v.is_finite() => row_vals.push(v),
                        _ => {
                            ok = false;
                            break;
                        }
                    }
                }
                if !ok {
                    continue;
                }
                let pos = match sk {
                    CategorySortKey::Num(of) => {
                        if let Some(target_n) = state_val_num {
                            (of.0 - target_n).abs() <= 1e-9
                        } else {
                            slbl.eq_ignore_ascii_case(state_val_str.trim())
                        }
                    }
                    CategorySortKey::Str(s) => {
                        s.eq_ignore_ascii_case(state_val_str.trim())
                            || slbl.eq_ignore_ascii_case(state_val_str.trim())
                    }
                };
                is_pos.push(pos);
                for (j, v) in row_vals.into_iter().enumerate() {
                    scores[j].push(v);
                }
            }

            let n_pos = is_pos.iter().filter(|&&b| b).count();
            let n_neg = is_pos.len().saturating_sub(n_pos);

            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Case Processing Summary", split),
                &state_var,
                vec![
                    format!("Positive ({state_val_str})"),
                    "Negative".into(),
                    "Total Valid".into(),
                ],
                "Count",
                vec!["Valid N".into()],
                vec![
                    vec![cell_int(n_pos as i64)],
                    vec![cell_int(n_neg as i64)],
                    vec![cell_int((n_pos + n_neg) as i64)],
                ],
            )?));

            if n_pos == 0 || n_neg == 0 {
                output.warnings.push(format!(
                    "{}: both positive ({n_pos}) and negative ({n_neg}) cases are required for ROC.",
                    split.label
                ));
                continue;
            }

            // Compute exact ROC + DeLong structural components + PR-AUC for each test variable
            let mut roc_results = Vec::with_capacity(test_vars.len());
            for (j, var) in test_vars.iter().enumerate() {
                let res = compute_single_roc(&scores[j], &is_pos, smaller_is_pos);
                roc_results.push((var.clone(), res));
            }

            // Area Under the Curve Table
            let mut auc_rows = Vec::with_capacity(test_vars.len());
            let mut opt_rows = Vec::with_capacity(test_vars.len());
            for (_, r) in &roc_results {
                let se = if use_hanley {
                    hanley_mcneil_se(r.auc, n_pos, n_neg)
                } else {
                    r.delong_se
                };
                let ci_lo = (r.auc - z_crit * se).clamp(0.0, 1.0);
                let ci_hi = (r.auc + z_crit * se).clamp(0.0, 1.0);
                // Null SE under H0: AUC = 0.5 (Mann-Whitney null variance)
                let se_null =
                    ((n_pos + n_neg + 1) as f64 / (12.0 * (n_pos as f64) * (n_neg as f64))).sqrt();
                let z_null = if se_null > 1e-15 {
                    (r.auc - 0.5) / se_null
                } else {
                    0.0
                };
                let sig = (2.0 * (1.0 - normal_cdf(z_null.abs()))).clamp(0.0, 1.0);
                let gini = 2.0 * r.auc - 1.0;

                auc_rows.push(vec![
                    cell_num(r.auc, 4),
                    cell_num(se, 4),
                    cell_p(sig),
                    cell_num(ci_lo, 4),
                    cell_num(ci_hi, 4),
                    cell_num(gini, 4),
                    cell_num(ci_lo, 4),
                    cell_num(r.pr_auc, 4),
                ]);

                opt_rows.push(vec![
                    cell_num(r.best_cutoff, 4),
                    cell_num(r.best_sens, 4),
                    cell_num(1.0 - r.best_fpr, 4),
                    cell_num(r.best_youden, 4),
                ]);
            }

            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Area Under the Curve", split),
                "Test Result Variable(s)",
                test_vars.clone(),
                "Statistics",
                vec![
                    "Area (AUC)".into(),
                    "Std. Error".into(),
                    "Asymptotic Sig.".into(),
                    "95% CI Lower".into(),
                    "95% CI Upper".into(),
                    "Gini Index".into(),
                    "Overall Model Quality".into(),
                    "PR-AUC".into(),
                ],
                auc_rows,
            )?));

            // Optimal Cutoff (Youden's J) Summary Table
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Optimal Cutoff (Youden's J)", split),
                "Test Result Variable(s)",
                test_vars.clone(),
                "Cutoff Summary",
                vec![
                    "Optimal Cutoff".into(),
                    "Sensitivity".into(),
                    "Specificity".into(),
                    "Youden's J".into(),
                ],
                opt_rows,
            )?));

            // Pairwise DeLong Test (when >= 2 test variables)
            if roc_results.len() >= 2 {
                let mut pair_labels = Vec::new();
                let mut pair_rows = Vec::new();
                for a in 0..roc_results.len() {
                    for b in (a + 1)..roc_results.len() {
                        let (ref name_a, ref ra) = roc_results[a];
                        let (ref name_b, ref rb) = roc_results[b];
                        let diff = ra.auc - rb.auc;
                        let cov_ab = delong_covariance(ra, rb);
                        let var_diff = (ra.delong_var + rb.delong_var - 2.0 * cov_ab).max(0.0);
                        let se_diff = var_diff.sqrt();
                        let z = if se_diff > 1e-15 { diff / se_diff } else { 0.0 };
                        let p_val = (2.0 * (1.0 - normal_cdf(z.abs()))).clamp(0.0, 1.0);
                        let lo = diff - z_crit * se_diff;
                        let hi = diff + z_crit * se_diff;
                        pair_labels.push(format!("{name_a} - {name_b}"));
                        pair_rows.push(vec![
                            cell_num(diff, 4),
                            cell_num(se_diff, 4),
                            cell_num(z, 3),
                            cell_p(p_val),
                            cell_num(lo, 4),
                            cell_num(hi, 4),
                        ]);
                    }
                }
                output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                    title_with_split(
                        "Paired-Sample Area Difference Under the ROC Curves (DeLong)",
                        split,
                    ),
                    "Test Result Pair(s)",
                    pair_labels,
                    "Statistics",
                    vec![
                        "AUC Difference".into(),
                        "Std. Error Diff".into(),
                        "z".into(),
                        "Asymptotic Sig.".into(),
                        "95% CI Lower".into(),
                        "95% CI Upper".into(),
                    ],
                    pair_rows,
                )?));
            }

            // Coordinates of the Curve Table (first variable or all up to 100 points each)
            let mut coord_labels = Vec::new();
            let mut coord_rows = Vec::new();
            for (var, r) in &roc_results {
                let step = (r.coords.len() / 50).max(1);
                for (idx, pt) in r.coords.iter().enumerate() {
                    if idx % step != 0
                        && idx + 1 != r.coords.len()
                        && (pt.youden - r.best_youden).abs() > 1e-12
                    {
                        continue;
                    }
                    coord_labels.push(format!("{var} #{}", idx + 1));
                    coord_rows.push(vec![
                        cell_num(pt.cutoff, 4),
                        cell_num(pt.tpr, 4),
                        cell_num(pt.fpr, 4),
                        cell_num(pt.youden, 4),
                    ]);
                }
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Coordinates of the Curve", split),
                "Variable : Point",
                coord_labels,
                "Coordinates",
                vec![
                    if smaller_is_pos {
                        "Positive if <=".into()
                    } else {
                        "Positive if >=".into()
                    },
                    "Sensitivity".into(),
                    "1 - Specificity".into(),
                    "Youden's J".into(),
                ],
                coord_rows,
            )?));

            // ChartType::ROC (all curves + diagonal + PR curves)
            let curves_json: Vec<serde_json::Value> = roc_results
                .iter()
                .map(|(var, r)| {
                    let pts: Vec<serde_json::Value> = r
                        .coords
                        .iter()
                        .map(|c| json!({"fpr": c.fpr, "tpr": c.tpr, "cutoff": c.cutoff}))
                        .collect();
                    let pr_pts: Vec<serde_json::Value> = r
                        .pr_coords
                        .iter()
                        .map(|&(rec, prec)| json!({"recall": rec, "precision": prec}))
                        .collect();
                    json!({
                        "name": var,
                        "auc": r.auc,
                        "pr_auc": r.pr_auc,
                        "roc_points": pts,
                        "pr_points": pr_pts,
                    })
                })
                .collect();
            output.push_item(OutputItem::Chart(make_chart(
                ChartType::ROC,
                title_with_split("ROC Curve", split),
                Some(format!("State: {state_var} = {state_val_str}")),
                json!({
                    "diagonal": [{"fpr": 0.0, "tpr": 0.0}, {"fpr": 1.0, "tpr": 1.0}],
                    "curves": curves_json,
                }),
            )));
        }

        Ok(output)
    }
}

struct RocPoint {
    cutoff: f64,
    tpr: f64,
    fpr: f64,
    youden: f64,
}

struct SingleRocResult {
    auc: f64,
    delong_var: f64,
    delong_se: f64,
    v10: Vec<f64>,
    v01: Vec<f64>,
    coords: Vec<RocPoint>,
    best_cutoff: f64,
    best_sens: f64,
    best_fpr: f64,
    best_youden: f64,
    pr_auc: f64,
    pr_coords: Vec<(f64, f64)>,
}

fn compute_single_roc(scores: &[f64], is_pos: &[bool], smaller_is_pos: bool) -> SingleRocResult {
    let mut pos_vals = Vec::new();
    let mut neg_vals = Vec::new();
    for (&s, &p) in scores.iter().zip(is_pos) {
        let adj = if smaller_is_pos { -s } else { s };
        if p {
            pos_vals.push(adj);
        } else {
            neg_vals.push(adj);
        }
    }
    let m = pos_vals.len();
    let n = neg_vals.len();

    // Exact DeLong structural components V10 (for positives) and V01 (for negatives)
    // psi(x, y) = 1 if x > y, 0.5 if x == y, 0 if x < y
    let mut v10 = vec![0.0_f64; m];
    let mut v01 = vec![0.0_f64; n];
    for (i, &x) in pos_vals.iter().enumerate() {
        let mut s = 0.0;
        for (j, &y) in neg_vals.iter().enumerate() {
            let psi = if (x - y).abs() <= 1e-12 {
                0.5
            } else if x > y {
                1.0
            } else {
                0.0
            };
            s += psi;
            v01[j] += psi;
        }
        v10[i] = s / (n as f64);
    }
    for slot in &mut v01 {
        *slot /= m as f64;
    }

    let auc = v10.iter().sum::<f64>() / (m as f64);
    let s10 = if m > 1 {
        v10.iter().map(|&v| (v - auc).powi(2)).sum::<f64>() / ((m - 1) as f64)
    } else {
        0.0
    };
    let s01 = if n > 1 {
        v01.iter().map(|&v| (v - auc).powi(2)).sum::<f64>() / ((n - 1) as f64)
    } else {
        0.0
    };
    let delong_var = (s10 / (m as f64) + s01 / (n as f64)).max(0.0);
    let delong_se = delong_var.sqrt();

    // Build exact ROC & PR coordinates sorted descending by adjusted score
    let mut pairs: Vec<(f64, f64, bool)> = scores
        .iter()
        .zip(is_pos)
        .map(|(&orig, &p)| (if smaller_is_pos { -orig } else { orig }, orig, p))
        .collect();
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0));

    let mut coords = Vec::new();
    let mut pr_coords = Vec::new();
    coords.push(RocPoint {
        cutoff: if smaller_is_pos {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        },
        tpr: 0.0,
        fpr: 0.0,
        youden: 0.0,
    });
    pr_coords.push((0.0, 1.0));

    let mut tp = 0usize;
    let mut fp = 0usize;
    let mut i = 0usize;
    let mut best_youden = -2.0_f64;
    let mut best_cutoff = pairs.first().map(|p| p.1).unwrap_or(0.0);
    let mut best_sens = 0.0_f64;
    let mut best_fpr = 0.0_f64;

    while i < pairs.len() {
        let cur_adj = pairs[i].0;
        let cur_orig = pairs[i].1;
        while i < pairs.len() && (pairs[i].0 - cur_adj).abs() <= 1e-12 {
            if pairs[i].2 {
                tp += 1;
            } else {
                fp += 1;
            }
            i += 1;
        }
        let tpr = (tp as f64) / (m as f64);
        let fpr = (fp as f64) / (n as f64);
        let youden = tpr - fpr;
        if youden > best_youden {
            best_youden = youden;
            best_cutoff = cur_orig;
            best_sens = tpr;
            best_fpr = fpr;
        }
        coords.push(RocPoint {
            cutoff: cur_orig,
            tpr,
            fpr,
            youden,
        });
        let prec = if tp + fp > 0 {
            (tp as f64) / ((tp + fp) as f64)
        } else {
            1.0
        };
        pr_coords.push((tpr, prec));
    }

    // Trapezoidal PR-AUC
    let mut pr_auc = 0.0_f64;
    for w in pr_coords.windows(2) {
        let (r0, p0) = w[0];
        let (r1, p1) = w[1];
        pr_auc += (r1 - r0).abs() * 0.5 * (p0 + p1);
    }

    SingleRocResult {
        auc,
        delong_var,
        delong_se,
        v10,
        v01,
        coords,
        best_cutoff,
        best_sens,
        best_fpr,
        best_youden,
        pr_auc: pr_auc.clamp(0.0, 1.0),
        pr_coords,
    }
}

fn delong_covariance(a: &SingleRocResult, b: &SingleRocResult) -> f64 {
    let m = a.v10.len();
    let n = a.v01.len();
    let s10 = if m > 1 {
        a.v10
            .iter()
            .zip(&b.v10)
            .map(|(&x, &y)| (x - a.auc) * (y - b.auc))
            .sum::<f64>()
            / ((m - 1) as f64)
    } else {
        0.0
    };
    let s01 = if n > 1 {
        a.v01
            .iter()
            .zip(&b.v01)
            .map(|(&x, &y)| (x - a.auc) * (y - b.auc))
            .sum::<f64>()
            / ((n - 1) as f64)
    } else {
        0.0
    };
    s10 / (m as f64) + s01 / (n as f64)
}

fn hanley_mcneil_se(auc: f64, n_pos: usize, n_neg: usize) -> f64 {
    let a = auc.clamp(0.0, 1.0);
    let q1 = a / (2.0 - a);
    let q2 = (2.0 * a * a) / (1.0 + a);
    let np = n_pos as f64;
    let nn = n_neg as f64;
    let num = a * (1.0 - a) + (np - 1.0) * (q1 - a * a) + (nn - 1.0) * (q2 - a * a);
    (num / (np * nn)).max(0.0).sqrt()
}
