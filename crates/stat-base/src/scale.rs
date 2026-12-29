//! Scale Analysis procedures (`stat-base`):
//!
//! - `base.reliability` (Cronbach's Alpha, Standardized Alpha, Split-Half, Guttman L1-L6,
//!   Parallel, Strict Parallel, Item-Total Statistics, Inter-Item Corr/Cov, and ICC)
//! - `base.mds` (Classical Torgerson MDS + SMACOF iterations minimizing Kruskal Stress-1 + ChartSpec)

use nalgebra::DMatrix;
use serde_json::json;
use stat_core::prelude::{
    CellValue, ChartSpec, ChartType, Dataset, ExecutionContext, OutputItem, PivotTable,
    ProcedureCategory, ProcedureMetadata, ProcedureOutput, ProcedureParams, StatError, StatResult,
    StatisticalProcedure, TableStylePreset,
};
use uuid::Uuid;

use crate::common::{
    cell_int, cell_num, cell_opt_num, cell_opt_p, check_cancelled, extract_listwise_matrix,
    extract_weights, f_inv_cdf, f_upper_p, include_user_missing, partition_dataset,
    require_numeric_vars, title_with_split, unweighted_moments, var_display_name,
};
use crate::correlate::compute_proximity;

// ===========================================================================
// 1. base.reliability
// ===========================================================================

/// SPSS `RELIABILITY` procedure (Cronbach's Alpha, Split-Half, Guttman L1–L6,
/// Parallel, Strict Parallel, Item-Total, Inter-Item, and ICC).
pub struct ReliabilityProcedure;

impl StatisticalProcedure for ReliabilityProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "base.reliability".into(),
            name: "Reliability Analysis".into(),
            category: ProcedureCategory::Scale,
            description: "Internal consistency reliability (Cronbach's Alpha, Split-Half, Guttman L1-L6, Parallel, ICC) and Item-Total statistics.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let items = params.require_string_list("items", true)?;
        if items.len() < 2 {
            return Err(StatError::InvalidParameter {
                name: "items".into(),
                reason: "at least 2 scale items are required".into(),
            });
        }
        require_numeric_vars(dataset, items)
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let items = params.require_string_list("items", true)?.to_vec();
        let model = params
            .get_string("model")
            .unwrap_or("alpha")
            .to_ascii_lowercase();
        let item_total = params.get_bool("item_total").unwrap_or(true);
        let inter_item_corr = params.get_bool("inter_item_corr").unwrap_or(false);
        let inter_item_cov = params.get_bool("inter_item_cov").unwrap_or(false);
        let want_icc = params.get_bool("icc").unwrap_or(false);
        let icc_model = params
            .get_string("icc_model")
            .unwrap_or("two_way_mixed")
            .to_ascii_lowercase();
        let icc_type = params
            .get_string("icc_type")
            .unwrap_or("consistency")
            .to_ascii_lowercase();
        let conf = params
            .get_f64("confidence_level")
            .unwrap_or(ctx.confidence_level)
            .clamp(0.5, 0.9999);
        let inc_um = include_user_missing(ctx);

        let mut cols = Vec::with_capacity(items.len());
        for v in &items {
            cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }

        let partitions = partition_dataset(dataset)?;
        let weights = extract_weights(dataset)?;

        let mut output = ProcedureOutput::new("base.reliability", "Reliability Analysis");
        output.push_item(OutputItem::Title("Reliability".into()));

        let k = items.len();
        let kf = k as f64;

        for split in &partitions {
            check_cancelled(ctx)?;
            let (mat, _) = extract_listwise_matrix(&cols, &weights, &split.row_indices);
            let n_valid = mat.len();
            let n_total = split.row_indices.len();
            let n_excl = n_total.saturating_sub(n_valid);

            // 1. Case Processing Summary
            let mut cps = PivotTable::new_simple_2d(
                title_with_split("Case Processing Summary", split),
                "Cases",
                vec!["Valid".into(), "Excluded".into(), "Total".into()],
                "Summary",
                vec!["N".into(), "%".into()],
                vec![
                    vec![
                        cell_int(n_valid as i64),
                        cell_num(
                            if n_total > 0 {
                                100.0 * (n_valid as f64) / (n_total as f64)
                            } else {
                                0.0
                            },
                            1,
                        ),
                    ],
                    vec![
                        cell_int(n_excl as i64),
                        cell_num(
                            if n_total > 0 {
                                100.0 * (n_excl as f64) / (n_total as f64)
                            } else {
                                0.0
                            },
                            1,
                        ),
                    ],
                    vec![cell_int(n_total as i64), cell_num(100.0, 1)],
                ],
            )?;
            cps.style = TableStylePreset::ApaStyle;
            cps.add_footnote(
                "a",
                "Listwise deletion based on all variables in the procedure.",
            );
            output.push_item(OutputItem::PivotTable(cps));

            if n_valid < 2 {
                output.push_item(OutputItem::Warning(
                    "Insufficient valid cases (N < 2) to compute reliability.".into(),
                ));
                continue;
            }

            // Compute item means, sample covariance matrix S (k x k), and correlation matrix R (k x k)
            let nf = n_valid as f64;
            let means: Vec<f64> = (0..k)
                .map(|j| mat.iter().map(|r| r[j]).sum::<f64>() / nf)
                .collect();

            let mut cov = DMatrix::<f64>::zeros(k, k);
            for i in 0..k {
                for j in i..k {
                    let s: f64 = mat
                        .iter()
                        .map(|r| (r[i] - means[i]) * (r[j] - means[j]))
                        .sum::<f64>()
                        / (nf - 1.0);
                    cov[(i, j)] = s;
                    cov[(j, i)] = s;
                }
            }

            let mut corr = DMatrix::<f64>::identity(k, k);
            for i in 0..k {
                for j in (i + 1)..k {
                    let d = (cov[(i, i)] * cov[(j, j)]).max(0.0).sqrt();
                    let r = if d > 1e-15 {
                        (cov[(i, j)] / d).clamp(-1.0, 1.0)
                    } else {
                        0.0
                    };
                    corr[(i, j)] = r;
                    corr[(j, i)] = r;
                }
            }

            let sum_item_var: f64 = (0..k).map(|i| cov[(i, i)]).sum();
            let total_var: f64 = cov.iter().sum();
            let alpha = if total_var > 1e-15 {
                Some((kf / (kf - 1.0)) * (1.0 - sum_item_var / total_var))
            } else {
                None
            };

            let avg_r = {
                let mut sum_r = 0.0;
                for i in 0..k {
                    for j in (i + 1)..k {
                        sum_r += corr[(i, j)];
                    }
                }
                sum_r / (kf * (kf - 1.0) / 2.0)
            };
            let std_alpha = {
                let den = 1.0 + (kf - 1.0) * avg_r;
                if den.abs() > 1e-15 {
                    Some((kf * avg_r) / den)
                } else {
                    None
                }
            };

            // 2. Reliability Statistics (model-dependent)
            match model.as_str() {
                "split_half" => {
                    let k1 = k.div_ceil(2);
                    let k2 = k - k1;
                    let mut v1 = 0.0;
                    let mut v2 = 0.0;
                    let mut cov12 = 0.0;
                    let mut iv1 = 0.0;
                    let mut iv2 = 0.0;
                    for i in 0..k1 {
                        iv1 += cov[(i, i)];
                        for j in 0..k1 {
                            v1 += cov[(i, j)];
                        }
                    }
                    for i in k1..k {
                        iv2 += cov[(i, i)];
                        for j in k1..k {
                            v2 += cov[(i, j)];
                        }
                    }
                    for i in 0..k1 {
                        for j in k1..k {
                            cov12 += cov[(i, j)];
                        }
                    }
                    let a1 = if k1 > 1 && v1 > 1e-15 {
                        Some(((k1 as f64) / ((k1 - 1) as f64)) * (1.0 - iv1 / v1))
                    } else {
                        None
                    };
                    let a2 = if k2 > 1 && v2 > 1e-15 {
                        Some(((k2 as f64) / ((k2 - 1) as f64)) * (1.0 - iv2 / v2))
                    } else {
                        None
                    };
                    let r12 = if (v1 * v2) > 1e-15 {
                        Some((cov12 / (v1 * v2).sqrt()).clamp(-1.0, 1.0))
                    } else {
                        None
                    };
                    let sb_eq = r12.map(|r| (2.0 * r) / (1.0 + r));
                    let sb_uneq = r12.map(|r| {
                        let c = ((k1 as f64) * (k2 as f64)) / (kf * kf);
                        let disc = (1.0 - 4.0 * c * (1.0 - r * r)).max(0.0).sqrt();
                        (-r * r + disc) / (2.0 * c * r).max(1e-15)
                    });
                    let guttman_sh = if total_var > 1e-15 {
                        Some(2.0 * (1.0 - (v1 + v2) / total_var))
                    } else {
                        None
                    };

                    let mut tbl = PivotTable::new_simple_2d(
                        title_with_split("Reliability Statistics (Split-Half)", split),
                        "Statistic",
                        vec![
                            format!("Cronbach's Alpha — Part 1 (N={k1})"),
                            format!("Cronbach's Alpha — Part 2 (N={k2})"),
                            "Total N of Items".into(),
                            "Correlation Between Forms".into(),
                            "Spearman-Brown Coefficient (Equal Length)".into(),
                            "Spearman-Brown Coefficient (Unequal Length)".into(),
                            "Guttman Split-Half Coefficient".into(),
                        ],
                        "Value",
                        vec!["Estimate".into()],
                        vec![
                            vec![cell_opt_num(a1, 3)],
                            vec![cell_opt_num(a2, 3)],
                            vec![cell_int(k as i64)],
                            vec![cell_opt_num(r12, 3)],
                            vec![cell_opt_num(sb_eq, 3)],
                            vec![cell_opt_num(if k1 == k2 { sb_eq } else { sb_uneq }, 3)],
                            vec![cell_opt_num(guttman_sh, 3)],
                        ],
                    )?;
                    tbl.style = TableStylePreset::ApaStyle;
                    output.push_item(OutputItem::PivotTable(tbl));
                }
                "guttman" => {
                    let (l1, l2, l3, l4, l5, l6) = compute_guttman_lambdas(&cov);
                    let mut tbl = PivotTable::new_simple_2d(
                        title_with_split("Reliability Statistics (Guttman)", split),
                        "Lambda",
                        vec![
                            "Lambda 1".into(),
                            "Lambda 2".into(),
                            "Lambda 3 (Cronbach's Alpha)".into(),
                            "Lambda 4 (Split-Half)".into(),
                            "Lambda 5".into(),
                            "Lambda 6 (SMC)".into(),
                            "N of Items".into(),
                        ],
                        "Estimate",
                        vec!["Value".into()],
                        vec![
                            vec![cell_opt_num(l1, 3)],
                            vec![cell_opt_num(l2, 3)],
                            vec![cell_opt_num(l3, 3)],
                            vec![cell_opt_num(l4, 3)],
                            vec![cell_opt_num(l5, 3)],
                            vec![cell_opt_num(l6, 3)],
                            vec![cell_int(k as i64)],
                        ],
                    )?;
                    tbl.style = TableStylePreset::ApaStyle;
                    output.push_item(OutputItem::PivotTable(tbl));
                }
                "parallel" | "strict_parallel" => {
                    let mean_var = sum_item_var / kf;
                    let mean_cov = (total_var - sum_item_var) / (kf * (kf - 1.0));
                    let common_r = if mean_var > 1e-15 {
                        mean_cov / mean_var
                    } else {
                        f64::NAN
                    };
                    let err_var = (mean_var - mean_cov).max(0.0);
                    let true_var = mean_cov.max(0.0);
                    let rel = alpha;
                    let unbiased_rel = rel.map(|r| {
                        let denom = nf - 1.0;
                        if denom > 2.0 {
                            (1.0 - (1.0 - r) * (nf - 1.0) / (nf - 3.0)).clamp(-1.0, 1.0)
                        } else {
                            r
                        }
                    });
                    let mut tbl = PivotTable::new_simple_2d(
                        title_with_split(
                            if model == "strict_parallel" {
                                "Reliability Statistics (Strict Parallel)"
                            } else {
                                "Reliability Statistics (Parallel)"
                            },
                            split,
                        ),
                        "Parameter",
                        vec![
                            "Common Variance".into(),
                            "True Variance".into(),
                            "Error Variance".into(),
                            "Common Inter-Item Correlation".into(),
                            "Reliability of Scale".into(),
                            "Reliability of Scale (Unbiased)".into(),
                            "N of Items".into(),
                        ],
                        "Estimate",
                        vec!["Value".into()],
                        vec![
                            vec![cell_num(mean_var, 4)],
                            vec![cell_num(true_var, 4)],
                            vec![cell_num(err_var, 4)],
                            vec![cell_num(common_r, 3)],
                            vec![cell_opt_num(rel, 3)],
                            vec![cell_opt_num(unbiased_rel, 3)],
                            vec![cell_int(k as i64)],
                        ],
                    )?;
                    tbl.style = TableStylePreset::ApaStyle;
                    output.push_item(OutputItem::PivotTable(tbl));
                }
                _ => {
                    let mut tbl = PivotTable::new_simple_2d(
                        title_with_split("Reliability Statistics", split),
                        "Scale",
                        vec!["All Items".into()],
                        "Statistics",
                        vec![
                            "Cronbach's Alpha".into(),
                            "Cronbach's Alpha Based on Standardized Items".into(),
                            "N of Items".into(),
                        ],
                        vec![vec![
                            cell_opt_num(alpha, 3),
                            cell_opt_num(std_alpha, 3),
                            cell_int(k as i64),
                        ]],
                    )?;
                    tbl.style = TableStylePreset::ApaStyle;
                    output.push_item(OutputItem::PivotTable(tbl));
                }
            }

            // 3. Item Statistics
            let item_labels: Vec<String> =
                items.iter().map(|v| var_display_name(dataset, v)).collect();
            let mut is_mat = Vec::with_capacity(k);
            for i in 0..k {
                is_mat.push(vec![
                    cell_num(means[i], 4),
                    cell_num(cov[(i, i)].max(0.0).sqrt(), 4),
                    cell_int(n_valid as i64),
                ]);
            }
            let mut is_tbl = PivotTable::new_simple_2d(
                title_with_split("Item Statistics", split),
                "Item",
                item_labels.clone(),
                "Statistics",
                vec!["Mean".into(), "Std. Deviation".into(), "N".into()],
                is_mat,
            )?;
            is_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(is_tbl));

            // 4. Item-Total Statistics
            if item_total {
                let total_mean: f64 = means.iter().sum();
                let mut it_mat = Vec::with_capacity(k);
                for i in 0..k {
                    let mean_del = total_mean - means[i];
                    let cov_i_tot: f64 = (0..k).map(|j| cov[(i, j)]).sum();
                    let var_del = (total_var - 2.0 * cov_i_tot + cov[(i, i)]).max(0.0);
                    let cov_i_rest = cov_i_tot - cov[(i, i)];
                    let citc = if cov[(i, i)] > 1e-15 && var_del > 1e-15 {
                        Some((cov_i_rest / (cov[(i, i)] * var_del).sqrt()).clamp(-1.0, 1.0))
                    } else {
                        None
                    };
                    let sum_iv_del = sum_item_var - cov[(i, i)];
                    let alpha_del = if k > 2 && var_del > 1e-15 {
                        let km1 = (k - 1) as f64;
                        Some((km1 / (km1 - 1.0)) * (1.0 - sum_iv_del / var_del))
                    } else {
                        None
                    };
                    it_mat.push(vec![
                        cell_num(mean_del, 3),
                        cell_num(var_del, 3),
                        cell_opt_num(citc, 3),
                        cell_opt_num(alpha_del, 3),
                    ]);
                }
                let mut it_tbl = PivotTable::new_simple_2d(
                    title_with_split("Item-Total Statistics", split),
                    "Item",
                    item_labels.clone(),
                    "Statistics",
                    vec![
                        "Scale Mean if Item Deleted".into(),
                        "Scale Variance if Item Deleted".into(),
                        "Corrected Item-Total Correlation".into(),
                        "Cronbach's Alpha if Item Deleted".into(),
                    ],
                    it_mat,
                )?;
                it_tbl.style = TableStylePreset::ApaStyle;
                output.push_item(OutputItem::PivotTable(it_tbl));
            }

            // 5. Optional Inter-Item Correlation / Covariance Matrices
            if inter_item_corr {
                let mat_cells: Vec<Vec<CellValue>> = (0..k)
                    .map(|i| (0..k).map(|j| cell_num(corr[(i, j)], 3)).collect())
                    .collect();
                let mut tbl = PivotTable::new_simple_2d(
                    title_with_split("Inter-Item Correlation Matrix", split),
                    "Item",
                    items.clone(),
                    "Item",
                    items.clone(),
                    mat_cells,
                )?;
                tbl.style = TableStylePreset::ApaStyle;
                output.push_item(OutputItem::PivotTable(tbl));
            }
            if inter_item_cov {
                let mat_cells: Vec<Vec<CellValue>> = (0..k)
                    .map(|i| (0..k).map(|j| cell_num(cov[(i, j)], 3)).collect())
                    .collect();
                let mut tbl = PivotTable::new_simple_2d(
                    title_with_split("Inter-Item Covariance Matrix", split),
                    "Item",
                    items.clone(),
                    "Item",
                    items.clone(),
                    mat_cells,
                )?;
                tbl.style = TableStylePreset::ApaStyle;
                output.push_item(OutputItem::PivotTable(tbl));
            }

            // 6. Optional Intraclass Correlation Coefficient (ICC)
            if want_icc {
                let icc_tbl = build_icc_table(
                    &mat,
                    &icc_model,
                    &icc_type,
                    conf,
                    &title_with_split("Intraclass Correlation Coefficient", split),
                )?;
                output.push_item(OutputItem::PivotTable(icc_tbl));
            }
        }

        Ok(output)
    }
}

type GuttmanLambdas = (
    Option<f64>,
    Option<f64>,
    Option<f64>,
    Option<f64>,
    Option<f64>,
    Option<f64>,
);

fn compute_guttman_lambdas(cov: &DMatrix<f64>) -> GuttmanLambdas {
    let k = cov.nrows();
    let kf = k as f64;
    let sum_diag: f64 = (0..k).map(|i| cov[(i, i)]).sum();
    let total_var: f64 = cov.iter().sum();
    if total_var <= 1e-15 || k < 2 {
        return (None, None, None, None, None, None);
    }

    let l1 = 1.0 - sum_diag / total_var;
    let mut c2 = 0.0;
    let mut max_row_c2 = 0.0_f64;
    for i in 0..k {
        let mut row_c2 = 0.0;
        for j in 0..k {
            if i != j {
                let sq = cov[(i, j)] * cov[(i, j)];
                c2 += sq;
                row_c2 += sq;
            }
        }
        if row_c2 > max_row_c2 {
            max_row_c2 = row_c2;
        }
    }
    let l2 = l1 + ((kf / (kf - 1.0)) * c2).sqrt() / total_var;
    let l3 = (kf / (kf - 1.0)) * l1;

    // Lambda 4: even/odd split covariance
    let mut v_even = 0.0;
    let mut v_odd = 0.0;
    for i in 0..k {
        for j in 0..k {
            if i % 2 == 0 && j % 2 == 0 {
                v_even += cov[(i, j)];
            } else if i % 2 == 1 && j % 2 == 1 {
                v_odd += cov[(i, j)];
            }
        }
    }
    let l4 = 2.0 * (1.0 - (v_even + v_odd) / total_var);
    let l5 = l1 + (2.0 * max_row_c2.sqrt()) / total_var;

    // Lambda 6 using Squared Multiple Correlations (SMC): e_j^2 = 1 / (S^{-1})_{jj}
    let l6 = cov.clone().try_inverse().map(|inv| {
        let sum_e2: f64 = (0..k)
            .map(|i| {
                let d = inv[(i, i)];
                if d > 1e-15 {
                    1.0 / d
                } else {
                    cov[(i, i)]
                }
            })
            .sum();
        1.0 - sum_e2 / total_var
    });

    (Some(l1), Some(l2), Some(l3), Some(l4), Some(l5), l6)
}

/// Computes McGraw & Wong (1996) / Shrout & Fleiss (1979) Intraclass Correlation Coefficients
/// (`one_way_random`, `two_way_random`, `two_way_mixed`; `consistency` or `absolute`).
fn build_icc_table(
    mat: &[Vec<f64>],
    model: &str,
    icc_type: &str,
    conf: f64,
    title: &str,
) -> StatResult<PivotTable> {
    let n = mat.len();
    let k = mat[0].len();
    let nf = n as f64;
    let kf = k as f64;
    let alpha = 1.0 - conf;

    let grand: f64 = mat.iter().flat_map(|r| r.iter()).sum::<f64>() / (nf * kf);
    let row_means: Vec<f64> = mat.iter().map(|r| r.iter().sum::<f64>() / kf).collect();
    let col_means: Vec<f64> = (0..k)
        .map(|j| mat.iter().map(|r| r[j]).sum::<f64>() / nf)
        .collect();

    let ssr: f64 = row_means.iter().map(|&rm| kf * (rm - grand).powi(2)).sum();
    let ssc: f64 = col_means.iter().map(|&cm| nf * (cm - grand).powi(2)).sum();
    let sst: f64 = mat
        .iter()
        .flat_map(|r| r.iter())
        .map(|&x| (x - grand).powi(2))
        .sum();
    let sse = (sst - ssr - ssc).max(0.0);
    let ssw = (sst - ssr).max(0.0);

    let df_r = nf - 1.0;
    let df_c = kf - 1.0;
    let df_e = df_r * df_c;
    let df_w = nf * df_c;

    let msr = ssr / df_r;
    let msc = ssc / df_c;
    let mse = sse / df_e.max(1.0);
    let msw = ssw / df_w.max(1.0);

    let (icc_single, icc_avg, f_val, df1, df2, p_val, s_lo, s_hi, a_lo, a_hi) =
        if model == "one_way_random" {
            let icc1 = (msr - msw) / (msr + (kf - 1.0) * msw).max(1e-18);
            let icck = (msr - msw) / msr.max(1e-18);
            let f = if msw > 1e-18 { msr / msw } else { f64::NAN };
            let p = f_upper_p(f, df_r, df_w);
            let fl = f / f_inv_cdf(1.0 - 0.5 * alpha, df_r, df_w);
            let fu = f * f_inv_cdf(1.0 - 0.5 * alpha, df_w, df_r);
            let slo = (fl - 1.0) / (fl + kf - 1.0);
            let shi = (fu - 1.0) / (fu + kf - 1.0);
            let alo = 1.0 - 1.0 / fl;
            let ahi = 1.0 - 1.0 / fu;
            (icc1, icck, f, df_r, df_w, p, slo, shi, alo, ahi)
        } else if icc_type == "absolute" {
            // Two-Way Random / Mixed, Absolute Agreement: ICC(A,1) and ICC(A,k)
            let denom1 = msr + (kf - 1.0) * mse + (kf / nf) * (msc - mse);
            let denomk = msr + (msc - mse) / nf;
            let icc1 = (msr - mse) / denom1.max(1e-18);
            let icck = (msr - mse) / denomk.max(1e-18);
            let f = if mse > 1e-18 { msr / mse } else { f64::NAN };
            let p = f_upper_p(f, df_r, df_e);

            // Satterthwaite CI (McGraw & Wong 1996, Table 7)
            let a = (kf * icc1) / (nf * (1.0 - icc1).max(1e-12));
            let b = 1.0 + (kf * icc1 * (nf - 1.0)) / (nf * (1.0 - icc1).max(1e-12));
            let v_num = (a * msc + b * mse).powi(2);
            let v_den = (a * msc).powi(2) / df_c.max(1.0) + (b * mse).powi(2) / df_e.max(1.0);
            let v = (v_num / v_den.max(1e-18)).max(1.0);
            let f_star_lo = f_inv_cdf(1.0 - 0.5 * alpha, df_r, v);
            let f_star_hi = f_inv_cdf(1.0 - 0.5 * alpha, v, df_r);
            let slo = (nf * (msr - f_star_lo * mse))
                / (f_star_lo * (kf * msc + (kf * nf - kf - nf) * mse) + nf * msr).max(1e-18);
            let shi = (nf * (f_star_hi * msr - mse))
                / (kf * msc + (kf * nf - kf - nf) * mse + nf * f_star_hi * msr).max(1e-18);
            let alo = (kf * slo) / (1.0 + (kf - 1.0) * slo).max(1e-18);
            let ahi = (kf * shi) / (1.0 + (kf - 1.0) * shi).max(1e-18);
            (icc1, icck, f, df_r, df_e, p, slo, shi, alo, ahi)
        } else {
            // Two-Way Random / Mixed, Consistency: ICC(C,1) and ICC(C,k)
            let icc1 = (msr - mse) / (msr + (kf - 1.0) * mse).max(1e-18);
            let icck = (msr - mse) / msr.max(1e-18);
            let f = if mse > 1e-18 { msr / mse } else { f64::NAN };
            let p = f_upper_p(f, df_r, df_e);
            let fl = f / f_inv_cdf(1.0 - 0.5 * alpha, df_r, df_e);
            let fu = f * f_inv_cdf(1.0 - 0.5 * alpha, df_e, df_r);
            let slo = (fl - 1.0) / (fl + kf - 1.0);
            let shi = (fu - 1.0) / (fu + kf - 1.0);
            let alo = 1.0 - 1.0 / fl;
            let ahi = 1.0 - 1.0 / fu;
            (icc1, icck, f, df_r, df_e, p, slo, shi, alo, ahi)
        };

    let mut tbl = PivotTable::new_simple_2d(
        title,
        "Measure",
        vec!["Single Measures".into(), "Average Measures".into()],
        "Statistics",
        vec![
            "Intraclass Correlation".into(),
            format!("{:.0}% CI Lower", conf * 100.0),
            format!("{:.0}% CI Upper", conf * 100.0),
            "F".into(),
            "df1".into(),
            "df2".into(),
            "Sig.".into(),
        ],
        vec![
            vec![
                cell_num(icc_single, 3),
                cell_num(s_lo, 3),
                cell_num(s_hi, 3),
                cell_num(f_val, 3),
                cell_num(df1, 0),
                cell_num(df2, 0),
                cell_opt_p(Some(p_val)),
            ],
            vec![
                cell_num(icc_avg, 3),
                cell_num(a_lo, 3),
                cell_num(a_hi, 3),
                cell_num(f_val, 3),
                cell_num(df1, 0),
                cell_num(df2, 0),
                cell_opt_p(Some(p_val)),
            ],
        ],
    )?;
    tbl.style = TableStylePreset::ApaStyle;
    tbl.add_footnote("a", format!("Model: {model}, Type: {icc_type}."));
    Ok(tbl)
}

// ===========================================================================
// 2. base.mds (Multidimensional Scaling — Torgerson + SMACOF)
// ===========================================================================

/// SPSS `ALSCAL` / `PROXSCAL` Multidimensional Scaling procedure using Classical
/// Torgerson eigendecomposition (`nalgebra`) refined with SMACOF stress minimization.
pub struct MdsProcedure;

impl StatisticalProcedure for MdsProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "base.mds".into(),
            name: "Multidimensional Scaling (MDS)".into(),
            category: ProcedureCategory::Scale,
            description: "Classical Torgerson + SMACOF multidimensional scaling with Kruskal Stress-1, RSQ, and spatial map.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let vars = params.require_string_list("variables", true)?;
        if vars.len() < 3 {
            return Err(StatError::InvalidParameter {
                name: "variables".into(),
                reason: "at least 3 variables are required for Multidimensional Scaling".into(),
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
        let dims = params.get_i64("dimensions").unwrap_or(2).clamp(1, 3) as usize;
        let metric = params
            .get_string("metric")
            .unwrap_or("euclidean")
            .to_ascii_lowercase();
        let max_iter = params
            .get_i64("max_iterations")
            .unwrap_or(100)
            .clamp(1, 500) as usize;
        let inc_um = include_user_missing(ctx);

        let mut cols = Vec::with_capacity(vars.len());
        for v in &vars {
            cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }

        let partitions = partition_dataset(dataset)?;
        let weights = extract_weights(dataset)?;

        let mut output = ProcedureOutput::new("base.mds", "Multidimensional Scaling");
        output.push_item(OutputItem::Title(
            "Multidimensional Scaling (PROXSCAL / SMACOF)".into(),
        ));

        for split in &partitions {
            check_cancelled(ctx)?;
            let (rows_mat, _) = extract_listwise_matrix(&cols, &weights, &split.row_indices);
            if rows_mat.len() < 2 {
                output.push_item(OutputItem::Warning(
                    "Insufficient valid cases for MDS.".into(),
                ));
                continue;
            }

            // Build variable-by-variable dissimilarity matrix (m x m)
            let m = vars.len();
            let vectors: Vec<Vec<f64>> = (0..m)
                .map(|j| {
                    let col: Vec<f64> = rows_mat.iter().map(|r| r[j]).collect();
                    let mom = unweighted_moments(&col);
                    if let (Some(mu), Some(sd)) = (mom.mean, mom.std_dev) {
                        if sd > 1e-15 {
                            return col.into_iter().map(|x| (x - mu) / sd).collect();
                        }
                    }
                    col
                })
                .collect();

            let mut delta = DMatrix::<f64>::zeros(m, m);
            for i in 0..m {
                for j in (i + 1)..m {
                    let d = compute_proximity(&vectors[i], &vectors[j], &metric, 2.0).max(0.0);
                    delta[(i, j)] = d;
                    delta[(j, i)] = d;
                }
            }

            // Classical Torgerson MDS initialization: B = -0.5 * J * D^2 * J
            let mut d2 = DMatrix::<f64>::zeros(m, m);
            for i in 0..m {
                for j in 0..m {
                    d2[(i, j)] = delta[(i, j)] * delta[(i, j)];
                }
            }
            let mf = m as f64;
            let j_mat =
                DMatrix::<f64>::identity(m, m) - DMatrix::<f64>::from_element(m, m, 1.0 / mf);
            let b_mat = -0.5 * &j_mat * &d2 * &j_mat;
            let eig = b_mat.symmetric_eigen();

            let mut order: Vec<usize> = (0..m).collect();
            order.sort_by(|&a, &b| eig.eigenvalues[b].total_cmp(&eig.eigenvalues[a]));

            let actual_dims = dims.min(m - 1);
            let mut x = DMatrix::<f64>::zeros(m, actual_dims);
            for d_idx in 0..actual_dims {
                let ev = eig.eigenvalues[order[d_idx]].max(0.0).sqrt();
                for i in 0..m {
                    x[(i, d_idx)] = eig.eigenvectors[(i, order[d_idx])] * ev;
                }
            }

            // SMACOF Guttman-transform iterations minimizing Kruskal Stress-1
            let mut prev_stress = kruskal_stress_1(&delta, &x);
            let mut iters_done = 0usize;
            for iter in 0..max_iter {
                iters_done = iter + 1;
                let mut b_x = DMatrix::<f64>::zeros(m, m);
                for i in 0..m {
                    let mut row_sum = 0.0;
                    for j in 0..m {
                        if i == j {
                            continue;
                        }
                        let dist = row_euclid(&x, i, j);
                        let val = if dist > 1e-12 {
                            -delta[(i, j)] / dist
                        } else {
                            0.0
                        };
                        b_x[(i, j)] = val;
                        row_sum += val;
                    }
                    b_x[(i, i)] = -row_sum;
                }
                let x_next = (&b_x * &x) / mf;
                let next_stress = kruskal_stress_1(&delta, &x_next);
                x = x_next;
                if (prev_stress - next_stress).abs() < 1e-7 {
                    prev_stress = next_stress;
                    break;
                }
                prev_stress = next_stress;
            }

            // Compute RSQ between target dissimilarities and fitted Euclidean distances
            let mut d_orig = Vec::new();
            let mut d_fit = Vec::new();
            for i in 0..m {
                for j in (i + 1)..m {
                    d_orig.push(delta[(i, j)]);
                    d_fit.push(row_euclid(&x, i, j));
                }
            }
            let rsq = {
                let pairs: Vec<(f64, f64, f64)> = d_orig
                    .iter()
                    .zip(&d_fit)
                    .map(|(&a, &b)| (a, b, 1.0))
                    .collect();
                crate::correlate::pearson_corr(&pairs).0.map(|r| r * r)
            };

            // Fit Measures table
            let mut fit_tbl = PivotTable::new_simple_2d(
                title_with_split("Stress and Fit Measures", split),
                "Measure",
                vec![
                    "Kruskal's Stress-I".into(),
                    "Dispersion Accounted For (D.A.F.)".into(),
                    "Tucker's Coefficient of Congruence".into(),
                    "Squared Correlation (RSQ)".into(),
                    "Iterations".into(),
                ],
                "Estimate",
                vec!["Value".into()],
                vec![
                    vec![cell_num(prev_stress, 5)],
                    vec![cell_num((1.0 - prev_stress * prev_stress).max(0.0), 5)],
                    vec![cell_num(
                        (1.0 - prev_stress * prev_stress).max(0.0).sqrt(),
                        5,
                    )],
                    vec![cell_opt_num(rsq, 5)],
                    vec![cell_int(iters_done as i64)],
                ],
            )?;
            fit_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(fit_tbl));

            // Stimulus Coordinates table
            let col_hdrs: Vec<String> = (1..=actual_dims)
                .map(|d| format!("Dimension {d}"))
                .collect();
            let coord_mat: Vec<Vec<CellValue>> = (0..m)
                .map(|i| (0..actual_dims).map(|d| cell_num(x[(i, d)], 4)).collect())
                .collect();
            let mut coord_tbl = PivotTable::new_simple_2d(
                title_with_split("Final Coordinates", split),
                "Stimulus",
                vars.clone(),
                "Dimension",
                col_hdrs,
                coord_mat,
            )?;
            coord_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(coord_tbl));

            // 2D / 1D Spatial Configuration ChartSpec
            let points: Vec<serde_json::Value> = (0..m)
                .map(|i| {
                    json!({
                        "label": vars[i],
                        "x": x[(i, 0)],
                        "y": if actual_dims >= 2 { x[(i, 1)] } else { 0.0 },
                    })
                })
                .collect();
            output.push_item(OutputItem::Chart(ChartSpec {
                id: Uuid::new_v4(),
                chart_type: ChartType::Scatter,
                title: title_with_split("Derived Stimulus Configuration (MDS)", split),
                subtitle: Some(format!("Stress-I = {prev_stress:.4}")),
                spec_json: json!({
                    "dimensions": actual_dims,
                    "stress_1": prev_stress,
                    "points": points,
                }),
            }));
        }

        Ok(output)
    }
}

fn row_euclid(x: &DMatrix<f64>, i: usize, j: usize) -> f64 {
    let mut s = 0.0;
    for d in 0..x.ncols() {
        let diff = x[(i, d)] - x[(j, d)];
        s += diff * diff;
    }
    s.sqrt()
}

fn kruskal_stress_1(delta: &DMatrix<f64>, x: &DMatrix<f64>) -> f64 {
    let m = delta.nrows();
    let mut num = 0.0;
    let mut den = 0.0;
    for i in 0..m {
        for j in (i + 1)..m {
            let d_hat = row_euclid(x, i, j);
            let diff = delta[(i, j)] - d_hat;
            num += diff * diff;
            den += d_hat * d_hat;
        }
    }
    if den <= 1e-18 {
        0.0
    } else {
        (num / den).sqrt()
    }
}
