//! Nonparametric Tests procedures (`stat-base`):
//!
//! - `base.npar_one_sample`: Chi-Square GoF, Binomial Exact, Runs Test, One-Sample KS (Normal, Uniform, Poisson, Exponential)
//! - `base.npar_independent`: Mann-Whitney U (tie-corrected + exact for N<=40), 2-Sample KS-Z,
//!   Kruskal-Wallis H + Dunn-Bonferroni post-hoc, Mood's Median Test, Jonckheere-Terpstra
//! - `base.npar_related`: Wilcoxon Signed-Rank, Sign Test, McNemar (exact binomial / continuity-corrected Chi2),
//!   Friedman Chi2 + pairwise Bonferroni post-hoc, Kendall's W, Cochran's Q

use indexmap::IndexMap;
use stat_core::prelude::{
    CellValue, Dataset, ExecutionContext, OutputItem, PivotTable, ProcedureCategory,
    ProcedureMetadata, ProcedureOutput, ProcedureParams, StatError, StatResult,
    StatisticalProcedure, TableStylePreset,
};
use statrs::function::gamma::ln_gamma;

use crate::common::{
    average_ranks_with_ties, binomial_pmf, cell_int, cell_num, cell_opt_num, cell_opt_p, cell_p,
    check_cancelled, chi2_upper_p, extract_category_column, extract_listwise_matrix,
    extract_paired_values, extract_weighted_values, extract_weights, include_user_missing,
    normal_cdf, partition_dataset, require_any_vars, require_numeric_vars, sorted_weighted_values,
    spss_haverage_quantile, title_with_split, unweighted_moments, var_display_name,
    CategorySortKey,
};

// ===========================================================================
// 1. base.npar_one_sample
// ===========================================================================

/// SPSS One-Sample Nonparametric Tests (Chi-Square GoF, Binomial, Runs, 1-Sample KS).
pub struct NparOneSampleProcedure;

impl StatisticalProcedure for NparOneSampleProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "base.npar_one_sample".into(),
            name: "One-Sample Nonparametric Tests".into(),
            category: ProcedureCategory::NonparametricTests,
            description: "Chi-Square goodness-of-fit, exact Binomial, Wald-Wolfowitz Runs, and One-Sample Kolmogorov-Smirnov tests.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let vars = params.require_string_list("variables", true)?;
        let test = params
            .get_string("test")
            .unwrap_or("chi_square")
            .to_ascii_lowercase();
        if test == "chi_square" || test == "binomial" {
            require_any_vars(dataset, vars)
        } else {
            require_numeric_vars(dataset, vars)
        }
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let vars = params.require_string_list("variables", true)?.to_vec();
        let test = params
            .get_string("test")
            .unwrap_or("chi_square")
            .to_ascii_lowercase();
        let test_prop = params
            .get_f64("test_proportion")
            .unwrap_or(0.5)
            .clamp(0.001, 0.999);
        let cut_point = params.get_f64("cut_point");
        let runs_cut = params
            .get_string("runs_cut")
            .unwrap_or("median")
            .to_ascii_lowercase();
        let ks_dist = params
            .get_string("distribution")
            .unwrap_or("normal")
            .to_ascii_lowercase();
        let inc_um = include_user_missing(ctx);

        let partitions = partition_dataset(dataset)?;
        let weights = extract_weights(dataset)?;

        let mut output =
            ProcedureOutput::new("base.npar_one_sample", "One-Sample Nonparametric Tests");
        output.push_item(OutputItem::Title(format!(
            "Nonparametric Tests — One Sample ({test})"
        )));

        for split in &partitions {
            check_cancelled(ctx)?;
            match test.as_str() {
                "binomial" => {
                    let mut rows = Vec::new();
                    let mut mat = Vec::new();
                    for var in &vars {
                        let meta = dataset.require_variable(var)?;
                        let (n1, n2, g1_lbl, g2_lbl) = if meta.var_type.is_numeric() {
                            let col = dataset.extract_valid_f64(var, inc_um, false)?;
                            let vals: Vec<f64> =
                                extract_weighted_values(&col, &weights, &split.row_indices)
                                    .into_iter()
                                    .map(|(x, _)| x)
                                    .collect();
                            if let Some(cp) = cut_point {
                                let c1 = vals.iter().filter(|&&x| x <= cp).count();
                                let c2 = vals.len() - c1;
                                (c1, c2, format!("<= {cp}"), format!("> {cp}"))
                            } else {
                                // First distinct value vs rest
                                let mut distinct: Vec<f64> = Vec::new();
                                for &v in &vals {
                                    if !distinct.iter().any(|x| (x - v).abs() <= 1e-12) {
                                        distinct.push(v);
                                    }
                                }
                                distinct.sort_by(|a, b| a.total_cmp(b));
                                let first = distinct.first().copied().unwrap_or(0.0);
                                let c1 =
                                    vals.iter().filter(|&&x| (x - first).abs() <= 1e-12).count();
                                let c2 = vals.len() - c1;
                                let l1 = meta
                                    .value_labels
                                    .get_f64(first)
                                    .map(str::to_string)
                                    .unwrap_or_else(|| format!("{first}"));
                                let l2 = distinct
                                    .get(1)
                                    .map(|&v| {
                                        meta.value_labels
                                            .get_f64(v)
                                            .map(str::to_string)
                                            .unwrap_or_else(|| format!("{v}"))
                                    })
                                    .unwrap_or_else(|| "Other".into());
                                (c1, c2, l1, l2)
                            }
                        } else {
                            let col = extract_category_column(dataset, var, inc_um)?;
                            let mut counts: IndexMap<String, usize> = IndexMap::new();
                            for &r in &split.row_indices {
                                if let Some((_, lbl)) = col.get(r).and_then(|x| x.as_ref()) {
                                    *counts.entry(lbl.clone()).or_insert(0) += 1;
                                }
                            }
                            let mut it = counts.into_iter();
                            let (l1, c1) = it.next().unwrap_or(("Group 1".into(), 0));
                            let (l2, c2) = it.next().unwrap_or(("Group 2".into(), 0));
                            (c1, c2, l1, l2)
                        };

                        let n = n1 + n2;
                        let obs_p = if n > 0 {
                            (n1 as f64) / (n as f64)
                        } else {
                            f64::NAN
                        };
                        let p_exact = binomial_two_sided_p(n, n1, test_prop);
                        rows.push(format!("{var}: {g1_lbl} vs {g2_lbl}"));
                        mat.push(vec![
                            cell_int(n1 as i64),
                            cell_int(n as i64),
                            cell_num(obs_p, 3),
                            cell_num(test_prop, 3),
                            cell_opt_p(p_exact),
                        ]);
                    }
                    let mut tbl = PivotTable::new_simple_2d(
                        title_with_split("Binomial Test", split),
                        "Variable",
                        rows,
                        "Statistics",
                        vec![
                            "Group 1 N".into(),
                            "Total N".into(),
                            "Observed Prop.".into(),
                            "Test Prop.".into(),
                            "Exact Sig. (2-tailed)".into(),
                        ],
                        mat,
                    )?;
                    tbl.style = TableStylePreset::ApaStyle;
                    output.push_item(OutputItem::PivotTable(tbl));
                }

                "runs" => {
                    let mut rows = Vec::new();
                    let mut mat = Vec::new();
                    for var in &vars {
                        let col = dataset.extract_valid_f64(var, inc_um, false)?;
                        let vals: Vec<f64> =
                            extract_weighted_values(&col, &weights, &split.row_indices)
                                .into_iter()
                                .map(|(x, _)| x)
                                .collect();
                        if vals.len() < 2 {
                            continue;
                        }
                        let m = unweighted_moments(&vals);
                        let sorted = sorted_weighted_values(
                            &vals.iter().map(|&x| (x, 1.0)).collect::<Vec<_>>(),
                        );
                        let cut = if let Some(cp) = cut_point {
                            cp
                        } else if runs_cut == "mean" {
                            m.mean.unwrap_or(0.0)
                        } else {
                            spss_haverage_quantile(&sorted, 0.5).unwrap_or(0.0)
                        };

                        let signs: Vec<bool> = vals.iter().map(|&x| x >= cut).collect();
                        let n1 = signs.iter().filter(|&&b| !b).count() as f64;
                        let n2 = signs.iter().filter(|&&b| b).count() as f64;
                        let n = n1 + n2;
                        let mut runs = 1usize;
                        for w in signs.windows(2) {
                            if w[0] != w[1] {
                                runs += 1;
                            }
                        }
                        let (z_opt, p_opt) = if n1 > 0.0 && n2 > 0.0 && n > 1.0 {
                            let mu = 1.0 + (2.0 * n1 * n2) / n;
                            let var = (2.0 * n1 * n2 * (2.0 * n1 * n2 - n)) / (n * n * (n - 1.0));
                            if var > 1e-15 {
                                let z = (runs as f64 - mu) / var.sqrt();
                                let p = 2.0 * (1.0 - normal_cdf(z.abs()));
                                (Some(z), Some(p))
                            } else {
                                (None, None)
                            }
                        } else {
                            (None, None)
                        };

                        rows.push(var_display_name(dataset, var));
                        mat.push(vec![
                            cell_num(cut, 4),
                            cell_num(n1, 0),
                            cell_num(n2, 0),
                            cell_num(n, 0),
                            cell_int(runs as i64),
                            cell_opt_num(z_opt, 3),
                            cell_opt_p(p_opt),
                        ]);
                    }
                    let mut tbl = PivotTable::new_simple_2d(
                        title_with_split("Runs Test", split),
                        "Variable",
                        rows,
                        "Statistics",
                        vec![
                            "Test Value".into(),
                            "Cases < Test Value".into(),
                            "Cases >= Test Value".into(),
                            "Total Cases".into(),
                            "Number of Runs".into(),
                            "Z".into(),
                            "Asymp. Sig. (2-tailed)".into(),
                        ],
                        mat,
                    )?;
                    tbl.style = TableStylePreset::ApaStyle;
                    output.push_item(OutputItem::PivotTable(tbl));
                }

                "ks" | "kolmogorov_smirnov" => {
                    let mut rows = Vec::new();
                    let mut mat = Vec::new();
                    for var in &vars {
                        let col = dataset.extract_valid_f64(var, inc_um, false)?;
                        let mut vals: Vec<f64> =
                            extract_weighted_values(&col, &weights, &split.row_indices)
                                .into_iter()
                                .map(|(x, _)| x)
                                .collect();
                        let n = vals.len();
                        if n < 2 {
                            continue;
                        }
                        vals.sort_by(|a, b| a.total_cmp(b));
                        let m = unweighted_moments(&vals);
                        let nf = n as f64;
                        let mut d_pos = 0.0_f64;
                        let mut d_neg = 0.0_f64;
                        for (i, &x) in vals.iter().enumerate() {
                            let cdf = match ks_dist.as_str() {
                                "uniform" => {
                                    let lo = m.min.unwrap_or(0.0);
                                    let rng = m.range.unwrap_or(1.0).max(1e-15);
                                    ((x - lo) / rng).clamp(0.0, 1.0)
                                }
                                "exponential" => {
                                    let mu = m.mean.unwrap_or(1.0).max(1e-15);
                                    if x <= 0.0 {
                                        0.0
                                    } else {
                                        1.0 - (-x / mu).exp()
                                    }
                                }
                                "poisson" => {
                                    let lam = m.mean.unwrap_or(1.0).max(1e-9);
                                    poisson_cdf(x.floor() as i64, lam)
                                }
                                _ => {
                                    let mu = m.mean.unwrap_or(0.0);
                                    let sd = m.std_dev.unwrap_or(1.0).max(1e-15);
                                    normal_cdf((x - mu) / sd)
                                }
                            };
                            d_pos = d_pos.max(((i + 1) as f64) / nf - cdf);
                            d_neg = d_neg.max(cdf - (i as f64) / nf);
                        }
                        let d_abs = d_pos.max(d_neg);
                        let z = d_abs * nf.sqrt();
                        let p = ks_asymptotic_p(z);
                        rows.push(var_display_name(dataset, var));
                        mat.push(vec![
                            cell_int(n as i64),
                            cell_num(d_abs, 4),
                            cell_num(d_pos, 4),
                            cell_num(-d_neg, 4),
                            cell_num(z, 3),
                            cell_p(p),
                        ]);
                    }
                    let mut tbl = PivotTable::new_simple_2d(
                        title_with_split(
                            &format!("One-Sample Kolmogorov-Smirnov Test ({ks_dist})"),
                            split,
                        ),
                        "Variable",
                        rows,
                        "Statistics",
                        vec![
                            "N".into(),
                            "Absolute D".into(),
                            "Positive".into(),
                            "Negative".into(),
                            "Test Statistic Z".into(),
                            "Asymp. Sig. (2-tailed)".into(),
                        ],
                        mat,
                    )?;
                    tbl.style = TableStylePreset::ApaStyle;
                    output.push_item(OutputItem::PivotTable(tbl));
                }

                _ => {
                    // Chi-Square Goodness-of-Fit
                    let mut summary_rows = Vec::new();
                    let mut summary_mat = Vec::new();
                    for var in &vars {
                        let col = extract_category_column(dataset, var, inc_um)?;
                        let mut counts: IndexMap<CategorySortKey, (String, f64)> = IndexMap::new();
                        for &r in &split.row_indices {
                            if let Some((sk, lbl)) = col.get(r).and_then(|x| x.as_ref()) {
                                counts
                                    .entry(sk.clone())
                                    .or_insert_with(|| (lbl.clone(), 0.0))
                                    .1 += 1.0;
                            }
                        }
                        let mut entries: Vec<(CategorySortKey, String, f64)> =
                            counts.into_iter().map(|(k, (l, c))| (k, l, c)).collect();
                        entries.sort_by(|a, b| a.0.cmp(&b.0));

                        let k = entries.len();
                        let total: f64 = entries.iter().map(|(_, _, c)| *c).sum();
                        if k < 2 || total <= 0.0 {
                            continue;
                        }
                        let expected = total / (k as f64);
                        let mut chi2 = 0.0;
                        let mut freq_rows = Vec::new();
                        let mut freq_mat = Vec::new();
                        for (_, lbl, obs) in &entries {
                            chi2 += (obs - expected).powi(2) / expected;
                            freq_rows.push(lbl.clone());
                            freq_mat.push(vec![
                                cell_num(*obs, 0),
                                cell_num(expected, 1),
                                cell_num(obs - expected, 1),
                            ]);
                        }
                        freq_rows.push("Total".into());
                        freq_mat.push(vec![cell_num(total, 0), CellValue::Empty, CellValue::Empty]);

                        let mut f_tbl = PivotTable::new_simple_2d(
                            title_with_split(&format!("Frequencies — {var}"), split),
                            "Category",
                            freq_rows,
                            "Counts",
                            vec!["Observed N".into(), "Expected N".into(), "Residual".into()],
                            freq_mat,
                        )?;
                        f_tbl.style = TableStylePreset::ApaStyle;
                        output.push_item(OutputItem::PivotTable(f_tbl));

                        let df = (k - 1) as f64;
                        summary_rows.push(var_display_name(dataset, var));
                        summary_mat.push(vec![
                            cell_num(chi2, 3),
                            cell_num(df, 0),
                            cell_p(chi2_upper_p(chi2, df)),
                        ]);
                    }
                    if !summary_rows.is_empty() {
                        let mut tbl = PivotTable::new_simple_2d(
                            title_with_split("Test Statistics (Chi-Square)", split),
                            "Variable",
                            summary_rows,
                            "Statistics",
                            vec!["Chi-Square".into(), "df".into(), "Asymp. Sig.".into()],
                            summary_mat,
                        )?;
                        tbl.style = TableStylePreset::ApaStyle;
                        output.push_item(OutputItem::PivotTable(tbl));
                    }
                }
            }
        }

        Ok(output)
    }
}

fn binomial_two_sided_p(n: usize, k: usize, p: f64) -> Option<f64> {
    if n == 0 {
        return None;
    }
    if n > 2000 {
        // Normal approximation with continuity correction for huge N
        let mu = (n as f64) * p;
        let sd = ((n as f64) * p * (1.0 - p)).sqrt();
        if sd <= 1e-12 {
            return Some(1.0);
        }
        let z = (((k as f64) - mu).abs() - 0.5).max(0.0) / sd;
        return Some((2.0 * (1.0 - normal_cdf(z))).clamp(0.0, 1.0));
    }
    let pk = binomial_pmf(n, k, p);
    let mut sum = 0.0;
    for i in 0..=n {
        let pi = binomial_pmf(n, i, p);
        if pi <= pk * (1.0 + 1e-12) {
            sum += pi;
        }
    }
    Some(sum.clamp(0.0, 1.0))
}

fn poisson_cdf(k: i64, lambda: f64) -> f64 {
    if k < 0 {
        return 0.0;
    }
    let k_cap = (k as usize).min(1000);
    let mut sum = 0.0;
    for i in 0..=k_cap {
        let lp = -lambda + (i as f64) * lambda.ln() - ln_gamma((i + 1) as f64);
        sum += lp.exp();
    }
    sum.clamp(0.0, 1.0)
}

/// Kolmogorov-Smirnov asymptotic two-sided p-value (Kolmogorov distribution series).
pub fn ks_asymptotic_p(z: f64) -> f64 {
    if !z.is_finite() || z <= 0.0 {
        return 1.0;
    }
    if z < 0.27 {
        return 1.0;
    }
    if z > 4.0 {
        return 0.0;
    }
    let mut sum = 0.0;
    for k in 1..=100 {
        let kf = k as f64;
        let term = (-2.0 * kf * kf * z * z).exp();
        if k % 2 == 1 {
            sum += term;
        } else {
            sum -= term;
        }
        if term < 1e-15 {
            break;
        }
    }
    (2.0 * sum).clamp(0.0, 1.0)
}

// ===========================================================================
// 2. base.npar_independent
// ===========================================================================

/// SPSS Independent-Samples Nonparametric Tests:
/// Mann-Whitney U (tie-corrected + exact for N<=40), 2-Sample KS-Z,
/// Kruskal-Wallis H (+ Dunn-Bonferroni post-hoc), Mood's Median Test, Jonckheere-Terpstra.
pub struct NparIndependentProcedure;

impl StatisticalProcedure for NparIndependentProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "base.npar_independent".into(),
            name: "Independent-Samples Nonparametric Tests".into(),
            category: ProcedureCategory::NonparametricTests,
            description: "Mann-Whitney U, 2-Sample KS, Kruskal-Wallis H (+ Dunn post-hoc), Mood's Median, and Jonckheere-Terpstra.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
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
        let test = params
            .get_string("test")
            .unwrap_or("mann_whitney")
            .to_ascii_lowercase();
        let post_hoc = params.get_bool("post_hoc").unwrap_or(true);
        let inc_um = include_user_missing(ctx);

        let g_col = extract_category_column(dataset, &gvar, inc_um)?;
        let partitions = partition_dataset(dataset)?;
        let weights = extract_weights(dataset)?;

        let mut output = ProcedureOutput::new(
            "base.npar_independent",
            "Independent-Samples Nonparametric Tests",
        );
        output.push_item(OutputItem::Title(format!(
            "Nonparametric Tests — Independent Samples ({test})"
        )));

        for split in &partitions {
            check_cancelled(ctx)?;

            for tv in &test_vars {
                check_cancelled(ctx)?;
                let col = dataset.extract_valid_f64(tv, inc_um, false)?;
                let tv_lbl = var_display_name(dataset, tv);

                let mut map: IndexMap<CategorySortKey, (String, Vec<f64>)> = IndexMap::new();
                for &r in &split.row_indices {
                    if weights.get(r).copied().unwrap_or(0.0) <= 0.0 {
                        continue;
                    }
                    if let (Some((gk, gl)), Some(Some(v))) =
                        (g_col.get(r).and_then(|x| x.as_ref()), col.get(r))
                    {
                        if v.is_finite() {
                            map.entry(gk.clone())
                                .or_insert_with(|| (gl.clone(), Vec::new()))
                                .1
                                .push(*v);
                        }
                    }
                }
                let mut groups: Vec<(CategorySortKey, String, Vec<f64>)> =
                    map.into_iter().map(|(k, (l, v))| (k, l, v)).collect();
                groups.sort_by(|a, b| a.0.cmp(&b.0));

                if groups.len() < 2 {
                    output.push_item(OutputItem::Warning(format!(
                        "{tv} by {gvar}: fewer than 2 non-empty groups."
                    )));
                    continue;
                }

                match test.as_str() {
                    "mann_whitney" => {
                        let (_, ref l1, ref g1) = groups[0];
                        let (_, ref l2, ref g2) = groups[1];
                        let mw = compute_mann_whitney(g1, g2);

                        let mut r_tbl = PivotTable::new_simple_2d(
                            title_with_split(&format!("Ranks — {tv_lbl}"), split),
                            &gvar,
                            vec![l1.clone(), l2.clone(), "Total".into()],
                            "Rank Statistics",
                            vec!["N".into(), "Mean Rank".into(), "Sum of Ranks".into()],
                            vec![
                                vec![
                                    cell_int(g1.len() as i64),
                                    cell_num(mw.mean_rank_1, 2),
                                    cell_num(mw.sum_rank_1, 2),
                                ],
                                vec![
                                    cell_int(g2.len() as i64),
                                    cell_num(mw.mean_rank_2, 2),
                                    cell_num(mw.sum_rank_2, 2),
                                ],
                                vec![
                                    cell_int((g1.len() + g2.len()) as i64),
                                    CellValue::Empty,
                                    CellValue::Empty,
                                ],
                            ],
                        )?;
                        r_tbl.style = TableStylePreset::ApaStyle;
                        output.push_item(OutputItem::PivotTable(r_tbl));

                        let mut t_tbl = PivotTable::new_simple_2d(
                            title_with_split(
                                &format!("Test Statistics (Mann-Whitney U) — {tv_lbl}"),
                                split,
                            ),
                            "Statistic",
                            vec![
                                "Mann-Whitney U".into(),
                                "Wilcoxon W".into(),
                                "Z".into(),
                                "Asymp. Sig. (2-tailed)".into(),
                                "Exact Sig. [2*(1-tailed Sig.)]".into(),
                            ],
                            "Value",
                            vec![tv.clone()],
                            vec![
                                vec![cell_num(mw.u, 3)],
                                vec![cell_num(mw.wilcoxon_w, 3)],
                                vec![cell_opt_num(mw.z, 3)],
                                vec![cell_opt_p(mw.p_asymp)],
                                vec![cell_opt_p(mw.p_exact)],
                            ],
                        )?;
                        t_tbl.style = TableStylePreset::ApaStyle;
                        output.push_item(OutputItem::PivotTable(t_tbl));
                    }

                    "ks" | "two_sample_ks" => {
                        let (_, ref l1, ref g1) = groups[0];
                        let (_, ref l2, ref g2) = groups[1];
                        let (d_abs, d_pos, d_neg, z, p) = two_sample_ks(g1, g2);
                        let mut tbl = PivotTable::new_simple_2d(
                            title_with_split(
                                &format!(
                                    "Two-Sample Kolmogorov-Smirnov Test ({l1} vs {l2}) — {tv_lbl}"
                                ),
                                split,
                            ),
                            "Statistic",
                            vec![
                                "Most Extreme Differences — Absolute".into(),
                                "Most Extreme Differences — Positive".into(),
                                "Most Extreme Differences — Negative".into(),
                                "Kolmogorov-Smirnov Z".into(),
                                "Asymp. Sig. (2-tailed)".into(),
                            ],
                            "Value",
                            vec![tv.clone()],
                            vec![
                                vec![cell_num(d_abs, 4)],
                                vec![cell_num(d_pos, 4)],
                                vec![cell_num(d_neg, 4)],
                                vec![cell_num(z, 3)],
                                vec![cell_p(p)],
                            ],
                        )?;
                        tbl.style = TableStylePreset::ApaStyle;
                        output.push_item(OutputItem::PivotTable(tbl));
                    }

                    "median" | "mood_median" => {
                        let all: Vec<f64> = groups
                            .iter()
                            .flat_map(|(_, _, g)| g.iter().copied())
                            .collect();
                        let sorted = sorted_weighted_values(
                            &all.iter().map(|&x| (x, 1.0)).collect::<Vec<_>>(),
                        );
                        let grand_med = spss_haverage_quantile(&sorted, 0.5).unwrap_or(0.0);

                        let k = groups.len();
                        let mut obs = vec![vec![0.0_f64; k]; 2];
                        let mut f_rows = Vec::new();
                        let mut f_mat = Vec::new();
                        for (j, (_, lbl, g)) in groups.iter().enumerate() {
                            let gt = g.iter().filter(|&&x| x > grand_med).count() as f64;
                            let le = (g.len() as f64) - gt;
                            obs[0][j] = gt;
                            obs[1][j] = le;
                            f_rows.push(lbl.clone());
                            f_mat.push(vec![cell_num(gt, 0), cell_num(le, 0)]);
                        }
                        let mut freq_tbl = PivotTable::new_simple_2d(
                            title_with_split(&format!("Median Test Frequencies — {tv_lbl}"), split),
                            &gvar,
                            f_rows,
                            "Count",
                            vec!["> Median".into(), "<= Median".into()],
                            f_mat,
                        )?;
                        freq_tbl.style = TableStylePreset::ApaStyle;
                        output.push_item(OutputItem::PivotTable(freq_tbl));

                        let n = all.len() as f64;
                        let r0: f64 = obs[0].iter().sum();
                        let r1: f64 = obs[1].iter().sum();
                        let mut chi2 = 0.0;
                        for j in 0..k {
                            let cj = obs[0][j] + obs[1][j];
                            let e0 = r0 * cj / n;
                            let e1 = r1 * cj / n;
                            if e0 > 0.0 {
                                chi2 += (obs[0][j] - e0).powi(2) / e0;
                            }
                            if e1 > 0.0 {
                                chi2 += (obs[1][j] - e1).powi(2) / e1;
                            }
                        }
                        let df = (k - 1) as f64;
                        let mut t_tbl = PivotTable::new_simple_2d(
                            title_with_split(
                                &format!("Test Statistics (Median Test) — {tv_lbl}"),
                                split,
                            ),
                            "Statistic",
                            vec![
                                "N".into(),
                                "Median".into(),
                                "Chi-Square".into(),
                                "df".into(),
                                "Asymp. Sig.".into(),
                            ],
                            "Value",
                            vec![tv.clone()],
                            vec![
                                vec![cell_num(n, 0)],
                                vec![cell_num(grand_med, 4)],
                                vec![cell_num(chi2, 3)],
                                vec![cell_num(df, 0)],
                                vec![cell_p(chi2_upper_p(chi2, df))],
                            ],
                        )?;
                        t_tbl.style = TableStylePreset::ApaStyle;
                        output.push_item(OutputItem::PivotTable(t_tbl));
                    }

                    "jonckheere" | "jonckheere_terpstra" => {
                        let k = groups.len();
                        let mut j_stat = 0.0_f64;
                        for a in 0..k {
                            for b in (a + 1)..k {
                                for &xa in &groups[a].2 {
                                    for &xb in &groups[b].2 {
                                        if xb > xa + 1e-12 {
                                            j_stat += 1.0;
                                        } else if (xb - xa).abs() <= 1e-12 {
                                            j_stat += 0.5;
                                        }
                                    }
                                }
                            }
                        }
                        let ns: Vec<f64> = groups.iter().map(|g| g.2.len() as f64).collect();
                        let n: f64 = ns.iter().sum();
                        let mean_j = (n * n - ns.iter().map(|x| x * x).sum::<f64>()) / 4.0;
                        let var_j = (n * n * (2.0 * n + 3.0)
                            - ns.iter().map(|x| x * x * (2.0 * x + 3.0)).sum::<f64>())
                            / 72.0;
                        let (z, p) = if var_j > 1e-15 {
                            let zv = (j_stat - mean_j) / var_j.sqrt();
                            (Some(zv), Some(2.0 * (1.0 - normal_cdf(zv.abs()))))
                        } else {
                            (None, None)
                        };
                        let mut tbl = PivotTable::new_simple_2d(
                            title_with_split(
                                &format!("Jonckheere-Terpstra Test — {tv_lbl}"),
                                split,
                            ),
                            "Statistic",
                            vec![
                                "Number of Levels".into(),
                                "N".into(),
                                "Observed J-T Statistic".into(),
                                "Mean J-T Statistic".into(),
                                "Std. Deviation of J-T Statistic".into(),
                                "Std. J-T Statistic (Z)".into(),
                                "Asymp. Sig. (2-tailed)".into(),
                            ],
                            "Value",
                            vec![tv.clone()],
                            vec![
                                vec![cell_int(k as i64)],
                                vec![cell_num(n, 0)],
                                vec![cell_num(j_stat, 3)],
                                vec![cell_num(mean_j, 3)],
                                vec![cell_num(var_j.max(0.0).sqrt(), 3)],
                                vec![cell_opt_num(z, 3)],
                                vec![cell_opt_p(p)],
                            ],
                        )?;
                        tbl.style = TableStylePreset::ApaStyle;
                        output.push_item(OutputItem::PivotTable(tbl));
                    }

                    _ => {
                        // Kruskal-Wallis H + Dunn-Bonferroni Post-Hoc
                        let k = groups.len();
                        let mut all_vals = Vec::new();
                        let mut group_idx = Vec::new();
                        for (gi, (_, _, g)) in groups.iter().enumerate() {
                            for &v in g {
                                all_vals.push(v);
                                group_idx.push(gi);
                            }
                        }
                        let n = all_vals.len();
                        let nf = n as f64;
                        let (ranks, tie_sum) = average_ranks_with_ties(&all_vals);

                        let mut sum_r = vec![0.0_f64; k];
                        let mut cnt_g = vec![0usize; k];
                        for (idx, &gi) in group_idx.iter().enumerate() {
                            sum_r[gi] += ranks[idx];
                            cnt_g[gi] += 1;
                        }
                        let mean_r: Vec<f64> = (0..k)
                            .map(|gi| sum_r[gi] / (cnt_g[gi].max(1) as f64))
                            .collect();

                        let mut r_rows = Vec::new();
                        let mut r_mat = Vec::new();
                        for (gi, (_, lbl, _)) in groups.iter().enumerate() {
                            r_rows.push(lbl.clone());
                            r_mat.push(vec![cell_int(cnt_g[gi] as i64), cell_num(mean_r[gi], 2)]);
                        }
                        r_rows.push("Total".into());
                        r_mat.push(vec![cell_int(n as i64), CellValue::Empty]);

                        let mut r_tbl = PivotTable::new_simple_2d(
                            title_with_split(&format!("Ranks (Kruskal-Wallis) — {tv_lbl}"), split),
                            &gvar,
                            r_rows,
                            "Statistics",
                            vec!["N".into(), "Mean Rank".into()],
                            r_mat,
                        )?;
                        r_tbl.style = TableStylePreset::ApaStyle;
                        output.push_item(OutputItem::PivotTable(r_tbl));

                        let h_raw = (12.0 / (nf * (nf + 1.0)))
                            * (0..k)
                                .map(|gi| (sum_r[gi] * sum_r[gi]) / (cnt_g[gi] as f64))
                                .sum::<f64>()
                            - 3.0 * (nf + 1.0);
                        let tie_factor = 1.0 - tie_sum / (nf * nf * nf - nf).max(1.0);
                        let h = if tie_factor > 1e-12 {
                            h_raw / tie_factor
                        } else {
                            h_raw
                        };
                        let df = (k - 1) as f64;
                        let p = chi2_upper_p(h.max(0.0), df);

                        let mut t_tbl = PivotTable::new_simple_2d(
                            title_with_split(
                                &format!("Test Statistics (Kruskal-Wallis) — {tv_lbl}"),
                                split,
                            ),
                            "Statistic",
                            vec!["Kruskal-Wallis H".into(), "df".into(), "Asymp. Sig.".into()],
                            "Value",
                            vec![tv.clone()],
                            vec![
                                vec![cell_num(h.max(0.0), 3)],
                                vec![cell_num(df, 0)],
                                vec![cell_p(p)],
                            ],
                        )?;
                        t_tbl.style = TableStylePreset::ApaStyle;
                        output.push_item(OutputItem::PivotTable(t_tbl));

                        // Dunn-Bonferroni pairwise comparisons
                        if post_hoc && k >= 3 {
                            let m_pairs = (k * (k - 1) / 2) as f64;
                            let base_var =
                                (nf * (nf + 1.0) / 12.0) - tie_sum / (12.0 * (nf - 1.0).max(1.0));
                            let mut ph_rows = Vec::new();
                            let mut ph_mat = Vec::new();
                            for i in 0..k {
                                for j in (i + 1)..k {
                                    let diff = mean_r[i] - mean_r[j];
                                    let se = (base_var
                                        * (1.0 / (cnt_g[i] as f64) + 1.0 / (cnt_g[j] as f64)))
                                        .max(0.0)
                                        .sqrt();
                                    let (z, p_raw, p_adj) = if se > 1e-15 {
                                        let zv = diff / se;
                                        let pr =
                                            (2.0 * (1.0 - normal_cdf(zv.abs()))).clamp(0.0, 1.0);
                                        (Some(zv), Some(pr), Some((pr * m_pairs).min(1.0)))
                                    } else {
                                        (None, None, None)
                                    };
                                    ph_rows.push(format!("{} - {}", groups[i].1, groups[j].1));
                                    ph_mat.push(vec![
                                        cell_num(diff, 3),
                                        cell_num(se, 3),
                                        cell_opt_num(z, 3),
                                        cell_opt_p(p_raw),
                                        cell_opt_p(p_adj),
                                    ]);
                                }
                            }
                            let mut ph_tbl = PivotTable::new_simple_2d(
                                title_with_split(
                                    &format!("Pairwise Comparisons (Dunn-Bonferroni) — {tv_lbl}"),
                                    split,
                                ),
                                "Sample 1 - Sample 2",
                                ph_rows,
                                "Statistics",
                                vec![
                                    "Test Statistic".into(),
                                    "Std. Error".into(),
                                    "Std. Test Statistic (Z)".into(),
                                    "Sig.".into(),
                                    "Adj. Sig. (Bonferroni)".into(),
                                ],
                                ph_mat,
                            )?;
                            ph_tbl.style = TableStylePreset::ApaStyle;
                            output.push_item(OutputItem::PivotTable(ph_tbl));
                        }
                    }
                }
            }
        }

        Ok(output)
    }
}

/// Mann-Whitney U result struct.
pub struct MannWhitneyResult {
    pub u: f64,
    pub wilcoxon_w: f64,
    pub mean_rank_1: f64,
    pub mean_rank_2: f64,
    pub sum_rank_1: f64,
    pub sum_rank_2: f64,
    pub z: Option<f64>,
    pub p_asymp: Option<f64>,
    pub p_exact: Option<f64>,
}

/// Computes tie-corrected Mann-Whitney U (with exact DP p-value when untied & $N \le 40$).
pub fn compute_mann_whitney(g1: &[f64], g2: &[f64]) -> MannWhitneyResult {
    let n1 = g1.len();
    let n2 = g2.len();
    let n = n1 + n2;
    let mut all = Vec::with_capacity(n);
    all.extend_from_slice(g1);
    all.extend_from_slice(g2);

    let (ranks, tie_sum) = average_ranks_with_ties(&all);
    let r1: f64 = ranks[..n1].iter().sum();
    let r2: f64 = ranks[n1..].iter().sum();

    let n1f = n1 as f64;
    let n2f = n2 as f64;
    let nf = n as f64;

    let u1 = n1f * n2f + n1f * (n1f + 1.0) / 2.0 - r1;
    let u2 = n1f * n2f - u1;
    let (u, w) = if u1 <= u2 { (u1, r1) } else { (u2, r2) };

    let mu = 0.5 * n1f * n2f;
    let var_u = (n1f * n2f / 12.0) * ((nf + 1.0) - tie_sum / (nf * (nf - 1.0)).max(1.0));
    let (z, p_asymp) = if var_u > 1e-15 {
        let zv = (u - mu) / var_u.sqrt();
        (
            Some(zv),
            Some((2.0 * (1.0 - normal_cdf(zv.abs()))).clamp(0.0, 1.0)),
        )
    } else {
        (None, None)
    };

    // Exact DP p-value for small untied samples (N <= 40)
    let p_exact = if n <= 40 && tie_sum == 0.0 && n1 > 0 && n2 > 0 {
        let u_int = u.round() as usize;
        Some(mann_whitney_exact_p(n1, n2, u_int))
    } else {
        None
    };

    MannWhitneyResult {
        u,
        wilcoxon_w: w,
        mean_rank_1: r1 / n1f.max(1.0),
        mean_rank_2: r2 / n2f.max(1.0),
        sum_rank_1: r1,
        sum_rank_2: r2,
        z,
        p_asymp,
        p_exact,
    }
}

fn mann_whitney_exact_p(n1: usize, n2: usize, u_obs: usize) -> f64 {
    // DP over ways(i, j, u) = number of orderings of i items from G1 and j from G2 with U = u
    let max_u = n1 * n2;
    let mut dp = vec![vec![0.0_f64; max_u + 1]; n1 + 1];
    dp[0][0] = 1.0;
    for total in 1..=(n1 + n2) {
        let mut next = vec![vec![0.0_f64; max_u + 1]; n1 + 1];
        for i in 0..=n1.min(total) {
            let j = total - i;
            if j > n2 {
                continue;
            }
            // Place item from G1 (adds j to U)
            if i > 0 {
                for u in j..=max_u {
                    next[i][u] += dp[i - 1][u - j];
                }
            }
            // Place item from G2 (adds 0 to U)
            if j > 0 {
                for u in 0..=max_u {
                    next[i][u] += dp[i][u];
                }
            }
        }
        dp = next;
    }
    let total_ways: f64 = dp[n1].iter().sum();
    if total_ways <= 0.0 {
        return 1.0;
    }
    let tail: f64 = dp[n1].iter().take(u_obs + 1).sum();
    (2.0 * tail / total_ways).clamp(0.0, 1.0)
}

fn two_sample_ks(g1: &[f64], g2: &[f64]) -> (f64, f64, f64, f64, f64) {
    let mut s1 = g1.to_vec();
    let mut s2 = g2.to_vec();
    s1.sort_by(|a, b| a.total_cmp(b));
    s2.sort_by(|a, b| a.total_cmp(b));
    let n1 = s1.len() as f64;
    let n2 = s2.len() as f64;
    let mut i = 0;
    let mut j = 0;
    let mut d_pos = 0.0_f64;
    let mut d_neg = 0.0_f64;
    while i < s1.len() || j < s2.len() {
        let v = if i < s1.len() && j < s2.len() {
            s1[i].min(s2[j])
        } else if i < s1.len() {
            s1[i]
        } else {
            s2[j]
        };
        while i < s1.len() && s1[i] <= v {
            i += 1;
        }
        while j < s2.len() && s2[j] <= v {
            j += 1;
        }
        let diff = (i as f64) / n1 - (j as f64) / n2;
        if diff > d_pos {
            d_pos = diff;
        }
        if diff < d_neg {
            d_neg = diff;
        }
    }
    let d_abs = d_pos.max(-d_neg);
    let z = d_abs * ((n1 * n2) / (n1 + n2)).sqrt();
    let p = ks_asymptotic_p(z);
    (d_abs, d_pos, d_neg, z, p)
}

// ===========================================================================
// 3. base.npar_related
// ===========================================================================

/// SPSS Related-Samples Nonparametric Tests:
/// Wilcoxon Signed-Rank, Sign Test, McNemar, Friedman (+ pairwise post-hoc),
/// Kendall's W, and Cochran's Q.
pub struct NparRelatedProcedure;

impl StatisticalProcedure for NparRelatedProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "base.npar_related".into(),
            name: "Related-Samples Nonparametric Tests".into(),
            category: ProcedureCategory::NonparametricTests,
            description: "Wilcoxon Signed-Rank, Sign, McNemar, Friedman (+ post-hoc), Kendall's W, and Cochran's Q.".into(),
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
                reason: "at least 2 related variables are required".into(),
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
        let test = params
            .get_string("test")
            .unwrap_or("wilcoxon")
            .to_ascii_lowercase();
        let post_hoc = params.get_bool("post_hoc").unwrap_or(true);
        let inc_um = include_user_missing(ctx);

        let mut cols = Vec::with_capacity(vars.len());
        for v in &vars {
            cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }

        let partitions = partition_dataset(dataset)?;
        let weights = extract_weights(dataset)?;

        let mut output =
            ProcedureOutput::new("base.npar_related", "Related-Samples Nonparametric Tests");
        output.push_item(OutputItem::Title(format!(
            "Nonparametric Tests — Related Samples ({test})"
        )));

        for split in &partitions {
            check_cancelled(ctx)?;
            match test.as_str() {
                "wilcoxon" => {
                    let paired =
                        extract_paired_values(&cols[0], &cols[1], &weights, &split.row_indices);
                    let mut diffs_nz = Vec::new();
                    let mut n_ties = 0usize;
                    for &(x, y, _) in &paired {
                        let d = y - x;
                        if d.abs() <= 1e-12 {
                            n_ties += 1;
                        } else {
                            diffs_nz.push(d);
                        }
                    }
                    let abs_diffs: Vec<f64> = diffs_nz.iter().map(|d| d.abs()).collect();
                    let (ranks, tie_sum) = average_ranks_with_ties(&abs_diffs);

                    let mut n_neg = 0usize;
                    let mut n_pos = 0usize;
                    let mut sum_neg = 0.0;
                    let mut sum_pos = 0.0;
                    for (&d, &rk) in diffs_nz.iter().zip(&ranks) {
                        if d < 0.0 {
                            n_neg += 1;
                            sum_neg += rk;
                        } else {
                            n_pos += 1;
                            sum_pos += rk;
                        }
                    }
                    let nr = diffs_nz.len() as f64;
                    let w_min = sum_neg.min(sum_pos);
                    let mu = nr * (nr + 1.0) / 4.0;
                    let var = (nr * (nr + 1.0) * (2.0 * nr + 1.0) - 0.5 * tie_sum) / 24.0;
                    let (z, p) = if var > 1e-15 {
                        let zv = (w_min - mu) / var.sqrt();
                        (
                            Some(zv),
                            Some((2.0 * (1.0 - normal_cdf(zv.abs()))).clamp(0.0, 1.0)),
                        )
                    } else {
                        (None, None)
                    };

                    let pair_lbl = format!("{} - {}", vars[1], vars[0]);
                    let mut r_tbl = PivotTable::new_simple_2d(
                        title_with_split(
                            &format!("Ranks (Wilcoxon Signed Ranks) — {pair_lbl}"),
                            split,
                        ),
                        "Ranks",
                        vec![
                            "Negative Ranks".into(),
                            "Positive Ranks".into(),
                            "Ties".into(),
                            "Total".into(),
                        ],
                        "Statistics",
                        vec!["N".into(), "Mean Rank".into(), "Sum of Ranks".into()],
                        vec![
                            vec![
                                cell_int(n_neg as i64),
                                cell_num(
                                    if n_neg > 0 {
                                        sum_neg / (n_neg as f64)
                                    } else {
                                        0.0
                                    },
                                    2,
                                ),
                                cell_num(sum_neg, 2),
                            ],
                            vec![
                                cell_int(n_pos as i64),
                                cell_num(
                                    if n_pos > 0 {
                                        sum_pos / (n_pos as f64)
                                    } else {
                                        0.0
                                    },
                                    2,
                                ),
                                cell_num(sum_pos, 2),
                            ],
                            vec![cell_int(n_ties as i64), CellValue::Empty, CellValue::Empty],
                            vec![
                                cell_int(paired.len() as i64),
                                CellValue::Empty,
                                CellValue::Empty,
                            ],
                        ],
                    )?;
                    r_tbl.style = TableStylePreset::ApaStyle;
                    output.push_item(OutputItem::PivotTable(r_tbl));

                    let mut t_tbl = PivotTable::new_simple_2d(
                        title_with_split("Test Statistics (Wilcoxon Signed Ranks)", split),
                        "Statistic",
                        vec!["Z".into(), "Asymp. Sig. (2-tailed)".into()],
                        "Pair",
                        vec![pair_lbl],
                        vec![vec![cell_opt_num(z, 3)], vec![cell_opt_p(p)]],
                    )?;
                    t_tbl.style = TableStylePreset::ApaStyle;
                    output.push_item(OutputItem::PivotTable(t_tbl));
                }

                "sign" => {
                    let paired =
                        extract_paired_values(&cols[0], &cols[1], &weights, &split.row_indices);
                    let mut n_neg = 0usize;
                    let mut n_pos = 0usize;
                    let mut n_ties = 0usize;
                    for &(x, y, _) in &paired {
                        if y < x - 1e-12 {
                            n_neg += 1;
                        } else if y > x + 1e-12 {
                            n_pos += 1;
                        } else {
                            n_ties += 1;
                        }
                    }
                    let nr = n_neg + n_pos;
                    let p_exact = binomial_two_sided_p(nr, n_neg.min(n_pos), 0.5);
                    let pair_lbl = format!("{} - {}", vars[1], vars[0]);
                    let mut tbl = PivotTable::new_simple_2d(
                        title_with_split(&format!("Sign Test — {pair_lbl}"), split),
                        "Statistic",
                        vec![
                            "Negative Differences".into(),
                            "Positive Differences".into(),
                            "Ties".into(),
                            "Total".into(),
                            "Exact Sig. (2-tailed)".into(),
                        ],
                        "Value",
                        vec![pair_lbl],
                        vec![
                            vec![cell_int(n_neg as i64)],
                            vec![cell_int(n_pos as i64)],
                            vec![cell_int(n_ties as i64)],
                            vec![cell_int(paired.len() as i64)],
                            vec![cell_opt_p(p_exact)],
                        ],
                    )?;
                    tbl.style = TableStylePreset::ApaStyle;
                    output.push_item(OutputItem::PivotTable(tbl));
                }

                "mcnemar" => {
                    let paired =
                        extract_paired_values(&cols[0], &cols[1], &weights, &split.row_indices);
                    let mut vals: Vec<f64> = Vec::new();
                    for &(x, y, _) in &paired {
                        if !vals.iter().any(|v| (v - x).abs() <= 1e-12) {
                            vals.push(x);
                        }
                        if !vals.iter().any(|v| (v - y).abs() <= 1e-12) {
                            vals.push(y);
                        }
                    }
                    vals.sort_by(|a, b| a.total_cmp(b));
                    if vals.len() != 2 {
                        output.push_item(OutputItem::Warning(format!(
                            "McNemar test requires dichotomous variables (found {} distinct values).",
                            vals.len()
                        )));
                        continue;
                    }
                    let (v0, v1) = (vals[0], vals[1]);
                    let mut a = 0usize;
                    let mut b = 0usize;
                    let mut c = 0usize;
                    let mut d = 0usize;
                    for &(x, y, _) in &paired {
                        let x1 = (x - v1).abs() <= 1e-12;
                        let y1 = (y - v1).abs() <= 1e-12;
                        match (x1, y1) {
                            (false, false) => a += 1,
                            (false, true) => b += 1,
                            (true, false) => c += 1,
                            (true, true) => d += 1,
                        }
                    }
                    let discord = b + c;
                    let chi2_cc = if discord > 0 {
                        let diff = ((b as f64 - c as f64).abs() - 1.0).max(0.0);
                        Some(diff * diff / (discord as f64))
                    } else {
                        None
                    };
                    let p_exact = binomial_two_sided_p(discord, b.min(c), 0.5);

                    let mut tbl = PivotTable::new_simple_2d(
                        title_with_split(
                            &format!("McNemar Test ({} & {})", vars[0], vars[1]),
                            split,
                        ),
                        "Statistic",
                        vec![
                            format!("({v0}, {v0})"),
                            format!("({v0}, {v1})"),
                            format!("({v1}, {v0})"),
                            format!("({v1}, {v1})"),
                            "N".into(),
                            "Chi-Square (Continuity Corrected)".into(),
                            "Asymp. Sig.".into(),
                            "Exact Sig. (2-tailed)".into(),
                        ],
                        "Value",
                        vec!["Estimate".into()],
                        vec![
                            vec![cell_int(a as i64)],
                            vec![cell_int(b as i64)],
                            vec![cell_int(c as i64)],
                            vec![cell_int(d as i64)],
                            vec![cell_int(paired.len() as i64)],
                            vec![cell_opt_num(chi2_cc, 3)],
                            vec![cell_opt_p(chi2_cc.map(|x| chi2_upper_p(x, 1.0)))],
                            vec![cell_opt_p(p_exact)],
                        ],
                    )?;
                    tbl.style = TableStylePreset::ApaStyle;
                    output.push_item(OutputItem::PivotTable(tbl));
                }

                "cochran" | "cochran_q" => {
                    let (mat, _) = extract_listwise_matrix(&cols, &weights, &split.row_indices);
                    let n = mat.len();
                    let k = vars.len();
                    if n == 0 || k < 2 {
                        continue;
                    }
                    // Treat max distinct value (usually 1) as success
                    let success_val = mat
                        .iter()
                        .flat_map(|r| r.iter())
                        .copied()
                        .fold(f64::NEG_INFINITY, f64::max);
                    let mut col_sums = vec![0.0_f64; k];
                    let mut row_sums = Vec::with_capacity(n);
                    for row in &mat {
                        let mut rs = 0.0;
                        for (j, &x) in row.iter().enumerate() {
                            if (x - success_val).abs() <= 1e-12 {
                                col_sums[j] += 1.0;
                                rs += 1.0;
                            }
                        }
                        row_sums.push(rs);
                    }
                    let kf = k as f64;
                    let t_tot: f64 = col_sums.iter().sum();
                    let sum_c2: f64 = col_sums.iter().map(|c| c * c).sum();
                    let sum_l2: f64 = row_sums.iter().map(|l| l * l).sum();
                    let num = (kf - 1.0) * (kf * sum_c2 - t_tot * t_tot);
                    let den = kf * t_tot - sum_l2;
                    let q = if den > 1e-15 { Some(num / den) } else { None };
                    let df = (k - 1) as f64;

                    let mut tbl = PivotTable::new_simple_2d(
                        title_with_split("Test Statistics (Cochran's Q)", split),
                        "Statistic",
                        vec![
                            "N".into(),
                            "Cochran's Q".into(),
                            "df".into(),
                            "Asymp. Sig.".into(),
                        ],
                        "Value",
                        vec!["Estimate".into()],
                        vec![
                            vec![cell_int(n as i64)],
                            vec![cell_opt_num(q, 3)],
                            vec![cell_num(df, 0)],
                            vec![cell_opt_p(q.map(|x| chi2_upper_p(x.max(0.0), df)))],
                        ],
                    )?;
                    tbl.style = TableStylePreset::ApaStyle;
                    output.push_item(OutputItem::PivotTable(tbl));
                }

                _ => {
                    // Friedman Test & Kendall's W (+ pairwise Bonferroni post-hoc)
                    let (mat, _) = extract_listwise_matrix(&cols, &weights, &split.row_indices);
                    let n = mat.len();
                    let k = vars.len();
                    if n == 0 || k < 2 {
                        output.push_item(OutputItem::Warning(
                            "Insufficient valid cases for Friedman / Kendall's W.".into(),
                        ));
                        continue;
                    }
                    let nf = n as f64;
                    let kf = k as f64;
                    let mut rank_sums = vec![0.0_f64; k];
                    let mut total_tie_sum = 0.0_f64;
                    for row in &mat {
                        let (rks, ts) = average_ranks_with_ties(row);
                        total_tie_sum += ts;
                        for (j, &rk) in rks.iter().enumerate() {
                            rank_sums[j] += rk;
                        }
                    }
                    let mean_ranks: Vec<f64> = rank_sums.iter().map(|&s| s / nf).collect();

                    let r_mat: Vec<Vec<CellValue>> =
                        mean_ranks.iter().map(|&mr| vec![cell_num(mr, 2)]).collect();
                    let mut r_tbl = PivotTable::new_simple_2d(
                        title_with_split("Ranks (Friedman / Kendall's W)", split),
                        "Variable",
                        vars.iter().map(|v| var_display_name(dataset, v)).collect(),
                        "Statistic",
                        vec!["Mean Rank".into()],
                        r_mat,
                    )?;
                    r_tbl.style = TableStylePreset::ApaStyle;
                    output.push_item(OutputItem::PivotTable(r_tbl));

                    let r_bar = nf * (kf + 1.0) / 2.0;
                    let ssr: f64 = rank_sums.iter().map(|&r| (r - r_bar).powi(2)).sum();
                    let denom = (nf * kf * (kf * kf - 1.0) - total_tie_sum) / 12.0;
                    let chi2 = if denom > 1e-15 {
                        (kf - 1.0) * ssr / denom
                    } else {
                        0.0
                    };
                    let kendall_w = if nf > 0.0 && kf > 1.0 {
                        (chi2 / (nf * (kf - 1.0))).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let df = kf - 1.0;
                    let p = chi2_upper_p(chi2.max(0.0), df);

                    let mut t_tbl = PivotTable::new_simple_2d(
                        title_with_split(
                            if test == "kendall_w" {
                                "Test Statistics (Kendall's W)"
                            } else {
                                "Test Statistics (Friedman)"
                            },
                            split,
                        ),
                        "Statistic",
                        vec![
                            "N".into(),
                            "Kendall's W".into(),
                            "Chi-Square".into(),
                            "df".into(),
                            "Asymp. Sig.".into(),
                        ],
                        "Value",
                        vec!["Estimate".into()],
                        vec![
                            vec![cell_int(n as i64)],
                            vec![cell_num(kendall_w, 3)],
                            vec![cell_num(chi2.max(0.0), 3)],
                            vec![cell_num(df, 0)],
                            vec![cell_p(p)],
                        ],
                    )?;
                    t_tbl.style = TableStylePreset::ApaStyle;
                    output.push_item(OutputItem::PivotTable(t_tbl));

                    if post_hoc && k >= 3 {
                        let m_pairs = (k * (k - 1) / 2) as f64;
                        let se = (kf * (kf + 1.0) / (6.0 * nf)).sqrt();
                        let mut ph_rows = Vec::new();
                        let mut ph_mat = Vec::new();
                        for i in 0..k {
                            for j in (i + 1)..k {
                                let diff = mean_ranks[i] - mean_ranks[j];
                                let (z, pr, pa) = if se > 1e-15 {
                                    let zv = diff / se;
                                    let p_raw =
                                        (2.0 * (1.0 - normal_cdf(zv.abs()))).clamp(0.0, 1.0);
                                    (Some(zv), Some(p_raw), Some((p_raw * m_pairs).min(1.0)))
                                } else {
                                    (None, None, None)
                                };
                                ph_rows.push(format!("{} - {}", vars[i], vars[j]));
                                ph_mat.push(vec![
                                    cell_num(diff, 3),
                                    cell_num(se, 3),
                                    cell_opt_num(z, 3),
                                    cell_opt_p(pr),
                                    cell_opt_p(pa),
                                ]);
                            }
                        }
                        let mut ph_tbl = PivotTable::new_simple_2d(
                            title_with_split("Pairwise Comparisons (Friedman-Bonferroni)", split),
                            "Sample 1 - Sample 2",
                            ph_rows,
                            "Statistics",
                            vec![
                                "Test Statistic".into(),
                                "Std. Error".into(),
                                "Std. Test Statistic (Z)".into(),
                                "Sig.".into(),
                                "Adj. Sig. (Bonferroni)".into(),
                            ],
                            ph_mat,
                        )?;
                        ph_tbl.style = TableStylePreset::ApaStyle;
                        output.push_item(OutputItem::PivotTable(ph_tbl));
                    }
                }
            }
        }

        Ok(output)
    }
}
