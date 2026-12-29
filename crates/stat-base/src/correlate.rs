//! Correlation and Proximity procedures (`stat-base`):
//!
//! - `base.bivariate_corr` (Pearson r, Spearman rho, Kendall tau-b; 1/2-tailed; Pairwise/Listwise; `*`/`**` flags)
//! - `base.partial_corr` (Partial correlations controlling for Z via `nalgebra` + optional zero-order)
//! - `base.distances` (Euclidean, Squared Euclidean, Manhattan, Chebychev, Minkowski, Cosine, Pearson + standardization)

use nalgebra::DMatrix;
use stat_core::prelude::{
    CellValue, Dataset, ExecutionContext, MissingValueHandling, OutputItem, PivotCell,
    PivotDimension, PivotTable, ProcedureCategory, ProcedureMetadata, ProcedureOutput,
    ProcedureParams, StatError, StatResult, StatisticalProcedure, TableStylePreset,
};
use uuid::Uuid;

use crate::common::{
    average_ranks_with_ties, cell_num, cell_opt_num, cell_opt_p, check_cancelled,
    extract_listwise_matrix, extract_paired_values, extract_weights, include_user_missing,
    normal_cdf, partition_dataset, require_numeric_vars, t_one_tailed_p, t_two_tailed_p,
    title_with_split, unweighted_moments, var_display_name, weighted_moments,
};

// ===========================================================================
// Helper functions (public for reuse by scale/tests)
// ===========================================================================

/// Weighted Pearson correlation `r` and `(two_tailed_p, one_tailed_p, weight_sum)`.
pub fn pearson_corr(pairs: &[(f64, f64, f64)]) -> (Option<f64>, Option<f64>, Option<f64>, f64) {
    let sx: Vec<(f64, f64)> = pairs.iter().map(|&(x, _, w)| (x, w)).collect();
    let sy: Vec<(f64, f64)> = pairs.iter().map(|&(_, y, w)| (y, w)).collect();
    let mx = weighted_moments(&sx);
    let my = weighted_moments(&sy);
    let n = mx.weight_sum;
    let (Some(ux), Some(uy)) = (mx.mean, my.mean) else {
        return (None, None, None, 0.0);
    };
    if n < 2.0 || mx.m2 <= 1e-18 || my.m2 <= 1e-18 {
        return (None, None, None, n);
    }
    let cov: f64 = pairs.iter().map(|&(x, y, w)| w * (x - ux) * (y - uy)).sum();
    let r = (cov / (mx.m2 * my.m2).sqrt()).clamp(-1.0, 1.0);
    let (p2, p1) = if n > 2.0 {
        let df = n - 2.0;
        let denom = (1.0 - r * r).max(0.0);
        if denom <= 1e-15 {
            (Some(0.0), Some(0.0))
        } else {
            let t = r * (df / denom).sqrt();
            (Some(t_two_tailed_p(t, df)), Some(t_one_tailed_p(t, df)))
        }
    } else {
        (None, None)
    };
    (Some(r), p2, p1, n)
}

/// Spearman rank-order correlation $\rho$ with tie-adjusted mid-ranks.
pub fn spearman_corr(xs: &[f64], ys: &[f64]) -> (Option<f64>, Option<f64>, Option<f64>, usize) {
    let n = xs.len().min(ys.len());
    if n < 2 {
        return (None, None, None, n);
    }
    let (rx, _) = average_ranks_with_ties(&xs[..n]);
    let (ry, _) = average_ranks_with_ties(&ys[..n]);
    let pairs: Vec<(f64, f64, f64)> = rx.into_iter().zip(ry).map(|(a, b)| (a, b, 1.0)).collect();
    let (r, p2, p1, _) = pearson_corr(&pairs);
    (r, p2, p1, n)
}

/// Kendall's $\tau_b$ correlation with exact tie-corrected asymptotic standard error (SPSS formula).
pub fn kendall_tau_b(xs: &[f64], ys: &[f64]) -> (Option<f64>, Option<f64>, Option<f64>, usize) {
    let n = xs.len().min(ys.len());
    if n < 2 {
        return (None, None, None, n);
    }
    let mut c = 0.0_f64;
    let mut d = 0.0_f64;
    let mut tx_pairs = 0.0_f64;
    let mut ty_pairs = 0.0_f64;
    for i in 0..n {
        for j in (i + 1)..n {
            let dx = xs[i] - xs[j];
            let dy = ys[i] - ys[j];
            let x_tie = dx.abs() <= 1e-12;
            let y_tie = dy.abs() <= 1e-12;
            if x_tie && y_tie {
                continue;
            } else if x_tie {
                tx_pairs += 1.0;
            } else if y_tie {
                ty_pairs += 1.0;
            } else if dx * dy > 0.0 {
                c += 1.0;
            } else {
                d += 1.0;
            }
        }
    }

    let denom = ((c + d + tx_pairs) * (c + d + ty_pairs)).max(0.0).sqrt();
    if denom <= 1e-15 {
        return (None, None, None, n);
    }
    let s = c - d;
    let tau = (s / denom).clamp(-1.0, 1.0);

    // Exact tie-group variance of S (Kendall 1970 / IBM SPSS)
    let x_ties = tie_group_sizes(&xs[..n]);
    let y_ties = tie_group_sizes(&ys[..n]);
    let nf = n as f64;
    let v0 = nf * (nf - 1.0) * (2.0 * nf + 5.0);
    let vt: f64 = x_ties
        .iter()
        .map(|&t| t * (t - 1.0) * (2.0 * t + 5.0))
        .sum();
    let vu: f64 = y_ties
        .iter()
        .map(|&u| u * (u - 1.0) * (2.0 * u + 5.0))
        .sum();
    let v1 = x_ties.iter().map(|&t| t * (t - 1.0)).sum::<f64>()
        * y_ties.iter().map(|&u| u * (u - 1.0)).sum::<f64>();
    let v2 = x_ties
        .iter()
        .map(|&t| t * (t - 1.0) * (t - 2.0))
        .sum::<f64>()
        * y_ties
            .iter()
            .map(|&u| u * (u - 1.0) * (u - 2.0))
            .sum::<f64>();

    let mut var_s = (v0 - vt - vu) / 18.0;
    if n > 2 {
        var_s += v2 / (9.0 * nf * (nf - 1.0) * (nf - 2.0));
    }
    if n > 1 {
        var_s += v1 / (2.0 * nf * (nf - 1.0));
    }

    let (p2, p1) = if var_s > 1e-15 {
        let z = s / var_s.sqrt();
        let p_two = (2.0 * (1.0 - normal_cdf(z.abs()))).clamp(0.0, 1.0);
        (Some(p_two), Some(0.5 * p_two))
    } else {
        (None, None)
    };
    (Some(tau), p2, p1, n)
}

fn tie_group_sizes(vals: &[f64]) -> Vec<f64> {
    let mut s = vals.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    let mut sizes = Vec::new();
    let mut i = 0;
    while i < s.len() {
        let mut j = i + 1;
        while j < s.len() && (s[j] - s[i]).abs() <= 1e-12 {
            j += 1;
        }
        if j - i > 1 {
            sizes.push((j - i) as f64);
        }
        i = j;
    }
    sizes
}

// ===========================================================================
// 1. base.bivariate_corr
// ===========================================================================

/// SPSS `CORRELATIONS` / `NONPAR CORR` procedure.
pub struct BivariateCorrProcedure;

impl StatisticalProcedure for BivariateCorrProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "base.bivariate_corr".into(),
            name: "Bivariate Correlations".into(),
            category: ProcedureCategory::Correlate,
            description:
                "Pearson, Spearman, and Kendall tau-b correlation matrices with significance flags."
                    .into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let vars = params.require_string_list("variables", true)?;
        if vars.len() < 2 {
            return Err(StatError::InvalidParameter {
                name: "variables".into(),
                reason: "at least 2 variables are required for correlation".into(),
            });
        }
        require_numeric_vars(dataset, vars)
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let vars = params.require_string_list("variables", true)?.to_vec();
        let want_pearson = params.get_bool("pearson").unwrap_or(true);
        let want_spearman = params.get_bool("spearman").unwrap_or(false);
        let want_kendall = params.get_bool("kendall").unwrap_or(false);
        let two_tailed = params.get_bool("two_tailed").unwrap_or(true);
        let flag_sig = params.get_bool("flag_significant").unwrap_or(true);
        let listwise = params
            .get_string("missing")
            .map(|s| s.eq_ignore_ascii_case("listwise"))
            .unwrap_or_else(|| matches!(ctx.missing_handling, MissingValueHandling::Listwise));
        let inc_um = include_user_missing(ctx);

        let partitions = partition_dataset(dataset)?;
        let weights = extract_weights(dataset)?;

        let mut cols = Vec::with_capacity(vars.len());
        for v in &vars {
            cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }

        let mut output = ProcedureOutput::new("base.bivariate_corr", "Correlations");
        output.push_item(OutputItem::Title("Correlations".into()));

        for split in &partitions {
            check_cancelled(ctx)?;

            // Determine row indices (listwise or full split)
            let active_rows: Vec<usize> = if listwise {
                split
                    .row_indices
                    .iter()
                    .copied()
                    .filter(|&r| {
                        weights.get(r).copied().unwrap_or(0.0) > 0.0
                            && cols.iter().all(|c| c.get(r).and_then(|x| *x).is_some())
                    })
                    .collect()
            } else {
                split.row_indices.clone()
            };

            if want_pearson {
                let tbl = build_corr_matrix_table(
                    dataset,
                    &vars,
                    &cols,
                    &weights,
                    &active_rows,
                    "Pearson Correlation",
                    two_tailed,
                    flag_sig,
                    &title_with_split("Correlations (Pearson)", split),
                    CorrKind::Pearson,
                )?;
                output.push_item(OutputItem::PivotTable(tbl));
            }
            if want_kendall {
                let tbl = build_corr_matrix_table(
                    dataset,
                    &vars,
                    &cols,
                    &weights,
                    &active_rows,
                    "Kendall's tau_b",
                    two_tailed,
                    flag_sig,
                    &title_with_split("Nonparametric Correlations (Kendall's tau_b)", split),
                    CorrKind::Kendall,
                )?;
                output.push_item(OutputItem::PivotTable(tbl));
            }
            if want_spearman {
                let tbl = build_corr_matrix_table(
                    dataset,
                    &vars,
                    &cols,
                    &weights,
                    &active_rows,
                    "Spearman's rho",
                    two_tailed,
                    flag_sig,
                    &title_with_split("Nonparametric Correlations (Spearman's rho)", split),
                    CorrKind::Spearman,
                )?;
                output.push_item(OutputItem::PivotTable(tbl));
            }
        }

        Ok(output)
    }
}

#[derive(Clone, Copy)]
enum CorrKind {
    Pearson,
    Spearman,
    Kendall,
}

#[allow(clippy::too_many_arguments)]
fn build_corr_matrix_table(
    dataset: &Dataset,
    vars: &[String],
    cols: &[Vec<Option<f64>>],
    weights: &[f64],
    rows: &[usize],
    coeff_label: &str,
    two_tailed: bool,
    flag_sig: bool,
    title: &str,
    kind: CorrKind,
) -> StatResult<PivotTable> {
    let k = vars.len();
    let var_labels: Vec<String> = vars.iter().map(|v| var_display_name(dataset, v)).collect();
    let sig_label = if two_tailed {
        "Sig. (2-tailed)"
    } else {
        "Sig. (1-tailed)"
    };
    let metric_labels = vec![coeff_label.to_string(), sig_label.to_string(), "N".into()];

    let mut cells = Vec::with_capacity(k * k * 3);
    let mut any_05 = false;
    let mut any_01 = false;

    for i in 0..k {
        for j in 0..k {
            let pairs = extract_paired_values(&cols[i], &cols[j], weights, rows);
            let (coeff, p_val, n_val) = if i == j {
                let n = match kind {
                    CorrKind::Pearson => pairs.iter().map(|(_, _, w)| *w).sum::<f64>(),
                    _ => pairs.len() as f64,
                };
                (Some(1.0), None, n)
            } else {
                match kind {
                    CorrKind::Pearson => {
                        let (r, p2, p1, n) = pearson_corr(&pairs);
                        (r, if two_tailed { p2 } else { p1 }, n)
                    }
                    CorrKind::Spearman => {
                        let xs: Vec<f64> = pairs.iter().map(|&(x, _, _)| x).collect();
                        let ys: Vec<f64> = pairs.iter().map(|&(_, y, _)| y).collect();
                        let (r, p2, p1, n) = spearman_corr(&xs, &ys);
                        (r, if two_tailed { p2 } else { p1 }, n as f64)
                    }
                    CorrKind::Kendall => {
                        let xs: Vec<f64> = pairs.iter().map(|&(x, _, _)| x).collect();
                        let ys: Vec<f64> = pairs.iter().map(|&(_, y, _)| y).collect();
                        let (r, p2, p1, n) = kendall_tau_b(&xs, &ys);
                        (r, if two_tailed { p2 } else { p1 }, n as f64)
                    }
                }
            };

            let mut fn_refs = Vec::new();
            if flag_sig && i != j {
                if let Some(p) = p_val {
                    if p < 0.01 {
                        any_01 = true;
                        fn_refs.push("**".to_string());
                    } else if p < 0.05 {
                        any_05 = true;
                        fn_refs.push("*".to_string());
                    }
                }
            }

            cells.push(PivotCell {
                coords: vec![i, 0, j],
                value: cell_opt_num(coeff, 3),
                footnote_refs: fn_refs,
            });
            cells.push(PivotCell {
                coords: vec![i, 1, j],
                value: if i == j {
                    CellValue::Empty
                } else {
                    cell_opt_p(p_val)
                },
                footnote_refs: Vec::new(),
            });
            cells.push(PivotCell {
                coords: vec![i, 2, j],
                value: cell_num(n_val, 0),
                footnote_refs: Vec::new(),
            });
        }
    }

    let mut tbl = PivotTable {
        id: Uuid::new_v4(),
        title: title.to_string(),
        caption: None,
        style: TableStylePreset::ApaStyle,
        row_dimensions: vec![
            PivotDimension::from_labels("Variable", var_labels.clone()),
            PivotDimension::from_labels("Metric", metric_labels),
        ],
        col_dimensions: vec![PivotDimension::from_labels("Variables", var_labels)],
        layer_dimensions: Vec::new(),
        cells,
        footnotes: Default::default(),
    };
    if any_01 {
        tbl.add_footnote(
            "**",
            format!(
                "Correlation is significant at the 0.01 level ({}).",
                if two_tailed { "2-tailed" } else { "1-tailed" }
            ),
        );
    }
    if any_05 {
        tbl.add_footnote(
            "*",
            format!(
                "Correlation is significant at the 0.05 level ({}).",
                if two_tailed { "2-tailed" } else { "1-tailed" }
            ),
        );
    }
    Ok(tbl)
}

// ===========================================================================
// 2. base.partial_corr
// ===========================================================================

/// SPSS `PARTIAL CORR` procedure computing $R_{XX \cdot Z}$ via `nalgebra`.
pub struct PartialCorrProcedure;

impl StatisticalProcedure for PartialCorrProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "base.partial_corr".into(),
            name: "Partial Correlations".into(),
            category: ProcedureCategory::Correlate,
            description:
                "Partial correlation matrix controlling for one or more numeric control variables."
                    .into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let vars = params.require_string_list("variables", true)?;
        if vars.len() < 2 {
            return Err(StatError::InvalidParameter {
                name: "variables".into(),
                reason: "at least 2 variables are required".into(),
            });
        }
        let controls = params.require_string_list("control_vars", true)?;
        require_numeric_vars(dataset, vars)?;
        require_numeric_vars(dataset, controls)
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let vars = params.require_string_list("variables", true)?.to_vec();
        let controls = params.require_string_list("control_vars", true)?.to_vec();
        let two_tailed = params.get_bool("two_tailed").unwrap_or(true);
        let zero_order = params.get_bool("zero_order").unwrap_or(false);
        let inc_um = include_user_missing(ctx);

        let all_vars: Vec<String> = vars.iter().chain(&controls).cloned().collect();
        let mut cols = Vec::with_capacity(all_vars.len());
        for v in &all_vars {
            cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }

        let partitions = partition_dataset(dataset)?;
        let weights = extract_weights(dataset)?;

        let mut output = ProcedureOutput::new("base.partial_corr", "Partial Correlations");
        output.push_item(OutputItem::Title("Partial Corr".into()));

        let p = vars.len();
        let q = controls.len();

        for split in &partitions {
            check_cancelled(ctx)?;
            let (mat_rows, row_w) = extract_listwise_matrix(&cols, &weights, &split.row_indices);
            let n_w: f64 = row_w.iter().sum();
            let df = n_w - 2.0 - (q as f64);

            if mat_rows.len() <= q + 2 || df <= 0.0 {
                output.push_item(OutputItem::Warning(format!(
                    "Insufficient valid cases ({}) for partial correlation controlling for {q} variable(s).",
                    mat_rows.len()
                )));
                continue;
            }

            // Compute weighted correlation matrix R of size (p+q) x (p+q)
            let m = p + q;
            let mut r_full = DMatrix::<f64>::identity(m, m);
            for i in 0..m {
                for j in (i + 1)..m {
                    let pairs: Vec<(f64, f64, f64)> = mat_rows
                        .iter()
                        .zip(&row_w)
                        .map(|(row, &w)| (row[i], row[j], w))
                        .collect();
                    let (r_ij, _, _, _) = pearson_corr(&pairs);
                    let val = r_ij.unwrap_or(0.0);
                    r_full[(i, j)] = val;
                    r_full[(j, i)] = val;
                }
            }

            let r_xx = r_full.view((0, 0), (p, p)).into_owned();
            let r_xz = r_full.view((0, p), (p, q)).into_owned();
            let r_zx = r_full.view((p, 0), (q, p)).into_owned();
            let r_zz = r_full.view((p, p), (q, q)).into_owned();

            // Regularized/pseudo-inverse of R_zz via SVD if near-singular
            let r_zz_inv = match r_zz.clone().try_inverse() {
                Some(inv) => inv,
                None => r_zz.svd(true, true).pseudo_inverse(1e-10).map_err(|e| {
                    StatError::ComputationError(format!("singular control matrix: {e}"))
                })?,
            };

            // Residual covariance: Sigma_{XX.Z} = R_xx - R_xz * R_zz^{-1} * R_zx
            let sigma = &r_xx - &r_xz * &r_zz_inv * &r_zx;
            let mut r_part = DMatrix::<f64>::identity(p, p);
            for i in 0..p {
                for j in 0..p {
                    if i == j {
                        r_part[(i, j)] = 1.0;
                    } else {
                        let d = (sigma[(i, i)] * sigma[(j, j)]).max(0.0).sqrt();
                        r_part[(i, j)] = if d > 1e-15 {
                            (sigma[(i, j)] / d).clamp(-1.0, 1.0)
                        } else {
                            f64::NAN
                        };
                    }
                }
            }

            let var_labels: Vec<String> =
                vars.iter().map(|v| var_display_name(dataset, v)).collect();
            let sig_lbl = if two_tailed {
                "Significance (2-tailed)"
            } else {
                "Significance (1-tailed)"
            };

            let make_table = |title: String, mat: &DMatrix<f64>, df_val: f64| -> PivotTable {
                let mut cells = Vec::with_capacity(p * p * 3);
                for i in 0..p {
                    for j in 0..p {
                        let r = mat[(i, j)];
                        let p_val = if i == j || !r.is_finite() {
                            None
                        } else {
                            let denom = (1.0 - r * r).max(0.0);
                            if denom <= 1e-15 {
                                Some(0.0)
                            } else {
                                let t = r * (df_val / denom).sqrt();
                                Some(if two_tailed {
                                    t_two_tailed_p(t, df_val)
                                } else {
                                    t_one_tailed_p(t, df_val)
                                })
                            }
                        };
                        cells.push(PivotCell {
                            coords: vec![i, 0, j],
                            value: cell_num(r, 3),
                            footnote_refs: Vec::new(),
                        });
                        cells.push(PivotCell {
                            coords: vec![i, 1, j],
                            value: if i == j {
                                CellValue::Empty
                            } else {
                                cell_opt_p(p_val)
                            },
                            footnote_refs: Vec::new(),
                        });
                        cells.push(PivotCell {
                            coords: vec![i, 2, j],
                            value: if i == j {
                                CellValue::Integer(0)
                            } else {
                                cell_num(df_val, 0)
                            },
                            footnote_refs: Vec::new(),
                        });
                    }
                }
                PivotTable {
                    id: Uuid::new_v4(),
                    title,
                    caption: None,
                    style: TableStylePreset::ApaStyle,
                    row_dimensions: vec![
                        PivotDimension::from_labels("Variable", var_labels.clone()),
                        PivotDimension::from_labels("Metric", vec!["Correlation", sig_lbl, "df"]),
                    ],
                    col_dimensions: vec![PivotDimension::from_labels(
                        "Variables",
                        var_labels.clone(),
                    )],
                    layer_dimensions: Vec::new(),
                    cells,
                    footnotes: Default::default(),
                }
            };

            if zero_order {
                output.push_item(OutputItem::PivotTable(make_table(
                    title_with_split("Zero-Order Correlations", split),
                    &r_xx,
                    n_w - 2.0,
                )));
            }

            output.push_item(OutputItem::PivotTable(make_table(
                title_with_split(
                    &format!(
                        "Partial Correlations (Controlling for: {})",
                        controls.join(", ")
                    ),
                    split,
                ),
                &r_part,
                df,
            )));
        }

        Ok(output)
    }
}

// ===========================================================================
// 3. base.distances (PROXIMITIES)
// ===========================================================================

/// SPSS `PROXIMITIES` / Distances procedure.
pub struct DistancesProcedure;

impl StatisticalProcedure for DistancesProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "base.distances".into(),
            name: "Distances (Proximities)".into(),
            category: ProcedureCategory::Correlate,
            description:
                "Computes dissimilarity or similarity matrices between variables or cases.".into(),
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
                reason: "at least 2 variables are required".into(),
            });
        }
        require_numeric_vars(dataset, vars)
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let vars = params.require_string_list("variables", true)?.to_vec();
        let metric = params
            .get_string("metric")
            .unwrap_or("euclidean")
            .to_ascii_lowercase();
        let minkowski_p = params.get_f64("minkowski_p").unwrap_or(2.0).max(1.0);
        let standardize = params
            .get_string("standardize")
            .unwrap_or("none")
            .to_ascii_lowercase();
        let between = params
            .get_string("between")
            .unwrap_or("variables")
            .to_ascii_lowercase();
        let inc_um = include_user_missing(ctx);

        let mut cols = Vec::with_capacity(vars.len());
        for v in &vars {
            cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }

        let partitions = partition_dataset(dataset)?;
        let weights = extract_weights(dataset)?;

        let mut output = ProcedureOutput::new("base.distances", "Proximities");
        output.push_item(OutputItem::Title("Proximities".into()));

        for split in &partitions {
            check_cancelled(ctx)?;
            let (mut rows_mat, _) = extract_listwise_matrix(&cols, &weights, &split.row_indices);
            if rows_mat.is_empty() {
                output.push_item(OutputItem::Warning(
                    "No listwise valid cases available.".into(),
                ));
                continue;
            }

            // Standardize columns if requested
            let n_cases = rows_mat.len();
            let n_vars = vars.len();
            if standardize == "zscore" {
                for j in 0..n_vars {
                    let col_vals: Vec<f64> = rows_mat.iter().map(|r| r[j]).collect();
                    let m = unweighted_moments(&col_vals);
                    if let (Some(mu), Some(sd)) = (m.mean, m.std_dev) {
                        if sd > 1e-15 {
                            for row in &mut rows_mat {
                                row[j] = (row[j] - mu) / sd;
                            }
                        }
                    }
                }
            } else if standardize == "range0to1" {
                for j in 0..n_vars {
                    let col_vals: Vec<f64> = rows_mat.iter().map(|r| r[j]).collect();
                    let m = unweighted_moments(&col_vals);
                    if let (Some(min_v), Some(rng)) = (m.min, m.range) {
                        if rng > 1e-15 {
                            for row in &mut rows_mat {
                                row[j] = (row[j] - min_v) / rng;
                            }
                        }
                    }
                }
            }

            // Build vectors to compare
            let (labels, vectors): (Vec<String>, Vec<Vec<f64>>) = if between == "cases" {
                let cap = n_cases.min(100);
                if n_cases > 100 {
                    output.push_item(OutputItem::Warning(format!(
                        "Case-by-case proximity matrix truncated to first 100 of {n_cases} cases for readability."
                    )));
                }
                let lbls = (0..cap).map(|i| format!("Case {}", i + 1)).collect();
                let vecs = rows_mat.into_iter().take(cap).collect();
                (lbls, vecs)
            } else {
                let vecs = (0..n_vars)
                    .map(|j| rows_mat.iter().map(|r| r[j]).collect())
                    .collect();
                (vars.clone(), vecs)
            };

            let m_len = vectors.len();
            let mut matrix = vec![vec![CellValue::Missing; m_len]; m_len];
            for i in 0..m_len {
                for j in 0..m_len {
                    let val = compute_proximity(&vectors[i], &vectors[j], &metric, minkowski_p);
                    matrix[i][j] = cell_num(val, 4);
                }
            }

            let mut tbl = PivotTable::new_simple_2d(
                title_with_split(&format!("Proximity Matrix ({metric})"), split),
                "Item",
                labels.clone(),
                "Item",
                labels,
                matrix,
            )?;
            tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(tbl));
        }

        Ok(output)
    }
}

/// Computes distance or similarity between two equal-length vectors.
pub fn compute_proximity(a: &[f64], b: &[f64], metric: &str, minkowski_p: f64) -> f64 {
    let n = a.len().min(b.len());
    if n == 0 {
        return f64::NAN;
    }
    match metric {
        "squared_euclidean" => a.iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum(),
        "manhattan" | "city_block" => a.iter().zip(b).map(|(x, y)| (x - y).abs()).sum(),
        "chebychev" | "chebyshev" => a
            .iter()
            .zip(b)
            .map(|(x, y)| (x - y).abs())
            .fold(0.0_f64, f64::max),
        "minkowski" => a
            .iter()
            .zip(b)
            .map(|(x, y)| (x - y).abs().powf(minkowski_p))
            .sum::<f64>()
            .powf(1.0 / minkowski_p),
        "cosine" => {
            let dot: f64 = a.iter().zip(b).map(|(x, y)| x * y).sum();
            let na: f64 = a.iter().map(|x| x * x).sum::<f64>().sqrt();
            let nb: f64 = b.iter().map(|y| y * y).sum::<f64>().sqrt();
            if na > 1e-15 && nb > 1e-15 {
                (dot / (na * nb)).clamp(-1.0, 1.0)
            } else {
                f64::NAN
            }
        }
        "pearson" | "pearson_correlation" => {
            let pairs: Vec<(f64, f64, f64)> = a.iter().zip(b).map(|(&x, &y)| (x, y, 1.0)).collect();
            pearson_corr(&pairs).0.unwrap_or(f64::NAN)
        }
        _ => a
            .iter()
            .zip(b)
            .map(|(x, y)| (x - y).powi(2))
            .sum::<f64>()
            .sqrt(),
    }
}
