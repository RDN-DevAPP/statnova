//! Compare Means and Proportions procedures (`stat-base`):
//!
//! - `base.means` (Means + ANOVA Table + Linearity + Eta / Eta-Squared)
//! - `base.one_sample_t` (One-Sample T Test + Cohen's d & Hedges' g)
//! - `base.independent_t` (Independent-Samples T Test: Levene + Student + Welch + Cohen's d, Hedges' g, Glass's Delta)
//! - `base.paired_t` (Paired-Samples T Test + Paired Correlations + Effect Sizes)
//! - `base.oneway_anova` (One-Way ANOVA: Descriptives, Levene, ANOVA, Eta2/Epsilon2/Omega2,
//!   Welch, Brown-Forsythe, Contrasts, and 14 Post-Hoc Multiple Comparisons + Means Plot)

use indexmap::IndexMap;
use serde_json::json;
use stat_core::prelude::{
    CellValue, ChartSpec, ChartType, Dataset, ExecutionContext, OutputItem, PivotTable,
    ProcedureCategory, ProcedureMetadata, ProcedureOutput, ProcedureParams, StatError, StatResult,
    StatisticalProcedure, TableStylePreset,
};
use statrs::function::gamma::ln_gamma;
use uuid::Uuid;

use crate::common::{
    cell_int, cell_num, cell_opt_num, cell_opt_p, check_cancelled, extract_category_column,
    extract_paired_values, extract_weighted_values, extract_weights, f_inv_cdf, f_upper_p,
    include_user_missing, partition_dataset, require_any_vars, require_numeric_vars,
    sorted_weighted_values, spss_haverage_quantile, studentized_range_crit, studentized_range_p,
    t_inv_cdf, t_one_tailed_p, t_two_tailed_p, title_with_split, var_display_name,
    weighted_moments, CategorySortKey,
};
use crate::descriptives::compute_levene_suite;

/// Exact Hedges' $g$ bias-correction factor $J(\nu) = \frac{\Gamma(\nu/2)}{\sqrt{\nu/2}\,\Gamma((\nu-1)/2)}$.
fn hedges_j(df: f64) -> f64 {
    if !df.is_finite() || df <= 1.0 {
        return f64::NAN;
    }
    if df > 200.0 {
        return 1.0 - 3.0 / (4.0 * df - 1.0);
    }
    (ln_gamma(0.5 * df) - 0.5 * (0.5 * df).ln() - ln_gamma(0.5 * (df - 1.0))).exp()
}

/// Ordered group buckets holding `(sort_key, display_label, weighted_samples)`.
type GroupedWeightedSamples = Vec<(CategorySortKey, String, Vec<(f64, f64)>)>;

/// All 14 canonical One-Way ANOVA post-hoc method keys supported by `base.oneway_anova`.
pub const POST_HOC_METHODS: [&str; 14] = [
    "tukey",
    "bonferroni",
    "sidak",
    "scheffe",
    "lsd",
    "gabriel",
    "hochberg",
    "snk",
    "duncan",
    "dunnett",
    "games_howell",
    "tamhane",
    "dunnett_t3",
    "dunnett_c",
];

// ===========================================================================
// 1. base.means
// ===========================================================================

/// SPSS `MEANS` procedure with subgroup summary, ANOVA table, and Eta/R measures.
pub struct MeansProcedure;

impl StatisticalProcedure for MeansProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "base.means".into(),
            name: "Means".into(),
            category: ProcedureCategory::CompareMeans,
            description: "Subgroup means and summary statistics with optional ANOVA table, linearity test, and Eta squared.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let deps = params.require_string_list("dependent_vars", true)?;
        let inds = params.require_string_list("independent_vars", true)?;
        require_numeric_vars(dataset, deps)?;
        require_any_vars(dataset, inds)
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let deps = params.require_string_list("dependent_vars", true)?.to_vec();
        let inds = params
            .require_string_list("independent_vars", true)?
            .to_vec();
        let show_anova = params.get_bool("anova_table").unwrap_or(true);
        let show_eta = params.get_bool("eta").unwrap_or(true);
        let inc_um = include_user_missing(ctx);

        let partitions = partition_dataset(dataset)?;
        let weights = extract_weights(dataset)?;

        let mut output = ProcedureOutput::new("base.means", "Means");
        output.push_item(OutputItem::Title("Means".into()));

        for split in &partitions {
            check_cancelled(ctx)?;
            for ind in &inds {
                let grp_col = extract_category_column(dataset, ind, inc_um)?;
                for dep in &deps {
                    check_cancelled(ctx)?;
                    let dep_col = dataset.extract_valid_f64(dep, inc_um, false)?;

                    let mut groups: IndexMap<CategorySortKey, (String, Vec<(f64, f64)>)> =
                        IndexMap::new();
                    let mut all_samples: Vec<(f64, f64)> = Vec::new();
                    for &r in &split.row_indices {
                        let w = weights.get(r).copied().unwrap_or(0.0);
                        if w <= 0.0 {
                            continue;
                        }
                        if let (Some((gk, gl)), Some(Some(y))) =
                            (grp_col.get(r).and_then(|x| x.as_ref()), dep_col.get(r))
                        {
                            if y.is_finite() {
                                groups
                                    .entry(gk.clone())
                                    .or_insert_with(|| (gl.clone(), Vec::new()))
                                    .1
                                    .push((*y, w));
                                all_samples.push((*y, w));
                            }
                        }
                    }

                    let mut sorted_groups: GroupedWeightedSamples =
                        groups.into_iter().map(|(k, (l, v))| (k, l, v)).collect();
                    sorted_groups.sort_by(|a, b| a.0.cmp(&b.0));

                    if sorted_groups.is_empty() {
                        output.push_item(OutputItem::Warning(format!(
                            "Means {dep} by {ind}: no valid cases."
                        )));
                        continue;
                    }

                    let mut row_labels = Vec::new();
                    let mut matrix = Vec::new();
                    for (_, lbl, samps) in &sorted_groups {
                        let m = weighted_moments(samps);
                        let sorted = sorted_weighted_values(samps);
                        let med = spss_haverage_quantile(&sorted, 0.5);
                        row_labels.push(lbl.clone());
                        matrix.push(vec![
                            cell_opt_num(m.mean, 4),
                            cell_num(m.weight_sum, 0),
                            cell_opt_num(m.std_dev, 4),
                            cell_opt_num(med, 4),
                            cell_num(m.sum, 3),
                            cell_opt_num(m.min, 3),
                            cell_opt_num(m.max, 3),
                        ]);
                    }
                    let tot_m = weighted_moments(&all_samples);
                    let tot_sorted = sorted_weighted_values(&all_samples);
                    row_labels.push("Total".into());
                    matrix.push(vec![
                        cell_opt_num(tot_m.mean, 4),
                        cell_num(tot_m.weight_sum, 0),
                        cell_opt_num(tot_m.std_dev, 4),
                        cell_opt_num(spss_haverage_quantile(&tot_sorted, 0.5), 4),
                        cell_num(tot_m.sum, 3),
                        cell_opt_num(tot_m.min, 3),
                        cell_opt_num(tot_m.max, 3),
                    ]);

                    let mut rep_tbl = PivotTable::new_simple_2d(
                        title_with_split(&format!("Report — {dep} by {ind}"), split),
                        ind,
                        row_labels,
                        "Statistics",
                        vec![
                            "Mean".into(),
                            "N".into(),
                            "Std. Deviation".into(),
                            "Median".into(),
                            "Sum".into(),
                            "Minimum".into(),
                            "Maximum".into(),
                        ],
                        matrix,
                    )?;
                    rep_tbl.style = TableStylePreset::ApaStyle;
                    output.push_item(OutputItem::PivotTable(rep_tbl));

                    // ANOVA & Linearity + Measures of Association
                    let k = sorted_groups.len();
                    let n_tot = tot_m.weight_sum;
                    let grand_mean = tot_m.mean.unwrap_or(0.0);
                    let mut ss_between = 0.0_f64;
                    let mut ss_within = 0.0_f64;
                    for (_, _, samps) in &sorted_groups {
                        let gm = weighted_moments(samps);
                        if let Some(mu) = gm.mean {
                            ss_between += gm.weight_sum * (mu - grand_mean).powi(2);
                        }
                        ss_within += gm.m2;
                    }
                    let ss_total = ss_between + ss_within;

                    // Linearity when independent variable has numeric codes
                    let numeric_codes: Option<Vec<f64>> = sorted_groups
                        .iter()
                        .map(|(sk, _, _)| match sk {
                            CategorySortKey::Num(v) => Some(v.0),
                            CategorySortKey::Str(_) => None,
                        })
                        .collect();

                    let r_linear = numeric_codes.as_ref().and_then(|codes| {
                        let x_mean: f64 = sorted_groups
                            .iter()
                            .zip(codes)
                            .map(|((_, _, s), &x)| x * s.iter().map(|(_, w)| *w).sum::<f64>())
                            .sum::<f64>()
                            / n_tot.max(1.0);
                        let mut sxx = 0.0;
                        let mut sxy = 0.0;
                        for ((_, _, samps), &x) in sorted_groups.iter().zip(codes) {
                            for &(y, w) in samps {
                                sxx += w * (x - x_mean).powi(2);
                                sxy += w * (x - x_mean) * (y - grand_mean);
                            }
                        }
                        if sxx > 1e-15 && ss_total > 1e-15 {
                            Some(sxy / (sxx * ss_total).sqrt())
                        } else {
                            None
                        }
                    });

                    if show_anova && k >= 2 && n_tot > k as f64 {
                        let df_b = (k - 1) as f64;
                        let df_w = n_tot - k as f64;
                        let ms_b = ss_between / df_b;
                        let ms_w = ss_within / df_w;
                        let f_b = if ms_w > 1e-18 {
                            Some(ms_b / ms_w)
                        } else {
                            None
                        };
                        let p_b = f_b.map(|f| f_upper_p(f, df_b, df_w));

                        let mut a_rows = vec!["Between Groups (Combined)".to_string()];
                        let mut a_mat = vec![vec![
                            cell_num(ss_between, 3),
                            cell_num(df_b, 0),
                            cell_num(ms_b, 3),
                            cell_opt_num(f_b, 3),
                            cell_opt_p(p_b),
                        ]];

                        if let Some(r_val) = r_linear {
                            let ss_lin = r_val * r_val * ss_total;
                            let ss_dev = (ss_between - ss_lin).max(0.0);
                            let f_lin = if ms_w > 1e-18 {
                                Some(ss_lin / ms_w)
                            } else {
                                None
                            };
                            a_rows.push("  Linearity".into());
                            a_mat.push(vec![
                                cell_num(ss_lin, 3),
                                cell_int(1),
                                cell_num(ss_lin, 3),
                                cell_opt_num(f_lin, 3),
                                cell_opt_p(f_lin.map(|f| f_upper_p(f, 1.0, df_w))),
                            ]);
                            if k > 2 {
                                let df_dev = (k - 2) as f64;
                                let ms_dev = ss_dev / df_dev;
                                let f_dev = if ms_w > 1e-18 {
                                    Some(ms_dev / ms_w)
                                } else {
                                    None
                                };
                                a_rows.push("  Deviation from Linearity".into());
                                a_mat.push(vec![
                                    cell_num(ss_dev, 3),
                                    cell_num(df_dev, 0),
                                    cell_num(ms_dev, 3),
                                    cell_opt_num(f_dev, 3),
                                    cell_opt_p(f_dev.map(|f| f_upper_p(f, df_dev, df_w))),
                                ]);
                            }
                        }

                        a_rows.push("Within Groups".into());
                        a_mat.push(vec![
                            cell_num(ss_within, 3),
                            cell_num(df_w, 0),
                            cell_num(ms_w, 3),
                            CellValue::Empty,
                            CellValue::Empty,
                        ]);
                        a_rows.push("Total".into());
                        a_mat.push(vec![
                            cell_num(ss_total, 3),
                            cell_num(n_tot - 1.0, 0),
                            CellValue::Empty,
                            CellValue::Empty,
                            CellValue::Empty,
                        ]);

                        let mut a_tbl = PivotTable::new_simple_2d(
                            title_with_split(&format!("ANOVA Table — {dep} * {ind}"), split),
                            "Source",
                            a_rows,
                            "Statistics",
                            vec![
                                "Sum of Squares".into(),
                                "df".into(),
                                "Mean Square".into(),
                                "F".into(),
                                "Sig.".into(),
                            ],
                            a_mat,
                        )?;
                        a_tbl.style = TableStylePreset::ApaStyle;
                        output.push_item(OutputItem::PivotTable(a_tbl));
                    }

                    if show_eta && ss_total > 1e-15 {
                        let eta_sq = (ss_between / ss_total).clamp(0.0, 1.0);
                        let eta = eta_sq.sqrt();
                        let mut e_tbl = PivotTable::new_simple_2d(
                            title_with_split("Measures of Association", split),
                            "Pair",
                            vec![format!("{dep} * {ind}")],
                            "Measure",
                            vec![
                                "R".into(),
                                "R Squared".into(),
                                "Eta".into(),
                                "Eta Squared".into(),
                            ],
                            vec![vec![
                                cell_opt_num(r_linear, 3),
                                cell_opt_num(r_linear.map(|r| r * r), 3),
                                cell_num(eta, 3),
                                cell_num(eta_sq, 3),
                            ]],
                        )?;
                        e_tbl.style = TableStylePreset::ApaStyle;
                        output.push_item(OutputItem::PivotTable(e_tbl));
                    }
                }
            }
        }

        Ok(output)
    }
}

// ===========================================================================
// 2. base.one_sample_t
// ===========================================================================

/// SPSS One-Sample T Test procedure.
pub struct OneSampleTProcedure;

impl StatisticalProcedure for OneSampleTProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "base.one_sample_t".into(),
            name: "One-Sample T Test".into(),
            category: ProcedureCategory::CompareMeans,
            description: "Tests whether variable means differ from a specified test value with Cohen's d and Hedges' g.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let vars = params.require_string_list("variables", true)?;
        require_numeric_vars(dataset, vars)
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let vars = params.require_string_list("variables", true)?.to_vec();
        let test_val = params.get_f64("test_value").unwrap_or(0.0);
        let conf = params
            .get_f64("confidence_level")
            .unwrap_or(ctx.confidence_level)
            .clamp(0.5, 0.9999);
        let inc_um = include_user_missing(ctx);

        let partitions = partition_dataset(dataset)?;
        let weights = extract_weights(dataset)?;

        let mut output = ProcedureOutput::new("base.one_sample_t", "One-Sample T Test");
        output.push_item(OutputItem::Title("T-Test (One-Sample)".into()));

        for split in &partitions {
            check_cancelled(ctx)?;
            let mut stat_rows = Vec::new();
            let mut stat_mat = Vec::new();
            let mut test_mat = Vec::new();
            let mut es_rows = Vec::new();
            let mut es_mat = Vec::new();

            for var in &vars {
                let col = dataset.extract_valid_f64(var, inc_um, false)?;
                let samples = extract_weighted_values(&col, &weights, &split.row_indices);
                let m = weighted_moments(&samples);
                let lbl = var_display_name(dataset, var);
                stat_rows.push(lbl.clone());
                stat_mat.push(vec![
                    cell_num(m.weight_sum, 0),
                    cell_opt_num(m.mean, 4),
                    cell_opt_num(m.std_dev, 4),
                    cell_opt_num(m.sem, 4),
                ]);

                let df = (m.weight_sum - 1.0).max(0.0);
                let (t_stat, p1, p2, diff, ci_lo, ci_hi, d_val, g_val) =
                    match (m.mean, m.std_dev, m.sem, df > 0.0) {
                        (Some(mean), Some(sd), Some(sem), true) => {
                            let diff = mean - test_val;
                            if sem > 1e-15 {
                                let t = diff / sem;
                                let t_crit = t_inv_cdf(0.5 + 0.5 * conf, df);
                                let d = diff / sd;
                                let g = d * hedges_j(df);
                                (
                                    Some(t),
                                    Some(t_one_tailed_p(t, df)),
                                    Some(t_two_tailed_p(t, df)),
                                    Some(diff),
                                    Some(diff - t_crit * sem),
                                    Some(diff + t_crit * sem),
                                    Some(d),
                                    Some(g),
                                )
                            } else {
                                (None, None, None, Some(diff), None, None, None, None)
                            }
                        }
                        _ => (None, None, None, None, None, None, None, None),
                    };

                test_mat.push(vec![
                    cell_opt_num(t_stat, 4),
                    cell_num(df, 0),
                    cell_opt_p(p1),
                    cell_opt_p(p2),
                    cell_opt_num(diff, 4),
                    cell_opt_num(ci_lo, 4),
                    cell_opt_num(ci_hi, 4),
                ]);

                es_rows.push(format!("{lbl} — Cohen's d"));
                es_mat.push(vec![cell_opt_num(m.std_dev, 4), cell_opt_num(d_val, 3)]);
                es_rows.push(format!("{lbl} — Hedges' correction"));
                es_mat.push(vec![
                    cell_opt_num(m.std_dev.map(|s| s / hedges_j(df)), 4),
                    cell_opt_num(g_val, 3),
                ]);
            }

            let mut s_tbl = PivotTable::new_simple_2d(
                title_with_split("One-Sample Statistics", split),
                "Variable",
                stat_rows.clone(),
                "Statistics",
                vec![
                    "N".into(),
                    "Mean".into(),
                    "Std. Deviation".into(),
                    "Std. Error Mean".into(),
                ],
                stat_mat,
            )?;
            s_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(s_tbl));

            let mut t_tbl = PivotTable::new_simple_2d(
                title_with_split(&format!("One-Sample Test (Test Value = {test_val})"), split),
                "Variable",
                stat_rows,
                "Test",
                vec![
                    "t".into(),
                    "df".into(),
                    "One-Sided p".into(),
                    "Two-Sided p".into(),
                    "Mean Difference".into(),
                    format!("{:.0}% CI Lower", conf * 100.0),
                    format!("{:.0}% CI Upper", conf * 100.0),
                ],
                test_mat,
            )?;
            t_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(t_tbl));

            let mut es_tbl = PivotTable::new_simple_2d(
                title_with_split("One-Sample Effect Sizes", split),
                "Effect Size",
                es_rows,
                "Metrics",
                vec!["Standardizer".into(), "Point Estimate".into()],
                es_mat,
            )?;
            es_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(es_tbl));
        }

        Ok(output)
    }
}

// ===========================================================================
// 3. base.independent_t
// ===========================================================================

/// SPSS Independent-Samples T Test (Levene, Student, Welch, Cohen's d, Hedges' g, Glass's Delta).
pub struct IndependentTProcedure;

impl StatisticalProcedure for IndependentTProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "base.independent_t".into(),
            name: "Independent-Samples T Test".into(),
            category: ProcedureCategory::CompareMeans,
            description: "Compares means of two independent groups with Levene's test, Student's t, Welch's t, and effect sizes.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let test_vars = params.require_string_list("test_vars", true)?;
        require_numeric_vars(dataset, test_vars)?;
        let gvar = params.require_string("grouping_var")?;
        dataset.require_variable(gvar)?;
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let test_vars = params.require_string_list("test_vars", true)?.to_vec();
        let gvar = params.require_string("grouping_var")?.to_string();
        let cut_point = params.get_f64("cut_point");
        let g1_str = param_as_code_string(params, "group1");
        let g2_str = param_as_code_string(params, "group2");
        let conf = params
            .get_f64("confidence_level")
            .unwrap_or(ctx.confidence_level)
            .clamp(0.5, 0.9999);
        let inc_um = include_user_missing(ctx);

        let g_meta = dataset.require_variable(&gvar)?;
        let g_is_num = g_meta.var_type.is_numeric();
        let g_num_col = if g_is_num {
            Some(dataset.extract_valid_f64(&gvar, inc_um, false)?)
        } else {
            None
        };
        let g_str_col = if !g_is_num {
            Some(dataset.extract_valid_str(&gvar, inc_um, false)?)
        } else {
            None
        };

        let partitions = partition_dataset(dataset)?;
        let weights = extract_weights(dataset)?;

        let mut output = ProcedureOutput::new("base.independent_t", "Independent-Samples T Test");
        output.push_item(OutputItem::Title("T-Test (Independent Samples)".into()));

        for split in &partitions {
            check_cancelled(ctx)?;

            // Resolve group1 / group2 labels and row sets
            let (lbl1, rows1, lbl2, rows2) = if let (Some(cp), Some(col)) = (cut_point, &g_num_col)
            {
                let mut r1 = Vec::new();
                let mut r2 = Vec::new();
                for &r in &split.row_indices {
                    if let Some(Some(v)) = col.get(r) {
                        if *v >= cp {
                            r1.push(r);
                        } else {
                            r2.push(r);
                        }
                    }
                }
                (format!(">= {cp}"), r1, format!("< {cp}"), r2)
            } else if let Some(col) = &g_num_col {
                let (v1, v2) =
                    resolve_two_numeric_groups(col, &split.row_indices, &g1_str, &g2_str)?;
                let mut r1 = Vec::new();
                let mut r2 = Vec::new();
                for &r in &split.row_indices {
                    if let Some(Some(v)) = col.get(r) {
                        if (*v - v1).abs() <= 1e-12 {
                            r1.push(r);
                        } else if (*v - v2).abs() <= 1e-12 {
                            r2.push(r);
                        }
                    }
                }
                let l1 = g_meta
                    .value_labels
                    .get_f64(v1)
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("{v1}"));
                let l2 = g_meta
                    .value_labels
                    .get_f64(v2)
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("{v2}"));
                (l1, r1, l2, r2)
            } else if let Some(col) = &g_str_col {
                let (v1, v2) =
                    resolve_two_string_groups(col, &split.row_indices, &g1_str, &g2_str)?;
                let mut r1 = Vec::new();
                let mut r2 = Vec::new();
                for &r in &split.row_indices {
                    if let Some(Some(s)) = col.get(r) {
                        let t = s.trim_end();
                        if t == v1 {
                            r1.push(r);
                        } else if t == v2 {
                            r2.push(r);
                        }
                    }
                }
                (v1, r1, v2, r2)
            } else {
                return Err(StatError::ComputationError(
                    "unable to partition grouping variable".into(),
                ));
            };

            let mut gs_rows = Vec::new();
            let mut gs_mat = Vec::new();
            let mut tt_rows = Vec::new();
            let mut tt_mat = Vec::new();
            let mut es_rows = Vec::new();
            let mut es_mat = Vec::new();

            for tv in &test_vars {
                let col = dataset.extract_valid_f64(tv, inc_um, false)?;
                let s1 = extract_weighted_values(&col, &weights, &rows1);
                let s2 = extract_weighted_values(&col, &weights, &rows2);
                let m1 = weighted_moments(&s1);
                let m2 = weighted_moments(&s2);
                let tv_lbl = var_display_name(dataset, tv);

                gs_rows.push(format!("{tv_lbl} — {lbl1}"));
                gs_mat.push(vec![
                    cell_num(m1.weight_sum, 0),
                    cell_opt_num(m1.mean, 4),
                    cell_opt_num(m1.std_dev, 4),
                    cell_opt_num(m1.sem, 4),
                ]);
                gs_rows.push(format!("{tv_lbl} — {lbl2}"));
                gs_mat.push(vec![
                    cell_num(m2.weight_sum, 0),
                    cell_opt_num(m2.mean, 4),
                    cell_opt_num(m2.std_dev, 4),
                    cell_opt_num(m2.sem, 4),
                ]);

                let raw1: Vec<f64> = s1.iter().map(|(x, _)| *x).collect();
                let raw2: Vec<f64> = s2.iter().map(|(x, _)| *x).collect();
                let lev = compute_levene_suite(&[&raw1, &raw2]);

                let n1 = m1.weight_sum;
                let n2 = m2.weight_sum;
                let diff = match (m1.mean, m2.mean) {
                    (Some(a), Some(b)) => Some(a - b),
                    _ => None,
                };

                // Equal variances assumed (Student)
                let df_eq = n1 + n2 - 2.0;
                let (t_eq, p1_eq, p2_eq, se_eq, lo_eq, hi_eq, sp) = match (
                    diff,
                    m1.variance,
                    m2.variance,
                    df_eq > 0.0 && n1 > 0.0 && n2 > 0.0,
                ) {
                    (Some(d), Some(v1), Some(v2), true) => {
                        let sp2 = ((n1 - 1.0) * v1 + (n2 - 1.0) * v2) / df_eq;
                        let sp = sp2.max(0.0).sqrt();
                        let se = (sp2 * (1.0 / n1 + 1.0 / n2)).max(0.0).sqrt();
                        if se > 1e-15 {
                            let t = d / se;
                            let tc = t_inv_cdf(0.5 + 0.5 * conf, df_eq);
                            (
                                Some(t),
                                Some(t_one_tailed_p(t, df_eq)),
                                Some(t_two_tailed_p(t, df_eq)),
                                Some(se),
                                Some(d - tc * se),
                                Some(d + tc * se),
                                Some(sp),
                            )
                        } else {
                            (None, None, None, Some(se), None, None, Some(sp))
                        }
                    }
                    _ => (None, None, None, None, None, None, None),
                };

                // Equal variances not assumed (Welch)
                let (t_w, df_w, p1_w, p2_w, se_w, lo_w, hi_w) =
                    match (diff, m1.variance, m2.variance, n1 > 1.0 && n2 > 1.0) {
                        (Some(d), Some(v1), Some(v2), true) => {
                            let a1 = v1 / n1;
                            let a2 = v2 / n2;
                            let se = (a1 + a2).max(0.0).sqrt();
                            let num = (a1 + a2).powi(2);
                            let den = (a1 * a1) / (n1 - 1.0) + (a2 * a2) / (n2 - 1.0);
                            let dfw = if den > 1e-18 { num / den } else { df_eq };
                            if se > 1e-15 && dfw > 0.0 {
                                let t = d / se;
                                let tc = t_inv_cdf(0.5 + 0.5 * conf, dfw);
                                (
                                    Some(t),
                                    Some(dfw),
                                    Some(t_one_tailed_p(t, dfw)),
                                    Some(t_two_tailed_p(t, dfw)),
                                    Some(se),
                                    Some(d - tc * se),
                                    Some(d + tc * se),
                                )
                            } else {
                                (None, Some(dfw), None, None, Some(se), None, None)
                            }
                        }
                        _ => (None, None, None, None, None, None, None),
                    };

                tt_rows.push(format!("{tv_lbl} — Equal variances assumed"));
                tt_mat.push(vec![
                    cell_opt_num(lev.mean.0, 3),
                    cell_opt_p(lev.mean.3),
                    cell_opt_num(t_eq, 4),
                    cell_num(df_eq.max(0.0), 0),
                    cell_opt_p(p1_eq),
                    cell_opt_p(p2_eq),
                    cell_opt_num(diff, 4),
                    cell_opt_num(se_eq, 4),
                    cell_opt_num(lo_eq, 4),
                    cell_opt_num(hi_eq, 4),
                ]);

                tt_rows.push(format!("{tv_lbl} — Equal variances not assumed"));
                tt_mat.push(vec![
                    CellValue::Empty,
                    CellValue::Empty,
                    cell_opt_num(t_w, 4),
                    cell_opt_num(df_w, 3),
                    cell_opt_p(p1_w),
                    cell_opt_p(p2_w),
                    cell_opt_num(diff, 4),
                    cell_opt_num(se_w, 4),
                    cell_opt_num(lo_w, 4),
                    cell_opt_num(hi_w, 4),
                ]);

                let cohen_d = match (diff, sp) {
                    (Some(d), Some(s)) if s > 1e-15 => Some(d / s),
                    _ => None,
                };
                let hedges_g = cohen_d.map(|d| d * hedges_j(df_eq));
                let glass_delta = match (diff, m2.std_dev) {
                    (Some(d), Some(s2)) if s2 > 1e-15 => Some(d / s2),
                    _ => None,
                };

                es_rows.push(format!("{tv_lbl} — Cohen's d"));
                es_mat.push(vec![cell_opt_num(sp, 4), cell_opt_num(cohen_d, 3)]);
                es_rows.push(format!("{tv_lbl} — Hedges' correction"));
                es_mat.push(vec![
                    cell_opt_num(sp.map(|s| s / hedges_j(df_eq)), 4),
                    cell_opt_num(hedges_g, 3),
                ]);
                es_rows.push(format!("{tv_lbl} — Glass's delta"));
                es_mat.push(vec![
                    cell_opt_num(m2.std_dev, 4),
                    cell_opt_num(glass_delta, 3),
                ]);
            }

            let mut gs_tbl = PivotTable::new_simple_2d(
                title_with_split("Group Statistics", split),
                "Group",
                gs_rows,
                "Statistics",
                vec![
                    "N".into(),
                    "Mean".into(),
                    "Std. Deviation".into(),
                    "Std. Error Mean".into(),
                ],
                gs_mat,
            )?;
            gs_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(gs_tbl));

            let mut tt_tbl = PivotTable::new_simple_2d(
                title_with_split("Independent Samples Test", split),
                "Test",
                tt_rows,
                "Statistics",
                vec![
                    "Levene F".into(),
                    "Levene Sig.".into(),
                    "t".into(),
                    "df".into(),
                    "One-Sided p".into(),
                    "Two-Sided p".into(),
                    "Mean Difference".into(),
                    "Std. Error Difference".into(),
                    format!("{:.0}% CI Lower", conf * 100.0),
                    format!("{:.0}% CI Upper", conf * 100.0),
                ],
                tt_mat,
            )?;
            tt_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(tt_tbl));

            let mut es_tbl = PivotTable::new_simple_2d(
                title_with_split("Independent Samples Effect Sizes", split),
                "Effect Size",
                es_rows,
                "Metrics",
                vec!["Standardizer".into(), "Point Estimate".into()],
                es_mat,
            )?;
            es_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(es_tbl));
        }

        Ok(output)
    }
}

fn param_as_code_string(params: &ProcedureParams, key: &str) -> Option<String> {
    if let Some(s) = params.get_string(key) {
        if !s.trim().is_empty() {
            return Some(s.trim().to_string());
        }
    }
    if let Some(v) = params.get_f64(key) {
        return Some(format!("{v}"));
    }
    None
}

fn resolve_two_numeric_groups(
    col: &[Option<f64>],
    rows: &[usize],
    g1: &Option<String>,
    g2: &Option<String>,
) -> StatResult<(f64, f64)> {
    if let (Some(a), Some(b)) = (g1, g2) {
        let v1 = a.parse::<f64>().map_err(|_| StatError::InvalidParameter {
            name: "group1".into(),
            reason: format!("expected numeric code, got '{a}'"),
        })?;
        let v2 = b.parse::<f64>().map_err(|_| StatError::InvalidParameter {
            name: "group2".into(),
            reason: format!("expected numeric code, got '{b}'"),
        })?;
        return Ok((v1, v2));
    }
    // Auto-select first two distinct numeric values in sorted order
    let mut vals: Vec<f64> = Vec::new();
    for &r in rows {
        if let Some(Some(v)) = col.get(r) {
            if v.is_finite() && !vals.iter().any(|x| (x - v).abs() <= 1e-12) {
                vals.push(*v);
            }
        }
    }
    vals.sort_by(|a, b| a.total_cmp(b));
    if vals.len() < 2 {
        return Err(StatError::InvalidParameter {
            name: "grouping_var".into(),
            reason: "grouping variable needs at least 2 distinct valid values".into(),
        });
    }
    Ok((vals[0], vals[1]))
}

fn resolve_two_string_groups(
    col: &[Option<String>],
    rows: &[usize],
    g1: &Option<String>,
    g2: &Option<String>,
) -> StatResult<(String, String)> {
    if let (Some(a), Some(b)) = (g1, g2) {
        return Ok((a.clone(), b.clone()));
    }
    let mut vals: Vec<String> = Vec::new();
    for &r in rows {
        if let Some(Some(s)) = col.get(r) {
            let t = s.trim_end().to_string();
            if !vals.contains(&t) {
                vals.push(t);
            }
        }
    }
    vals.sort();
    if vals.len() < 2 {
        return Err(StatError::InvalidParameter {
            name: "grouping_var".into(),
            reason: "grouping variable needs at least 2 distinct valid string values".into(),
        });
    }
    Ok((vals[0].clone(), vals[1].clone()))
}

// ===========================================================================
// 4. base.paired_t
// ===========================================================================

/// SPSS Paired-Samples T Test procedure.
pub struct PairedTProcedure;

impl StatisticalProcedure for PairedTProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "base.paired_t".into(),
            name: "Paired-Samples T Test".into(),
            category: ProcedureCategory::CompareMeans,
            description: "Compares means of paired variables with paired correlations and Cohen's d / Hedges' g.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let pairs = parse_variable_pairs(params)?;
        for (a, b) in &pairs {
            dataset.require_numeric(a)?;
            dataset.require_numeric(b)?;
        }
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let pairs = parse_variable_pairs(params)?;
        let conf = params
            .get_f64("confidence_level")
            .unwrap_or(ctx.confidence_level)
            .clamp(0.5, 0.9999);
        let inc_um = include_user_missing(ctx);

        let partitions = partition_dataset(dataset)?;
        let weights = extract_weights(dataset)?;

        let mut output = ProcedureOutput::new("base.paired_t", "Paired-Samples T Test");
        output.push_item(OutputItem::Title("T-Test (Paired Samples)".into()));

        for split in &partitions {
            check_cancelled(ctx)?;
            let mut ps_rows = Vec::new();
            let mut ps_mat = Vec::new();
            let mut corr_rows = Vec::new();
            let mut corr_mat = Vec::new();
            let mut test_rows = Vec::new();
            let mut test_mat = Vec::new();
            let mut es_rows = Vec::new();
            let mut es_mat = Vec::new();

            for (idx, (v1, v2)) in pairs.iter().enumerate() {
                let c1 = dataset.extract_valid_f64(v1, inc_um, false)?;
                let c2 = dataset.extract_valid_f64(v2, inc_um, false)?;
                let paired = extract_paired_values(&c1, &c2, &weights, &split.row_indices);

                let s1: Vec<(f64, f64)> = paired.iter().map(|&(x, _, w)| (x, w)).collect();
                let s2: Vec<(f64, f64)> = paired.iter().map(|&(_, y, w)| (y, w)).collect();
                let diffs: Vec<(f64, f64)> = paired.iter().map(|&(x, y, w)| (x - y, w)).collect();

                let m1 = weighted_moments(&s1);
                let m2 = weighted_moments(&s2);
                let md = weighted_moments(&diffs);
                let pair_tag = format!("Pair {}: {v1} - {v2}", idx + 1);

                ps_rows.push(format!("Pair {} — {v1}", idx + 1));
                ps_mat.push(vec![
                    cell_opt_num(m1.mean, 4),
                    cell_num(m1.weight_sum, 0),
                    cell_opt_num(m1.std_dev, 4),
                    cell_opt_num(m1.sem, 4),
                ]);
                ps_rows.push(format!("Pair {} — {v2}", idx + 1));
                ps_mat.push(vec![
                    cell_opt_num(m2.mean, 4),
                    cell_num(m2.weight_sum, 0),
                    cell_opt_num(m2.std_dev, 4),
                    cell_opt_num(m2.sem, 4),
                ]);

                // Paired correlation
                let (r_val, p1_r, p2_r) = match (m1.mean, m2.mean, m1.m2 > 0.0 && m2.m2 > 0.0) {
                    (Some(mu1), Some(mu2), true) if md.weight_sum > 2.0 => {
                        let cov: f64 = paired
                            .iter()
                            .map(|&(x, y, w)| w * (x - mu1) * (y - mu2))
                            .sum();
                        let r = (cov / (m1.m2 * m2.m2).sqrt()).clamp(-1.0, 1.0);
                        let df_r = md.weight_sum - 2.0;
                        let p2 = if (1.0 - r * r).abs() <= 1e-15 {
                            0.0
                        } else {
                            let t_r = r * (df_r / (1.0 - r * r)).sqrt();
                            t_two_tailed_p(t_r, df_r)
                        };
                        (Some(r), Some(0.5 * p2), Some(p2))
                    }
                    _ => (None, None, None),
                };

                corr_rows.push(format!("Pair {}: {v1} & {v2}", idx + 1));
                corr_mat.push(vec![
                    cell_num(md.weight_sum, 0),
                    cell_opt_num(r_val, 3),
                    cell_opt_p(p1_r),
                    cell_opt_p(p2_r),
                ]);

                let df = (md.weight_sum - 1.0).max(0.0);
                let (t_stat, p1, p2, lo, hi, cohen_d, hedges_g) =
                    match (md.mean, md.std_dev, md.sem, df > 0.0) {
                        (Some(mean_d), Some(sd_d), Some(sem_d), true) if sem_d > 1e-15 => {
                            let t = mean_d / sem_d;
                            let tc = t_inv_cdf(0.5 + 0.5 * conf, df);
                            let d = mean_d / sd_d;
                            let g = d * hedges_j(df);
                            (
                                Some(t),
                                Some(t_one_tailed_p(t, df)),
                                Some(t_two_tailed_p(t, df)),
                                Some(mean_d - tc * sem_d),
                                Some(mean_d + tc * sem_d),
                                Some(d),
                                Some(g),
                            )
                        }
                        _ => (None, None, None, None, None, None, None),
                    };

                test_rows.push(pair_tag.clone());
                test_mat.push(vec![
                    cell_opt_num(md.mean, 4),
                    cell_opt_num(md.std_dev, 4),
                    cell_opt_num(md.sem, 4),
                    cell_opt_num(lo, 4),
                    cell_opt_num(hi, 4),
                    cell_opt_num(t_stat, 4),
                    cell_num(df, 0),
                    cell_opt_p(p1),
                    cell_opt_p(p2),
                ]);

                es_rows.push(format!("{pair_tag} — Cohen's d"));
                es_mat.push(vec![cell_opt_num(md.std_dev, 4), cell_opt_num(cohen_d, 3)]);
                es_rows.push(format!("{pair_tag} — Hedges' correction"));
                es_mat.push(vec![
                    cell_opt_num(md.std_dev.map(|s| s / hedges_j(df)), 4),
                    cell_opt_num(hedges_g, 3),
                ]);
            }

            let mut ps_tbl = PivotTable::new_simple_2d(
                title_with_split("Paired Samples Statistics", split),
                "Pair",
                ps_rows,
                "Statistics",
                vec![
                    "Mean".into(),
                    "N".into(),
                    "Std. Deviation".into(),
                    "Std. Error Mean".into(),
                ],
                ps_mat,
            )?;
            ps_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(ps_tbl));

            let mut c_tbl = PivotTable::new_simple_2d(
                title_with_split("Paired Samples Correlations", split),
                "Pair",
                corr_rows,
                "Statistics",
                vec![
                    "N".into(),
                    "Correlation".into(),
                    "One-Sided p".into(),
                    "Two-Sided p".into(),
                ],
                corr_mat,
            )?;
            c_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(c_tbl));

            let mut t_tbl = PivotTable::new_simple_2d(
                title_with_split("Paired Samples Test", split),
                "Pair",
                test_rows,
                "Paired Differences",
                vec![
                    "Mean".into(),
                    "Std. Deviation".into(),
                    "Std. Error Mean".into(),
                    format!("{:.0}% CI Lower", conf * 100.0),
                    format!("{:.0}% CI Upper", conf * 100.0),
                    "t".into(),
                    "df".into(),
                    "One-Sided p".into(),
                    "Two-Sided p".into(),
                ],
                test_mat,
            )?;
            t_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(t_tbl));

            let mut es_tbl = PivotTable::new_simple_2d(
                title_with_split("Paired Samples Effect Sizes", split),
                "Effect Size",
                es_rows,
                "Metrics",
                vec!["Standardizer".into(), "Point Estimate".into()],
                es_mat,
            )?;
            es_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(es_tbl));
        }

        Ok(output)
    }
}

fn parse_variable_pairs(params: &ProcedureParams) -> StatResult<Vec<(String, String)>> {
    let raw = params.require_string_list("pairs", true)?;
    let mut pairs = Vec::new();
    // Support either ["var1:var2", "var3:var4"] or flat even-length ["var1", "var2", ...]
    if raw.iter().all(|s| s.contains(':')) {
        for item in raw {
            let mut it = item.split(':').filter(|s| !s.is_empty());
            let (Some(a), Some(b)) = (it.next(), it.next()) else {
                return Err(StatError::InvalidParameter {
                    name: "pairs".into(),
                    reason: format!("invalid pair specification '{item}'"),
                });
            };
            pairs.push((a.trim().to_string(), b.trim().to_string()));
        }
    } else {
        if raw.len() % 2 != 0 {
            return Err(StatError::InvalidParameter {
                name: "pairs".into(),
                reason:
                    "pairs must contain an even number of variable names or 'var1:var2' entries"
                        .into(),
            });
        }
        for [a, b] in raw.as_chunks::<2>().0 {
            pairs.push((a.clone(), b.clone()));
        }
    }
    Ok(pairs)
}

// ===========================================================================
// 5. base.oneway_anova (with Welch, Brown-Forsythe, Contrasts, 14 Post-Hoc)
// ===========================================================================

/// SPSS `ONEWAY` ANOVA procedure with 14 Post-Hoc methods, Contrasts, Welch,
/// Brown-Forsythe, Levene, and Effect Sizes ($\eta^2, \epsilon^2, \omega^2$).
pub struct OneWayAnovaProcedure;

#[derive(Debug, Clone)]
struct AnovaGroup {
    label: String,
    n: f64,
    mean: f64,
    var: f64,
    sd: f64,
    sem: f64,
    min: f64,
    max: f64,
    raw: Vec<f64>,
}

impl StatisticalProcedure for OneWayAnovaProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "base.oneway_anova".into(),
            name: "One-Way ANOVA".into(),
            category: ProcedureCategory::CompareMeans,
            description: "One-way analysis of variance with Levene, Welch, Brown-Forsythe, Contrasts, Effect Sizes, and 14 Post-Hoc tests.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let deps = params.require_string_list("dependent_vars", true)?;
        require_numeric_vars(dataset, deps)?;
        let factor = params.require_string("factor_var")?;
        dataset.require_variable(factor)?;
        if let Some(methods) = params.get_string_list("post_hoc") {
            for m in methods {
                let lower = m.to_ascii_lowercase();
                if !POST_HOC_METHODS.contains(&lower.as_str()) {
                    return Err(StatError::InvalidParameter {
                        name: "post_hoc".into(),
                        reason: format!("unknown post-hoc method '{m}'"),
                    });
                }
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
        let deps = params.require_string_list("dependent_vars", true)?.to_vec();
        let factor_var = params.require_string("factor_var")?.to_string();
        let show_desc = params.get_bool("descriptives").unwrap_or(true);
        let show_homog = params.get_bool("homogeneity").unwrap_or(true);
        let show_welch = params.get_bool("welch").unwrap_or(false);
        let show_bf = params.get_bool("brown_forsythe").unwrap_or(false);
        let show_es = params.get_bool("effect_sizes").unwrap_or(true);
        let show_means_plot = params.get_bool("means_plot").unwrap_or(false);
        let post_hoc_methods: Vec<String> = params
            .get_string_list("post_hoc")
            .map(|l| l.iter().map(|s| s.to_ascii_lowercase()).collect())
            .unwrap_or_default();
        let dunnett_control = params
            .get_string("dunnett_control")
            .unwrap_or("last")
            .to_ascii_lowercase();
        let contrasts_raw: Vec<String> = params
            .get_string_list("contrasts")
            .map(<[String]>::to_vec)
            .unwrap_or_default();
        let conf = params
            .get_f64("confidence_level")
            .unwrap_or(ctx.confidence_level)
            .clamp(0.5, 0.9999);
        let alpha = 1.0 - conf;
        let inc_um = include_user_missing(ctx);

        let factor_col = extract_category_column(dataset, &factor_var, inc_um)?;
        let partitions = partition_dataset(dataset)?;
        let weights = extract_weights(dataset)?;

        let mut output = ProcedureOutput::new("base.oneway_anova", "One-Way ANOVA");
        output.push_item(OutputItem::Title("Oneway".into()));

        for split in &partitions {
            check_cancelled(ctx)?;
            for dep in &deps {
                check_cancelled(ctx)?;
                let dep_col = dataset.extract_valid_f64(dep, inc_um, false)?;
                let dep_lbl = var_display_name(dataset, dep);

                let mut map: IndexMap<CategorySortKey, (String, Vec<(f64, f64)>)> = IndexMap::new();
                let mut all_samples = Vec::new();
                for &r in &split.row_indices {
                    let w = weights.get(r).copied().unwrap_or(0.0);
                    if w <= 0.0 {
                        continue;
                    }
                    if let (Some((gk, gl)), Some(Some(y))) =
                        (factor_col.get(r).and_then(|x| x.as_ref()), dep_col.get(r))
                    {
                        if y.is_finite() {
                            map.entry(gk.clone())
                                .or_insert_with(|| (gl.clone(), Vec::new()))
                                .1
                                .push((*y, w));
                            all_samples.push((*y, w));
                        }
                    }
                }

                let mut entries: GroupedWeightedSamples =
                    map.into_iter().map(|(k, (l, v))| (k, l, v)).collect();
                entries.sort_by(|a, b| a.0.cmp(&b.0));

                let groups: Vec<AnovaGroup> = entries
                    .into_iter()
                    .filter_map(|(_, label, samps)| {
                        let m = weighted_moments(&samps);
                        Some(AnovaGroup {
                            label,
                            n: m.weight_sum,
                            mean: m.mean?,
                            var: m.variance.unwrap_or(0.0),
                            sd: m.std_dev.unwrap_or(0.0),
                            sem: m.sem.unwrap_or(0.0),
                            min: m.min.unwrap_or(f64::NAN),
                            max: m.max.unwrap_or(f64::NAN),
                            raw: samps.into_iter().map(|(x, _)| x).collect(),
                        })
                    })
                    .collect();

                if groups.len() < 2 {
                    output.push_item(OutputItem::Warning(format!(
                        "One-Way ANOVA for {dep} by {factor_var}: fewer than 2 non-empty groups."
                    )));
                    continue;
                }

                let tot_m = weighted_moments(&all_samples);
                let k = groups.len();
                let n_tot: f64 = groups.iter().map(|g| g.n).sum();
                let grand_mean = tot_m.mean.unwrap_or(0.0);

                // 1. Descriptives
                if show_desc {
                    let mut d_rows = Vec::new();
                    let mut d_mat = Vec::new();
                    for g in &groups {
                        let (lo, hi) = if g.n > 1.0 {
                            let tc = t_inv_cdf(0.5 + 0.5 * conf, g.n - 1.0);
                            (Some(g.mean - tc * g.sem), Some(g.mean + tc * g.sem))
                        } else {
                            (None, None)
                        };
                        d_rows.push(g.label.clone());
                        d_mat.push(vec![
                            cell_num(g.n, 0),
                            cell_num(g.mean, 4),
                            cell_num(g.sd, 4),
                            cell_num(g.sem, 4),
                            cell_opt_num(lo, 4),
                            cell_opt_num(hi, 4),
                            cell_num(g.min, 3),
                            cell_num(g.max, 3),
                        ]);
                    }
                    let (tlo, thi) = match (tot_m.mean, tot_m.sem, n_tot > 1.0) {
                        (Some(mu), Some(sem), true) => {
                            let tc = t_inv_cdf(0.5 + 0.5 * conf, n_tot - 1.0);
                            (Some(mu - tc * sem), Some(mu + tc * sem))
                        }
                        _ => (None, None),
                    };
                    d_rows.push("Total".into());
                    d_mat.push(vec![
                        cell_num(n_tot, 0),
                        cell_opt_num(tot_m.mean, 4),
                        cell_opt_num(tot_m.std_dev, 4),
                        cell_opt_num(tot_m.sem, 4),
                        cell_opt_num(tlo, 4),
                        cell_opt_num(thi, 4),
                        cell_opt_num(tot_m.min, 3),
                        cell_opt_num(tot_m.max, 3),
                    ]);

                    let mut tbl = PivotTable::new_simple_2d(
                        title_with_split(&format!("Descriptives — {dep_lbl}"), split),
                        &factor_var,
                        d_rows,
                        "Statistics",
                        vec![
                            "N".into(),
                            "Mean".into(),
                            "Std. Deviation".into(),
                            "Std. Error".into(),
                            format!("{:.0}% CI Lower", conf * 100.0),
                            format!("{:.0}% CI Upper", conf * 100.0),
                            "Minimum".into(),
                            "Maximum".into(),
                        ],
                        d_mat,
                    )?;
                    tbl.style = TableStylePreset::ApaStyle;
                    output.push_item(OutputItem::PivotTable(tbl));
                }

                // 2. Test of Homogeneity of Variances (Levene)
                if show_homog {
                    let slices: Vec<&[f64]> = groups.iter().map(|g| g.raw.as_slice()).collect();
                    let lev = compute_levene_suite(&slices);
                    let mut tbl = PivotTable::new_simple_2d(
                        title_with_split(
                            &format!("Test of Homogeneity of Variances — {dep_lbl}"),
                            split,
                        ),
                        "Method",
                        vec![
                            "Based on Mean".into(),
                            "Based on Median".into(),
                            "Based on Median and with adjusted df".into(),
                            "Based on Trimmed Mean".into(),
                        ],
                        "Levene Test",
                        vec![
                            "Levene Statistic".into(),
                            "df1".into(),
                            "df2".into(),
                            "Sig.".into(),
                        ],
                        vec![
                            vec![
                                cell_opt_num(lev.mean.0, 4),
                                cell_opt_num(lev.mean.1, 0),
                                cell_opt_num(lev.mean.2, 0),
                                cell_opt_p(lev.mean.3),
                            ],
                            vec![
                                cell_opt_num(lev.median.0, 4),
                                cell_opt_num(lev.median.1, 0),
                                cell_opt_num(lev.median.2, 0),
                                cell_opt_p(lev.median.3),
                            ],
                            vec![
                                cell_opt_num(lev.median_adj.0, 4),
                                cell_opt_num(lev.median_adj.1, 0),
                                cell_opt_num(lev.median_adj.2, 3),
                                cell_opt_p(lev.median_adj.3),
                            ],
                            vec![
                                cell_opt_num(lev.trimmed.0, 4),
                                cell_opt_num(lev.trimmed.1, 0),
                                cell_opt_num(lev.trimmed.2, 0),
                                cell_opt_p(lev.trimmed.3),
                            ],
                        ],
                    )?;
                    tbl.style = TableStylePreset::ApaStyle;
                    output.push_item(OutputItem::PivotTable(tbl));
                }

                // 3. ANOVA Table
                let ss_b: f64 = groups
                    .iter()
                    .map(|g| g.n * (g.mean - grand_mean).powi(2))
                    .sum();
                let ss_w: f64 = groups
                    .iter()
                    .map(|g| if g.n > 1.0 { (g.n - 1.0) * g.var } else { 0.0 })
                    .sum();
                let ss_t = ss_b + ss_w;
                let df_b = (k - 1) as f64;
                let df_w = (n_tot - k as f64).max(0.0);
                let ms_b = ss_b / df_b;
                let ms_w = if df_w > 0.0 { ss_w / df_w } else { f64::NAN };
                let f_stat = if ms_w.is_finite() && ms_w > 1e-18 {
                    Some(ms_b / ms_w)
                } else {
                    None
                };
                let p_val = f_stat.map(|f| f_upper_p(f, df_b, df_w));

                let mut anova_tbl = PivotTable::new_simple_2d(
                    title_with_split(&format!("ANOVA — {dep_lbl}"), split),
                    "Source",
                    vec![
                        "Between Groups".into(),
                        "Within Groups".into(),
                        "Total".into(),
                    ],
                    "Statistics",
                    vec![
                        "Sum of Squares".into(),
                        "df".into(),
                        "Mean Square".into(),
                        "F".into(),
                        "Sig.".into(),
                    ],
                    vec![
                        vec![
                            cell_num(ss_b, 3),
                            cell_num(df_b, 0),
                            cell_num(ms_b, 3),
                            cell_opt_num(f_stat, 4),
                            cell_opt_p(p_val),
                        ],
                        vec![
                            cell_num(ss_w, 3),
                            cell_num(df_w, 0),
                            cell_num(ms_w, 3),
                            CellValue::Empty,
                            CellValue::Empty,
                        ],
                        vec![
                            cell_num(ss_t, 3),
                            cell_num((n_tot - 1.0).max(0.0), 0),
                            CellValue::Empty,
                            CellValue::Empty,
                            CellValue::Empty,
                        ],
                    ],
                )?;
                anova_tbl.style = TableStylePreset::ApaStyle;
                output.push_item(OutputItem::PivotTable(anova_tbl));

                // 4. ANOVA Effect Sizes
                if show_es && ss_t > 1e-15 && ms_w.is_finite() {
                    let eta_sq = (ss_b / ss_t).clamp(0.0, 1.0);
                    let eps_sq = ((ss_b - df_b * ms_w) / ss_t).clamp(0.0, 1.0);
                    let omega_sq = ((ss_b - df_b * ms_w) / (ss_t + ms_w)).clamp(0.0, 1.0);
                    let mut es_tbl = PivotTable::new_simple_2d(
                        title_with_split(&format!("ANOVA Effect Sizes — {dep_lbl}"), split),
                        "Effect Size",
                        vec![
                            "Eta-squared".into(),
                            "Epsilon-squared".into(),
                            "Omega-squared Fixed-effect".into(),
                        ],
                        "Estimate",
                        vec!["Point Estimate".into()],
                        vec![
                            vec![cell_num(eta_sq, 3)],
                            vec![cell_num(eps_sq, 3)],
                            vec![cell_num(omega_sq, 3)],
                        ],
                    )?;
                    es_tbl.style = TableStylePreset::ApaStyle;
                    output.push_item(OutputItem::PivotTable(es_tbl));
                }

                // 5. Robust Tests of Equality of Means (Welch & Brown-Forsythe)
                if show_welch || show_bf {
                    let mut rob_rows = Vec::new();
                    let mut rob_mat = Vec::new();
                    if show_welch {
                        let (wf, wdf1, wdf2, wp) = compute_welch_anova(&groups);
                        rob_rows.push("Welch".into());
                        rob_mat.push(vec![
                            cell_opt_num(wf, 3),
                            cell_opt_num(wdf1, 0),
                            cell_opt_num(wdf2, 3),
                            cell_opt_p(wp),
                        ]);
                    }
                    if show_bf {
                        let (bf, bdf1, bdf2, bp) = compute_brown_forsythe_anova(&groups);
                        rob_rows.push("Brown-Forsythe".into());
                        rob_mat.push(vec![
                            cell_opt_num(bf, 3),
                            cell_opt_num(bdf1, 0),
                            cell_opt_num(bdf2, 3),
                            cell_opt_p(bp),
                        ]);
                    }
                    let mut r_tbl = PivotTable::new_simple_2d(
                        title_with_split(
                            &format!("Robust Tests of Equality of Means — {dep_lbl}"),
                            split,
                        ),
                        "Test",
                        rob_rows,
                        "Statistics",
                        vec![
                            "Statistic".into(),
                            "df1".into(),
                            "df2".into(),
                            "Sig.".into(),
                        ],
                        rob_mat,
                    )?;
                    r_tbl.style = TableStylePreset::ApaStyle;
                    output.push_item(OutputItem::PivotTable(r_tbl));
                }

                // 6. Planned Contrasts
                if !contrasts_raw.is_empty() && ms_w.is_finite() && df_w > 0.0 {
                    if let Some(c_tbl) = build_contrasts_table(
                        &groups,
                        &contrasts_raw,
                        ms_w,
                        df_w,
                        &title_with_split(&format!("Contrast Tests — {dep_lbl}"), split),
                    )? {
                        output.push_item(OutputItem::PivotTable(c_tbl));
                    }
                }

                // 7. Post-Hoc Multiple Comparisons (14 methods)
                if !post_hoc_methods.is_empty() && k >= 2 && ms_w.is_finite() && df_w > 0.0 {
                    let (mc_tbl_opt, subset_tbls) = build_post_hoc_tables(
                        &groups,
                        &post_hoc_methods,
                        &dunnett_control,
                        ms_w,
                        df_w,
                        alpha,
                        &dep_lbl,
                        split,
                    )?;
                    if let Some(mc) = mc_tbl_opt {
                        output.push_item(OutputItem::PivotTable(mc));
                    }
                    for st in subset_tbls {
                        output.push_item(OutputItem::PivotTable(st));
                    }
                }

                // 8. Optional Means Plot
                if show_means_plot {
                    output.push_item(OutputItem::Chart(ChartSpec {
                        id: Uuid::new_v4(),
                        chart_type: ChartType::Line,
                        title: title_with_split(
                            &format!("Means Plot — {dep_lbl} by {factor_var}"),
                            split,
                        ),
                        subtitle: None,
                        spec_json: json!({
                            "factor": factor_var,
                            "dependent": dep,
                            "points": groups.iter().map(|g| json!({
                                "group": g.label,
                                "mean": g.mean,
                                "n": g.n,
                                "sem": g.sem,
                            })).collect::<Vec<_>>(),
                        }),
                    }));
                }
            }
        }

        Ok(output)
    }
}

fn compute_welch_anova(
    groups: &[AnovaGroup],
) -> (Option<f64>, Option<f64>, Option<f64>, Option<f64>) {
    let k = groups.len();
    if k < 2 || groups.iter().any(|g| g.n <= 1.0 || g.var <= 1e-18) {
        return (None, None, None, None);
    }
    let kf = k as f64;
    let w_vec: Vec<f64> = groups.iter().map(|g| g.n / g.var).collect();
    let w_sum: f64 = w_vec.iter().sum();
    let x_bar: f64 = groups
        .iter()
        .zip(&w_vec)
        .map(|(g, &w)| w * g.mean)
        .sum::<f64>()
        / w_sum;
    let num: f64 = groups
        .iter()
        .zip(&w_vec)
        .map(|(g, &w)| w * (g.mean - x_bar).powi(2))
        .sum::<f64>()
        / (kf - 1.0);
    let lambda: f64 = groups
        .iter()
        .zip(&w_vec)
        .map(|(g, &w)| (1.0 - w / w_sum).powi(2) / (g.n - 1.0))
        .sum::<f64>();
    let denom = 1.0 + (2.0 * (kf - 2.0) / (kf * kf - 1.0)) * lambda;
    let f = num / denom;
    let df1 = kf - 1.0;
    let df2 = (kf * kf - 1.0) / (3.0 * lambda).max(1e-15);
    let p = f_upper_p(f, df1, df2);
    (Some(f), Some(df1), Some(df2), Some(p))
}

fn compute_brown_forsythe_anova(
    groups: &[AnovaGroup],
) -> (Option<f64>, Option<f64>, Option<f64>, Option<f64>) {
    let k = groups.len();
    if k < 2 || groups.iter().any(|g| g.n <= 1.0) {
        return (None, None, None, None);
    }
    let n_tot: f64 = groups.iter().map(|g| g.n).sum();
    let grand: f64 = groups.iter().map(|g| g.n * g.mean).sum::<f64>() / n_tot;
    let num: f64 = groups.iter().map(|g| g.n * (g.mean - grand).powi(2)).sum();
    let den_terms: Vec<f64> = groups.iter().map(|g| (1.0 - g.n / n_tot) * g.var).collect();
    let den: f64 = den_terms.iter().sum();
    if den <= 1e-18 {
        return (None, None, None, None);
    }
    let f = num / den;
    let df1 = (k - 1) as f64;
    let inv_df2: f64 = groups
        .iter()
        .zip(&den_terms)
        .map(|(g, &c)| (c / den).powi(2) / (g.n - 1.0))
        .sum();
    let df2 = if inv_df2 > 1e-18 {
        1.0 / inv_df2
    } else {
        n_tot - k as f64
    };
    let p = f_upper_p(f, df1, df2);
    (Some(f), Some(df1), Some(df2), Some(p))
}

fn build_contrasts_table(
    groups: &[AnovaGroup],
    contrasts_raw: &[String],
    ms_w: f64,
    df_w: f64,
    title: &str,
) -> StatResult<Option<PivotTable>> {
    let mut rows = Vec::new();
    let mut mat = Vec::new();
    for (ci, spec) in contrasts_raw.iter().enumerate() {
        let coeffs: Vec<f64> = spec
            .split([',', ' ', ';'])
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse::<f64>().ok())
            .collect();
        if coeffs.len() != groups.len() {
            continue;
        }
        let val: f64 = coeffs.iter().zip(groups).map(|(&c, g)| c * g.mean).sum();
        let se_eq = (ms_w
            * coeffs
                .iter()
                .zip(groups)
                .map(|(&c, g)| c * c / g.n)
                .sum::<f64>())
        .max(0.0)
        .sqrt();
        let (t_eq, p_eq) = if se_eq > 1e-15 {
            let t = val / se_eq;
            (Some(t), Some(t_two_tailed_p(t, df_w)))
        } else {
            (None, None)
        };

        let var_uneq: f64 = coeffs
            .iter()
            .zip(groups)
            .map(|(&c, g)| c * c * g.var / g.n)
            .sum();
        let se_uneq = var_uneq.max(0.0).sqrt();
        let den_df: f64 = coeffs
            .iter()
            .zip(groups)
            .map(|(&c, g)| {
                if g.n > 1.0 {
                    (c * c * g.var / g.n).powi(2) / (g.n - 1.0)
                } else {
                    0.0
                }
            })
            .sum();
        let df_u = if den_df > 1e-18 {
            (var_uneq * var_uneq) / den_df
        } else {
            df_w
        };
        let (t_u, p_u) = if se_uneq > 1e-15 && df_u > 0.0 {
            let t = val / se_uneq;
            (Some(t), Some(t_two_tailed_p(t, df_u)))
        } else {
            (None, None)
        };

        rows.push(format!("Contrast {} (Assume equal var)", ci + 1));
        mat.push(vec![
            cell_num(val, 4),
            cell_num(se_eq, 4),
            cell_opt_num(t_eq, 4),
            cell_num(df_w, 0),
            cell_opt_p(p_eq),
        ]);
        rows.push(format!("Contrast {} (Does not assume equal var)", ci + 1));
        mat.push(vec![
            cell_num(val, 4),
            cell_num(se_uneq, 4),
            cell_opt_num(t_u, 4),
            cell_num(df_u, 3),
            cell_opt_p(p_u),
        ]);
    }
    if rows.is_empty() {
        return Ok(None);
    }
    let mut tbl = PivotTable::new_simple_2d(
        title,
        "Contrast",
        rows,
        "Statistics",
        vec![
            "Value of Contrast".into(),
            "Std. Error".into(),
            "t".into(),
            "df".into(),
            "Sig. (2-tailed)".into(),
        ],
        mat,
    )?;
    tbl.style = TableStylePreset::ApaStyle;
    Ok(Some(tbl))
}

#[allow(clippy::too_many_arguments)]
fn build_post_hoc_tables(
    groups: &[AnovaGroup],
    methods: &[String],
    dunnett_control: &str,
    ms_w: f64,
    df_w: f64,
    alpha: f64,
    dep_lbl: &str,
    split: &crate::common::SplitPartition,
) -> StatResult<(Option<PivotTable>, Vec<PivotTable>)> {
    let k = groups.len();
    let m_pairs = (k * (k - 1) / 2) as f64;
    let mut mc_rows = Vec::new();
    let mut mc_mat = Vec::new();
    let mut subset_tables = Vec::new();

    for method in methods {
        match method.as_str() {
            "snk" | "duncan" => {
                let tbl = build_homogeneous_subsets_table(
                    groups,
                    method,
                    ms_w,
                    df_w,
                    alpha,
                    &title_with_split(
                        &format!(
                            "Homogeneous Subsets ({}) — {dep_lbl}",
                            if method == "snk" {
                                "Student-Newman-Keuls"
                            } else {
                                "Duncan"
                            }
                        ),
                        split,
                    ),
                )?;
                subset_tables.push(tbl);
            }
            "dunnett" => {
                let ctrl_idx = if dunnett_control == "first" { 0 } else { k - 1 };
                let gc = &groups[ctrl_idx];
                let m_cmp = (k - 1) as f64;
                let alpha_adj = 1.0 - (1.0 - alpha).powf(1.0 / m_cmp.max(1.0));
                let t_crit = t_inv_cdf(1.0 - 0.5 * alpha_adj, df_w);
                for (i, gi) in groups.iter().enumerate() {
                    if i == ctrl_idx {
                        continue;
                    }
                    let diff = gi.mean - gc.mean;
                    let se = (ms_w * (1.0 / gi.n + 1.0 / gc.n)).max(0.0).sqrt();
                    let p_adj = if se > 1e-15 {
                        let p_raw = t_two_tailed_p(diff / se, df_w);
                        Some((1.0 - (1.0 - p_raw).powf(m_cmp)).clamp(0.0, 1.0))
                    } else {
                        None
                    };
                    let half = t_crit * se;
                    mc_rows.push(format!(
                        "Dunnett (2-sided): {} vs {} (Ctrl)",
                        gi.label, gc.label
                    ));
                    mc_mat.push(vec![
                        cell_num(diff, 4),
                        cell_num(se, 4),
                        cell_opt_p(p_adj),
                        cell_num(diff - half, 4),
                        cell_num(diff + half, 4),
                    ]);
                }
            }
            _ => {
                let method_title = post_hoc_display_name(method);
                for i in 0..k {
                    for j in 0..k {
                        if i == j {
                            continue;
                        }
                        let gi = &groups[i];
                        let gj = &groups[j];
                        let diff = gi.mean - gj.mean;
                        let (se, p_val, half) = compute_pairwise_post_hoc(
                            method, gi, gj, k, m_pairs, ms_w, df_w, alpha,
                        );
                        mc_rows.push(format!("{method_title}: {} vs {}", gi.label, gj.label));
                        mc_mat.push(vec![
                            cell_num(diff, 4),
                            cell_num(se, 4),
                            cell_opt_p(p_val),
                            cell_num(diff - half, 4),
                            cell_num(diff + half, 4),
                        ]);
                    }
                }
            }
        }
    }

    let mc_tbl = if !mc_rows.is_empty() {
        let mut tbl = PivotTable::new_simple_2d(
            title_with_split(&format!("Multiple Comparisons — {dep_lbl}"), split),
            "Comparison",
            mc_rows,
            "Statistics",
            vec![
                "Mean Difference (I-J)".into(),
                "Std. Error".into(),
                "Sig.".into(),
                format!("{:.0}% CI Lower", (1.0 - alpha) * 100.0),
                format!("{:.0}% CI Upper", (1.0 - alpha) * 100.0),
            ],
            mc_mat,
        )?;
        tbl.style = TableStylePreset::ApaStyle;
        Some(tbl)
    } else {
        None
    };

    Ok((mc_tbl, subset_tables))
}

fn post_hoc_display_name(method: &str) -> &'static str {
    match method {
        "tukey" => "Tukey HSD",
        "bonferroni" => "Bonferroni",
        "sidak" => "Sidak",
        "scheffe" => "Scheffe",
        "lsd" => "LSD",
        "gabriel" => "Gabriel",
        "hochberg" => "Hochberg GT2",
        "games_howell" => "Games-Howell",
        "tamhane" => "Tamhane T2",
        "dunnett_t3" => "Dunnett T3",
        "dunnett_c" => "Dunnett C",
        _ => "Post-Hoc",
    }
}

#[allow(clippy::too_many_arguments)]
fn compute_pairwise_post_hoc(
    method: &str,
    gi: &AnovaGroup,
    gj: &AnovaGroup,
    k: usize,
    m_pairs: f64,
    ms_w: f64,
    df_w: f64,
    alpha: f64,
) -> (f64, Option<f64>, f64) {
    let diff = (gi.mean - gj.mean).abs();
    let se_eq = (ms_w * (1.0 / gi.n + 1.0 / gj.n)).max(0.0).sqrt();

    let a_i = gi.var / gi.n;
    let a_j = gj.var / gj.n;
    let se_uneq = (a_i + a_j).max(0.0).sqrt();
    let df_uneq = {
        let den = if gi.n > 1.0 && gj.n > 1.0 {
            (a_i * a_i) / (gi.n - 1.0) + (a_j * a_j) / (gj.n - 1.0)
        } else {
            0.0
        };
        if den > 1e-18 {
            ((a_i + a_j).powi(2) / den).max(1.0)
        } else {
            df_w
        }
    };

    match method {
        "tukey" => {
            if se_eq <= 1e-15 {
                return (se_eq, Some(1.0), 0.0);
            }
            let q = std::f64::consts::SQRT_2 * diff / se_eq;
            let p = studentized_range_p(q, k, df_w);
            let q_crit = studentized_range_crit(alpha, k, df_w);
            (se_eq, Some(p), q_crit * se_eq / std::f64::consts::SQRT_2)
        }
        "bonferroni" => {
            if se_eq <= 1e-15 {
                return (se_eq, Some(1.0), 0.0);
            }
            let p_raw = t_two_tailed_p(diff / se_eq, df_w);
            let p = (p_raw * m_pairs).clamp(0.0, 1.0);
            let tc = t_inv_cdf(1.0 - alpha / (2.0 * m_pairs), df_w);
            (se_eq, Some(p), tc * se_eq)
        }
        "sidak" => {
            if se_eq <= 1e-15 {
                return (se_eq, Some(1.0), 0.0);
            }
            let p_raw = t_two_tailed_p(diff / se_eq, df_w);
            let p = (1.0 - (1.0 - p_raw).powf(m_pairs)).clamp(0.0, 1.0);
            let alpha_s = 1.0 - (1.0 - alpha).powf(1.0 / m_pairs.max(1.0));
            let tc = t_inv_cdf(1.0 - 0.5 * alpha_s, df_w);
            (se_eq, Some(p), tc * se_eq)
        }
        "scheffe" => {
            if se_eq <= 1e-15 {
                return (se_eq, Some(1.0), 0.0);
            }
            let df1 = (k - 1) as f64;
            let f_ij = (diff * diff) / (df1 * se_eq * se_eq);
            let p = f_upper_p(f_ij, df1, df_w);
            let f_crit = f_inv_cdf(1.0 - alpha, df1, df_w);
            (se_eq, Some(p), (df1 * f_crit).sqrt() * se_eq)
        }
        "lsd" => {
            if se_eq <= 1e-15 {
                return (se_eq, Some(1.0), 0.0);
            }
            let p = t_two_tailed_p(diff / se_eq, df_w);
            let tc = t_inv_cdf(1.0 - 0.5 * alpha, df_w);
            (se_eq, Some(p), tc * se_eq)
        }
        "gabriel" => {
            let se_g =
                ms_w.max(0.0).sqrt() * (1.0 / (2.0 * gi.n).sqrt() + 1.0 / (2.0 * gj.n).sqrt());
            if se_g <= 1e-15 {
                return (se_eq, Some(1.0), 0.0);
            }
            let p_raw = t_two_tailed_p(diff / se_g, df_w);
            let p = (1.0 - (1.0 - p_raw).powf(m_pairs)).clamp(0.0, 1.0);
            let alpha_s = 1.0 - (1.0 - alpha).powf(1.0 / m_pairs.max(1.0));
            let tc = t_inv_cdf(1.0 - 0.5 * alpha_s, df_w);
            (se_eq, Some(p), tc * se_g)
        }
        "hochberg" => {
            if se_eq <= 1e-15 {
                return (se_eq, Some(1.0), 0.0);
            }
            let p_raw = t_two_tailed_p(diff / se_eq, df_w);
            let p = (1.0 - (1.0 - p_raw).powf(m_pairs)).clamp(0.0, 1.0);
            let alpha_s = 1.0 - (1.0 - alpha).powf(1.0 / m_pairs.max(1.0));
            let tc = t_inv_cdf(1.0 - 0.5 * alpha_s, df_w);
            (se_eq, Some(p), tc * se_eq)
        }
        "games_howell" => {
            if se_uneq <= 1e-15 {
                return (se_uneq, Some(1.0), 0.0);
            }
            let q = std::f64::consts::SQRT_2 * diff / se_uneq;
            let p = studentized_range_p(q, k, df_uneq);
            let q_crit = studentized_range_crit(alpha, k, df_uneq);
            (
                se_uneq,
                Some(p),
                q_crit * se_uneq / std::f64::consts::SQRT_2,
            )
        }
        "tamhane" | "dunnett_t3" => {
            if se_uneq <= 1e-15 {
                return (se_uneq, Some(1.0), 0.0);
            }
            let p_raw = t_two_tailed_p(diff / se_uneq, df_uneq);
            let p = (1.0 - (1.0 - p_raw).powf(m_pairs)).clamp(0.0, 1.0);
            let alpha_s = 1.0 - (1.0 - alpha).powf(1.0 / m_pairs.max(1.0));
            let tc = t_inv_cdf(1.0 - 0.5 * alpha_s, df_uneq);
            (se_uneq, Some(p), tc * se_uneq)
        }
        "dunnett_c" => {
            if se_uneq <= 1e-15 {
                return (se_uneq, None, 0.0);
            }
            let qi = studentized_range_crit(alpha, k, (gi.n - 1.0).max(1.0));
            let qj = studentized_range_crit(alpha, k, (gj.n - 1.0).max(1.0));
            let q_star = (qi * a_i + qj * a_j) / (a_i + a_j).max(1e-18);
            let half = q_star * se_uneq / std::f64::consts::SQRT_2;
            (se_uneq, None, half)
        }
        _ => (se_eq, None, 0.0),
    }
}

fn build_homogeneous_subsets_table(
    groups: &[AnovaGroup],
    method: &str,
    ms_w: f64,
    df_w: f64,
    alpha: f64,
    title: &str,
) -> StatResult<PivotTable> {
    let mut order: Vec<usize> = (0..groups.len()).collect();
    order.sort_by(|&a, &b| groups[a].mean.total_cmp(&groups[b].mean));

    let k = groups.len();
    let harmonic_n = (k as f64) / groups.iter().map(|g| 1.0 / g.n.max(1.0)).sum::<f64>();
    let se_h = (ms_w / harmonic_n).max(0.0).sqrt();

    // Maximal homogeneous intervals [lo..=hi]
    let mut subsets: Vec<(usize, usize)> = Vec::new();
    for lo in 0..k {
        let mut best_hi = lo;
        for hi in (lo + 1)..k {
            let span = hi - lo + 1;
            let eff_alpha = if method == "duncan" {
                1.0 - (1.0 - alpha).powi((span - 1) as i32)
            } else {
                alpha
            };
            let q_crit = studentized_range_crit(eff_alpha, span, df_w);
            let range_val = groups[order[hi]].mean - groups[order[lo]].mean;
            if range_val <= q_crit * se_h + 1e-12 {
                best_hi = hi;
            } else {
                break;
            }
        }
        // Only add if not completely contained in previous subset
        if !subsets.iter().any(|&(a, b)| a <= lo && best_hi <= b) {
            subsets.push((lo, best_hi));
        }
    }

    let n_sub = subsets.len().max(1);
    let mut col_labels = vec!["N".to_string()];
    for s in 0..n_sub {
        col_labels.push(format!("Subset {}", s + 1));
    }

    let mut row_labels = Vec::with_capacity(k);
    let mut matrix = Vec::with_capacity(k);
    for (pos, &g_idx) in order.iter().enumerate() {
        let g = &groups[g_idx];
        row_labels.push(g.label.clone());
        let mut row = vec![cell_num(g.n, 0)];
        for &(lo, hi) in &subsets {
            if pos >= lo && pos <= hi {
                row.push(cell_num(g.mean, 4));
            } else {
                row.push(CellValue::Empty);
            }
        }
        matrix.push(row);
    }

    let mut tbl = PivotTable::new_simple_2d(
        title,
        "Group",
        row_labels,
        "Subsets for alpha",
        col_labels,
        matrix,
    )?;
    tbl.style = TableStylePreset::ApaStyle;
    tbl.add_footnote(
        "a",
        format!("Uses Harmonic Mean Sample Size = {harmonic_n:.3}."),
    );
    Ok(tbl)
}
