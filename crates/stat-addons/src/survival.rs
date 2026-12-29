//! Survival Analysis procedures:
//! - `addons.life_tables` (Actuarial Life Tables + Gehan-Wilcoxon test)
//! - `addons.kaplan_meier` (Product-Limit S(t), Greenwood SE, Mean/Median CI, Log-Rank/Breslow/Tarone-Ware)
//! - `addons.cox_regression` (Cox PH Newton-Raphson Breslow/Efron, strata, T_ time-dep, Schoenfeld PH check)

use indexmap::IndexMap;
use nalgebra::{DMatrix, DVector};
use polars::prelude::{Column, DataFrame, NamedFrom, PlSmallStr, Series};
use serde_json::json;
use stat_base::common::{
    cell_int, cell_num, cell_p, cell_pct, check_cancelled, chi2_upper_p, extract_category_column,
    extract_weights, include_user_missing, partition_dataset, require_numeric_vars, t_two_tailed_p,
    title_with_split, CategorySortKey,
};
use stat_core::prelude::{
    CellValue, ChartType, Dataset, DatasetParts, ExecutionContext, MeasureLevel, OutputItem,
    PivotTable, ProcedureCategory, ProcedureMetadata, ProcedureOutput, ProcedureParams,
    SplitFileConfig, StatError, StatResult, StatisticalProcedure, VariableMetadata,
};
use stat_transform::{evaluate_expression, parse_expression, EvalValue};

use crate::common::{make_chart, safe_inv, save_numeric_column, z_crit};

fn is_event_match(
    val: Option<&(CategorySortKey, String)>,
    target_str: &str,
    target_num: Option<f64>,
) -> bool {
    let Some((sk, lbl)) = val else {
        return false;
    };
    match sk {
        CategorySortKey::Num(of) => {
            if let Some(tn) = target_num {
                (of.0 - tn).abs() <= 1e-9
            } else {
                lbl.eq_ignore_ascii_case(target_str.trim())
            }
        }
        CategorySortKey::Str(s) => {
            s.eq_ignore_ascii_case(target_str.trim()) || lbl.eq_ignore_ascii_case(target_str.trim())
        }
    }
}

fn parse_event_spec(params: &ProcedureParams) -> (String, Option<f64>) {
    let s = params
        .get_string("event_value")
        .map(str::to_string)
        .or_else(|| params.get_f64("event_value").map(|v| format!("{v}")))
        .or_else(|| params.get_i64("event_value").map(|v| format!("{v}")))
        .unwrap_or_else(|| "1".into());
    let n = s.trim().parse::<f64>().ok();
    (s, n)
}

// ===========================================================================
// 1. LIFE TABLES (`addons.life_tables`)
// ===========================================================================

/// Actuarial Life Tables (`addons.life_tables`).
pub struct LifeTablesProcedure;

impl StatisticalProcedure for LifeTablesProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.life_tables".into(),
            name: "Life Tables".into(),
            category: ProcedureCategory::Survival,
            description: "Actuarial life tables with fixed time intervals, survival/hazard estimates, and Wilcoxon (Gehan) comparison.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let time_var = params.require_string("time_var")?;
        let status_var = params.require_string("status_var")?;
        dataset.require_numeric(time_var)?;
        dataset.require_variable(status_var)?;
        if let Some(f) = params.get_string("factor_var").filter(|s| !s.is_empty()) {
            dataset.require_variable(f)?;
        }
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let time_var = params.require_string("time_var")?.to_string();
        let status_var = params.require_string("status_var")?.to_string();
        let factor_var = params
            .get_string("factor_var")
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let (ev_str, ev_num) = parse_event_spec(params);
        let width_opt = params.get_f64("interval_width").filter(|&w| w > 0.0);
        let max_time_opt = params.get_f64("max_time").filter(|&m| m > 0.0);

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;

        let time_col = dataset.extract_valid_f64(&time_var, inc_um, false)?;
        let status_col = extract_category_column(dataset, &status_var, inc_um)?;
        let factor_col = match &factor_var {
            Some(f) => Some(extract_category_column(dataset, f, inc_um)?),
            None => None,
        };

        let mut output = ProcedureOutput::new("addons.life_tables", "Life Tables");

        for split in &partitions {
            check_cancelled(ctx)?;
            // Collect (time, event, weight, group_label)
            let mut records: Vec<(f64, bool, f64, String)> = Vec::new();
            let mut group_order: IndexMap<CategorySortKey, String> = IndexMap::new();
            for &r in &split.row_indices {
                let w = weights_full.get(r).copied().unwrap_or(0.0);
                if w <= 0.0 {
                    continue;
                }
                let Some(Some(t)) = time_col.get(r) else {
                    continue;
                };
                if !t.is_finite() || *t < 0.0 {
                    continue;
                }
                let Some(st_pair) = status_col.get(r).and_then(|x| x.as_ref()) else {
                    continue;
                };
                let is_ev = is_event_match(Some(st_pair), &ev_str, ev_num);
                let grp = if let Some(fc) = &factor_col {
                    let Some((gk, gl)) = fc.get(r).and_then(|x| x.as_ref()) else {
                        continue;
                    };
                    group_order.entry(gk.clone()).or_insert_with(|| gl.clone());
                    gl.clone()
                } else {
                    "All Cases".to_string()
                };
                records.push((*t, is_ev, w, grp));
            }

            if records.is_empty() {
                output
                    .warnings
                    .push(format!("{}: no valid survival cases.", split.label));
                continue;
            }

            let data_max = records.iter().map(|r| r.0).fold(0.0_f64, f64::max).max(1.0);
            let max_t = max_time_opt.unwrap_or(data_max);
            let width = width_opt.unwrap_or_else(|| (max_t / 10.0).max(1.0));
            let n_bins = ((max_t / width).ceil() as usize).clamp(1, 200);

            let groups: Vec<String> = if factor_col.is_some() {
                let mut entries: Vec<(CategorySortKey, String)> = group_order.into_iter().collect();
                entries.sort_by(|a, b| a.0.cmp(&b.0));
                entries.into_iter().map(|(_, l)| l).collect()
            } else {
                vec!["All Cases".into()]
            };

            let mut row_labels = Vec::new();
            let mut rows = Vec::new();

            for grp in &groups {
                let g_recs: Vec<&(f64, bool, f64, String)> =
                    records.iter().filter(|r| &r.3 == grp).collect();
                let mut entering: f64 = g_recs.iter().map(|r| r.2).sum();
                let mut cum_surv = 1.0_f64;
                let mut greenwood_sum = 0.0_f64;

                for b in 0..n_bins {
                    let lo = (b as f64) * width;
                    let hi = lo + width;
                    let mut events = 0.0_f64;
                    let mut withdrawn = 0.0_f64;
                    for r in &g_recs {
                        let in_bin = if b + 1 == n_bins {
                            r.0 >= lo
                        } else {
                            r.0 >= lo && r.0 < hi
                        };
                        if in_bin {
                            if r.1 {
                                events += r.2;
                            } else {
                                withdrawn += r.2;
                            }
                        }
                    }
                    let exposed = (entering - 0.5 * withdrawn).max(0.0);
                    let q = if exposed > 0.0 {
                        (events / exposed).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let p = (1.0 - q).clamp(0.0, 1.0);
                    cum_surv *= p;
                    if exposed > events && exposed > 0.0 {
                        greenwood_sum += events / (exposed * (exposed - events));
                    }
                    let se_surv = cum_surv * greenwood_sum.max(0.0).sqrt();
                    let hazard = if exposed > 0.0 && width > 0.0 {
                        events / (width * (exposed - 0.5 * events).max(1e-12))
                    } else {
                        0.0
                    };

                    let lbl = if groups.len() > 1 {
                        format!("{grp}: {lo:.1}")
                    } else {
                        format!("{lo:.1}")
                    };
                    row_labels.push(lbl);
                    rows.push(vec![
                        cell_num(entering, 0),
                        cell_num(withdrawn, 0),
                        cell_num(exposed, 1),
                        cell_num(events, 0),
                        cell_num(q, 4),
                        cell_num(p, 4),
                        cell_num(cum_surv, 4),
                        cell_num(se_surv, 4),
                        cell_num(hazard, 4),
                    ]);
                    entering = (entering - events - withdrawn).max(0.0);
                    if entering <= 0.0 {
                        break;
                    }
                }
            }

            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Life Table", split),
                "Interval Start Time",
                row_labels,
                "Statistics",
                vec![
                    "Number Entering".into(),
                    "Number Withdrawing".into(),
                    "Number Exposed to Risk".into(),
                    "Terminal Events".into(),
                    "Proportion Terminating".into(),
                    "Proportion Surviving".into(),
                    "Cumulative Surviving".into(),
                    "Std. Error".into(),
                    "Hazard Rate".into(),
                ],
                rows,
            )?));

            // Wilcoxon (Gehan) comparison across factor groups
            if groups.len() >= 2 {
                let (stat, df, pval) = gehan_wilcoxon_test(&records, &groups);
                output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                    title_with_split("Overall Comparisons (Wilcoxon / Gehan)", split),
                    "Test",
                    vec!["Wilcoxon (Gehan)".into()],
                    "Statistics",
                    vec!["Statistic".into(), "df".into(), "Sig.".into()],
                    vec![vec![cell_num(stat, 3), cell_int(df as i64), cell_p(pval)]],
                )?));
            }
        }

        Ok(output)
    }
}

fn gehan_wilcoxon_test(
    records: &[(f64, bool, f64, String)],
    groups: &[String],
) -> (f64, usize, f64) {
    // Generalized Wilcoxon (Gehan) using pairwise U-score u_i = sum_j sgn(t_i, t_j)
    let n = records.len();
    let g_cnt = groups.len();
    if n < 2 || g_cnt < 2 {
        return (0.0, 0, 1.0);
    }
    let mut u_scores = vec![0.0_f64; n];
    for i in 0..n {
        let (ti, ei, _, _) = records[i];
        let mut s = 0.0_f64;
        for (j, &(tj, ej, wj, _)) in records.iter().enumerate() {
            if i == j {
                continue;
            }
            if ti > tj && ej {
                s += wj;
            } else if tj > ti && ei {
                s -= wj;
            }
        }
        u_scores[i] = s;
    }

    let mut group_sums = vec![0.0_f64; g_cnt];
    let mut group_n = vec![0.0_f64; g_cnt];
    let mut total_w = 0.0_f64;
    let mut sum_u2 = 0.0_f64;
    for (i, rec) in records.iter().enumerate() {
        let w = rec.2;
        total_w += w;
        sum_u2 += w * u_scores[i] * u_scores[i];
        if let Some(gi) = groups.iter().position(|g| g == &rec.3) {
            group_sums[gi] += w * u_scores[i];
            group_n[gi] += w;
        }
    }
    if sum_u2 <= 1e-12 || total_w <= 1.0 {
        return (0.0, g_cnt - 1, 1.0);
    }
    // Mantel-Haenszel / permutation variance approximation for Gehan statistic
    let var_u = sum_u2 / (total_w - 1.0);
    let mut chi2 = 0.0_f64;
    for gi in 0..g_cnt {
        if group_n[gi] > 0.0 {
            chi2 += (group_sums[gi] * group_sums[gi]) / (group_n[gi] * var_u).max(1e-12);
        }
    }
    // Scale by (total_w - 1) / total_w
    let stat = chi2 * ((total_w - 1.0) / total_w);
    let df = g_cnt - 1;
    (stat.max(0.0), df, chi2_upper_p(stat.max(0.0), df as f64))
}

// ===========================================================================
// 2. KAPLAN-MEIER (`addons.kaplan_meier`)
// ===========================================================================

#[derive(Debug, Clone)]
struct KmStep {
    time: f64,
    n_at_risk: f64,
    n_events: f64,
    n_censored: f64,
    survival: f64,
    se: f64,
    cum_hazard: f64,
}

/// Kaplan-Meier Survival Analysis (`addons.kaplan_meier`).
pub struct KaplanMeierProcedure;

impl StatisticalProcedure for KaplanMeierProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.kaplan_meier".into(),
            name: "Kaplan-Meier Survival Analysis".into(),
            category: ProcedureCategory::Survival,
            description: "Product-limit survival estimator with Greenwood SE, Mean/Median Survival CI, and Log-Rank, Breslow, Tarone-Ware tests.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let time_var = params.require_string("time_var")?;
        let status_var = params.require_string("status_var")?;
        dataset.require_numeric(time_var)?;
        dataset.require_variable(status_var)?;
        if let Some(f) = params.get_string("factor_var").filter(|s| !s.is_empty()) {
            dataset.require_variable(f)?;
        }
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let time_var = params.require_string("time_var")?.to_string();
        let status_var = params.require_string("status_var")?.to_string();
        let factor_var = params
            .get_string("factor_var")
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let (ev_str, ev_num) = parse_event_spec(params);
        let zc = z_crit(ctx.confidence_level);

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;

        let time_col = dataset.extract_valid_f64(&time_var, inc_um, false)?;
        let status_col = extract_category_column(dataset, &status_var, inc_um)?;
        let factor_col = match &factor_var {
            Some(f) => Some(extract_category_column(dataset, f, inc_um)?),
            None => None,
        };

        let mut output =
            ProcedureOutput::new("addons.kaplan_meier", "Kaplan-Meier Survival Analysis");

        for split in &partitions {
            check_cancelled(ctx)?;
            let mut recs: Vec<(f64, bool, f64, usize)> = Vec::new();
            let mut g_map: IndexMap<CategorySortKey, String> = IndexMap::new();
            let mut raw_grps: Vec<(f64, bool, f64, Option<CategorySortKey>)> = Vec::new();

            for &r in &split.row_indices {
                let w = weights_full.get(r).copied().unwrap_or(0.0);
                if w <= 0.0 {
                    continue;
                }
                let Some(Some(t)) = time_col.get(r) else {
                    continue;
                };
                if !t.is_finite() {
                    continue;
                }
                let Some(st_pair) = status_col.get(r).and_then(|x| x.as_ref()) else {
                    continue;
                };
                let is_ev = is_event_match(Some(st_pair), &ev_str, ev_num);
                if let Some(fc) = &factor_col {
                    let Some((gk, gl)) = fc.get(r).and_then(|x| x.as_ref()) else {
                        continue;
                    };
                    g_map.entry(gk.clone()).or_insert_with(|| gl.clone());
                    raw_grps.push((*t, is_ev, w, Some(gk.clone())));
                } else {
                    raw_grps.push((*t, is_ev, w, None));
                }
            }

            if raw_grps.is_empty() {
                output
                    .warnings
                    .push(format!("{}: no valid survival cases.", split.label));
                continue;
            }

            let mut sorted_g: Vec<(CategorySortKey, String)> = g_map.into_iter().collect();
            sorted_g.sort_by(|a, b| a.0.cmp(&b.0));
            let group_labels: Vec<String> = if factor_col.is_some() {
                sorted_g.iter().map(|(_, l)| l.clone()).collect()
            } else {
                vec!["Overall".into()]
            };

            for (t, ev, w, gk) in raw_grps {
                let g_idx = match gk {
                    Some(k) => sorted_g.iter().position(|(sk, _)| sk == &k).unwrap_or(0),
                    None => 0,
                };
                recs.push((t, ev, w, g_idx));
            }

            let n_groups = group_labels.len();
            // Case Processing Summary
            let mut cps_labels = group_labels.clone();
            if n_groups > 1 {
                cps_labels.push("Overall".into());
            }
            let mut cps_rows = Vec::new();
            let mut tot_n = 0.0;
            let mut tot_ev = 0.0;
            for g in 0..n_groups {
                let gn: f64 = recs.iter().filter(|r| r.3 == g).map(|r| r.2).sum();
                let gev: f64 = recs.iter().filter(|r| r.3 == g && r.1).map(|r| r.2).sum();
                let gcen = gn - gev;
                tot_n += gn;
                tot_ev += gev;
                cps_rows.push(vec![
                    cell_num(gn, 0),
                    cell_num(gev, 0),
                    cell_num(gcen, 0),
                    cell_pct(if gn > 0.0 { 100.0 * gcen / gn } else { 0.0 }, 1),
                ]);
            }
            if n_groups > 1 {
                let tcen = tot_n - tot_ev;
                cps_rows.push(vec![
                    cell_num(tot_n, 0),
                    cell_num(tot_ev, 0),
                    cell_num(tcen, 0),
                    cell_pct(
                        if tot_n > 0.0 {
                            100.0 * tcen / tot_n
                        } else {
                            0.0
                        },
                        1,
                    ),
                ]);
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Case Processing Summary", split),
                factor_var.as_deref().unwrap_or("Group"),
                cps_labels,
                "Summary",
                vec![
                    "Total N".into(),
                    "N of Events".into(),
                    "Censored N".into(),
                    "Censored Percent".into(),
                ],
                cps_rows,
            )?));

            // Compute KM curve per group + Overall
            let mut mm_labels = Vec::new();
            let mut mm_rows = Vec::new();
            let mut curves_json = Vec::new();

            for (g, glbl) in group_labels.iter().enumerate() {
                let subset: Vec<(f64, bool, f64)> = recs
                    .iter()
                    .filter(|r| r.3 == g)
                    .map(|r| (r.0, r.1, r.2))
                    .collect();
                let steps = compute_km_curve(&subset);
                let (mean_s, se_mean, med_s, med_lo, med_hi) = km_mean_median(&steps, &subset, zc);
                mm_labels.push(glbl.clone());
                mm_rows.push(vec![
                    cell_num(mean_s, 4),
                    cell_num(se_mean, 4),
                    cell_num(mean_s - zc * se_mean, 4),
                    cell_num(mean_s + zc * se_mean, 4),
                    med_s.map_or(CellValue::Missing, |v| cell_num(v, 4)),
                    med_lo.map_or(CellValue::Missing, |v| cell_num(v, 4)),
                    med_hi.map_or(CellValue::Missing, |v| cell_num(v, 4)),
                ]);

                let pts: Vec<serde_json::Value> = steps
                    .iter()
                    .map(|s| {
                        json!({
                            "time": s.time,
                            "survival": s.survival,
                            "one_minus_survival": 1.0 - s.survival,
                            "cum_hazard": s.cum_hazard,
                            "se": s.se,
                            "censored": s.n_censored > 0.0,
                        })
                    })
                    .collect();
                curves_json.push(json!({"group": glbl, "points": pts}));
            }

            if n_groups > 1 {
                let all_sub: Vec<(f64, bool, f64)> = recs.iter().map(|r| (r.0, r.1, r.2)).collect();
                let steps = compute_km_curve(&all_sub);
                let (mean_s, se_mean, med_s, med_lo, med_hi) = km_mean_median(&steps, &all_sub, zc);
                mm_labels.push("Overall".into());
                mm_rows.push(vec![
                    cell_num(mean_s, 4),
                    cell_num(se_mean, 4),
                    cell_num(mean_s - zc * se_mean, 4),
                    cell_num(mean_s + zc * se_mean, 4),
                    med_s.map_or(CellValue::Missing, |v| cell_num(v, 4)),
                    med_lo.map_or(CellValue::Missing, |v| cell_num(v, 4)),
                    med_hi.map_or(CellValue::Missing, |v| cell_num(v, 4)),
                ]);
            }

            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Means and Medians for Survival Time", split),
                factor_var.as_deref().unwrap_or("Group"),
                mm_labels,
                "Estimate",
                vec![
                    "Mean".into(),
                    "Mean SE".into(),
                    "Mean 95% CI Lower".into(),
                    "Mean 95% CI Upper".into(),
                    "Median".into(),
                    "Median 95% CI Lower".into(),
                    "Median 95% CI Upper".into(),
                ],
                mm_rows,
            )?));

            // Overall Comparisons: Log Rank (Mantel-Cox), Breslow, Tarone-Ware
            if n_groups >= 2 {
                let (lr_c2, lr_df, lr_p) =
                    weighted_logrank_test(&recs, n_groups, LogRankWeight::LogRank);
                let (br_c2, br_df, br_p) =
                    weighted_logrank_test(&recs, n_groups, LogRankWeight::Breslow);
                let (tw_c2, tw_df, tw_p) =
                    weighted_logrank_test(&recs, n_groups, LogRankWeight::TaroneWare);

                output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                    title_with_split("Overall Comparisons", split),
                    "Test",
                    vec![
                        "Log Rank (Mantel-Cox)".into(),
                        "Breslow (Generalized Wilcoxon)".into(),
                        "Tarone-Ware".into(),
                    ],
                    "Statistics",
                    vec!["Chi-Square".into(), "df".into(), "Sig.".into()],
                    vec![
                        vec![cell_num(lr_c2, 4), cell_int(lr_df as i64), cell_p(lr_p)],
                        vec![cell_num(br_c2, 4), cell_int(br_df as i64), cell_p(br_p)],
                        vec![cell_num(tw_c2, 4), cell_int(tw_df as i64), cell_p(tw_p)],
                    ],
                )?));

                // Pairwise comparisons if >= 3 groups
                if n_groups >= 3 {
                    let mut pw_labels = Vec::new();
                    let mut pw_rows = Vec::new();
                    for a in 0..n_groups {
                        for b in (a + 1)..n_groups {
                            let sub: Vec<(f64, bool, f64, usize)> = recs
                                .iter()
                                .filter(|r| r.3 == a || r.3 == b)
                                .map(|r| (r.0, r.1, r.2, usize::from(r.3 == b)))
                                .collect();
                            let (c2, _, pv) =
                                weighted_logrank_test(&sub, 2, LogRankWeight::LogRank);
                            pw_labels.push(format!("{} vs {}", group_labels[a], group_labels[b]));
                            pw_rows.push(vec![cell_num(c2, 4), cell_p(pv)]);
                        }
                    }
                    output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                        title_with_split("Pairwise Comparisons (Log Rank)", split),
                        "Pair",
                        pw_labels,
                        "Statistics",
                        vec!["Chi-Square".into(), "Sig.".into()],
                        pw_rows,
                    )?));
                }
            }

            output.push_item(OutputItem::Chart(make_chart(
                ChartType::KaplanMeier,
                title_with_split("Survival Functions (Kaplan-Meier)", split),
                factor_var.as_ref().map(|f| format!("By {f}")),
                json!({
                    "x_label": time_var,
                    "y_label": "Cum Survival",
                    "curves": curves_json,
                }),
            )));
        }

        Ok(output)
    }
}

fn compute_km_curve(samples: &[(f64, bool, f64)]) -> Vec<KmStep> {
    if samples.is_empty() {
        return Vec::new();
    }
    let mut sorted = samples.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut at_risk: f64 = sorted.iter().map(|s| s.2).sum();
    let mut surv = 1.0_f64;
    let mut greenwood = 0.0_f64;
    let mut cum_haz = 0.0_f64;
    let mut steps = vec![KmStep {
        time: 0.0,
        n_at_risk: at_risk,
        n_events: 0.0,
        n_censored: 0.0,
        survival: 1.0,
        se: 0.0,
        cum_hazard: 0.0,
    }];

    let mut i = 0usize;
    while i < sorted.len() {
        let t = sorted[i].0;
        let mut d = 0.0_f64;
        let mut c = 0.0_f64;
        while i < sorted.len() && (sorted[i].0 - t).abs() <= 1e-12 {
            if sorted[i].1 {
                d += sorted[i].2;
            } else {
                c += sorted[i].2;
            }
            i += 1;
        }
        if d > 0.0 && at_risk > 0.0 {
            surv *= (1.0 - d / at_risk).clamp(0.0, 1.0);
            cum_haz += d / at_risk;
            if at_risk > d {
                greenwood += d / (at_risk * (at_risk - d));
            }
        }
        let se = surv * greenwood.max(0.0).sqrt();
        steps.push(KmStep {
            time: t,
            n_at_risk: at_risk,
            n_events: d,
            n_censored: c,
            survival: surv,
            se,
            cum_hazard: cum_haz,
        });
        at_risk = (at_risk - d - c).max(0.0);
    }
    steps
}

fn km_mean_median(
    steps: &[KmStep],
    samples: &[(f64, bool, f64)],
    zc: f64,
) -> (f64, f64, Option<f64>, Option<f64>, Option<f64>) {
    if steps.len() < 2 {
        return (0.0, 0.0, None, None, None);
    }
    let max_t = samples.iter().map(|s| s.0).fold(0.0_f64, f64::max);
    // Restricted mean = integral_0^{max_t} S(t) dt
    let mut mean = 0.0_f64;
    for w in steps.windows(2) {
        mean += w[0].survival * (w[1].time - w[0].time).max(0.0);
    }
    // Greenwood variance of restricted mean: sum_{event j} A_j^2 * d_j / (n_j (n_j - d_j))
    let mut var_mean = 0.0_f64;
    let m = steps.len();
    for j in 1..m {
        let d = steps[j].n_events;
        let nr = steps[j].n_at_risk;
        if d > 0.0 && nr > d {
            // Area A_j = integral_{t_j}^{max_t} S(u) du
            let mut area = 0.0_f64;
            for k in j..(m - 1) {
                area += steps[k].survival * (steps[k + 1].time - steps[k].time).max(0.0);
            }
            if max_t > steps[m - 1].time {
                area += steps[m - 1].survival * (max_t - steps[m - 1].time);
            }
            var_mean += area * area * d / (nr * (nr - d));
        }
    }
    // Median: first event time where S(t) <= 0.5
    let median = steps
        .iter()
        .skip(1)
        .find(|s| s.survival <= 0.5 + 1e-12)
        .map(|s| s.time);
    // 95% CI for median via Brookmeyer-Crowley (S(t) +/- z * SE crossing 0.5)
    let med_lo = steps
        .iter()
        .skip(1)
        .find(|s| s.survival - zc * s.se <= 0.5)
        .map(|s| s.time);
    let med_hi = steps
        .iter()
        .skip(1)
        .find(|s| s.survival + zc * s.se <= 0.5)
        .map(|s| s.time);
    (mean, var_mean.max(0.0).sqrt(), median, med_lo, med_hi)
}

#[derive(Debug, Clone, Copy)]
enum LogRankWeight {
    LogRank,
    Breslow,
    TaroneWare,
}

fn weighted_logrank_test(
    recs: &[(f64, bool, f64, usize)],
    n_groups: usize,
    weight_kind: LogRankWeight,
) -> (f64, usize, f64) {
    if n_groups < 2 || recs.is_empty() {
        return (0.0, 0, 1.0);
    }
    let mut times: Vec<f64> = recs.iter().filter(|r| r.1).map(|r| r.0).collect();
    times.sort_by(f64::total_cmp);
    times.dedup_by(|a, b| (*a - *b).abs() <= 1e-12);
    if times.is_empty() {
        return (0.0, n_groups - 1, 1.0);
    }

    let k = n_groups - 1;
    let mut u_vec = DVector::<f64>::zeros(k);
    let mut v_mat = DMatrix::<f64>::zeros(k, k);

    for &t in &times {
        let mut n_g = vec![0.0_f64; n_groups];
        let mut d_g = vec![0.0_f64; n_groups];
        for &(ti, ev, w, g) in recs {
            if ti >= t - 1e-12 {
                n_g[g] += w;
            }
            if ev && (ti - t).abs() <= 1e-12 {
                d_g[g] += w;
            }
        }
        let n_tot: f64 = n_g.iter().sum();
        let d_tot: f64 = d_g.iter().sum();
        if n_tot <= 1.0 || d_tot <= 0.0 {
            continue;
        }
        let wt = match weight_kind {
            LogRankWeight::LogRank => 1.0,
            LogRankWeight::Breslow => n_tot,
            LogRankWeight::TaroneWare => n_tot.sqrt(),
        };
        let hyper_factor = if n_tot > 1.0 {
            (d_tot * (n_tot - d_tot)) / (n_tot * n_tot * (n_tot - 1.0))
        } else {
            0.0
        };
        for a in 0..k {
            let e_a = n_g[a] * d_tot / n_tot;
            u_vec[a] += wt * (d_g[a] - e_a);
            for b in 0..k {
                let delta = if a == b { 1.0 } else { 0.0 };
                let cov_ab = n_g[a] * (n_tot * delta - n_g[b]) * hyper_factor;
                v_mat[(a, b)] += wt * wt * cov_ab;
            }
        }
    }

    let Some(v_inv) = safe_inv(&v_mat) else {
        return (0.0, k, 1.0);
    };
    let chi2 = ((u_vec.transpose() * v_inv * &u_vec)[(0, 0)]).max(0.0);
    (chi2, k, chi2_upper_p(chi2, k as f64))
}

// ===========================================================================
// 3. COX PROPORTIONAL HAZARDS REGRESSION (`addons.cox_regression`)
// ===========================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CoxTies {
    Breslow,
    Efron,
}

/// Cox Proportional Hazards Regression (`addons.cox_regression`).
pub struct CoxRegressionProcedure;

impl StatisticalProcedure for CoxRegressionProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.cox_regression".into(),
            name: "Cox Regression".into(),
            category: ProcedureCategory::Survival,
            description: "Cox Proportional Hazards regression (Breslow/Efron ties, strata, time-dependent T_ covariates, Schoenfeld PH test).".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let time_var = params.require_string("time_var")?;
        let status_var = params.require_string("status_var")?;
        let covs = params.require_string_list("covariates", true)?;
        dataset.require_numeric(time_var)?;
        dataset.require_variable(status_var)?;
        require_numeric_vars(dataset, covs)?;
        if let Some(s) = params.get_string("strata_var").filter(|x| !x.is_empty()) {
            dataset.require_variable(s)?;
        }
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let time_var = params.require_string("time_var")?.to_string();
        let status_var = params.require_string("status_var")?.to_string();
        let mut cov_names = params.require_string_list("covariates", true)?.to_vec();
        let strata_var = params
            .get_string("strata_var")
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let time_dep_expr = params
            .get_string("time_dep_expr")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let ties = match params
            .get_string("ties")
            .map(|s| s.to_ascii_lowercase())
            .as_deref()
        {
            Some("efron") => CoxTies::Efron,
            _ => CoxTies::Breslow,
        };
        let (ev_str, ev_num) = parse_event_spec(params);
        let save_surv = params.get_bool("save_survival").unwrap_or(false);
        let save_haz = params.get_bool("save_hazard").unwrap_or(false);
        let save_xb = params.get_bool("save_xb").unwrap_or(false);
        let max_iter = params.get_i64("max_iter").unwrap_or(50).clamp(5, 200) as usize;
        let zc = z_crit(ctx.confidence_level);

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;

        let time_col = dataset.extract_valid_f64(&time_var, inc_um, false)?;
        let status_col = extract_category_column(dataset, &status_var, inc_um)?;
        let strata_col = match &strata_var {
            Some(s) => Some(extract_category_column(dataset, s, inc_um)?),
            None => None,
        };
        let mut x_cols = Vec::with_capacity(cov_names.len());
        for c in &cov_names {
            x_cols.push(dataset.extract_valid_f64(c, inc_um, false)?);
        }

        // Optional time-dependent covariate evaluated via `stat_transform::expr` with `T_` = time_var
        let td_vals: Option<Vec<Option<f64>>> = if let Some(ref expr_str) = time_dep_expr {
            let parsed = parse_expression(expr_str).map_err(|e| StatError::InvalidParameter {
                name: "time_dep_expr".into(),
                reason: e.to_string(),
            })?;
            // Build temporary dataset containing T_ + covariates
            let n_all = dataset.row_count();
            let mut cols = vec![Column::from(Series::new(PlSmallStr::from("T_"), &time_col))];
            let mut vars = IndexMap::new();
            vars.insert("T_".to_string(), VariableMetadata::new_numeric("T_")?);
            for (cname, cvals) in cov_names.iter().zip(&x_cols) {
                cols.push(Column::from(Series::new(
                    PlSmallStr::from(cname.as_str()),
                    cvals,
                )));
                vars.insert(cname.clone(), VariableMetadata::new_numeric(cname)?);
            }
            let df = DataFrame::new(n_all, cols)?;
            let tmp_ds = Dataset::from_parts(DatasetParts {
                name: "_cox_td".into(),
                file_path: None,
                df,
                variables: vars,
                multiple_response_sets: IndexMap::new(),
                weight_variable: None,
                filter_variable: None,
                split_file: SplitFileConfig::Off,
                custom_attributes: IndexMap::new(),
            })?;
            let evals = evaluate_expression(&tmp_ds, &parsed, ctx.random_seed).map_err(|e| {
                StatError::ComputationError(format!("Time-dependent expr error: {e}"))
            })?;
            cov_names.push(format!("T_COV ({expr_str})"));
            Some(
                evals
                    .into_iter()
                    .map(|ev| match ev {
                        EvalValue::Number(v) if v.is_finite() => Some(v),
                        _ => None,
                    })
                    .collect(),
            )
        } else {
            None
        };

        let p = cov_names.len();
        let mut output = ProcedureOutput::new("addons.cox_regression", "Cox Regression");
        let mut save_rows_all = Vec::new();
        let mut save_sur_all = Vec::new();
        let mut save_haz_all = Vec::new();
        let mut save_xb_all = Vec::new();

        for split in &partitions {
            check_cancelled(ctx)?;
            let mut kept_rows = Vec::new();
            let mut times = Vec::new();
            let mut events = Vec::new();
            let mut ws = Vec::new();
            let mut strata_ids = Vec::new();
            let mut x_mat_rows: Vec<Vec<f64>> = Vec::new();
            let mut s_map: IndexMap<CategorySortKey, usize> = IndexMap::new();

            for &r in &split.row_indices {
                let w = weights_full.get(r).copied().unwrap_or(0.0);
                if w <= 0.0 {
                    continue;
                }
                let Some(Some(t)) = time_col.get(r) else {
                    continue;
                };
                if !t.is_finite() {
                    continue;
                }
                let Some(st_pair) = status_col.get(r).and_then(|x| x.as_ref()) else {
                    continue;
                };
                let is_ev = is_event_match(Some(st_pair), &ev_str, ev_num);
                let s_id = if let Some(sc) = &strata_col {
                    let Some((sk, _)) = sc.get(r).and_then(|x| x.as_ref()) else {
                        continue;
                    };
                    let next_id = s_map.len();
                    *s_map.entry(sk.clone()).or_insert(next_id)
                } else {
                    0
                };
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
                if let Some(ref td) = td_vals {
                    match td.get(r).and_then(|v| *v) {
                        Some(v) if v.is_finite() => rx.push(v),
                        _ => ok = false,
                    }
                }
                if ok {
                    kept_rows.push(r);
                    times.push(*t);
                    events.push(is_ev);
                    ws.push(w);
                    strata_ids.push(s_id);
                    x_mat_rows.push(rx);
                }
            }

            let n = kept_rows.len();
            let n_events: usize = events.iter().filter(|&&e| e).count();
            if n < p + 2 || n_events == 0 {
                output.warnings.push(format!(
                    "{}: insufficient cases ({n}) or events ({n_events}) for Cox regression.",
                    split.label
                ));
                continue;
            }

            // Case Processing Summary
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Case Processing Summary", split),
                "Cases",
                vec!["Events".into(), "Censored".into(), "Total Valid".into()],
                "Summary",
                vec!["N".into(), "Percent".into()],
                vec![
                    vec![
                        cell_int(n_events as i64),
                        cell_pct(100.0 * (n_events as f64) / (n as f64), 1),
                    ],
                    vec![
                        cell_int((n - n_events) as i64),
                        cell_pct(100.0 * ((n - n_events) as f64) / (n as f64), 1),
                    ],
                    vec![cell_int(n as i64), cell_pct(100.0, 1)],
                ],
            )?));

            // Standardize X internally for numerical stability during Newton-Raphson
            let mut x_mean = vec![0.0_f64; p];
            let mut x_sd = vec![1.0_f64; p];
            for j in 0..p {
                let m = (0..n).map(|i| x_mat_rows[i][j]).sum::<f64>() / (n as f64);
                let v = (0..n).map(|i| (x_mat_rows[i][j] - m).powi(2)).sum::<f64>()
                    / ((n - 1).max(1) as f64);
                x_mean[j] = m;
                x_sd[j] = v.sqrt().max(1e-12);
            }
            let x_std: Vec<Vec<f64>> = (0..n)
                .map(|i| {
                    (0..p)
                        .map(|j| (x_mat_rows[i][j] - x_mean[j]) / x_sd[j])
                        .collect()
                })
                .collect();

            let beta0 = DVector::<f64>::zeros(p);
            let (ll0, _, _) =
                cox_partial_ll(&x_std, &times, &events, &ws, &strata_ids, &beta0, ties);

            let mut beta_s = DVector::<f64>::zeros(p);

            for _ in 0..max_iter {
                check_cancelled(ctx)?;
                let (cur_ll, grad, info_s) =
                    cox_partial_ll(&x_std, &times, &events, &ws, &strata_ids, &beta_s, ties);
                let Some(inv_info) = safe_inv(&info_s) else {
                    break;
                };
                let step = inv_info * grad;
                if step.norm() < 1e-8 {
                    break;
                }
                // Backtracking line search (step-halving)
                let mut alpha = 1.0_f64;
                let mut accepted = false;
                for _ in 0..20 {
                    let cand = &beta_s + &step * alpha;
                    let (cand_ll, _, _) =
                        cox_partial_ll(&x_std, &times, &events, &ws, &strata_ids, &cand, ties);
                    if cand_ll.is_finite() && cand_ll >= cur_ll - 1e-12 {
                        beta_s = cand;
                        accepted = true;
                        break;
                    }
                    alpha *= 0.5;
                }
                if !accepted {
                    break;
                }
            }

            // Recompute final covariance and unstandardize beta & SE
            let (final_ll, _, final_info) =
                cox_partial_ll(&x_std, &times, &events, &ws, &strata_ids, &beta_s, ties);
            let cov_s = safe_inv(&final_info).unwrap_or_else(|| DMatrix::identity(p, p));
            let mut beta = vec![0.0_f64; p];
            let mut se = vec![0.0_f64; p];
            for j in 0..p {
                beta[j] = beta_s[j] / x_sd[j];
                se[j] = (cov_s[(j, j)].max(0.0)).sqrt() / x_sd[j];
            }

            // Omnibus Tests of Model Coefficients
            let neg2ll_0 = -2.0 * ll0;
            let neg2ll = -2.0 * final_ll;
            let lr_chi2 = (neg2ll_0 - neg2ll).max(0.0);
            let lr_p = chi2_upper_p(lr_chi2, p as f64);
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Omnibus Tests of Model Coefficients", split),
                "Model",
                vec!["Block 1 (Enter)".into()],
                "Statistics",
                vec![
                    "-2 Log Likelihood".into(),
                    "Chi-square".into(),
                    "df".into(),
                    "Sig.".into(),
                ],
                vec![vec![
                    cell_num(neg2ll, 3),
                    cell_num(lr_chi2, 3),
                    cell_int(p as i64),
                    cell_p(lr_p),
                ]],
            )?));

            // Variables in the Equation
            let mut eq_rows = Vec::with_capacity(p);
            for j in 0..p {
                let wald = if se[j] > 1e-15 {
                    (beta[j] / se[j]).powi(2)
                } else {
                    f64::NAN
                };
                let pval = chi2_upper_p(wald, 1.0);
                let hr = beta[j].clamp(-50.0, 50.0).exp();
                let hr_lo = (beta[j] - zc * se[j]).clamp(-50.0, 50.0).exp();
                let hr_hi = (beta[j] + zc * se[j]).clamp(-50.0, 50.0).exp();
                eq_rows.push(vec![
                    cell_num(beta[j], 4),
                    cell_num(se[j], 4),
                    cell_num(wald, 4),
                    cell_int(1),
                    cell_p(pval),
                    cell_num(hr, 4),
                    cell_num(hr_lo, 4),
                    cell_num(hr_hi, 4),
                ]);
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Variables in the Equation", split),
                "Covariate",
                cov_names.clone(),
                "Statistics",
                vec![
                    "B".into(),
                    "SE".into(),
                    "Wald".into(),
                    "df".into(),
                    "Sig.".into(),
                    "Exp(B)".into(),
                    "95% CI Lower".into(),
                    "95% CI Upper".into(),
                ],
                eq_rows,
            )?));

            // Proportional Hazards Check (Schoenfeld residuals correlation vs time)
            let (ph_corrs, ph_ps) = schoenfeld_ph_test(&x_mat_rows, &times, &events, &ws, &beta);
            let mut ph_rows = Vec::with_capacity(p);
            for j in 0..p {
                ph_rows.push(vec![cell_num(ph_corrs[j], 4), cell_p(ph_ps[j])]);
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Proportional Hazards Check (Schoenfeld Residuals)", split),
                "Covariate",
                cov_names.clone(),
                "Statistics",
                vec!["Corr(Residual, Time)".into(), "Sig.".into()],
                ph_rows,
            )?));

            // Breslow baseline cumulative hazard H0(t) & baseline survival S0(t)
            let xb_vals: Vec<f64> = (0..n)
                .map(|i| {
                    (0..p)
                        .map(|j| (x_mat_rows[i][j] - x_mean[j]) * beta[j])
                        .sum::<f64>()
                })
                .collect();
            let base_curve = breslow_baseline_hazard(&times, &events, &ws, &xb_vals);

            let base_pts: Vec<serde_json::Value> = base_curve
                .iter()
                .map(|&(t, h0, s0)| json!({"time": t, "cum_hazard": h0, "survival": s0}))
                .collect();
            output.push_item(OutputItem::Chart(make_chart(
                ChartType::KaplanMeier,
                title_with_split("Baseline Survival & Hazard (at Mean of Covariates)", split),
                Some(format!("Ties: {ties:?}")),
                json!({"x_label": time_var, "points": base_pts}),
            )));

            if save_surv || save_haz || save_xb {
                for i in 0..n {
                    let h0_i = lookup_h0(&base_curve, times[i]);
                    let haz_i = h0_i * xb_vals[i].clamp(-50.0, 50.0).exp();
                    let sur_i = (-haz_i).exp();
                    save_rows_all.push(kept_rows[i]);
                    save_sur_all.push(sur_i);
                    save_haz_all.push(haz_i);
                    save_xb_all.push(xb_vals[i]);
                }
            }
        }

        let mut saved = Vec::new();
        if save_surv && !save_rows_all.is_empty() {
            saved.push(save_numeric_column(
                dataset,
                "SUR",
                "Cox Survival Function",
                &save_rows_all,
                &save_sur_all,
                5,
                MeasureLevel::Scale,
            )?);
        }
        if save_haz && !save_rows_all.is_empty() {
            saved.push(save_numeric_column(
                dataset,
                "HAZ",
                "Cox Cumulative Hazard",
                &save_rows_all,
                &save_haz_all,
                5,
                MeasureLevel::Scale,
            )?);
        }
        if save_xb && !save_rows_all.is_empty() {
            saved.push(save_numeric_column(
                dataset,
                "XBE",
                "Cox Linear Predictor (X*Beta)",
                &save_rows_all,
                &save_xb_all,
                5,
                MeasureLevel::Scale,
            )?);
        }
        if !saved.is_empty() {
            output.push_item(OutputItem::Notes(vec![(
                "Saved Variables".into(),
                saved.join(", "),
            )]));
        }

        Ok(output)
    }
}

fn cox_partial_ll(
    x: &[Vec<f64>],
    times: &[f64],
    events: &[bool],
    ws: &[f64],
    strata: &[usize],
    beta: &DVector<f64>,
    ties: CoxTies,
) -> (f64, DVector<f64>, DMatrix<f64>) {
    let n = x.len();
    let p = beta.len();
    let mut ll = 0.0_f64;
    let mut grad = DVector::<f64>::zeros(p);
    let mut info = DMatrix::<f64>::zeros(p, p);

    let max_s = strata.iter().copied().max().unwrap_or(0);
    for s_id in 0..=max_s {
        let mut idx: Vec<usize> = (0..n).filter(|&i| strata[i] == s_id).collect();
        if idx.is_empty() {
            continue;
        }
        // Sort descending by time so risk set accumulates in O(n)
        idx.sort_by(|&a, &b| times[b].total_cmp(&times[a]));

        let mut s0 = 0.0_f64;
        let mut s1 = vec![0.0_f64; p];
        let mut s2 = vec![vec![0.0_f64; p]; p];

        let mut pos = 0usize;
        while pos < idx.len() {
            let t_cur = times[idx[pos]];
            let mut d_cnt = 0usize;
            let mut d_w_sum = 0.0_f64;
            let mut d_x_sum = vec![0.0_f64; p];
            let mut d_s0 = 0.0_f64;
            let mut d_s1 = vec![0.0_f64; p];
            let mut d_s2 = vec![vec![0.0_f64; p]; p];

            while pos < idx.len() && (times[idx[pos]] - t_cur).abs() <= 1e-12 {
                let i = idx[pos];
                let eta: f64 = (0..p).map(|j| x[i][j] * beta[j]).sum();
                let er = ws[i] * eta.clamp(-50.0, 50.0).exp();
                s0 += er;
                for j in 0..p {
                    s1[j] += er * x[i][j];
                    for k in j..p {
                        s2[j][k] += er * x[i][j] * x[i][k];
                    }
                }
                if events[i] {
                    d_cnt += 1;
                    d_w_sum += ws[i];
                    d_s0 += er;
                    for j in 0..p {
                        d_x_sum[j] += ws[i] * x[i][j];
                        d_s1[j] += er * x[i][j];
                        for k in j..p {
                            d_s2[j][k] += er * x[i][j] * x[i][k];
                        }
                    }
                    ll += ws[i] * eta;
                }
                pos += 1;
            }

            if d_cnt > 0 && s0 > 1e-15 {
                for j in 0..p {
                    grad[j] += d_x_sum[j];
                }
                match ties {
                    CoxTies::Breslow => {
                        ll -= d_w_sum * s0.ln();
                        for j in 0..p {
                            let mj = s1[j] / s0;
                            grad[j] -= d_w_sum * mj;
                            for k in j..p {
                                let mk = s1[k] / s0;
                                let v = d_w_sum * (s2[j][k] / s0 - mj * mk);
                                info[(j, k)] += v;
                                if j != k {
                                    info[(k, j)] += v;
                                }
                            }
                        }
                    }
                    CoxTies::Efron => {
                        let w_unit = d_w_sum / (d_cnt as f64);
                        for m in 0..d_cnt {
                            let frac = (m as f64) / (d_cnt as f64);
                            let e_s0 = (s0 - frac * d_s0).max(1e-15);
                            ll -= w_unit * e_s0.ln();
                            for j in 0..p {
                                let e_s1j = s1[j] - frac * d_s1[j];
                                let mj = e_s1j / e_s0;
                                grad[j] -= w_unit * mj;
                                for k in j..p {
                                    let e_s1k = s1[k] - frac * d_s1[k];
                                    let mk = e_s1k / e_s0;
                                    let e_s2 = s2[j][k] - frac * d_s2[j][k];
                                    let v = w_unit * (e_s2 / e_s0 - mj * mk);
                                    info[(j, k)] += v;
                                    if j != k {
                                        info[(k, j)] += v;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    (ll, grad, info)
}

fn schoenfeld_ph_test(
    x: &[Vec<f64>],
    times: &[f64],
    events: &[bool],
    ws: &[f64],
    beta: &[f64],
) -> (Vec<f64>, Vec<f64>) {
    let n = x.len();
    let p = beta.len();
    let mut ev_times = Vec::new();
    let mut resids = vec![Vec::new(); p];

    for i in 0..n {
        if !events[i] {
            continue;
        }
        let t = times[i];
        let mut s0 = 0.0_f64;
        let mut s1 = vec![0.0_f64; p];
        for k in 0..n {
            if times[k] >= t - 1e-12 {
                let eta: f64 = (0..p).map(|j| x[k][j] * beta[j]).sum();
                let er = ws[k] * eta.clamp(-50.0, 50.0).exp();
                s0 += er;
                for j in 0..p {
                    s1[j] += er * x[k][j];
                }
            }
        }
        if s0 > 1e-15 {
            ev_times.push(t);
            for j in 0..p {
                resids[j].push(x[i][j] - s1[j] / s0);
            }
        }
    }

    let m = ev_times.len();
    let mut corrs = vec![f64::NAN; p];
    let mut pvals = vec![f64::NAN; p];
    if m < 3 {
        return (corrs, pvals);
    }
    let mt = ev_times.iter().sum::<f64>() / (m as f64);
    let vt: f64 = ev_times.iter().map(|&t| (t - mt).powi(2)).sum();
    for j in 0..p {
        let mr = resids[j].iter().sum::<f64>() / (m as f64);
        let vr: f64 = resids[j].iter().map(|&r| (r - mr).powi(2)).sum();
        let cov: f64 = ev_times
            .iter()
            .zip(&resids[j])
            .map(|(&t, &r)| (t - mt) * (r - mr))
            .sum();
        let denom = (vt * vr).sqrt();
        if denom > 1e-15 {
            let r = (cov / denom).clamp(-0.999_999, 0.999_999);
            let df = (m - 2) as f64;
            let t_stat = r * (df / (1.0 - r * r)).sqrt();
            corrs[j] = r;
            pvals[j] = t_two_tailed_p(t_stat, df);
        }
    }
    (corrs, pvals)
}

fn breslow_baseline_hazard(
    times: &[f64],
    events: &[bool],
    ws: &[f64],
    xb: &[f64],
) -> Vec<(f64, f64, f64)> {
    let mut ev_t: Vec<f64> = times
        .iter()
        .zip(events)
        .filter(|&(_, &e)| e)
        .map(|(&t, _)| t)
        .collect();
    ev_t.sort_by(f64::total_cmp);
    ev_t.dedup_by(|a, b| (*a - *b).abs() <= 1e-12);

    let mut out = vec![(0.0, 0.0, 1.0)];
    let mut cum_h = 0.0_f64;
    for &t in &ev_t {
        let mut d = 0.0;
        let mut denom = 0.0;
        for i in 0..times.len() {
            if times[i] >= t - 1e-12 {
                denom += ws[i] * xb[i].clamp(-50.0, 50.0).exp();
            }
            if events[i] && (times[i] - t).abs() <= 1e-12 {
                d += ws[i];
            }
        }
        if denom > 1e-15 {
            cum_h += d / denom;
        }
        out.push((t, cum_h, (-cum_h).exp()));
    }
    out
}

fn lookup_h0(curve: &[(f64, f64, f64)], t: f64) -> f64 {
    let mut h0 = 0.0;
    for &(ct, ch, _) in curve {
        if ct <= t + 1e-12 {
            h0 = ch;
        } else {
            break;
        }
    }
    h0
}
