//! Quality Control (SPC) procedures (`stat-base`):
//!
//! - `base.control_chart` (`XBarR`, `XBarS`, `IMR`, `P`, `NP`, `C`, `U` with exact SPC
//!   constants $A_2, A_3, D_3, D_4, B_3, B_4, d_2, c_4$ for $n = 2..25$, $C_p/C_{pk}$ capability,
//!   Western Electric Rules 1–4 violations, and `ChartSpec`)
//! - `base.pareto` (Pareto Analysis with sorted frequencies, cumulative %, optional Other threshold, and `ChartSpec`)

use indexmap::IndexMap;
use serde_json::json;
use stat_core::prelude::{
    CellValue, ChartSpec, ChartType, Dataset, ExecutionContext, OutputItem, PivotTable,
    ProcedureCategory, ProcedureMetadata, ProcedureOutput, ProcedureParams, StatError, StatResult,
    StatisticalProcedure, TableStylePreset,
};
use uuid::Uuid;

use crate::common::{
    cell_int, cell_num, cell_opt_num, cell_pct, check_cancelled, extract_category_column,
    extract_weighted_values, extract_weights, include_user_missing, partition_dataset,
    title_with_split, unweighted_moments, var_display_name, CategorySortKey,
};

// ===========================================================================
// SPC Control Chart Constants Table (n = 2..=25)
// ===========================================================================

#[derive(Debug, Clone, Copy)]
struct SpcConstants {
    a2: f64,
    a3: f64,
    d3: f64,
    d4: f64,
    b3: f64,
    b4: f64,
    d2: f64,
    c4: f64,
}

/// Standard ASTM / AIAG / IBM SPSS control chart constants for subgroup size `n` (clamped to `2..=25`).
fn spc_constants(n: usize) -> SpcConstants {
    // Indexed by (n - 2), for n = 2..=25
    const TABLE: [SpcConstants; 24] = [
        SpcConstants {
            a2: 1.880,
            a3: 2.659,
            d3: 0.000,
            d4: 3.267,
            b3: 0.000,
            b4: 3.267,
            d2: 1.128,
            c4: 0.7979,
        }, // 2
        SpcConstants {
            a2: 1.023,
            a3: 1.954,
            d3: 0.000,
            d4: 2.574,
            b3: 0.000,
            b4: 2.568,
            d2: 1.693,
            c4: 0.8862,
        }, // 3
        SpcConstants {
            a2: 0.729,
            a3: 1.628,
            d3: 0.000,
            d4: 2.282,
            b3: 0.000,
            b4: 2.266,
            d2: 2.059,
            c4: 0.9213,
        }, // 4
        SpcConstants {
            a2: 0.577,
            a3: 1.427,
            d3: 0.000,
            d4: 2.114,
            b3: 0.000,
            b4: 2.089,
            d2: 2.326,
            c4: 0.9400,
        }, // 5
        SpcConstants {
            a2: 0.483,
            a3: 1.287,
            d3: 0.000,
            d4: 2.004,
            b3: 0.030,
            b4: 1.970,
            d2: 2.534,
            c4: 0.9515,
        }, // 6
        SpcConstants {
            a2: 0.419,
            a3: 1.182,
            d3: 0.076,
            d4: 1.924,
            b3: 0.118,
            b4: 1.882,
            d2: 2.704,
            c4: 0.9594,
        }, // 7
        SpcConstants {
            a2: 0.373,
            a3: 1.099,
            d3: 0.136,
            d4: 1.864,
            b3: 0.185,
            b4: 1.815,
            d2: 2.847,
            c4: 0.9650,
        }, // 8
        SpcConstants {
            a2: 0.337,
            a3: 1.032,
            d3: 0.184,
            d4: 1.816,
            b3: 0.239,
            b4: 1.761,
            d2: 2.970,
            c4: 0.9693,
        }, // 9
        SpcConstants {
            a2: 0.308,
            a3: 0.975,
            d3: 0.223,
            d4: 1.777,
            b3: 0.284,
            b4: 1.716,
            d2: 3.078,
            c4: 0.9727,
        }, // 10
        SpcConstants {
            a2: 0.285,
            a3: 0.927,
            d3: 0.256,
            d4: 1.744,
            b3: 0.321,
            b4: 1.679,
            d2: 3.173,
            c4: 0.9754,
        }, // 11
        SpcConstants {
            a2: 0.266,
            a3: 0.886,
            d3: 0.283,
            d4: 1.717,
            b3: 0.354,
            b4: 1.646,
            d2: 3.258,
            c4: 0.9776,
        }, // 12
        SpcConstants {
            a2: 0.249,
            a3: 0.850,
            d3: 0.307,
            d4: 1.693,
            b3: 0.382,
            b4: 1.618,
            d2: 3.336,
            c4: 0.9794,
        }, // 13
        SpcConstants {
            a2: 0.235,
            a3: 0.817,
            d3: 0.328,
            d4: 1.672,
            b3: 0.406,
            b4: 1.594,
            d2: 3.407,
            c4: 0.9810,
        }, // 14
        SpcConstants {
            a2: 0.223,
            a3: 0.789,
            d3: 0.347,
            d4: 1.653,
            b3: 0.428,
            b4: 1.572,
            d2: 3.472,
            c4: 0.9823,
        }, // 15
        SpcConstants {
            a2: 0.212,
            a3: 0.763,
            d3: 0.363,
            d4: 1.637,
            b3: 0.448,
            b4: 1.552,
            d2: 3.532,
            c4: 0.9835,
        }, // 16
        SpcConstants {
            a2: 0.203,
            a3: 0.739,
            d3: 0.378,
            d4: 1.622,
            b3: 0.466,
            b4: 1.534,
            d2: 3.588,
            c4: 0.9845,
        }, // 17
        SpcConstants {
            a2: 0.194,
            a3: 0.718,
            d3: 0.391,
            d4: 1.608,
            b3: 0.482,
            b4: 1.518,
            d2: 3.640,
            c4: 0.9854,
        }, // 18
        SpcConstants {
            a2: 0.187,
            a3: 0.698,
            d3: 0.403,
            d4: 1.597,
            b3: 0.497,
            b4: 1.503,
            d2: 3.689,
            c4: 0.9862,
        }, // 19
        SpcConstants {
            a2: 0.180,
            a3: 0.680,
            d3: 0.415,
            d4: 1.585,
            b3: 0.510,
            b4: 1.490,
            d2: 3.735,
            c4: 0.9869,
        }, // 20
        SpcConstants {
            a2: 0.173,
            a3: 0.663,
            d3: 0.425,
            d4: 1.575,
            b3: 0.523,
            b4: 1.477,
            d2: 3.778,
            c4: 0.9876,
        }, // 21
        SpcConstants {
            a2: 0.167,
            a3: 0.647,
            d3: 0.434,
            d4: 1.566,
            b3: 0.534,
            b4: 1.466,
            d2: 3.819,
            c4: 0.9882,
        }, // 22
        SpcConstants {
            a2: 0.162,
            a3: 0.633,
            d3: 0.443,
            d4: 1.557,
            b3: 0.545,
            b4: 1.455,
            d2: 3.858,
            c4: 0.9887,
        }, // 23
        SpcConstants {
            a2: 0.157,
            a3: 0.619,
            d3: 0.451,
            d4: 1.548,
            b3: 0.555,
            b4: 1.445,
            d2: 3.895,
            c4: 0.9892,
        }, // 24
        SpcConstants {
            a2: 0.153,
            a3: 0.606,
            d3: 0.459,
            d4: 1.541,
            b3: 0.565,
            b4: 1.435,
            d2: 3.931,
            c4: 0.9896,
        }, // 25
    ];
    TABLE[n.clamp(2, 25) - 2]
}

// ===========================================================================
// Western Electric Rules 1–4 Detector
// ===========================================================================

#[derive(Debug, Clone)]
struct RuleViolation {
    point_index: usize,
    subgroup_label: String,
    value: f64,
    rule: String,
}

fn detect_western_electric_rules(
    labels: &[String],
    values: &[f64],
    cl: f64,
    sigma: f64,
) -> Vec<RuleViolation> {
    if sigma <= 1e-15 || values.is_empty() {
        return Vec::new();
    }
    let mut violations = Vec::new();
    let zs: Vec<f64> = values.iter().map(|&v| (v - cl) / sigma).collect();

    for i in 0..zs.len() {
        let z = zs[i];
        // Rule 1: 1 point beyond 3 sigma
        if z.abs() > 3.0 {
            violations.push(RuleViolation {
                point_index: i + 1,
                subgroup_label: labels[i].clone(),
                value: values[i],
                rule: "Rule 1: Point beyond 3 sigma".into(),
            });
        }
        // Rule 2: 2 of 3 consecutive points beyond 2 sigma on same side
        if i >= 2 {
            let win = &zs[(i - 2)..=i];
            let pos2 = win.iter().filter(|&&v| v > 2.0).count();
            let neg2 = win.iter().filter(|&&v| v < -2.0).count();
            if (pos2 >= 2 && z > 2.0) || (neg2 >= 2 && z < -2.0) {
                violations.push(RuleViolation {
                    point_index: i + 1,
                    subgroup_label: labels[i].clone(),
                    value: values[i],
                    rule: "Rule 2: 2 of 3 points beyond 2 sigma (same side)".into(),
                });
            }
        }
        // Rule 3: 4 of 5 consecutive points beyond 1 sigma on same side
        if i >= 4 {
            let win = &zs[(i - 4)..=i];
            let pos1 = win.iter().filter(|&&v| v > 1.0).count();
            let neg1 = win.iter().filter(|&&v| v < -1.0).count();
            if (pos1 >= 4 && z > 1.0) || (neg1 >= 4 && z < -1.0) {
                violations.push(RuleViolation {
                    point_index: i + 1,
                    subgroup_label: labels[i].clone(),
                    value: values[i],
                    rule: "Rule 3: 4 of 5 points beyond 1 sigma (same side)".into(),
                });
            }
        }
        // Rule 4: 8 consecutive points on same side of center line
        if i >= 7 {
            let win = &zs[(i - 7)..=i];
            let all_pos = win.iter().all(|&v| v > 0.0);
            let all_neg = win.iter().all(|&v| v < 0.0);
            if all_pos || all_neg {
                violations.push(RuleViolation {
                    point_index: i + 1,
                    subgroup_label: labels[i].clone(),
                    value: values[i],
                    rule: "Rule 4: 8 consecutive points on same side of CL".into(),
                });
            }
        }
    }
    violations
}

// ===========================================================================
// 1. base.control_chart
// ===========================================================================

/// SPSS `SPCHART` Statistical Process Control Charts (`XBarR`, `XBarS`, `IMR`, `P`, `NP`, `C`, `U`).
pub struct ControlChartProcedure;

impl StatisticalProcedure for ControlChartProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "base.control_chart".into(),
            name: "Control Charts (SPC)".into(),
            category: ProcedureCategory::QualityControl,
            description: "X-Bar/R, X-Bar/S, I-MR, p, np, c, and u control charts with Cp/Cpk capability and Western Electric rules.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let var = params.require_string("variable")?;
        dataset.require_numeric(var)?;
        if let Some(sg) = params.get_string("subgroup_var").filter(|s| !s.is_empty()) {
            dataset.require_variable(sg)?;
        }
        if let Some(sz) = params
            .get_string("sample_size_var")
            .filter(|s| !s.is_empty())
        {
            dataset.require_numeric(sz)?;
        }
        let ct = params
            .get_string("chart_type")
            .unwrap_or("xbar_r")
            .to_ascii_lowercase();
        if !matches!(
            ct.as_str(),
            "xbar_r" | "xbar_s" | "imr" | "p" | "np" | "c" | "u"
        ) {
            return Err(StatError::InvalidParameter {
                name: "chart_type".into(),
                reason: format!("unsupported chart_type '{ct}'"),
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
        let var = params.require_string("variable")?.to_string();
        let chart_type = params
            .get_string("chart_type")
            .unwrap_or("xbar_r")
            .to_ascii_lowercase();
        let subgroup_var = params
            .get_string("subgroup_var")
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let subgroup_size_fixed =
            params.get_i64("subgroup_size").unwrap_or(5).clamp(2, 25) as usize;
        let sample_size_var = params
            .get_string("sample_size_var")
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let sample_size_const = params.get_f64("sample_size").unwrap_or(100.0).max(1.0);
        let lsl = params.get_f64("lsl");
        let usl = params.get_f64("usl");
        let inc_um = include_user_missing(ctx);

        let val_col = dataset.extract_valid_f64(&var, inc_um, false)?;
        let sg_col = match &subgroup_var {
            Some(sg) => Some(extract_category_column(dataset, sg, inc_um)?),
            None => None,
        };
        let sz_col = match &sample_size_var {
            Some(sz) => Some(dataset.extract_valid_f64(sz, inc_um, false)?),
            None => None,
        };

        let partitions = partition_dataset(dataset)?;
        let weights = extract_weights(dataset)?;

        let mut output = ProcedureOutput::new("base.control_chart", "Control Charts");
        output.push_item(OutputItem::Title(format!(
            "Control Chart ({}) — {}",
            chart_type.to_uppercase(),
            var_display_name(dataset, &var)
        )));

        for split in &partitions {
            check_cancelled(ctx)?;

            match chart_type.as_str() {
                "xbar_r" | "xbar_s" => {
                    let subgroups = build_subgroups(
                        &val_col,
                        sg_col.as_deref(),
                        &split.row_indices,
                        subgroup_size_fixed,
                    );
                    if subgroups.len() < 2 {
                        output.push_item(OutputItem::Warning(
                            "At least 2 subgroups are required for X-Bar control charts.".into(),
                        ));
                        continue;
                    }

                    let avg_n = (subgroups.iter().map(|(_, v)| v.len()).sum::<usize>() as f64
                        / (subgroups.len() as f64))
                        .round()
                        .clamp(2.0, 25.0) as usize;
                    let c = spc_constants(avg_n);

                    let labels: Vec<String> = subgroups.iter().map(|(l, _)| l.clone()).collect();
                    let means: Vec<f64> = subgroups
                        .iter()
                        .map(|(_, v)| v.iter().sum::<f64>() / (v.len() as f64))
                        .collect();
                    let ranges: Vec<f64> = subgroups
                        .iter()
                        .map(|(_, v)| {
                            let mn = v.iter().copied().fold(f64::INFINITY, f64::min);
                            let mx = v.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                            mx - mn
                        })
                        .collect();
                    let sds: Vec<f64> = subgroups
                        .iter()
                        .map(|(_, v)| unweighted_moments(v).std_dev.unwrap_or(0.0))
                        .collect();

                    let x_dbar = means.iter().sum::<f64>() / (means.len() as f64);
                    let r_bar = ranges.iter().sum::<f64>() / (ranges.len() as f64);
                    let s_bar = sds.iter().sum::<f64>() / (sds.len() as f64);

                    let (ucl_x, lcl_x, sigma_within, sec_name, sec_vals, sec_cl, sec_ucl, sec_lcl) =
                        if chart_type == "xbar_s" {
                            let ucl = x_dbar + c.a3 * s_bar;
                            let lcl = x_dbar - c.a3 * s_bar;
                            let sw = s_bar / c.c4;
                            (
                                ucl,
                                lcl,
                                sw,
                                "S Chart",
                                sds,
                                s_bar,
                                c.b4 * s_bar,
                                c.b3 * s_bar,
                            )
                        } else {
                            let ucl = x_dbar + c.a2 * r_bar;
                            let lcl = x_dbar - c.a2 * r_bar;
                            let sw = r_bar / c.d2;
                            (
                                ucl,
                                lcl,
                                sw,
                                "R Chart",
                                ranges,
                                r_bar,
                                c.d4 * r_bar,
                                c.d3 * r_bar,
                            )
                        };

                    let sigma_xbar = (ucl_x - x_dbar) / 3.0;
                    let violations =
                        detect_western_electric_rules(&labels, &means, x_dbar, sigma_xbar);
                    let (cp, cpk) = compute_capability(x_dbar, sigma_within, lsl, usl);

                    emit_spc_outputs(
                        &mut output,
                        split,
                        &var,
                        &chart_type,
                        &labels,
                        &means,
                        x_dbar,
                        ucl_x,
                        lcl_x,
                        sigma_within,
                        Some((sec_name, &sec_vals, sec_cl, sec_ucl, sec_lcl)),
                        cp,
                        cpk,
                        &violations,
                    )?;
                }

                "imr" => {
                    let vals: Vec<f64> =
                        extract_weighted_values(&val_col, &weights, &split.row_indices)
                            .into_iter()
                            .map(|(x, _)| x)
                            .collect();
                    if vals.len() < 2 {
                        output.push_item(OutputItem::Warning(
                            "At least 2 observations are required for an I-MR chart.".into(),
                        ));
                        continue;
                    }
                    let labels: Vec<String> = (1..=vals.len()).map(|i| format!("{i}")).collect();
                    let mrs: Vec<f64> = vals.windows(2).map(|w| (w[1] - w[0]).abs()).collect();
                    let x_bar = vals.iter().sum::<f64>() / (vals.len() as f64);
                    let mr_bar = mrs.iter().sum::<f64>() / (mrs.len() as f64);
                    let c2 = spc_constants(2); // d2 = 1.128, D4 = 3.267, D3 = 0
                    let sigma_within = mr_bar / c2.d2;
                    let ucl_i = x_bar + 3.0 * sigma_within;
                    let lcl_i = x_bar - 3.0 * sigma_within;
                    let ucl_mr = c2.d4 * mr_bar;
                    let lcl_mr = c2.d3 * mr_bar;

                    let violations =
                        detect_western_electric_rules(&labels, &vals, x_bar, sigma_within);
                    let (cp, cpk) = compute_capability(x_bar, sigma_within, lsl, usl);

                    emit_spc_outputs(
                        &mut output,
                        split,
                        &var,
                        "imr",
                        &labels,
                        &vals,
                        x_bar,
                        ucl_i,
                        lcl_i,
                        sigma_within,
                        Some(("MR Chart", &mrs, mr_bar, ucl_mr, lcl_mr)),
                        cp,
                        cpk,
                        &violations,
                    )?;
                }

                "p" | "np" | "c" | "u" => {
                    let mut labels = Vec::new();
                    let mut counts = Vec::new();
                    let mut sizes = Vec::new();
                    for (idx, &r) in split.row_indices.iter().enumerate() {
                        if let Some(Some(x)) = val_col.get(r) {
                            if x.is_finite() && *x >= 0.0 {
                                let sz = sz_col
                                    .as_ref()
                                    .and_then(|c| c.get(r))
                                    .and_then(|v| *v)
                                    .filter(|v| v.is_finite() && *v > 0.0)
                                    .unwrap_or(sample_size_const);
                                labels.push(format!("{}", idx + 1));
                                counts.push(*x);
                                sizes.push(sz);
                            }
                        }
                    }
                    if counts.len() < 2 {
                        output.push_item(OutputItem::Warning(
                            "At least 2 observations are required for attribute control charts."
                                .into(),
                        ));
                        continue;
                    }

                    let sum_c: f64 = counts.iter().sum();
                    let sum_n: f64 = sizes.iter().sum();
                    let avg_n = sum_n / (sizes.len() as f64);

                    let (points, cl, sigma) = match chart_type.as_str() {
                        "p" => {
                            let pts: Vec<f64> = counts
                                .iter()
                                .zip(&sizes)
                                .map(|(&d, &n)| (d / n).clamp(0.0, 1.0))
                                .collect();
                            let p_bar = (sum_c / sum_n).clamp(0.0, 1.0);
                            let sig = (p_bar * (1.0 - p_bar) / avg_n).max(0.0).sqrt();
                            (pts, p_bar, sig)
                        }
                        "np" => {
                            let p_bar = (sum_c / sum_n).clamp(0.0, 1.0);
                            let np_bar = avg_n * p_bar;
                            let sig = (np_bar * (1.0 - p_bar)).max(0.0).sqrt();
                            (counts, np_bar, sig)
                        }
                        "u" => {
                            let pts: Vec<f64> =
                                counts.iter().zip(&sizes).map(|(&d, &n)| d / n).collect();
                            let u_bar = sum_c / sum_n;
                            let sig = (u_bar / avg_n).max(0.0).sqrt();
                            (pts, u_bar, sig)
                        }
                        _ => {
                            // c chart
                            let c_bar = sum_c / (counts.len() as f64);
                            let sig = c_bar.max(0.0).sqrt();
                            (counts, c_bar, sig)
                        }
                    };
                    let ucl = if chart_type == "p" {
                        (cl + 3.0 * sigma).min(1.0)
                    } else {
                        cl + 3.0 * sigma
                    };
                    let lcl = (cl - 3.0 * sigma).max(0.0);
                    let violations = detect_western_electric_rules(&labels, &points, cl, sigma);

                    emit_spc_outputs(
                        &mut output,
                        split,
                        &var,
                        &chart_type,
                        &labels,
                        &points,
                        cl,
                        ucl,
                        lcl,
                        sigma,
                        None,
                        None,
                        None,
                        &violations,
                    )?;
                }

                _ => {}
            }
        }

        Ok(output)
    }
}

fn build_subgroups(
    val_col: &[Option<f64>],
    sg_col: Option<&[Option<(CategorySortKey, String)>]>,
    rows: &[usize],
    fixed_size: usize,
) -> Vec<(String, Vec<f64>)> {
    if let Some(sg) = sg_col {
        let mut map: IndexMap<CategorySortKey, (String, Vec<f64>)> = IndexMap::new();
        for &r in rows {
            if let (Some((sk, lbl)), Some(Some(v))) =
                (sg.get(r).and_then(|x| x.as_ref()), val_col.get(r))
            {
                if v.is_finite() {
                    map.entry(sk.clone())
                        .or_insert_with(|| (lbl.clone(), Vec::new()))
                        .1
                        .push(*v);
                }
            }
        }
        let mut entries: Vec<(CategorySortKey, String, Vec<f64>)> =
            map.into_iter().map(|(k, (l, v))| (k, l, v)).collect();
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        entries
            .into_iter()
            .filter(|(_, _, v)| v.len() >= 2)
            .map(|(_, l, v)| (l, v))
            .collect()
    } else {
        let vals: Vec<f64> = rows
            .iter()
            .filter_map(|&r| val_col.get(r).and_then(|v| *v).filter(|x| x.is_finite()))
            .collect();
        vals.chunks(fixed_size)
            .enumerate()
            .filter(|(_, ch)| ch.len() >= 2)
            .map(|(i, ch)| (format!("Subgroup {}", i + 1), ch.to_vec()))
            .collect()
    }
}

fn compute_capability(
    mean: f64,
    sigma: f64,
    lsl: Option<f64>,
    usl: Option<f64>,
) -> (Option<f64>, Option<f64>) {
    if sigma <= 1e-15 {
        return (None, None);
    }
    let cp = match (lsl, usl) {
        (Some(l), Some(u)) if u > l => Some((u - l) / (6.0 * sigma)),
        _ => None,
    };
    let cpk = match (lsl, usl) {
        (Some(l), Some(u)) if u > l => {
            let cpu = (u - mean) / (3.0 * sigma);
            let cpl = (mean - l) / (3.0 * sigma);
            Some(cpu.min(cpl))
        }
        (Some(l), None) => Some((mean - l) / (3.0 * sigma)),
        (None, Some(u)) => Some((u - mean) / (3.0 * sigma)),
        _ => None,
    };
    (cp, cpk)
}

#[allow(clippy::too_many_arguments)]
fn emit_spc_outputs(
    output: &mut ProcedureOutput,
    split: &crate::common::SplitPartition,
    var: &str,
    chart_type: &str,
    labels: &[String],
    points: &[f64],
    cl: f64,
    ucl: f64,
    lcl: f64,
    sigma: f64,
    secondary: Option<(&str, &[f64], f64, f64, f64)>,
    cp: Option<f64>,
    cpk: Option<f64>,
    violations: &[RuleViolation],
) -> StatResult<()> {
    let mut rows = vec![
        "Subgroups / Points".into(),
        "Center Line (CL)".into(),
        "Upper Control Limit (UCL)".into(),
        "Lower Control Limit (LCL)".into(),
        "Estimated Sigma".into(),
        "Rule Violations Detected".into(),
    ];
    let mut mat = vec![
        vec![cell_int(points.len() as i64)],
        vec![cell_num(cl, 4)],
        vec![cell_num(ucl, 4)],
        vec![cell_num(lcl, 4)],
        vec![cell_num(sigma, 4)],
        vec![cell_int(violations.len() as i64)],
    ];
    if let Some((sec_name, _, s_cl, s_ucl, s_lcl)) = secondary {
        rows.push(format!("{sec_name} — Center Line"));
        mat.push(vec![cell_num(s_cl, 4)]);
        rows.push(format!("{sec_name} — UCL"));
        mat.push(vec![cell_num(s_ucl, 4)]);
        rows.push(format!("{sec_name} — LCL"));
        mat.push(vec![cell_num(s_lcl, 4)]);
    }
    if cp.is_some() || cpk.is_some() {
        rows.push("Process Capability (Cp)".into());
        mat.push(vec![cell_opt_num(cp, 3)]);
        rows.push("Process Capability Index (Cpk)".into());
        mat.push(vec![cell_opt_num(cpk, 3)]);
    }

    let mut sum_tbl = PivotTable::new_simple_2d(
        title_with_split(
            &format!("Control Chart Limits ({})", chart_type.to_uppercase()),
            split,
        ),
        "Parameter",
        rows,
        "Estimate",
        vec!["Value".into()],
        mat,
    )?;
    sum_tbl.style = TableStylePreset::ApaStyle;
    output.push_item(OutputItem::PivotTable(sum_tbl));

    if !violations.is_empty() {
        let v_rows: Vec<String> = violations
            .iter()
            .enumerate()
            .map(|(i, v)| format!("#{} ({})", i + 1, v.subgroup_label))
            .collect();
        let v_mat: Vec<Vec<CellValue>> = violations
            .iter()
            .map(|v| {
                vec![
                    cell_int(v.point_index as i64),
                    cell_num(v.value, 4),
                    CellValue::Text(v.rule.clone()),
                ]
            })
            .collect();
        let mut v_tbl = PivotTable::new_simple_2d(
            title_with_split(
                "Control Rule Violations (Western Electric Rules 1–4)",
                split,
            ),
            "Alert",
            v_rows,
            "Detail",
            vec!["Point".into(), "Value".into(), "Rule Violated".into()],
            v_mat,
        )?;
        v_tbl.style = TableStylePreset::ApaStyle;
        output.push_item(OutputItem::PivotTable(v_tbl));
    }

    let sec_json = secondary.map(|(name, vals, s_cl, s_ucl, s_lcl)| {
        json!({
            "name": name,
            "values": vals,
            "cl": s_cl,
            "ucl": s_ucl,
            "lcl": s_lcl,
        })
    });
    output.push_item(OutputItem::Chart(ChartSpec {
        id: Uuid::new_v4(),
        chart_type: ChartType::ControlChart,
        title: title_with_split(
            &format!("{} Control Chart — {var}", chart_type.to_uppercase()),
            split,
        ),
        subtitle: Some(format!("CL={cl:.4}, UCL={ucl:.4}, LCL={lcl:.4}")),
        spec_json: json!({
            "chart_type": chart_type,
            "variable": var,
            "labels": labels,
            "values": points,
            "cl": cl,
            "ucl": ucl,
            "lcl": lcl,
            "sigma": sigma,
            "secondary": sec_json,
            "violation_points": violations.iter().map(|v| v.point_index).collect::<Vec<_>>(),
        }),
    }));

    Ok(())
}

// ===========================================================================
// 2. base.pareto
// ===========================================================================

/// SPSS Pareto Analysis procedure (descending frequency, cumulative %, optional Other bin + `ChartSpec`).
pub struct ParetoProcedure;

impl StatisticalProcedure for ParetoProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "base.pareto".into(),
            name: "Pareto Charts".into(),
            category: ProcedureCategory::QualityControl,
            description: "Sorted defect/category counts, cumulative percentages, optional Other grouping, and Pareto chart.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let cat = params.require_string("category_var")?;
        dataset.require_variable(cat)?;
        if let Some(cnt) = params.get_string("count_var").filter(|s| !s.is_empty()) {
            dataset.require_numeric(cnt)?;
        }
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let cat_var = params.require_string("category_var")?.to_string();
        let count_var = params
            .get_string("count_var")
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let threshold_pct = params
            .get_f64("other_threshold_pct")
            .unwrap_or(0.0)
            .clamp(0.0, 50.0);
        let inc_um = include_user_missing(ctx);

        let cat_col = extract_category_column(dataset, &cat_var, inc_um)?;
        let cnt_col = match &count_var {
            Some(cv) => Some(dataset.extract_valid_f64(cv, inc_um, false)?),
            None => None,
        };
        let partitions = partition_dataset(dataset)?;
        let weights = extract_weights(dataset)?;

        let mut output = ProcedureOutput::new("base.pareto", "Pareto Analysis");
        output.push_item(OutputItem::Title(format!(
            "Pareto Analysis — {}",
            var_display_name(dataset, &cat_var)
        )));

        for split in &partitions {
            check_cancelled(ctx)?;
            let mut counts: IndexMap<CategorySortKey, (String, f64)> = IndexMap::new();
            for &r in &split.row_indices {
                let w = weights.get(r).copied().unwrap_or(0.0);
                if w <= 0.0 {
                    continue;
                }
                if let Some((sk, lbl)) = cat_col.get(r).and_then(|x| x.as_ref()) {
                    let add = match &cnt_col {
                        Some(col) => match col.get(r).and_then(|v| *v) {
                            Some(v) if v.is_finite() && v > 0.0 => v * w,
                            _ => 0.0,
                        },
                        None => w,
                    };
                    if add > 0.0 {
                        counts
                            .entry(sk.clone())
                            .or_insert_with(|| (lbl.clone(), 0.0))
                            .1 += add;
                    }
                }
            }

            let mut entries: Vec<(String, f64)> = counts.into_values().collect();
            entries.sort_by(|a, b| b.1.total_cmp(&a.1));

            let total: f64 = entries.iter().map(|(_, c)| *c).sum();
            if entries.is_empty() || total <= 0.0 {
                output.push_item(OutputItem::Warning(
                    "No valid observations for Pareto chart.".into(),
                ));
                continue;
            }

            // Optional "Other" tail aggregation
            let mut final_entries: Vec<(String, f64)> = Vec::new();
            let mut other_sum = 0.0;
            for (lbl, cnt) in entries {
                let pct = 100.0 * cnt / total;
                if threshold_pct > 0.0 && pct < threshold_pct {
                    other_sum += cnt;
                } else {
                    final_entries.push((lbl, cnt));
                }
            }
            if other_sum > 0.0 {
                final_entries.push(("Other".into(), other_sum));
            }

            let mut row_labels = Vec::with_capacity(final_entries.len() + 1);
            let mut mat = Vec::with_capacity(final_entries.len() + 1);
            let mut chart_cats = Vec::new();
            let mut chart_cnts = Vec::new();
            let mut chart_cumpct = Vec::new();

            let mut cum_cnt = 0.0;
            for (lbl, cnt) in &final_entries {
                cum_cnt += cnt;
                let pct = 100.0 * cnt / total;
                let cpct = (100.0 * cum_cnt / total).min(100.0);
                row_labels.push(lbl.clone());
                mat.push(vec![
                    cell_num(*cnt, 0),
                    cell_pct(pct, 1),
                    cell_num(cum_cnt, 0),
                    cell_pct(cpct, 1),
                ]);
                chart_cats.push(lbl.clone());
                chart_cnts.push(*cnt);
                chart_cumpct.push(cpct);
            }
            row_labels.push("Total".into());
            mat.push(vec![
                cell_num(total, 0),
                cell_pct(100.0, 1),
                CellValue::Empty,
                CellValue::Empty,
            ]);

            let mut tbl = PivotTable::new_simple_2d(
                title_with_split(&format!("Pareto Summary — {cat_var}"), split),
                &cat_var,
                row_labels,
                "Metrics",
                vec![
                    "Count".into(),
                    "Percent".into(),
                    "Cumulative Count".into(),
                    "Cumulative Percent".into(),
                ],
                mat,
            )?;
            tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(tbl));

            output.push_item(OutputItem::Chart(ChartSpec {
                id: Uuid::new_v4(),
                chart_type: ChartType::Pareto,
                title: title_with_split(&format!("Pareto Chart — {cat_var}"), split),
                subtitle: None,
                spec_json: json!({
                    "category_var": cat_var,
                    "categories": chart_cats,
                    "counts": chart_cnts,
                    "cumulative_percent": chart_cumpct,
                }),
            }));
        }

        Ok(output)
    }
}
