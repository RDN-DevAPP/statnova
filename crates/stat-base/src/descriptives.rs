//! Descriptive Statistics procedures (`stat-base`):
//!
//! - `base.frequencies`
//! - `base.descriptives` (+ Save Z-Scores)
//! - `base.explore` (`EXAMINE`: M-Estimators, Extremes, Royston Shapiro-Wilk, KS-Lilliefors, Levene)
//! - `base.crosstabs` (2D & 3D Layer PivotTable, Chi-Square, Yates, LR, Fisher Exact 2x2, Symmetric/Directional, Risk)
//! - `base.ratio` (Ratio Statistics: PRD, COD, Mean/Median/Weighted)
//! - `base.qq_pp` (Normal / Uniform / Exponential Q-Q & P-P plots)

use indexmap::IndexMap;
use polars::prelude::{NamedFrom, Series};
use serde_json::json;
use stat_core::prelude::{
    CellValue, ChartSpec, ChartType, Dataset, ExecutionContext, MeasureLevel, OutputItem,
    PivotCell, PivotDimension, PivotTable, ProcedureCategory, ProcedureMetadata, ProcedureOutput,
    ProcedureParams, StatError, StatResult, StatisticalProcedure, TableStylePreset,
    VariableMetadata,
};
use uuid::Uuid;

use crate::common::{
    cell_int, cell_num, cell_opt_num, cell_opt_p, cell_p, cell_pct, check_cancelled, chi2_upper_p,
    extract_category_column, extract_indexed_weighted_values, extract_listwise_matrix,
    extract_weighted_values, extract_weights, f_upper_p, include_user_missing, ln_choose,
    normal_cdf, normal_inv_cdf, partition_dataset, require_any_vars, require_numeric_vars,
    sorted_weighted_values, spss_haverage_quantile, spss_trimmed_mean, t_inv_cdf, title_with_split,
    unweighted_moments, var_display_name, weighted_mode, weighted_moments, CategorySortKey,
    SplitPartition,
};

// ===========================================================================
// 1. base.frequencies
// ===========================================================================

/// SPSS `FREQUENCIES` procedure.
pub struct FrequenciesProcedure;

impl StatisticalProcedure for FrequenciesProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "base.frequencies".into(),
            name: "Frequencies".into(),
            category: ProcedureCategory::DescriptiveStatistics,
            description: "Frequency tables, summary statistics, percentiles, and optional charts."
                .into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let vars = params.require_string_list("variables", true)?;
        require_any_vars(dataset, vars)
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let vars = params.require_string_list("variables", true)?.to_vec();
        let display_tables = params.get_bool("display_frequency_tables").unwrap_or(true);
        let quartiles = params.get_bool("quartiles").unwrap_or(false);
        let chart_kind = params
            .get_string("chart_type")
            .unwrap_or("none")
            .to_ascii_lowercase();
        let custom_pcts = parse_percentile_list(params);
        let inc_um = include_user_missing(ctx);

        let partitions = partition_dataset(dataset)?;
        let weights = extract_weights(dataset)?;

        let mut output = ProcedureOutput::new("base.frequencies", "Frequencies");
        output.push_item(OutputItem::Title("Frequencies".into()));
        output.push_item(OutputItem::Notes(vec![
            ("Dataset".into(), dataset.name.clone()),
            ("Variables".into(), vars.join(", ")),
        ]));

        for split in &partitions {
            check_cancelled(ctx)?;

            // Build combined Statistics table across all requested variables
            let mut pct_points: Vec<f64> = Vec::new();
            if quartiles {
                pct_points.extend_from_slice(&[25.0, 50.0, 75.0]);
            }
            for p in &custom_pcts {
                if !pct_points.iter().any(|x| (x - p).abs() < 1e-9) {
                    pct_points.push(*p);
                }
            }
            pct_points.sort_by(|a, b| a.total_cmp(b));

            let mut stat_rows: Vec<String> = vec![
                "N Valid".into(),
                "N Missing".into(),
                "Mean".into(),
                "Std. Error of Mean".into(),
                "Median".into(),
                "Mode".into(),
                "Std. Deviation".into(),
                "Variance".into(),
                "Skewness".into(),
                "Std. Error of Skewness".into(),
                "Kurtosis".into(),
                "Std. Error of Kurtosis".into(),
                "Range".into(),
                "Minimum".into(),
                "Maximum".into(),
                "Sum".into(),
            ];
            for p in &pct_points {
                stat_rows.push(format!("Percentile {p:.0}"));
            }

            let mut stat_matrix: Vec<Vec<CellValue>> =
                vec![Vec::with_capacity(vars.len()); stat_rows.len()];
            let mut any_multimode = false;
            let col_headers: Vec<String> =
                vars.iter().map(|v| var_display_name(dataset, v)).collect();

            for var in &vars {
                let meta = dataset.require_variable(var)?;
                let total_w: f64 = split
                    .row_indices
                    .iter()
                    .map(|&r| weights.get(r).copied().unwrap_or(0.0))
                    .filter(|&w| w > 0.0)
                    .sum();

                if meta.var_type.is_numeric() {
                    let col = dataset.extract_valid_f64(var, inc_um, false)?;
                    let samples = extract_weighted_values(&col, &weights, &split.row_indices);
                    let m = weighted_moments(&samples);
                    let sorted = sorted_weighted_values(&samples);
                    let median = spss_haverage_quantile(&sorted, 0.5);
                    let mode_info = weighted_mode(&sorted);
                    if mode_info.is_some_and(|(_, multi)| multi) {
                        any_multimode = true;
                    }
                    let missing_w = (total_w - m.weight_sum).max(0.0);

                    let mut vals = vec![
                        cell_num(m.weight_sum, 0),
                        cell_num(missing_w, 0),
                        cell_opt_num(m.mean, 4),
                        cell_opt_num(m.sem, 4),
                        cell_opt_num(median, 4),
                        cell_opt_num(mode_info.map(|(v, _)| v), 4),
                        cell_opt_num(m.std_dev, 4),
                        cell_opt_num(m.variance, 4),
                        cell_opt_num(m.skewness, 3),
                        cell_opt_num(m.se_skewness, 3),
                        cell_opt_num(m.kurtosis, 3),
                        cell_opt_num(m.se_kurtosis, 3),
                        cell_opt_num(m.range, 4),
                        cell_opt_num(m.min, 4),
                        cell_opt_num(m.max, 4),
                        cell_num(m.sum, 4),
                    ];
                    for p in &pct_points {
                        vals.push(cell_opt_num(spss_haverage_quantile(&sorted, *p / 100.0), 4));
                    }
                    for (r_idx, val) in vals.into_iter().enumerate() {
                        stat_matrix[r_idx].push(val);
                    }
                } else {
                    let col = dataset.extract_valid_str(var, inc_um, false)?;
                    let mut valid_w = 0.0;
                    for &r in &split.row_indices {
                        let w = weights.get(r).copied().unwrap_or(0.0);
                        if w > 0.0 && col.get(r).and_then(|x| x.as_ref()).is_some() {
                            valid_w += w;
                        }
                    }
                    let missing_w = (total_w - valid_w).max(0.0);
                    stat_matrix[0].push(cell_num(valid_w, 0));
                    stat_matrix[1].push(cell_num(missing_w, 0));
                    for row in stat_matrix.iter_mut().skip(2) {
                        row.push(CellValue::Missing);
                    }
                }
            }

            let mut stats_tbl = PivotTable::new_simple_2d(
                title_with_split("Statistics", split),
                "Statistic",
                stat_rows,
                "Variables",
                col_headers,
                stat_matrix,
            )?;
            stats_tbl.style = TableStylePreset::ApaStyle;
            if any_multimode {
                stats_tbl.add_footnote("a", "Multiple modes exist. The smallest value is shown.");
            }
            output.push_item(OutputItem::PivotTable(stats_tbl));

            // Frequency table & optional chart per variable
            for var in &vars {
                check_cancelled(ctx)?;
                let (freq_tbl, chart_opt) = build_frequency_table_and_chart(
                    dataset,
                    var,
                    &weights,
                    split,
                    inc_um,
                    &chart_kind,
                )?;
                if display_tables {
                    output.push_item(OutputItem::PivotTable(freq_tbl));
                }
                if let Some(chart) = chart_opt {
                    output.push_item(OutputItem::Chart(chart));
                }
            }
        }

        Ok(output)
    }
}

fn parse_percentile_list(params: &ProcedureParams) -> Vec<f64> {
    let mut out = Vec::new();
    if let Some(list) = params.get_string_list("percentiles") {
        for item in list {
            if let Ok(v) = item.trim().parse::<f64>() {
                if v > 0.0 && v < 100.0 {
                    out.push(v);
                }
            }
        }
    }
    out
}

fn build_frequency_table_and_chart(
    dataset: &Dataset,
    var: &str,
    weights: &[f64],
    split: &SplitPartition,
    inc_um: bool,
    chart_kind: &str,
) -> StatResult<(PivotTable, Option<ChartSpec>)> {
    let meta = dataset.require_variable(var)?;
    let cat_valid = extract_category_column(dataset, var, inc_um)?;
    let cat_all_raw = extract_category_column(dataset, var, true)?;

    let mut valid_counts: IndexMap<CategorySortKey, (String, f64)> = IndexMap::new();
    let mut user_missing_counts: IndexMap<CategorySortKey, (String, f64)> = IndexMap::new();
    let mut sys_missing_w = 0.0_f64;

    for &r in &split.row_indices {
        let w = weights.get(r).copied().unwrap_or(0.0);
        if w <= 0.0 {
            continue;
        }
        if let Some((sk, lbl)) = cat_valid.get(r).and_then(|x| x.as_ref()) {
            valid_counts
                .entry(sk.clone())
                .or_insert_with(|| (lbl.clone(), 0.0))
                .1 += w;
        } else if let Some((sk, lbl)) = cat_all_raw.get(r).and_then(|x| x.as_ref()) {
            user_missing_counts
                .entry(sk.clone())
                .or_insert_with(|| (lbl.clone(), 0.0))
                .1 += w;
        } else {
            sys_missing_w += w;
        }
    }

    let mut valid_entries: Vec<(CategorySortKey, String, f64)> = valid_counts
        .into_iter()
        .map(|(k, (lbl, c))| (k, lbl, c))
        .collect();
    valid_entries.sort_by(|a, b| a.0.cmp(&b.0));

    let mut um_entries: Vec<(CategorySortKey, String, f64)> = user_missing_counts
        .into_iter()
        .map(|(k, (lbl, c))| (k, lbl, c))
        .collect();
    um_entries.sort_by(|a, b| a.0.cmp(&b.0));

    let valid_total: f64 = valid_entries.iter().map(|(_, _, c)| *c).sum();
    let um_total: f64 = um_entries.iter().map(|(_, _, c)| *c).sum();
    let missing_total = sys_missing_w + um_total;
    let grand_total = valid_total + missing_total;

    let mut row_labels: Vec<String> = Vec::new();
    let mut matrix: Vec<Vec<CellValue>> = Vec::new();
    let mut cum_pct = 0.0_f64;

    for (_, lbl, cnt) in &valid_entries {
        let pct = if grand_total > 0.0 {
            100.0 * cnt / grand_total
        } else {
            0.0
        };
        let valid_pct = if valid_total > 0.0 {
            100.0 * cnt / valid_total
        } else {
            0.0
        };
        cum_pct = (cum_pct + valid_pct).min(100.0);
        row_labels.push(lbl.clone());
        matrix.push(vec![
            cell_num(*cnt, 0),
            cell_pct(pct, 1),
            cell_pct(valid_pct, 1),
            cell_pct(cum_pct, 1),
        ]);
    }

    row_labels.push("Valid Total".into());
    matrix.push(vec![
        cell_num(valid_total, 0),
        cell_pct(
            if grand_total > 0.0 {
                100.0 * valid_total / grand_total
            } else {
                0.0
            },
            1,
        ),
        cell_pct(if valid_total > 0.0 { 100.0 } else { 0.0 }, 1),
        CellValue::Empty,
    ]);

    if missing_total > 0.0 {
        for (_, lbl, cnt) in &um_entries {
            row_labels.push(format!("Missing: {lbl}"));
            matrix.push(vec![
                cell_num(*cnt, 0),
                cell_pct(
                    if grand_total > 0.0 {
                        100.0 * cnt / grand_total
                    } else {
                        0.0
                    },
                    1,
                ),
                CellValue::Empty,
                CellValue::Empty,
            ]);
        }
        if sys_missing_w > 0.0 {
            row_labels.push("Missing: System".into());
            matrix.push(vec![
                cell_num(sys_missing_w, 0),
                cell_pct(
                    if grand_total > 0.0 {
                        100.0 * sys_missing_w / grand_total
                    } else {
                        0.0
                    },
                    1,
                ),
                CellValue::Empty,
                CellValue::Empty,
            ]);
        }
        row_labels.push("Missing Total".into());
        matrix.push(vec![
            cell_num(missing_total, 0),
            cell_pct(
                if grand_total > 0.0 {
                    100.0 * missing_total / grand_total
                } else {
                    0.0
                },
                1,
            ),
            CellValue::Empty,
            CellValue::Empty,
        ]);
    }

    row_labels.push("Total".into());
    matrix.push(vec![
        cell_num(grand_total, 0),
        cell_pct(if grand_total > 0.0 { 100.0 } else { 0.0 }, 1),
        CellValue::Empty,
        CellValue::Empty,
    ]);

    let mut tbl = PivotTable::new_simple_2d(
        title_with_split(&var_display_name(dataset, var), split),
        "Category",
        row_labels,
        "Metrics",
        vec![
            "Frequency".into(),
            "Percent".into(),
            "Valid Percent".into(),
            "Cumulative Percent".into(),
        ],
        matrix,
    )?;
    tbl.style = TableStylePreset::ApaStyle;

    let chart = match chart_kind {
        "bar" | "pie" => {
            let categories: Vec<String> = valid_entries.iter().map(|(_, l, _)| l.clone()).collect();
            let counts: Vec<f64> = valid_entries.iter().map(|(_, _, c)| *c).collect();
            Some(ChartSpec {
                id: Uuid::new_v4(),
                chart_type: if chart_kind == "pie" {
                    ChartType::Pie
                } else {
                    ChartType::Bar
                },
                title: title_with_split(
                    &format!("{} Chart — {var}", chart_kind.to_uppercase()),
                    split,
                ),
                subtitle: meta.label.clone(),
                spec_json: json!({
                    "variable": var,
                    "categories": categories,
                    "counts": counts,
                }),
            })
        }
        "histogram" if meta.var_type.is_numeric() => {
            let col = dataset.extract_valid_f64(var, inc_um, false)?;
            let samples = extract_weighted_values(&col, weights, &split.row_indices);
            let m = weighted_moments(&samples);
            let bins = build_histogram_bins(&samples, 10);
            Some(ChartSpec {
                id: Uuid::new_v4(),
                chart_type: ChartType::Histogram,
                title: title_with_split(&format!("Histogram — {var}"), split),
                subtitle: meta.label.clone(),
                spec_json: json!({
                    "variable": var,
                    "mean": m.mean,
                    "std_dev": m.std_dev,
                    "n": m.weight_sum,
                    "bins": bins,
                }),
            })
        }
        _ => None,
    };

    Ok((tbl, chart))
}

fn build_histogram_bins(samples: &[(f64, f64)], num_bins: usize) -> Vec<serde_json::Value> {
    if samples.is_empty() {
        return Vec::new();
    }
    let min_v = samples
        .iter()
        .map(|(x, _)| *x)
        .fold(f64::INFINITY, f64::min);
    let max_v = samples
        .iter()
        .map(|(x, _)| *x)
        .fold(f64::NEG_INFINITY, f64::max);
    let k = num_bins.max(1);
    let span = (max_v - min_v).max(1e-9);
    let width = span / (k as f64);
    let mut counts = vec![0.0_f64; k];
    for &(x, w) in samples {
        let idx = (((x - min_v) / width).floor() as usize).min(k - 1);
        counts[idx] += w;
    }
    (0..k)
        .map(|i| {
            let lo = min_v + (i as f64) * width;
            let hi = lo + width;
            json!({ "start": lo, "end": hi, "count": counts[i] })
        })
        .collect()
}

// ===========================================================================
// 2. base.descriptives
// ===========================================================================

/// SPSS `DESCRIPTIVES` procedure with optional Z-score variable creation.
pub struct DescriptivesProcedure;

impl StatisticalProcedure for DescriptivesProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "base.descriptives".into(),
            name: "Descriptives".into(),
            category: ProcedureCategory::DescriptiveStatistics,
            description: "Summary statistics for numeric variables with optional standardized Z-score creation.".into(),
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
        let mut vars = params.require_string_list("variables", true)?.to_vec();
        let save_z = params.get_bool("save_z_scores").unwrap_or(false);
        let order = params
            .get_string("display_order")
            .unwrap_or("variable_list")
            .to_ascii_lowercase();
        let inc_um = include_user_missing(ctx);

        let partitions = partition_dataset(dataset)?;
        let weights = extract_weights(dataset)?;

        let mut cols: Vec<Vec<Option<f64>>> = Vec::with_capacity(vars.len());
        for v in &vars {
            cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }

        if order == "alphabetic" {
            let mut pairs: Vec<(String, Vec<Option<f64>>)> = vars.into_iter().zip(cols).collect();
            pairs.sort_by_key(|a| a.0.to_ascii_lowercase());
            let (v2, c2): (Vec<_>, Vec<_>) = pairs.into_iter().unzip();
            vars = v2;
            cols = c2;
        }

        let mut output = ProcedureOutput::new("base.descriptives", "Descriptives");
        output.push_item(OutputItem::Title("Descriptives".into()));

        for split in &partitions {
            check_cancelled(ctx)?;

            let mut stats_per_var: Vec<(String, crate::common::WeightedMoments)> =
                Vec::with_capacity(vars.len());
            for (var, col) in vars.iter().zip(&cols) {
                let samples = extract_weighted_values(col, &weights, &split.row_indices);
                stats_per_var.push((var.clone(), weighted_moments(&samples)));
            }

            if order == "ascending_means" {
                stats_per_var.sort_by(|a, b| {
                    a.1.mean
                        .unwrap_or(f64::INFINITY)
                        .total_cmp(&b.1.mean.unwrap_or(f64::INFINITY))
                });
            } else if order == "descending_means" {
                stats_per_var.sort_by(|a, b| {
                    b.1.mean
                        .unwrap_or(f64::NEG_INFINITY)
                        .total_cmp(&a.1.mean.unwrap_or(f64::NEG_INFINITY))
                });
            }

            let (lw_mat, lw_w) = extract_listwise_matrix(&cols, &weights, &split.row_indices);
            let listwise_n: f64 = lw_w.iter().sum();

            let mut row_labels: Vec<String> = Vec::with_capacity(stats_per_var.len() + 1);
            let mut matrix: Vec<Vec<CellValue>> = Vec::with_capacity(stats_per_var.len() + 1);

            for (var, m) in &stats_per_var {
                row_labels.push(var_display_name(dataset, var));
                matrix.push(vec![
                    cell_num(m.weight_sum, 0),
                    cell_opt_num(m.min, 3),
                    cell_opt_num(m.max, 3),
                    cell_num(m.sum, 3),
                    cell_opt_num(m.mean, 4),
                    cell_opt_num(m.sem, 4),
                    cell_opt_num(m.std_dev, 4),
                    cell_opt_num(m.variance, 4),
                    cell_opt_num(m.skewness, 3),
                    cell_opt_num(m.se_skewness, 3),
                    cell_opt_num(m.kurtosis, 3),
                    cell_opt_num(m.se_kurtosis, 3),
                ]);
            }

            row_labels.push("Valid N (listwise)".into());
            let mut lw_row = vec![CellValue::Empty; 12];
            lw_row[0] = cell_num(if lw_mat.is_empty() { 0.0 } else { listwise_n }, 0);
            matrix.push(lw_row);

            let mut tbl = PivotTable::new_simple_2d(
                title_with_split("Descriptive Statistics", split),
                "Variable",
                row_labels,
                "Statistics",
                vec![
                    "N".into(),
                    "Minimum".into(),
                    "Maximum".into(),
                    "Sum".into(),
                    "Mean".into(),
                    "Std. Error".into(),
                    "Std. Deviation".into(),
                    "Variance".into(),
                    "Skewness".into(),
                    "SE Skewness".into(),
                    "Kurtosis".into(),
                    "SE Kurtosis".into(),
                ],
                matrix,
            )?;
            tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(tbl));
        }

        // Save standardized Z-scores into the active dataset when requested
        if save_z {
            let mut created = Vec::new();
            let n_rows = dataset.row_count();
            for (var, col) in vars.iter().zip(&cols) {
                let mut z_vals: Vec<Option<f64>> = vec![None; n_rows];
                for split in &partitions {
                    let samples = extract_weighted_values(col, &weights, &split.row_indices);
                    let m = weighted_moments(&samples);
                    if let (Some(mean), Some(sd)) = (m.mean, m.std_dev) {
                        if sd > 0.0 {
                            for &r in &split.row_indices {
                                if let Some(Some(x)) = col.get(r) {
                                    if x.is_finite() {
                                        z_vals[r] = Some((x - mean) / sd);
                                    }
                                }
                            }
                        }
                    }
                }
                let z_name = unique_z_var_name(dataset, var);
                let mut meta = VariableMetadata::new_numeric(&z_name)?;
                meta.label = Some(format!("Zscore: {}", var_display_name(dataset, var)));
                meta.decimals = 5;
                meta.measure = MeasureLevel::Scale;
                let series = Series::new(z_name.clone().into(), &z_vals);
                dataset.add_variable(series, meta)?;
                created.push(z_name);
            }
            output.push_item(OutputItem::Notes(vec![(
                "Saved Z-Score Variables".into(),
                created.join(", "),
            )]));
        }

        Ok(output)
    }
}

fn unique_z_var_name(dataset: &Dataset, base_var: &str) -> String {
    let candidate = format!("Z{base_var}");
    if candidate.len() <= 64 && dataset.get_variable(&candidate).is_none() {
        return candidate;
    }
    for i in 1..=9999 {
        let c = format!("Z{base_var}_{i}");
        if c.len() <= 64 && dataset.get_variable(&c).is_none() {
            return c;
        }
    }
    dataset.next_auto_variable_name()
}

// ===========================================================================
// 3. base.explore (EXAMINE)
// ===========================================================================

/// SPSS `EXAMINE` / Explore procedure (Descriptives, M-Estimators, Extremes,
/// Shapiro-Wilk Royston AS R94, KS-Lilliefors, Levene's Test).
pub struct ExploreProcedure;

impl StatisticalProcedure for ExploreProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "base.explore".into(),
            name: "Explore".into(),
            category: ProcedureCategory::DescriptiveStatistics,
            description: "Exploratory descriptives, M-estimators, extremes, Shapiro-Wilk/Lilliefors normality, and Levene homogeneity tests.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let deps = params.require_string_list("dependent_vars", true)?;
        require_numeric_vars(dataset, deps)?;
        if let Some(factors) = params.get_string_list("factor_vars") {
            require_any_vars(dataset, factors)?;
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
        let factors = params
            .get_string_list("factor_vars")
            .map(<[String]>::to_vec)
            .unwrap_or_default();
        let show_m_est = params.get_bool("m_estimators").unwrap_or(true);
        let show_extremes = params.get_bool("extremes").unwrap_or(true);
        let show_normality = params.get_bool("normality_tests").unwrap_or(true);
        let show_levene = params.get_bool("levene_test").unwrap_or(true);
        let want_boxplot = params.get_bool("boxplot").unwrap_or(false);
        let want_qq = params.get_bool("qq_plot").unwrap_or(false);
        let conf_level = params
            .get_f64("confidence_level")
            .unwrap_or(ctx.confidence_level)
            .clamp(0.5, 0.9999);
        let inc_um = include_user_missing(ctx);

        let partitions = partition_dataset(dataset)?;
        let weights = extract_weights(dataset)?;

        let mut output = ProcedureOutput::new("base.explore", "Explore");
        output.push_item(OutputItem::Title("Explore".into()));

        for split in &partitions {
            check_cancelled(ctx)?;
            // Determine factor groups (or single "All Cases" group)
            let group_buckets =
                build_factor_buckets(dataset, &factors, &split.row_indices, inc_um)?;

            for dep in &deps {
                check_cancelled(ctx)?;
                let col = dataset.extract_valid_f64(dep, inc_um, false)?;
                let dep_label = var_display_name(dataset, dep);

                // 1. Case Processing Summary
                let mut cps_rows = Vec::new();
                let mut cps_mat = Vec::new();
                for (grp_lbl, grp_rows) in &group_buckets {
                    let valid_n = extract_weighted_values(&col, &weights, grp_rows)
                        .iter()
                        .map(|(_, w)| *w)
                        .sum::<f64>();
                    let tot_n = grp_rows
                        .iter()
                        .map(|&r| weights.get(r).copied().unwrap_or(0.0))
                        .filter(|&w| w > 0.0)
                        .sum::<f64>();
                    let miss_n = (tot_n - valid_n).max(0.0);
                    cps_rows.push(format!("{dep_label} [{grp_lbl}]"));
                    cps_mat.push(vec![
                        cell_num(valid_n, 0),
                        cell_pct(
                            if tot_n > 0.0 {
                                100.0 * valid_n / tot_n
                            } else {
                                0.0
                            },
                            1,
                        ),
                        cell_num(miss_n, 0),
                        cell_pct(
                            if tot_n > 0.0 {
                                100.0 * miss_n / tot_n
                            } else {
                                0.0
                            },
                            1,
                        ),
                        cell_num(tot_n, 0),
                        cell_pct(if tot_n > 0.0 { 100.0 } else { 0.0 }, 1),
                    ]);
                }
                let mut cps_tbl = PivotTable::new_simple_2d(
                    title_with_split("Case Processing Summary", split),
                    "Group",
                    cps_rows,
                    "Cases",
                    vec![
                        "Valid N".into(),
                        "Valid %".into(),
                        "Missing N".into(),
                        "Missing %".into(),
                        "Total N".into(),
                        "Total %".into(),
                    ],
                    cps_mat,
                )?;
                cps_tbl.style = TableStylePreset::ApaStyle;
                output.push_item(OutputItem::PivotTable(cps_tbl));

                // 2. Descriptives, M-Estimators, Extremes, Normality
                let mut desc_rows = Vec::new();
                let mut desc_mat = Vec::new();
                let mut mest_rows = Vec::new();
                let mut mest_mat = Vec::new();
                let mut norm_rows = Vec::new();
                let mut norm_mat = Vec::new();
                let mut ext_rows = Vec::new();
                let mut ext_mat = Vec::new();
                let mut group_raw_samples: Vec<(String, Vec<f64>)> = Vec::new();
                let mut boxplot_series = Vec::new();

                for (grp_lbl, grp_rows) in &group_buckets {
                    let samples = extract_weighted_values(&col, &weights, grp_rows);
                    let indexed = extract_indexed_weighted_values(&col, &weights, grp_rows);
                    let m = weighted_moments(&samples);
                    let sorted = sorted_weighted_values(&samples);
                    let median = spss_haverage_quantile(&sorted, 0.5);
                    let q1 = spss_haverage_quantile(&sorted, 0.25);
                    let q3 = spss_haverage_quantile(&sorted, 0.75);
                    let iqr = match (q1, q3) {
                        (Some(a), Some(b)) => Some(b - a),
                        _ => None,
                    };
                    let trimmed5 = spss_trimmed_mean(&sorted, 0.05);

                    let (ci_lo, ci_hi) = match (m.mean, m.sem, m.weight_sum > 1.0) {
                        (Some(mean), Some(sem), true) => {
                            let t_crit = t_inv_cdf(0.5 + 0.5 * conf_level, m.weight_sum - 1.0);
                            (Some(mean - t_crit * sem), Some(mean + t_crit * sem))
                        }
                        _ => (None, None),
                    };

                    let key = format!("{dep_label} [{grp_lbl}]");
                    desc_rows.push(key.clone());
                    desc_mat.push(vec![
                        cell_opt_num(m.mean, 4),
                        cell_opt_num(m.sem, 4),
                        cell_opt_num(ci_lo, 4),
                        cell_opt_num(ci_hi, 4),
                        cell_opt_num(trimmed5, 4),
                        cell_opt_num(median, 4),
                        cell_opt_num(m.variance, 4),
                        cell_opt_num(m.std_dev, 4),
                        cell_opt_num(m.min, 4),
                        cell_opt_num(m.max, 4),
                        cell_opt_num(m.range, 4),
                        cell_opt_num(iqr, 4),
                        cell_opt_num(m.skewness, 3),
                        cell_opt_num(m.kurtosis, 3),
                    ]);

                    let raw_vals: Vec<f64> = samples.iter().map(|(x, _)| *x).collect();
                    group_raw_samples.push((grp_lbl.clone(), raw_vals.clone()));

                    if show_m_est {
                        let huber = m_estimator_huber(&raw_vals, 1.339);
                        let tukey = m_estimator_tukey(&raw_vals, 4.685);
                        let hampel = m_estimator_hampel(&raw_vals, 1.7, 3.4, 8.5);
                        let andrews = m_estimator_andrews(&raw_vals, 1.34 * std::f64::consts::PI);
                        mest_rows.push(key.clone());
                        mest_mat.push(vec![
                            cell_opt_num(huber, 4),
                            cell_opt_num(tukey, 4),
                            cell_opt_num(hampel, 4),
                            cell_opt_num(andrews, 4),
                        ]);
                    }

                    if show_extremes && !indexed.is_empty() {
                        let mut by_val = indexed.clone();
                        by_val.sort_by(|a, b| b.1.total_cmp(&a.1));
                        for (rank, &(row_idx, val, _)) in by_val.iter().take(5).enumerate() {
                            ext_rows.push(format!("{grp_lbl} — Highest #{}", rank + 1));
                            ext_mat.push(vec![cell_int((row_idx + 1) as i64), cell_num(val, 4)]);
                        }
                        by_val.sort_by(|a, b| a.1.total_cmp(&b.1));
                        for (rank, &(row_idx, val, _)) in by_val.iter().take(5).enumerate() {
                            ext_rows.push(format!("{grp_lbl} — Lowest #{}", rank + 1));
                            ext_mat.push(vec![cell_int((row_idx + 1) as i64), cell_num(val, 4)]);
                        }
                    }

                    if show_normality {
                        let (ks_d, ks_df, ks_p) = ks_lilliefors_normality(&raw_vals);
                        let (sw_w, sw_df, sw_p) = shapiro_wilk_royston(&raw_vals);
                        norm_rows.push(key.clone());
                        norm_mat.push(vec![
                            cell_opt_num(ks_d, 4),
                            cell_int(ks_df as i64),
                            cell_opt_p(ks_p),
                            cell_opt_num(sw_w, 4),
                            cell_int(sw_df as i64),
                            cell_opt_p(sw_p),
                        ]);
                    }

                    if want_boxplot {
                        boxplot_series.push(json!({
                            "group": grp_lbl,
                            "min": m.min,
                            "q1": q1,
                            "median": median,
                            "q3": q3,
                            "max": m.max,
                            "mean": m.mean,
                        }));
                    }

                    if want_qq && raw_vals.len() >= 3 {
                        let pts = compute_qq_points(&raw_vals, "normal");
                        output.push_item(OutputItem::Chart(ChartSpec {
                            id: Uuid::new_v4(),
                            chart_type: ChartType::QQPlot,
                            title: title_with_split(
                                &format!("Normal Q-Q Plot of {dep} [{grp_lbl}]"),
                                split,
                            ),
                            subtitle: None,
                            spec_json: json!({
                                "variable": dep,
                                "group": grp_lbl,
                                "distribution": "normal",
                                "points": pts,
                            }),
                        }));
                    }
                }

                let mut desc_tbl = PivotTable::new_simple_2d(
                    title_with_split(&format!("Descriptives — {dep_label}"), split),
                    "Group",
                    desc_rows,
                    "Statistics",
                    vec![
                        "Mean".into(),
                        "SE Mean".into(),
                        format!("{:.0}% CI Lower", conf_level * 100.0),
                        format!("{:.0}% CI Upper", conf_level * 100.0),
                        "5% Trimmed Mean".into(),
                        "Median".into(),
                        "Variance".into(),
                        "Std. Deviation".into(),
                        "Minimum".into(),
                        "Maximum".into(),
                        "Range".into(),
                        "IQR".into(),
                        "Skewness".into(),
                        "Kurtosis".into(),
                    ],
                    desc_mat,
                )?;
                desc_tbl.style = TableStylePreset::ApaStyle;
                output.push_item(OutputItem::PivotTable(desc_tbl));

                if show_m_est && !mest_rows.is_empty() {
                    let mut tbl = PivotTable::new_simple_2d(
                        title_with_split(&format!("M-Estimators — {dep_label}"), split),
                        "Group",
                        mest_rows,
                        "Estimator",
                        vec![
                            "Huber's M-Estimator".into(),
                            "Tukey's Biweight".into(),
                            "Hampel's M-Estimator".into(),
                            "Andrews' Wave".into(),
                        ],
                        mest_mat,
                    )?;
                    tbl.style = TableStylePreset::ApaStyle;
                    tbl.add_footnote("a", "Weighting constants: Huber = 1.339, Tukey = 4.685, Hampel = (1.7, 3.4, 8.5), Andrews = 1.34*pi.");
                    output.push_item(OutputItem::PivotTable(tbl));
                }

                if show_extremes && !ext_rows.is_empty() {
                    let mut tbl = PivotTable::new_simple_2d(
                        title_with_split(&format!("Extreme Values — {dep_label}"), split),
                        "Rank",
                        ext_rows,
                        "Detail",
                        vec!["Case Number".into(), "Value".into()],
                        ext_mat,
                    )?;
                    tbl.style = TableStylePreset::ApaStyle;
                    output.push_item(OutputItem::PivotTable(tbl));
                }

                if show_normality && !norm_rows.is_empty() {
                    let mut tbl = PivotTable::new_simple_2d(
                        title_with_split(&format!("Tests of Normality — {dep_label}"), split),
                        "Group",
                        norm_rows,
                        "Test",
                        vec![
                            "KS Statistic".into(),
                            "KS df".into(),
                            "KS Sig. (Lilliefors)".into(),
                            "Shapiro-Wilk W".into(),
                            "SW df".into(),
                            "SW Sig.".into(),
                        ],
                        norm_mat,
                    )?;
                    tbl.style = TableStylePreset::ApaStyle;
                    tbl.add_footnote("a", "Lilliefors Significance Correction.");
                    output.push_item(OutputItem::PivotTable(tbl));
                }

                if show_levene && group_raw_samples.len() >= 2 {
                    let groups_only: Vec<&[f64]> = group_raw_samples
                        .iter()
                        .map(|(_, v)| v.as_slice())
                        .collect();
                    let lev = compute_levene_suite(&groups_only);
                    let mut tbl = PivotTable::new_simple_2d(
                        title_with_split(
                            &format!("Test of Homogeneity of Variance — {dep_label}"),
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

                if want_boxplot && !boxplot_series.is_empty() {
                    output.push_item(OutputItem::Chart(ChartSpec {
                        id: Uuid::new_v4(),
                        chart_type: ChartType::Boxplot,
                        title: title_with_split(&format!("Boxplot — {dep_label}"), split),
                        subtitle: None,
                        spec_json: json!({
                            "variable": dep,
                            "groups": boxplot_series,
                        }),
                    }));
                }
            }
        }

        Ok(output)
    }
}

fn build_factor_buckets(
    dataset: &Dataset,
    factors: &[String],
    rows: &[usize],
    inc_um: bool,
) -> StatResult<Vec<(String, Vec<usize>)>> {
    if factors.is_empty() {
        return Ok(vec![("All Cases".into(), rows.to_vec())]);
    }
    let mut cols = Vec::with_capacity(factors.len());
    for f in factors {
        cols.push(extract_category_column(dataset, f, inc_um)?);
    }
    let mut map: IndexMap<Vec<CategorySortKey>, (String, Vec<usize>)> = IndexMap::new();
    for &r in rows {
        let mut keys = Vec::with_capacity(factors.len());
        let mut parts = Vec::with_capacity(factors.len());
        let mut valid = true;
        for (i, f) in factors.iter().enumerate() {
            match cols.get(i).and_then(|c| c.get(r)).and_then(|x| x.as_ref()) {
                Some((sk, lbl)) => {
                    keys.push(sk.clone());
                    parts.push(format!("{f}={lbl}"));
                }
                None => {
                    valid = false;
                    break;
                }
            }
        }
        if valid {
            map.entry(keys)
                .or_insert_with(|| (parts.join(", "), Vec::new()))
                .1
                .push(r);
        }
    }
    let mut entries: Vec<(Vec<CategorySortKey>, String, Vec<usize>)> =
        map.into_iter().map(|(k, (l, rs))| (k, l, rs)).collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(entries.into_iter().map(|(_, l, rs)| (l, rs)).collect())
}

// --- M-Estimators (SPSS one-step redescending / Huber definitions) ---

fn sample_median_and_mad(values: &[f64]) -> Option<(f64, f64)> {
    if values.is_empty() {
        return None;
    }
    let sorted: Vec<(f64, f64)> = {
        let mut v: Vec<f64> = values.to_vec();
        v.sort_by(|a, b| a.total_cmp(b));
        v.into_iter().map(|x| (x, 1.0)).collect()
    };
    let med = spss_haverage_quantile(&sorted, 0.5)?;
    let mut devs: Vec<(f64, f64)> = values.iter().map(|&x| ((x - med).abs(), 1.0)).collect();
    devs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mad = spss_haverage_quantile(&devs, 0.5)?;
    Some((med, mad))
}

fn m_estimator_huber(values: &[f64], c: f64) -> Option<f64> {
    let (med, s) = sample_median_and_mad(values)?;
    if s <= 1e-12 {
        return Some(med);
    }
    let mut sum_psi = 0.0;
    let mut sum_dpsi = 0.0;
    for &x in values {
        let u = (x - med) / s;
        if u.abs() <= c {
            sum_psi += u;
            sum_dpsi += 1.0;
        } else {
            sum_psi += c * u.signum();
        }
    }
    if sum_dpsi > 0.0 {
        Some(med + s * sum_psi / sum_dpsi)
    } else {
        Some(med)
    }
}

fn m_estimator_tukey(values: &[f64], c: f64) -> Option<f64> {
    let (med, s) = sample_median_and_mad(values)?;
    if s <= 1e-12 {
        return Some(med);
    }
    let mut sum_psi = 0.0;
    let mut sum_dpsi = 0.0;
    for &x in values {
        let u = (x - med) / s;
        if u.abs() < c {
            let r = u / c;
            let t = 1.0 - r * r;
            sum_psi += u * t * t;
            sum_dpsi += t * (1.0 - 5.0 * r * r);
        }
    }
    if sum_dpsi.abs() > 1e-12 {
        Some(med + s * sum_psi / sum_dpsi)
    } else {
        Some(med)
    }
}

fn m_estimator_hampel(values: &[f64], a: f64, b: f64, c: f64) -> Option<f64> {
    let (med, s) = sample_median_and_mad(values)?;
    if s <= 1e-12 {
        return Some(med);
    }
    let mut sum_psi = 0.0;
    let mut sum_dpsi = 0.0;
    for &x in values {
        let u = (x - med) / s;
        let au = u.abs();
        if au < a {
            sum_psi += u;
            sum_dpsi += 1.0;
        } else if au < b {
            sum_psi += a * u.signum();
        } else if au < c {
            sum_psi += a * ((c - au) / (c - b)) * u.signum();
            sum_dpsi -= a / (c - b);
        }
    }
    if sum_dpsi.abs() > 1e-12 {
        Some(med + s * sum_psi / sum_dpsi)
    } else {
        Some(med)
    }
}

fn m_estimator_andrews(values: &[f64], c: f64) -> Option<f64> {
    let (med, s) = sample_median_and_mad(values)?;
    if s <= 1e-12 {
        return Some(med);
    }
    let mut sum_psi = 0.0;
    let mut sum_dpsi = 0.0;
    for &x in values {
        let u = (x - med) / s;
        if u.abs() < c {
            let z = std::f64::consts::PI * u / c;
            sum_psi += z.sin();
            sum_dpsi += (std::f64::consts::PI / c) * z.cos();
        }
    }
    if sum_dpsi.abs() > 1e-12 {
        Some(med + s * sum_psi / sum_dpsi)
    } else {
        Some(med)
    }
}

// --- Shapiro-Wilk (Royston AS R94, 1995) ---

fn poly_eval(coeffs: &[f64], x: f64) -> f64 {
    let mut acc = 0.0;
    for &c in coeffs.iter().rev() {
        acc = acc * x + c;
    }
    acc
}

/// Computes the Shapiro-Wilk normality test statistic $W$ and p-value using Royston's
/// AS R94 (1995) algorithm (valid for $3 \le N \le 5000$).
pub fn shapiro_wilk_royston(values: &[f64]) -> (Option<f64>, usize, Option<f64>) {
    let n = values.len();
    if !(3..=5000).contains(&n) {
        return (None, n, None);
    }
    let mut x = values.to_vec();
    x.sort_by(|a, b| a.total_cmp(b));

    let range = x[n - 1] - x[0];
    if range <= 1e-15 {
        return (Some(1.0), n, Some(1.0));
    }

    // Center & scale by range for numerical stability
    let x0 = x[0];
    let xs: Vec<f64> = x.iter().map(|&v| (v - x0) / range).collect();
    let mean = xs.iter().sum::<f64>() / (n as f64);
    let ss: f64 = xs.iter().map(|&v| (v - mean) * (v - mean)).sum();
    if ss <= 1e-18 {
        return (Some(1.0), n, Some(1.0));
    }

    let nf = n as f64;
    let mut m = vec![0.0_f64; n];
    for (i, slot) in m.iter_mut().enumerate() {
        let p = ((i + 1) as f64 - 0.375) / (nf + 0.25);
        *slot = normal_inv_cdf(p);
    }
    let m_ss: f64 = m.iter().map(|&v| v * v).sum();

    let mut a = vec![0.0_f64; n];
    if n == 3 {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        a[0] = -s;
        a[1] = 0.0;
        a[2] = s;
    } else {
        let u = 1.0 / nf.sqrt();
        const C1: [f64; 6] = [0.0, 0.221157, -0.147981, -2.071190, 4.434685, -2.706056];
        const C2: [f64; 6] = [0.0, 0.042981, -0.293762, -1.752461, 5.682633, -3.582633];

        let an = m[n - 1] / m_ss.sqrt() + poly_eval(&C1, u);
        a[n - 1] = an;
        a[0] = -an;

        if n <= 5 {
            let phi = (m_ss - 2.0 * m[n - 1] * m[n - 1]) / (1.0 - 2.0 * an * an);
            let inv_sqrt_phi = 1.0 / phi.sqrt();
            for i in 1..(n - 1) {
                a[i] = m[i] * inv_sqrt_phi;
            }
        } else {
            let anm1 = m[n - 2] / m_ss.sqrt() + poly_eval(&C2, u);
            a[n - 2] = anm1;
            a[1] = -anm1;
            let phi = (m_ss - 2.0 * m[n - 1] * m[n - 1] - 2.0 * m[n - 2] * m[n - 2])
                / (1.0 - 2.0 * an * an - 2.0 * anm1 * anm1);
            let inv_sqrt_phi = 1.0 / phi.sqrt();
            for i in 2..(n - 2) {
                a[i] = m[i] * inv_sqrt_phi;
            }
        }
    }

    let b: f64 = a.iter().zip(&xs).map(|(&ai, &xi)| ai * xi).sum();
    let w = ((b * b) / ss).clamp(0.0, 1.0);

    // Royston (1995) p-value transformation
    let p_val = if n == 3 {
        // Exact analytical CDF for n=3: P(W <= w) = 6/pi * (asin(sqrt(w)) - pi/3)
        let exact = (6.0 / std::f64::consts::PI)
            * (w.sqrt().clamp(0.0, 1.0).asin() - std::f64::consts::FRAC_PI_3);
        exact.clamp(0.0, 1.0)
    } else if n <= 11 {
        const C3: [f64; 4] = [0.5440, -0.39978, 0.025054, -0.0006714];
        const C4: [f64; 4] = [1.3822, -0.77857, 0.062767, -0.0020322];
        const G_COEFF: [f64; 2] = [-2.273, 0.459];
        let gamma = poly_eval(&G_COEFF, nf);
        let one_minus_w = (1.0 - w).max(1e-15);
        let lw = one_minus_w.ln();
        if -lw >= gamma {
            0.0
        } else {
            let y = -(gamma + lw).ln();
            let mu = poly_eval(&C3, nf);
            let sigma = poly_eval(&C4, nf).exp();
            let z = (y - mu) / sigma;
            (1.0 - normal_cdf(z)).clamp(0.0, 1.0)
        }
    } else {
        const C5: [f64; 4] = [-1.5861, -0.31082, -0.083751, 0.0038915];
        const C6: [f64; 3] = [-0.4803, -0.082676, 0.0030302];
        let x_ln = nf.ln();
        let y = (1.0 - w).max(1e-15).ln();
        let mu = poly_eval(&C5, x_ln);
        let sigma = poly_eval(&C6, x_ln).exp();
        let z = (y - mu) / sigma;
        (1.0 - normal_cdf(z)).clamp(0.0, 1.0)
    };

    (Some(w), n, Some(p_val))
}

/// Kolmogorov-Smirnov test of normality with Lilliefors (Dallal-Wilkinson / Molin-Abdi) significance.
pub fn ks_lilliefors_normality(values: &[f64]) -> (Option<f64>, usize, Option<f64>) {
    let n = values.len();
    if n < 5 {
        return (None, n, None);
    }
    let m = unweighted_moments(values);
    let (Some(mean), Some(sd)) = (m.mean, m.std_dev) else {
        return (None, n, None);
    };
    if sd <= 1e-15 {
        return (Some(0.0), n, Some(1.0));
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let nf = n as f64;
    let mut d = 0.0_f64;
    for (i, &x) in sorted.iter().enumerate() {
        let f = normal_cdf((x - mean) / sd);
        let d_plus = ((i + 1) as f64 / nf - f).abs();
        let d_minus = (f - (i as f64) / nf).abs();
        d = d.max(d_plus).max(d_minus);
    }

    // Dallal & Wilkinson (1986) approximation for Lilliefors p-value
    let n_eff = if n > 100 {
        let d_scaled = d * (nf / 100.0).powf(0.49);
        return (Some(d), n, Some(lilliefors_p_dallal(d_scaled, 100.0)));
    } else {
        nf
    };
    (Some(d), n, Some(lilliefors_p_dallal(d, n_eff)))
}

fn lilliefors_p_dallal(d: f64, n: f64) -> f64 {
    let p = (-7.01256 * d * d * (n + 2.78019) + 2.99587 * d * (n + 2.78019).sqrt() - 0.122119
        + 0.974598 / n.sqrt()
        + 1.67997 / n)
        .exp();
    // For very small D where p > 0.1, Dallal-Wilkinson can overshoot; blend smoothly to [0, 1]
    if d < 0.001 {
        return 1.0;
    }
    if p > 0.1 {
        // Molin & Abdi / asymptotic continuation for p > 0.10
        let z = d * (n.sqrt() - 0.01 + 0.85 / n.sqrt());
        let p_cont = (2.0 * (-2.0 * z * z).exp()).clamp(0.1, 1.0);
        return p_cont.min(1.0);
    }
    p.clamp(0.0, 1.0)
}

// --- Levene's Test Suite ---

/// Result of all four SPSS Levene homogeneity-of-variance variants: `(F, df1, df2, p)`.
#[derive(Debug, Clone, Copy, Default)]
pub struct LeveneSuite {
    /// Based on group means.
    pub mean: (Option<f64>, Option<f64>, Option<f64>, Option<f64>),
    /// Based on group medians (Brown-Forsythe).
    pub median: (Option<f64>, Option<f64>, Option<f64>, Option<f64>),
    /// Based on group medians with Welch-Satterthwaite adjusted `df2`.
    pub median_adj: (Option<f64>, Option<f64>, Option<f64>, Option<f64>),
    /// Based on 5% trimmed means.
    pub trimmed: (Option<f64>, Option<f64>, Option<f64>, Option<f64>),
}

/// Computes the 4-row SPSS Levene homogeneity of variance suite across `groups`.
pub fn compute_levene_suite(groups: &[&[f64]]) -> LeveneSuite {
    let valid_groups: Vec<&[f64]> = groups.iter().copied().filter(|g| !g.is_empty()).collect();
    if valid_groups.len() < 2 {
        return LeveneSuite::default();
    }

    let one_way_on_devs = |devs: &[Vec<f64>],
                           adjust_df: bool|
     -> (Option<f64>, Option<f64>, Option<f64>, Option<f64>) {
        let k = devs.len();
        let n_tot: usize = devs.iter().map(Vec::len).sum();
        if k < 2 || n_tot <= k {
            return (None, None, None, None);
        }
        let grand_mean: f64 = devs.iter().flat_map(|g| g.iter()).sum::<f64>() / (n_tot as f64);
        let mut ssb = 0.0;
        let mut ssw = 0.0;
        let mut num_adj = 0.0;
        let mut den_adj = 0.0;
        for g in devs {
            let ng = g.len() as f64;
            let gm = g.iter().sum::<f64>() / ng;
            ssb += ng * (gm - grand_mean).powi(2);
            let v: f64 = g.iter().map(|&z| (z - gm).powi(2)).sum();
            ssw += v;
            if g.len() > 1 {
                num_adj += v;
                den_adj += (v * v) / (ng - 1.0);
            }
        }
        let df1 = (k - 1) as f64;
        let df2 = if adjust_df && den_adj > 0.0 {
            (num_adj * num_adj) / den_adj
        } else {
            (n_tot - k) as f64
        };
        let msb = ssb / df1;
        let msw = ssw / ((n_tot - k) as f64);
        if msw <= 1e-18 {
            return (Some(0.0), Some(df1), Some(df2), Some(1.0));
        }
        let f = msb / msw;
        let p = f_upper_p(f, df1, df2);
        (Some(f), Some(df1), Some(df2), Some(p))
    };

    let devs_mean: Vec<Vec<f64>> = valid_groups
        .iter()
        .map(|g| {
            let mu = g.iter().sum::<f64>() / (g.len() as f64);
            g.iter().map(|&x| (x - mu).abs()).collect()
        })
        .collect();

    let devs_med: Vec<Vec<f64>> = valid_groups
        .iter()
        .map(|g| {
            let mut s: Vec<(f64, f64)> = g.iter().map(|&x| (x, 1.0)).collect();
            s.sort_by(|a, b| a.0.total_cmp(&b.0));
            let med = spss_haverage_quantile(&s, 0.5).unwrap_or(0.0);
            g.iter().map(|&x| (x - med).abs()).collect()
        })
        .collect();

    let devs_trim: Vec<Vec<f64>> = valid_groups
        .iter()
        .map(|g| {
            let mut s: Vec<(f64, f64)> = g.iter().map(|&x| (x, 1.0)).collect();
            s.sort_by(|a, b| a.0.total_cmp(&b.0));
            let tm = spss_trimmed_mean(&s, 0.05).unwrap_or(0.0);
            g.iter().map(|&x| (x - tm).abs()).collect()
        })
        .collect();

    LeveneSuite {
        mean: one_way_on_devs(&devs_mean, false),
        median: one_way_on_devs(&devs_med, false),
        median_adj: one_way_on_devs(&devs_med, true),
        trimmed: one_way_on_devs(&devs_trim, false),
    }
}

// ===========================================================================
// 4. base.crosstabs
// ===========================================================================

/// SPSS `CROSSTABS` procedure supporting 2D & 3D (Layer Tray) tables, Chi-Square,
/// Continuity Correction, Likelihood Ratio, Fisher's Exact (2x2), Symmetric/Directional
/// measures, Cohen's Kappa, and Risk Estimate (OR/RR).
pub struct CrosstabsProcedure;

impl StatisticalProcedure for CrosstabsProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "base.crosstabs".into(),
            name: "Crosstabs".into(),
            category: ProcedureCategory::DescriptiveStatistics,
            description: "Two-way and multi-way contingency tables with Chi-Square, Fisher Exact, measures of association, Kappa, and Odds/Risk ratios.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let rows = params.require_string_list("row_vars", true)?;
        let cols = params.require_string_list("col_vars", true)?;
        require_any_vars(dataset, rows)?;
        require_any_vars(dataset, cols)?;
        if let Some(layers) = params.get_string_list("layer_vars") {
            require_any_vars(dataset, layers)?;
        }
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let row_vars = params.require_string_list("row_vars", true)?.to_vec();
        let col_vars = params.require_string_list("col_vars", true)?.to_vec();
        let layer_vars = params
            .get_string_list("layer_vars")
            .map(<[String]>::to_vec)
            .unwrap_or_default();

        let show_expected = params.get_bool("show_expected").unwrap_or(false);
        let show_row_pct = params.get_bool("show_row_pct").unwrap_or(false);
        let show_col_pct = params.get_bool("show_col_pct").unwrap_or(false);
        let show_total_pct = params.get_bool("show_total_pct").unwrap_or(false);
        let show_residuals = params.get_bool("show_residuals").unwrap_or(false);
        let want_chi2 = params.get_bool("chi_square").unwrap_or(true);
        let want_symmetric = params.get_bool("symmetric_measures").unwrap_or(false);
        let want_directional = params.get_bool("directional_measures").unwrap_or(false);
        let want_kappa = params.get_bool("kappa").unwrap_or(false);
        let want_risk = params.get_bool("risk").unwrap_or(false);
        let inc_um = include_user_missing(ctx);

        let partitions = partition_dataset(dataset)?;
        let weights = extract_weights(dataset)?;

        let mut output = ProcedureOutput::new("base.crosstabs", "Crosstabs");
        output.push_item(OutputItem::Title("Crosstabs".into()));

        for split in &partitions {
            check_cancelled(ctx)?;
            let layer_buckets =
                build_factor_buckets(dataset, &layer_vars, &split.row_indices, inc_um)?;

            for rv in &row_vars {
                let r_col = extract_category_column(dataset, rv, inc_um)?;
                for cv in &col_vars {
                    check_cancelled(ctx)?;
                    let c_col = extract_category_column(dataset, cv, inc_um)?;

                    // Collect global row & column levels across all layers for consistent 3D grid
                    let mut r_levels_map: IndexMap<CategorySortKey, String> = IndexMap::new();
                    let mut c_levels_map: IndexMap<CategorySortKey, String> = IndexMap::new();
                    for &row_i in &split.row_indices {
                        if weights.get(row_i).copied().unwrap_or(0.0) <= 0.0 {
                            continue;
                        }
                        if let (Some((rk, rl)), Some((ck, cl))) = (
                            r_col.get(row_i).and_then(|x| x.as_ref()),
                            c_col.get(row_i).and_then(|x| x.as_ref()),
                        ) {
                            r_levels_map.entry(rk.clone()).or_insert_with(|| rl.clone());
                            c_levels_map.entry(ck.clone()).or_insert_with(|| cl.clone());
                        }
                    }

                    let mut r_levels: Vec<(CategorySortKey, String)> =
                        r_levels_map.into_iter().collect();
                    r_levels.sort_by(|a, b| a.0.cmp(&b.0));
                    let mut c_levels: Vec<(CategorySortKey, String)> =
                        c_levels_map.into_iter().collect();
                    c_levels.sort_by(|a, b| a.0.cmp(&b.0));

                    if r_levels.is_empty() || c_levels.is_empty() {
                        output.push_item(OutputItem::Warning(format!(
                            "Crosstab {rv} * {cv}: no valid cases available."
                        )));
                        continue;
                    }

                    let r_len = r_levels.len();
                    let c_len = c_levels.len();

                    // Build metric labels per row when extra cell details are requested
                    let mut metric_labels = vec!["Count".to_string()];
                    if show_expected {
                        metric_labels.push("Expected Count".into());
                    }
                    if show_row_pct {
                        metric_labels.push(format!("% within {rv}"));
                    }
                    if show_col_pct {
                        metric_labels.push(format!("% within {cv}"));
                    }
                    if show_total_pct {
                        metric_labels.push("% of Total".into());
                    }
                    if show_residuals {
                        metric_labels.push("Residual".into());
                        metric_labels.push("Std. Residual".into());
                        metric_labels.push("Adjusted Residual".into());
                    }
                    let multi_metric = metric_labels.len() > 1;

                    let mut ct_cells: Vec<PivotCell> = Vec::new();
                    let mut layer_labels: Vec<String> = Vec::new();
                    let mut layer_matrices: Vec<(String, Vec<Vec<f64>>)> = Vec::new();

                    for (l_idx, (l_lbl, l_rows)) in layer_buckets.iter().enumerate() {
                        layer_labels.push(l_lbl.clone());
                        let mut obs = vec![vec![0.0_f64; c_len]; r_len];
                        for &row_i in l_rows {
                            let w = weights.get(row_i).copied().unwrap_or(0.0);
                            if w <= 0.0 {
                                continue;
                            }
                            if let (Some((rk, _)), Some((ck, _))) = (
                                r_col.get(row_i).and_then(|x| x.as_ref()),
                                c_col.get(row_i).and_then(|x| x.as_ref()),
                            ) {
                                if let (Some(ri), Some(ci)) = (
                                    r_levels.iter().position(|(k, _)| k == rk),
                                    c_levels.iter().position(|(k, _)| k == ck),
                                ) {
                                    obs[ri][ci] += w;
                                }
                            }
                        }

                        let row_tots: Vec<f64> =
                            obs.iter().map(|r| r.iter().sum::<f64>()).collect();
                        let col_tots: Vec<f64> = (0..c_len)
                            .map(|c| obs.iter().map(|r| r[c]).sum::<f64>())
                            .collect();
                        let n_tot: f64 = row_tots.iter().sum();

                        for ri in 0..=r_len {
                            for ci in 0..=c_len {
                                let is_r_tot = ri == r_len;
                                let is_c_tot = ci == c_len;
                                let o = if is_r_tot && is_c_tot {
                                    n_tot
                                } else if is_r_tot {
                                    col_tots[ci]
                                } else if is_c_tot {
                                    row_tots[ri]
                                } else {
                                    obs[ri][ci]
                                };
                                let e = if is_r_tot || is_c_tot || n_tot <= 0.0 {
                                    o
                                } else {
                                    row_tots[ri] * col_tots[ci] / n_tot
                                };
                                let rp = if is_r_tot {
                                    if n_tot > 0.0 {
                                        100.0 * o / n_tot
                                    } else {
                                        0.0
                                    }
                                } else if row_tots[ri] > 0.0 {
                                    100.0 * o / row_tots[ri]
                                } else {
                                    0.0
                                };
                                let cp = if is_c_tot {
                                    if n_tot > 0.0 {
                                        100.0 * o / n_tot
                                    } else {
                                        0.0
                                    }
                                } else if col_tots[ci] > 0.0 {
                                    100.0 * o / col_tots[ci]
                                } else {
                                    0.0
                                };
                                let tp = if n_tot > 0.0 { 100.0 * o / n_tot } else { 0.0 };

                                let mut m_vals = vec![cell_num(o, 0)];
                                if show_expected {
                                    m_vals.push(cell_num(e, 1));
                                }
                                if show_row_pct {
                                    m_vals.push(cell_pct(rp, 1));
                                }
                                if show_col_pct {
                                    m_vals.push(cell_pct(cp, 1));
                                }
                                if show_total_pct {
                                    m_vals.push(cell_pct(tp, 1));
                                }
                                if show_residuals {
                                    if is_r_tot || is_c_tot || e <= 0.0 || n_tot <= 0.0 {
                                        m_vals.push(CellValue::Empty);
                                        m_vals.push(CellValue::Empty);
                                        m_vals.push(CellValue::Empty);
                                    } else {
                                        let res = o - e;
                                        let std_res = res / e.sqrt();
                                        let denom = (e
                                            * (1.0 - row_tots[ri] / n_tot)
                                            * (1.0 - col_tots[ci] / n_tot))
                                            .max(0.0)
                                            .sqrt();
                                        let adj_res =
                                            if denom > 1e-12 { res / denom } else { f64::NAN };
                                        m_vals.push(cell_num(res, 2));
                                        m_vals.push(cell_num(std_res, 2));
                                        m_vals.push(cell_num(adj_res, 2));
                                    }
                                }

                                for (mi, val) in m_vals.into_iter().enumerate() {
                                    let mut coords = Vec::new();
                                    if !layer_vars.is_empty() {
                                        coords.push(l_idx);
                                    }
                                    coords.push(ri);
                                    if multi_metric {
                                        coords.push(mi);
                                    }
                                    coords.push(ci);
                                    ct_cells.push(PivotCell {
                                        coords,
                                        value: val,
                                        footnote_refs: Vec::new(),
                                    });
                                }
                            }
                        }

                        layer_matrices.push((l_lbl.clone(), obs));
                    }

                    let mut r_dim_labels: Vec<String> =
                        r_levels.iter().map(|(_, l)| l.clone()).collect();
                    r_dim_labels.push("Total".into());
                    let mut c_dim_labels: Vec<String> =
                        c_levels.iter().map(|(_, l)| l.clone()).collect();
                    c_dim_labels.push("Total".into());

                    let mut row_dims = vec![PivotDimension::from_labels(rv, r_dim_labels)];
                    if multi_metric {
                        row_dims.push(PivotDimension::from_labels("Metric", metric_labels));
                    }
                    let col_dims = vec![PivotDimension::from_labels(cv, c_dim_labels)];
                    let layer_dims = if !layer_vars.is_empty() {
                        vec![PivotDimension::from_labels(
                            layer_vars.join(" * "),
                            layer_labels,
                        )]
                    } else {
                        Vec::new()
                    };

                    let ct_table = PivotTable {
                        id: Uuid::new_v4(),
                        title: title_with_split(&format!("{rv} * {cv} Crosstabulation"), split),
                        caption: None,
                        style: TableStylePreset::ApaStyle,
                        row_dimensions: row_dims,
                        col_dimensions: col_dims,
                        layer_dimensions: layer_dims,
                        cells: ct_cells,
                        footnotes: IndexMap::new(),
                    };
                    output.push_item(OutputItem::PivotTable(ct_table));

                    // Numeric codes for Linear-by-Linear & Eta when variables are numeric
                    let r_codes: Option<Vec<f64>> = r_levels
                        .iter()
                        .map(|(k, _)| match k {
                            CategorySortKey::Num(v) => Some(v.0),
                            CategorySortKey::Str(_) => None,
                        })
                        .collect();
                    let c_codes: Option<Vec<f64>> = c_levels
                        .iter()
                        .map(|(k, _)| match k {
                            CategorySortKey::Num(v) => Some(v.0),
                            CategorySortKey::Str(_) => None,
                        })
                        .collect();

                    for (l_lbl, obs) in &layer_matrices {
                        let suffix = if layer_vars.is_empty() {
                            String::new()
                        } else {
                            format!(" [{l_lbl}]")
                        };
                        if want_chi2 {
                            let chi_tbl = build_chi_square_table(
                                obs,
                                r_codes.as_deref(),
                                c_codes.as_deref(),
                                &title_with_split(
                                    &format!("Chi-Square Tests — {rv} * {cv}{suffix}"),
                                    split,
                                ),
                            )?;
                            output.push_item(OutputItem::PivotTable(chi_tbl));
                        }
                        if want_symmetric || want_kappa {
                            let sym_tbl = build_symmetric_measures_table(
                                obs,
                                want_kappa,
                                &title_with_split(
                                    &format!("Symmetric Measures — {rv} * {cv}{suffix}"),
                                    split,
                                ),
                            )?;
                            output.push_item(OutputItem::PivotTable(sym_tbl));
                        }
                        if want_directional {
                            let dir_tbl = build_directional_measures_table(
                                obs,
                                rv,
                                cv,
                                r_codes.as_deref(),
                                c_codes.as_deref(),
                                &title_with_split(
                                    &format!("Directional Measures — {rv} * {cv}{suffix}"),
                                    split,
                                ),
                            )?;
                            output.push_item(OutputItem::PivotTable(dir_tbl));
                        }
                        if want_risk {
                            if let Some(risk_tbl) = build_risk_estimate_table(
                                obs,
                                &title_with_split(
                                    &format!("Risk Estimate — {rv} * {cv}{suffix}"),
                                    split,
                                ),
                            )? {
                                output.push_item(OutputItem::PivotTable(risk_tbl));
                            } else {
                                output.push_item(OutputItem::Warning(format!(
                                    "Risk Estimate requires a 2x2 table ({rv} * {cv}{suffix} is {}x{}).",
                                    obs.len(),
                                    obs.first().map_or(0, Vec::len)
                                )));
                            }
                        }
                    }
                }
            }
        }

        Ok(output)
    }
}

/// Exact hypergeometric PMF $P(X = a)$ for a 2x2 table with margins $(r_1, r_2, c_1, c_2)$.
fn hypergeom_pmf(a: usize, r1: usize, r2: usize, c1: usize, n: usize) -> f64 {
    if a > r1 || a > c1 || c1 - a > r2 {
        return 0.0;
    }
    (ln_choose(r1, a) + ln_choose(r2, c1 - a) - ln_choose(n, c1)).exp()
}

/// Computes exact 2-sided and 1-sided Fisher's Exact Test p-values for a 2x2 table.
pub fn fisher_exact_2x2(a: usize, b: usize, c: usize, d: usize) -> (f64, f64) {
    let r1 = a + b;
    let r2 = c + d;
    let c1 = a + c;
    let n = r1 + r2;
    if n == 0 {
        return (1.0, 1.0);
    }
    let lo = c1.saturating_sub(r2);
    let hi = r1.min(c1);
    let p_obs = hypergeom_pmf(a, r1, r2, c1, n);

    let mut p_two = 0.0_f64;
    let mut p_le = 0.0_f64;
    let mut p_ge = 0.0_f64;
    for k in lo..=hi {
        let pk = hypergeom_pmf(k, r1, r2, c1, n);
        if pk <= p_obs * (1.0 + 1e-12) {
            p_two += pk;
        }
        if k <= a {
            p_le += pk;
        }
        if k >= a {
            p_ge += pk;
        }
    }
    (p_two.clamp(0.0, 1.0), p_le.min(p_ge).clamp(0.0, 1.0))
}

fn build_chi_square_table(
    obs: &[Vec<f64>],
    r_codes: Option<&[f64]>,
    c_codes: Option<&[f64]>,
    title: &str,
) -> StatResult<PivotTable> {
    let r = obs.len();
    let c = obs.first().map_or(0, Vec::len);
    let row_tots: Vec<f64> = obs.iter().map(|row| row.iter().sum::<f64>()).collect();
    let col_tots: Vec<f64> = (0..c)
        .map(|ci| obs.iter().map(|row| row[ci]).sum::<f64>())
        .collect();
    let n: f64 = row_tots.iter().sum();

    let mut pearson = 0.0_f64;
    let mut lr = 0.0_f64;
    let mut cells_lt5 = 0usize;
    let mut min_exp = f64::INFINITY;
    let total_cells = r * c;

    for i in 0..r {
        for j in 0..c {
            let e = if n > 0.0 {
                row_tots[i] * col_tots[j] / n
            } else {
                0.0
            };
            if e < 5.0 {
                cells_lt5 += 1;
            }
            if e < min_exp {
                min_exp = e;
            }
            let o = obs[i][j];
            if e > 0.0 {
                pearson += (o - e).powi(2) / e;
                if o > 0.0 {
                    lr += 2.0 * o * (o / e).ln();
                }
            }
        }
    }

    let df = if r > 1 && c > 1 {
        ((r - 1) * (c - 1)) as f64
    } else {
        0.0
    };
    let p_pearson = if df > 0.0 {
        Some(chi2_upper_p(pearson, df))
    } else {
        None
    };
    let p_lr = if df > 0.0 {
        Some(chi2_upper_p(lr, df))
    } else {
        None
    };

    let mut rows = vec!["Pearson Chi-Square".to_string()];
    let mut mat = vec![vec![
        cell_num(pearson, 3),
        cell_int(df as i64),
        cell_opt_p(p_pearson),
        CellValue::Empty,
        CellValue::Empty,
    ]];

    if r == 2 && c == 2 && n > 0.0 {
        let a = obs[0][0];
        let b = obs[0][1];
        let c_val = obs[1][0];
        let d = obs[1][1];
        let denom = row_tots[0] * row_tots[1] * col_tots[0] * col_tots[1];
        let yates = if denom > 0.0 {
            let diff = ((a * d - b * c_val).abs() - 0.5 * n).max(0.0);
            n * diff * diff / denom
        } else {
            0.0
        };
        rows.push("Continuity Correction".into());
        mat.push(vec![
            cell_num(yates, 3),
            cell_int(1),
            cell_p(chi2_upper_p(yates, 1.0)),
            CellValue::Empty,
            CellValue::Empty,
        ]);
    }

    rows.push("Likelihood Ratio".into());
    mat.push(vec![
        cell_num(lr, 3),
        cell_int(df as i64),
        cell_opt_p(p_lr),
        CellValue::Empty,
        CellValue::Empty,
    ]);

    if r == 2 && c == 2 && n > 0.0 {
        let (f2, f1) = fisher_exact_2x2(
            obs[0][0].round() as usize,
            obs[0][1].round() as usize,
            obs[1][0].round() as usize,
            obs[1][1].round() as usize,
        );
        rows.push("Fisher's Exact Test".into());
        mat.push(vec![
            CellValue::Empty,
            CellValue::Empty,
            CellValue::Empty,
            cell_p(f2),
            cell_p(f1),
        ]);
    }

    if let (Some(rc), Some(cc)) = (r_codes, c_codes) {
        if n > 1.0 && r > 1 && c > 1 {
            let r_mean: f64 = (0..r).map(|i| rc[i] * row_tots[i]).sum::<f64>() / n;
            let c_mean: f64 = (0..c).map(|j| cc[j] * col_tots[j]).sum::<f64>() / n;
            let mut sxx = 0.0;
            let mut syy = 0.0;
            let mut sxy = 0.0;
            for i in 0..r {
                for j in 0..c {
                    let w = obs[i][j];
                    let dx = rc[i] - r_mean;
                    let dy = cc[j] - c_mean;
                    sxx += w * dx * dx;
                    syy += w * dy * dy;
                    sxy += w * dx * dy;
                }
            }
            if sxx > 0.0 && syy > 0.0 {
                let corr = sxy / (sxx * syy).sqrt();
                let lbl = (n - 1.0) * corr * corr;
                rows.push("Linear-by-Linear Association".into());
                mat.push(vec![
                    cell_num(lbl, 3),
                    cell_int(1),
                    cell_p(chi2_upper_p(lbl, 1.0)),
                    CellValue::Empty,
                    CellValue::Empty,
                ]);
            }
        }
    }

    rows.push("N of Valid Cases".into());
    mat.push(vec![
        cell_num(n, 0),
        CellValue::Empty,
        CellValue::Empty,
        CellValue::Empty,
        CellValue::Empty,
    ]);

    let mut tbl = PivotTable::new_simple_2d(
        title,
        "Test",
        rows,
        "Metrics",
        vec![
            "Value".into(),
            "df".into(),
            "Asymptotic Sig. (2-sided)".into(),
            "Exact Sig. (2-sided)".into(),
            "Exact Sig. (1-sided)".into(),
        ],
        mat,
    )?;
    tbl.style = TableStylePreset::ApaStyle;
    let pct_lt5 = if total_cells > 0 {
        100.0 * (cells_lt5 as f64) / (total_cells as f64)
    } else {
        0.0
    };
    tbl.add_footnote(
        "a",
        format!(
            "{cells_lt5} cells ({pct_lt5:.1}%) have expected count less than 5. The minimum expected count is {:.2}.",
            if min_exp.is_finite() { min_exp } else { 0.0 }
        ),
    );
    Ok(tbl)
}

fn concordant_discordant(obs: &[Vec<f64>]) -> (f64, f64, f64, f64) {
    let r = obs.len();
    let c = obs.first().map_or(0, Vec::len);
    let mut p_sum = 0.0;
    let mut q_sum = 0.0;
    let mut t_r = 0.0;
    let mut t_c = 0.0;
    for i in 0..r {
        for j in 0..c {
            let nij = obs[i][j];
            if nij == 0.0 {
                continue;
            }
            let mut below_right = 0.0;
            let mut below_left = 0.0;
            for row_below in obs.iter().take(r).skip(i + 1) {
                for &val in row_below.iter().take(c).skip(j + 1) {
                    below_right += val;
                }
                for &val in row_below.iter().take(j) {
                    below_left += val;
                }
            }
            p_sum += nij * below_right;
            q_sum += nij * below_left;
        }
    }
    for row in obs {
        let rs: f64 = row.iter().sum();
        t_r += 0.5 * rs * (rs - 1.0);
    }
    for j in 0..c {
        let cs: f64 = obs.iter().map(|row| row[j]).sum();
        t_c += 0.5 * cs * (cs - 1.0);
    }
    (p_sum, q_sum, t_r, t_c)
}

fn build_symmetric_measures_table(
    obs: &[Vec<f64>],
    include_kappa: bool,
    title: &str,
) -> StatResult<PivotTable> {
    let r = obs.len();
    let c = obs.first().map_or(0, Vec::len);
    let row_tots: Vec<f64> = obs.iter().map(|row| row.iter().sum::<f64>()).collect();
    let col_tots: Vec<f64> = (0..c)
        .map(|ci| obs.iter().map(|row| row[ci]).sum::<f64>())
        .collect();
    let n: f64 = row_tots.iter().sum();

    let mut chi2 = 0.0_f64;
    for i in 0..r {
        for j in 0..c {
            let e = if n > 0.0 {
                row_tots[i] * col_tots[j] / n
            } else {
                0.0
            };
            if e > 0.0 {
                chi2 += (obs[i][j] - e).powi(2) / e;
            }
        }
    }
    let df = if r > 1 && c > 1 {
        ((r - 1) * (c - 1)) as f64
    } else {
        0.0
    };
    let p_chi2 = if df > 0.0 {
        Some(chi2_upper_p(chi2, df))
    } else {
        None
    };

    let phi = if n > 0.0 { (chi2 / n).sqrt() } else { f64::NAN };
    let min_dim = (r.min(c).saturating_sub(1)) as f64;
    let cramers_v = if n > 0.0 && min_dim > 0.0 {
        (chi2 / (n * min_dim)).sqrt()
    } else {
        f64::NAN
    };
    let cont_coeff = if n > 0.0 {
        (chi2 / (chi2 + n)).sqrt()
    } else {
        f64::NAN
    };

    let (p_conc, q_disc, tr, tc) = concordant_discordant(obs);
    let gamma = if p_conc + q_disc > 0.0 {
        (p_conc - q_disc) / (p_conc + q_disc)
    } else {
        f64::NAN
    };
    let n_pairs = 0.5 * n * (n - 1.0);
    let denom_b = ((n_pairs - tr) * (n_pairs - tc)).max(0.0).sqrt();
    let tau_b = if denom_b > 0.0 {
        (p_conc - q_disc) / denom_b
    } else {
        f64::NAN
    };
    let m_min = r.min(c) as f64;
    let tau_c = if n > 0.0 && m_min > 1.0 {
        2.0 * m_min * (p_conc - q_disc) / (n * n * (m_min - 1.0))
    } else {
        f64::NAN
    };

    let mut rows = vec![
        "Nominal by Nominal — Phi".into(),
        "Nominal by Nominal — Cramer's V".into(),
        "Nominal by Nominal — Contingency Coefficient".into(),
        "Ordinal by Ordinal — Kendall's tau-b".into(),
        "Ordinal by Ordinal — Kendall's tau-c".into(),
        "Ordinal by Ordinal — Gamma".into(),
    ];
    let mut mat = vec![
        vec![cell_num(phi, 3), CellValue::Empty, cell_opt_p(p_chi2)],
        vec![cell_num(cramers_v, 3), CellValue::Empty, cell_opt_p(p_chi2)],
        vec![
            cell_num(cont_coeff, 3),
            CellValue::Empty,
            cell_opt_p(p_chi2),
        ],
        vec![cell_num(tau_b, 3), CellValue::Empty, CellValue::Empty],
        vec![cell_num(tau_c, 3), CellValue::Empty, CellValue::Empty],
        vec![cell_num(gamma, 3), CellValue::Empty, CellValue::Empty],
    ];

    if include_kappa && r == c && n > 0.0 {
        let po: f64 = (0..r).map(|i| obs[i][i]).sum::<f64>() / n;
        let pe: f64 = (0..r).map(|i| (row_tots[i] / n) * (col_tots[i] / n)).sum();
        let kappa = if (1.0 - pe).abs() > 1e-12 {
            (po - pe) / (1.0 - pe)
        } else {
            f64::NAN
        };
        // Asymptotic standard error under H0: kappa = 0
        let sum_rc_sq: f64 = (0..r)
            .map(|i| {
                let pi = row_tots[i] / n;
                let qi = col_tots[i] / n;
                pi * qi * (pi + qi)
            })
            .sum();
        let var0 = (pe + pe * pe - sum_rc_sq) / (n * (1.0 - pe).powi(2));
        let se0 = if var0 > 0.0 { var0.sqrt() } else { f64::NAN };
        let z = if se0.is_finite() && se0 > 0.0 {
            kappa / se0
        } else {
            f64::NAN
        };
        let p_k = if z.is_finite() {
            Some(2.0 * (1.0 - normal_cdf(z.abs())))
        } else {
            None
        };
        rows.push("Measure of Agreement — Kappa".into());
        mat.push(vec![cell_num(kappa, 3), cell_num(se0, 3), cell_opt_p(p_k)]);
    }

    rows.push("N of Valid Cases".into());
    mat.push(vec![cell_num(n, 0), CellValue::Empty, CellValue::Empty]);

    let mut tbl = PivotTable::new_simple_2d(
        title,
        "Measure",
        rows,
        "Statistics",
        vec![
            "Value".into(),
            "Asymptotic Std. Error".into(),
            "Approximate Sig.".into(),
        ],
        mat,
    )?;
    tbl.style = TableStylePreset::ApaStyle;
    Ok(tbl)
}

fn build_directional_measures_table(
    obs: &[Vec<f64>],
    rv: &str,
    cv: &str,
    r_codes: Option<&[f64]>,
    c_codes: Option<&[f64]>,
    title: &str,
) -> StatResult<PivotTable> {
    let r = obs.len();
    let c = obs.first().map_or(0, Vec::len);
    let n: f64 = obs.iter().flat_map(|row| row.iter()).sum();
    let (p_conc, q_disc, tr, tc) = concordant_discordant(obs);
    let n_pairs = 0.5 * n * (n - 1.0);

    let d_r_dep = if (n_pairs - tc) > 0.0 {
        (p_conc - q_disc) / (n_pairs - tc)
    } else {
        f64::NAN
    };
    let d_c_dep = if (n_pairs - tr) > 0.0 {
        (p_conc - q_disc) / (n_pairs - tr)
    } else {
        f64::NAN
    };
    let d_sym = if (2.0 * n_pairs - tr - tc) > 0.0 {
        2.0 * (p_conc - q_disc) / (2.0 * n_pairs - tr - tc)
    } else {
        f64::NAN
    };

    let mut rows = vec![
        "Somers' d — Symmetric".into(),
        format!("Somers' d — {rv} Dependent"),
        format!("Somers' d — {cv} Dependent"),
    ];
    let mut mat = vec![
        vec![cell_num(d_sym, 3)],
        vec![cell_num(d_r_dep, 3)],
        vec![cell_num(d_c_dep, 3)],
    ];

    if let Some(rc) = r_codes {
        // Eta with row numeric dependent on col nominal
        let eta_r = compute_crosstab_eta_row_dep(obs, rc, r, c);
        rows.push(format!("Eta — {rv} Dependent"));
        mat.push(vec![cell_opt_num(eta_r, 3)]);
    }
    if let Some(cc) = c_codes {
        let mut trans = vec![vec![0.0; r]; c];
        for i in 0..r {
            for j in 0..c {
                trans[j][i] = obs[i][j];
            }
        }
        let eta_c = compute_crosstab_eta_row_dep(&trans, cc, c, r);
        rows.push(format!("Eta — {cv} Dependent"));
        mat.push(vec![cell_opt_num(eta_c, 3)]);
    }

    let mut tbl = PivotTable::new_simple_2d(
        title,
        "Measure",
        rows,
        "Statistic",
        vec!["Value".into()],
        mat,
    )?;
    tbl.style = TableStylePreset::ApaStyle;
    Ok(tbl)
}

fn compute_crosstab_eta_row_dep(
    obs: &[Vec<f64>],
    r_codes: &[f64],
    r: usize,
    c: usize,
) -> Option<f64> {
    let n: f64 = obs.iter().flat_map(|row| row.iter()).sum();
    if n <= 1.0 {
        return None;
    }
    let grand_mean: f64 = (0..r)
        .map(|i| r_codes[i] * obs[i].iter().sum::<f64>())
        .sum::<f64>()
        / n;
    let mut ss_tot = 0.0;
    let mut ss_within = 0.0;
    for j in 0..c {
        let nj: f64 = (0..r).map(|i| obs[i][j]).sum();
        if nj <= 0.0 {
            continue;
        }
        let mean_j: f64 = (0..r).map(|i| r_codes[i] * obs[i][j]).sum::<f64>() / nj;
        for i in 0..r {
            ss_tot += obs[i][j] * (r_codes[i] - grand_mean).powi(2);
            ss_within += obs[i][j] * (r_codes[i] - mean_j).powi(2);
        }
    }
    if ss_tot <= 1e-15 {
        return None;
    }
    Some((1.0 - ss_within / ss_tot).max(0.0).sqrt())
}

fn build_risk_estimate_table(obs: &[Vec<f64>], title: &str) -> StatResult<Option<PivotTable>> {
    if obs.len() != 2 || obs[0].len() != 2 {
        return Ok(None);
    }
    let a = obs[0][0];
    let b = obs[0][1];
    let c = obs[1][0];
    let d = obs[1][1];
    let r1 = a + b;
    let r2 = c + d;
    let n = r1 + r2;
    let z = 1.959_963_984_540_054_f64;

    let (or_val, or_lo, or_hi) = if a > 0.0 && b > 0.0 && c > 0.0 && d > 0.0 {
        let or = (a * d) / (b * c);
        let se = (1.0 / a + 1.0 / b + 1.0 / c + 1.0 / d).sqrt();
        (
            Some(or),
            Some((or.ln() - z * se).exp()),
            Some((or.ln() + z * se).exp()),
        )
    } else {
        (None, None, None)
    };

    let (rr1, rr1_lo, rr1_hi) = if a > 0.0 && c > 0.0 && r1 > 0.0 && r2 > 0.0 {
        let rr = (a / r1) / (c / r2);
        let se = (b / (a * r1) + d / (c * r2)).sqrt();
        (
            Some(rr),
            Some((rr.ln() - z * se).exp()),
            Some((rr.ln() + z * se).exp()),
        )
    } else {
        (None, None, None)
    };

    let (rr2, rr2_lo, rr2_hi) = if b > 0.0 && d > 0.0 && r1 > 0.0 && r2 > 0.0 {
        let rr = (b / r1) / (d / r2);
        let se = (a / (b * r1) + c / (d * r2)).sqrt();
        (
            Some(rr),
            Some((rr.ln() - z * se).exp()),
            Some((rr.ln() + z * se).exp()),
        )
    } else {
        (None, None, None)
    };

    let mut tbl = PivotTable::new_simple_2d(
        title,
        "Estimate",
        vec![
            "Odds Ratio (Row 1 / Row 2)".into(),
            "For cohort Col 1".into(),
            "For cohort Col 2".into(),
            "N of Valid Cases".into(),
        ],
        "95% Confidence Interval",
        vec!["Value".into(), "Lower".into(), "Upper".into()],
        vec![
            vec![
                cell_opt_num(or_val, 3),
                cell_opt_num(or_lo, 3),
                cell_opt_num(or_hi, 3),
            ],
            vec![
                cell_opt_num(rr1, 3),
                cell_opt_num(rr1_lo, 3),
                cell_opt_num(rr1_hi, 3),
            ],
            vec![
                cell_opt_num(rr2, 3),
                cell_opt_num(rr2_lo, 3),
                cell_opt_num(rr2_hi, 3),
            ],
            vec![cell_num(n, 0), CellValue::Empty, CellValue::Empty],
        ],
    )?;
    tbl.style = TableStylePreset::ApaStyle;
    Ok(Some(tbl))
}

// ===========================================================================
// 5. base.ratio
// ===========================================================================

/// SPSS `RATIO STATISTICS` procedure (Mean/Median/Weighted Ratio, PRD, COD).
pub struct RatioProcedure;

impl StatisticalProcedure for RatioProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "base.ratio".into(),
            name: "Ratio Statistics".into(),
            category: ProcedureCategory::DescriptiveStatistics,
            description: "Ratio statistics (Mean, Median, Weighted Mean, PRD, COD) for numerator/denominator pairs.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let num = params.require_string("numerator")?;
        let den = params.require_string("denominator")?;
        dataset.require_numeric(num)?;
        dataset.require_numeric(den)?;
        if let Some(grp) = params.get_string("group_var").filter(|s| !s.is_empty()) {
            dataset.require_variable(grp)?;
        }
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let num_var = params.require_string("numerator")?.to_string();
        let den_var = params.require_string("denominator")?.to_string();
        let grp_vars: Vec<String> = params
            .get_string("group_var")
            .filter(|s| !s.is_empty())
            .map(|s| vec![s.to_string()])
            .unwrap_or_default();
        let inc_um = include_user_missing(ctx);

        let num_col = dataset.extract_valid_f64(&num_var, inc_um, false)?;
        let den_col = dataset.extract_valid_f64(&den_var, inc_um, false)?;
        let partitions = partition_dataset(dataset)?;
        let weights = extract_weights(dataset)?;

        let mut output = ProcedureOutput::new("base.ratio", "Ratio Statistics");
        output.push_item(OutputItem::Title(format!(
            "Ratio Statistics for {num_var} / {den_var}"
        )));

        for split in &partitions {
            check_cancelled(ctx)?;
            let mut buckets = build_factor_buckets(dataset, &grp_vars, &split.row_indices, inc_um)?;
            if !grp_vars.is_empty() {
                buckets.push(("Overall".into(), split.row_indices.clone()));
            }

            let mut row_labels = Vec::new();
            let mut matrix = Vec::new();

            for (grp_lbl, grp_rows) in &buckets {
                let mut ratios: Vec<(f64, f64)> = Vec::new();
                let mut sum_num = 0.0_f64;
                let mut sum_den = 0.0_f64;
                for &r in grp_rows {
                    let w = weights.get(r).copied().unwrap_or(0.0);
                    if w <= 0.0 {
                        continue;
                    }
                    if let (Some(Some(a)), Some(Some(b))) = (num_col.get(r), den_col.get(r)) {
                        if a.is_finite() && b.is_finite() && b.abs() > 1e-15 {
                            ratios.push((a / b, w));
                            sum_num += w * a;
                            sum_den += w * b;
                        }
                    }
                }
                let m = weighted_moments(&ratios);
                let sorted = sorted_weighted_values(&ratios);
                let median = spss_haverage_quantile(&sorted, 0.5);
                let w_mean = if sum_den.abs() > 1e-15 {
                    Some(sum_num / sum_den)
                } else {
                    None
                };
                let prd = match (m.mean, w_mean) {
                    (Some(mr), Some(wm)) if wm.abs() > 1e-15 => Some(mr / wm),
                    _ => None,
                };
                let cod = median.and_then(|med| {
                    if med.abs() <= 1e-15 || m.weight_sum <= 0.0 {
                        None
                    } else {
                        let aad = ratios
                            .iter()
                            .map(|&(r, w)| w * (r - med).abs())
                            .sum::<f64>()
                            / m.weight_sum;
                        Some(100.0 * aad / med.abs())
                    }
                });

                row_labels.push(grp_lbl.clone());
                matrix.push(vec![
                    cell_num(m.weight_sum, 0),
                    cell_opt_num(m.mean, 4),
                    cell_opt_num(median, 4),
                    cell_opt_num(w_mean, 4),
                    cell_opt_num(prd, 4),
                    cell_opt_num(cod, 2),
                    cell_opt_num(m.std_dev, 4),
                    cell_opt_num(m.min, 4),
                    cell_opt_num(m.max, 4),
                ]);
            }

            let mut tbl = PivotTable::new_simple_2d(
                title_with_split(&format!("Ratio Statistics ({num_var} / {den_var})"), split),
                "Group",
                row_labels,
                "Statistics",
                vec![
                    "N".into(),
                    "Mean".into(),
                    "Median".into(),
                    "Weighted Mean".into(),
                    "Price Related Differential (PRD)".into(),
                    "Coefficient of Dispersion (COD %)".into(),
                    "Std. Deviation".into(),
                    "Minimum".into(),
                    "Maximum".into(),
                ],
                matrix,
            )?;
            tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(tbl));
        }

        Ok(output)
    }
}

// ===========================================================================
// 6. base.qq_pp (P-P & Q-Q Plots)
// ===========================================================================

/// SPSS `PPLOT` / Q-Q & P-P Plots procedure.
pub struct QqPpProcedure;

impl StatisticalProcedure for QqPpProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "base.qq_pp".into(),
            name: "Q-Q and P-P Plots".into(),
            category: ProcedureCategory::DescriptiveStatistics,
            description:
                "Normal, Uniform, and Exponential Q-Q and P-P probability plots with Blom ranks."
                    .into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let vars = params.require_string_list("variables", true)?;
        require_numeric_vars(dataset, vars)?;
        let dist = params
            .get_string("distribution")
            .unwrap_or("normal")
            .to_ascii_lowercase();
        if !matches!(dist.as_str(), "normal" | "uniform" | "exponential") {
            return Err(StatError::InvalidParameter {
                name: "distribution".into(),
                reason: format!(
                    "unsupported distribution '{dist}' (expected normal, uniform, exponential)"
                ),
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
        let plot_kind = params
            .get_string("plot_kind")
            .unwrap_or("qq")
            .to_ascii_lowercase();
        let dist = params
            .get_string("distribution")
            .unwrap_or("normal")
            .to_ascii_lowercase();
        let inc_um = include_user_missing(ctx);

        let partitions = partition_dataset(dataset)?;
        let weights = extract_weights(dataset)?;

        let title_label = if plot_kind == "pp" {
            "P-P Plots"
        } else {
            "Q-Q Plots"
        };
        let mut output = ProcedureOutput::new("base.qq_pp", title_label);
        output.push_item(OutputItem::Title(title_label.into()));

        for split in &partitions {
            check_cancelled(ctx)?;
            let mut param_rows = Vec::new();
            let mut param_mat = Vec::new();

            for var in &vars {
                let col = dataset.extract_valid_f64(var, inc_um, false)?;
                let vals: Vec<f64> = extract_weighted_values(&col, &weights, &split.row_indices)
                    .into_iter()
                    .map(|(x, _)| x)
                    .collect();
                let m = unweighted_moments(&vals);
                let (p1_lbl, p1, p2_lbl, p2) = match dist.as_str() {
                    "uniform" => ("Minimum", m.min, "Maximum", m.max),
                    "exponential" => (
                        "Scale (1/Mean)",
                        m.mean.filter(|&x| x > 0.0).map(|x| 1.0 / x),
                        "Mean",
                        m.mean,
                    ),
                    _ => ("Location (Mean)", m.mean, "Scale (SD)", m.std_dev),
                };

                param_rows.push(var_display_name(dataset, var));
                param_mat.push(vec![
                    cell_int(vals.len() as i64),
                    CellValue::Text(format!(
                        "{p1_lbl}: {}",
                        p1.map_or(".".into(), |v| format!("{v:.4}"))
                    )),
                    CellValue::Text(format!(
                        "{p2_lbl}: {}",
                        p2.map_or(".".into(), |v| format!("{v:.4}"))
                    )),
                ]);

                if vals.len() >= 3 {
                    let points = if plot_kind == "pp" {
                        compute_pp_points(&vals, &dist)
                    } else {
                        compute_qq_points(&vals, &dist)
                    };
                    output.push_item(OutputItem::Chart(ChartSpec {
                        id: Uuid::new_v4(),
                        chart_type: if plot_kind == "pp" {
                            ChartType::PPPlot
                        } else {
                            ChartType::QQPlot
                        },
                        title: title_with_split(
                            &format!(
                                "{} {} Plot of {var}",
                                dist.to_uppercase(),
                                if plot_kind == "pp" { "P-P" } else { "Q-Q" }
                            ),
                            split,
                        ),
                        subtitle: Some("Blom's proportion estimation formula".into()),
                        spec_json: json!({
                            "variable": var,
                            "distribution": dist,
                            "plot_kind": plot_kind,
                            "points": points,
                        }),
                    }));
                }
            }

            let mut tbl = PivotTable::new_simple_2d(
                title_with_split(
                    &format!("Estimated Distribution Parameters ({dist})"),
                    split,
                ),
                "Variable",
                param_rows,
                "Parameters",
                vec!["Valid N".into(), "Parameter 1".into(), "Parameter 2".into()],
                param_mat,
            )?;
            tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(tbl));
        }

        Ok(output)
    }
}

fn compute_qq_points(values: &[f64], dist: &str) -> Vec<serde_json::Value> {
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let n = sorted.len() as f64;
    let m = unweighted_moments(&sorted);
    let mean = m.mean.unwrap_or(0.0);
    let sd = m.std_dev.unwrap_or(1.0).max(1e-12);
    let min_v = m.min.unwrap_or(0.0);
    let max_v = m.max.unwrap_or(1.0);

    sorted
        .iter()
        .enumerate()
        .map(|(i, &obs)| {
            let p = (((i + 1) as f64) - 0.375) / (n + 0.25);
            let expected = match dist {
                "uniform" => min_v + p * (max_v - min_v),
                "exponential" => {
                    let lam = if mean > 0.0 { 1.0 / mean } else { 1.0 };
                    -(1.0 - p).max(1e-12).ln() / lam
                }
                _ => mean + sd * normal_inv_cdf(p),
            };
            json!({ "observed": obs, "expected": expected, "detrended": obs - expected })
        })
        .collect()
}

fn compute_pp_points(values: &[f64], dist: &str) -> Vec<serde_json::Value> {
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let n = sorted.len() as f64;
    let m = unweighted_moments(&sorted);
    let mean = m.mean.unwrap_or(0.0);
    let sd = m.std_dev.unwrap_or(1.0).max(1e-12);
    let min_v = m.min.unwrap_or(0.0);
    let span = (m.max.unwrap_or(1.0) - min_v).max(1e-12);

    sorted
        .iter()
        .enumerate()
        .map(|(i, &obs)| {
            let obs_p = (((i + 1) as f64) - 0.375) / (n + 0.25);
            let exp_p = match dist {
                "uniform" => ((obs - min_v) / span).clamp(0.0, 1.0),
                "exponential" => {
                    let lam = if mean > 0.0 { 1.0 / mean } else { 1.0 };
                    if obs <= 0.0 {
                        0.0
                    } else {
                        1.0 - (-lam * obs).exp()
                    }
                }
                _ => normal_cdf((obs - mean) / sd),
            };
            json!({ "observed_prob": obs_p, "expected_prob": exp_p, "detrended": obs_p - exp_p })
        })
        .collect()
}
