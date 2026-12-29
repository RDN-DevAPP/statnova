//! Shared numerical primitives, Split-File partitioning, weighted moments,
//! SPSS quantiles, tie-corrected ranks, and high-precision probability
//! distributions for `stat-base`.

use std::cmp::Ordering;

use indexmap::IndexMap;
use ordered_float::OrderedFloat;
use stat_core::prelude::{
    CellValue, Dataset, ExecutionContext, MissingValueHandling, SplitFileConfig, StatError,
    StatResult,
};
use statrs::distribution::{
    ChiSquared, Continuous, ContinuousCDF, FisherSnedecor, Normal, StudentsT,
};
use statrs::function::gamma::ln_gamma;

// ---------------------------------------------------------------------------
// Safe CellValue helpers (never leak NaN or Inf)
// ---------------------------------------------------------------------------

/// Builds a finite [`CellValue::Number`] or [`CellValue::Missing`] if non-finite.
pub fn cell_num(value: f64, decimals: u8) -> CellValue {
    if value.is_finite() {
        let cleaned = if value == 0.0 { 0.0 } else { value };
        CellValue::Number {
            value: cleaned,
            decimals,
        }
    } else {
        CellValue::Missing
    }
}

/// Builds a [`CellValue::Number`] from an optional float.
pub fn cell_opt_num(value: Option<f64>, decimals: u8) -> CellValue {
    match value {
        Some(v) => cell_num(v, decimals),
        None => CellValue::Missing,
    }
}

/// Builds a finite [`CellValue::Percent`] or [`CellValue::Missing`].
pub fn cell_pct(value: f64, decimals: u8) -> CellValue {
    if value.is_finite() {
        let cleaned = if value == 0.0 { 0.0 } else { value };
        CellValue::Percent {
            value: cleaned,
            decimals,
        }
    } else {
        CellValue::Missing
    }
}

/// Builds a finite [`CellValue::PValue`] clamped to `[0, 1]`, or [`CellValue::Missing`].
pub fn cell_p(value: f64) -> CellValue {
    if value.is_finite() {
        CellValue::PValue(value.clamp(0.0, 1.0))
    } else {
        CellValue::Missing
    }
}

/// Builds a [`CellValue::PValue`] from an optional float.
pub fn cell_opt_p(value: Option<f64>) -> CellValue {
    match value {
        Some(p) => cell_p(p),
        None => CellValue::Missing,
    }
}

/// Builds a [`CellValue::Integer`] from an integer count.
pub fn cell_int(value: i64) -> CellValue {
    CellValue::Integer(value)
}

/// Formats a variable's display name (`Label (name)` or `name`).
pub fn var_display_name(dataset: &Dataset, var: &str) -> String {
    if let Some(meta) = dataset.get_variable(var) {
        if let Some(lbl) = meta
            .label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return format!("{lbl} ({var})");
        }
    }
    var.to_string()
}

/// Checks cooperative cancellation on the [`ExecutionContext`].
pub fn check_cancelled(ctx: &ExecutionContext) -> StatResult<()> {
    if ctx.is_cancelled() {
        Err(StatError::Cancelled)
    } else {
        Ok(())
    }
}

/// Returns whether user-missing values should be treated as valid for `ctx`.
pub fn include_user_missing(ctx: &ExecutionContext) -> bool {
    matches!(
        ctx.missing_handling,
        MissingValueHandling::IncludeUserMissing
    )
}

/// Formats a split-group prefix for table titles.
pub fn title_with_split(base_title: &str, split: &SplitPartition) -> String {
    if split.is_split {
        format!("{base_title} [{}]", split.label)
    } else {
        base_title.to_string()
    }
}

// ---------------------------------------------------------------------------
// Split-File partitioning & weights
// ---------------------------------------------------------------------------

/// A single active-case partition produced by respecting `FILTER` and `SPLIT FILE`.
#[derive(Debug, Clone)]
pub struct SplitPartition {
    /// Human-readable group description (e.g. `"gender = Laki-laki"` or `"All Cases"`).
    pub label: String,
    /// Zero-based dataset row indices belonging to this partition.
    pub row_indices: Vec<usize>,
    /// `true` when `SPLIT FILE` is active.
    pub is_split: bool,
}

/// Key used to sort distinct group/category values deterministically.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CategorySortKey {
    /// Numeric key sorted numerically.
    Num(OrderedFloat<f64>),
    /// String key sorted lexicographically.
    Str(String),
}

/// Extracts per-row category `(sort_key, display_label)` for any numeric or string variable.
///
/// Missing values (system-missing, and user-missing unless `include_user_missing`) become `None`.
pub fn extract_category_column(
    dataset: &Dataset,
    var: &str,
    include_user_missing: bool,
) -> StatResult<Vec<Option<(CategorySortKey, String)>>> {
    let meta = dataset.require_variable(var)?;
    if meta.var_type.is_numeric() {
        let vals = dataset.extract_valid_f64(var, include_user_missing, false)?;
        let dec = usize::from(meta.decimals);
        Ok(vals
            .into_iter()
            .map(|opt| {
                opt.map(|v| {
                    let clean = if v == 0.0 { 0.0 } else { v };
                    let label = meta
                        .value_labels
                        .get_f64(clean)
                        .map(str::to_string)
                        .unwrap_or_else(|| {
                            if dec == 0 && (clean - clean.round()).abs() < 1e-10 {
                                format!("{}", clean.round() as i64)
                            } else {
                                format!("{clean:.dec$}")
                            }
                        });
                    (CategorySortKey::Num(OrderedFloat(clean)), label)
                })
            })
            .collect())
    } else {
        let vals = dataset.extract_valid_str(var, include_user_missing, false)?;
        Ok(vals
            .into_iter()
            .map(|opt| {
                opt.map(|s| {
                    let trimmed = s.trim_end().to_string();
                    let label = meta
                        .value_labels
                        .get_str(&trimmed)
                        .map(str::to_string)
                        .unwrap_or_else(|| trimmed.clone());
                    (CategorySortKey::Str(trimmed), label)
                })
            })
            .collect())
    }
}

/// Partitions active (filtered) row indices according to `Dataset::split_file`.
pub fn partition_dataset(dataset: &Dataset) -> StatResult<Vec<SplitPartition>> {
    let mask = dataset.active_row_mask()?;
    let active_rows: Vec<usize> = mask
        .iter()
        .enumerate()
        .filter_map(|(i, &keep)| keep.then_some(i))
        .collect();

    let split_vars = match dataset.split_file() {
        SplitFileConfig::Off => {
            return Ok(vec![SplitPartition {
                label: "All Cases".to_string(),
                row_indices: active_rows,
                is_split: false,
            }]);
        }
        SplitFileConfig::CompareGroups(vars) | SplitFileConfig::OrganizeOutputByGroups(vars) => {
            vars
        }
    };

    if split_vars.is_empty() {
        return Ok(vec![SplitPartition {
            label: "All Cases".to_string(),
            row_indices: active_rows,
            is_split: false,
        }]);
    }

    let mut split_cols: Vec<Vec<Option<(CategorySortKey, String)>>> =
        Vec::with_capacity(split_vars.len());
    for var in split_vars {
        split_cols.push(extract_category_column(dataset, var, false)?);
    }

    type SplitCompositeKey = Vec<Option<CategorySortKey>>;
    let mut groups: IndexMap<SplitCompositeKey, (String, Vec<usize>)> = IndexMap::new();

    for &row in &active_rows {
        let mut key: SplitCompositeKey = Vec::with_capacity(split_vars.len());
        let mut label_parts: Vec<String> = Vec::with_capacity(split_vars.len());
        for (col_idx, var) in split_vars.iter().enumerate() {
            match split_cols
                .get(col_idx)
                .and_then(|c| c.get(row))
                .and_then(|x| x.as_ref())
            {
                Some((sk, lbl)) => {
                    key.push(Some(sk.clone()));
                    label_parts.push(format!("{var} = {lbl}"));
                }
                None => {
                    key.push(None);
                    label_parts.push(format!("{var} = Missing"));
                }
            }
        }
        let label = label_parts.join(", ");
        groups
            .entry(key)
            .or_insert_with(|| (label, Vec::new()))
            .1
            .push(row);
    }

    let mut entries: Vec<(SplitCompositeKey, String, Vec<usize>)> = groups
        .into_iter()
        .map(|(k, (lbl, rows))| (k, lbl, rows))
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));

    Ok(entries
        .into_iter()
        .map(|(_, label, row_indices)| SplitPartition {
            label,
            row_indices,
            is_split: true,
        })
        .collect())
}

/// Extracts per-row case weights (`1.0` when unweighted; `0.0` for missing or non-positive weights).
pub fn extract_weights(dataset: &Dataset) -> StatResult<Vec<f64>> {
    let n = dataset.row_count();
    let Some(wvar) = dataset.weight_variable() else {
        return Ok(vec![1.0; n]);
    };
    let vals = dataset.extract_valid_f64(wvar, false, false)?;
    Ok(vals
        .into_iter()
        .map(|v| match v {
            Some(w) if w.is_finite() && w > 0.0 => w,
            _ => 0.0,
        })
        .collect())
}

/// Extracts valid `(value, weight)` pairs for `rows` (excluding missing values and non-positive weights).
pub fn extract_weighted_values(
    col: &[Option<f64>],
    weights: &[f64],
    rows: &[usize],
) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for &r in rows {
        let w = weights.get(r).copied().unwrap_or(0.0);
        if w <= 0.0 {
            continue;
        }
        if let Some(Some(v)) = col.get(r) {
            if v.is_finite() {
                out.push((*v, w));
            }
        }
    }
    out
}

/// Extracts `(row_index, value, weight)` triples for `rows`.
pub fn extract_indexed_weighted_values(
    col: &[Option<f64>],
    weights: &[f64],
    rows: &[usize],
) -> Vec<(usize, f64, f64)> {
    let mut out = Vec::new();
    for &r in rows {
        let w = weights.get(r).copied().unwrap_or(0.0);
        if w <= 0.0 {
            continue;
        }
        if let Some(Some(v)) = col.get(r) {
            if v.is_finite() {
                out.push((r, *v, w));
            }
        }
    }
    out
}

/// Extracts listwise-complete rows across multiple numeric columns.
/// Returns `(rows_by_case, row_weights)` where `rows_by_case[i][j]` is case `i`, variable `j`.
pub fn extract_listwise_matrix(
    cols: &[Vec<Option<f64>>],
    weights: &[f64],
    rows: &[usize],
) -> (Vec<Vec<f64>>, Vec<f64>) {
    let mut mat = Vec::new();
    let mut ws = Vec::new();
    let k = cols.len();
    for &r in rows {
        let w = weights.get(r).copied().unwrap_or(0.0);
        if w <= 0.0 {
            continue;
        }
        let mut row_vals = Vec::with_capacity(k);
        let mut all_valid = true;
        for col in cols {
            match col.get(r).and_then(|x| *x) {
                Some(v) if v.is_finite() => row_vals.push(v),
                _ => {
                    all_valid = false;
                    break;
                }
            }
        }
        if all_valid {
            mat.push(row_vals);
            ws.push(w);
        }
    }
    (mat, ws)
}

/// Extracts valid paired `(x, y, weight)` triples for `rows`.
pub fn extract_paired_values(
    col_x: &[Option<f64>],
    col_y: &[Option<f64>],
    weights: &[f64],
    rows: &[usize],
) -> Vec<(f64, f64, f64)> {
    let mut out = Vec::new();
    for &r in rows {
        let w = weights.get(r).copied().unwrap_or(0.0);
        if w <= 0.0 {
            continue;
        }
        if let (Some(Some(x)), Some(Some(y))) = (col_x.get(r), col_y.get(r)) {
            if x.is_finite() && y.is_finite() {
                out.push((*x, *y, w));
            }
        }
    }
    out
}

/// Checks that a variable exists and is numeric.
pub fn require_numeric_vars(dataset: &Dataset, vars: &[String]) -> StatResult<()> {
    for v in vars {
        dataset.require_numeric(v)?;
    }
    Ok(())
}

/// Checks that all variables exist (numeric or string).
pub fn require_any_vars(dataset: &Dataset, vars: &[String]) -> StatResult<()> {
    for v in vars {
        dataset.require_variable(v)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Weighted Moments (SPSS standard two-pass / Welford)
// ---------------------------------------------------------------------------

/// Summary moments computed with SPSS weighted formulas.
#[derive(Debug, Clone, Default)]
pub struct WeightedMoments {
    /// Total valid weight $W = \sum w_i$.
    pub weight_sum: f64,
    /// Raw number of valid observations.
    pub raw_count: usize,
    /// Weighted sum $\sum w_i x_i$.
    pub sum: f64,
    /// Weighted arithmetic mean.
    pub mean: Option<f64>,
    /// Sample variance $s^2 = M_2 / (W - 1)$.
    pub variance: Option<f64>,
    /// Sample standard deviation $s = \sqrt{s^2}$.
    pub std_dev: Option<f64>,
    /// Standard error of the mean $s / \sqrt{W}$.
    pub sem: Option<f64>,
    /// Unbiased sample skewness $G_1$ (SPSS definition).
    pub skewness: Option<f64>,
    /// Standard error of skewness $SE_{G_1}$.
    pub se_skewness: Option<f64>,
    /// Unbiased excess kurtosis $G_2$ (SPSS definition).
    pub kurtosis: Option<f64>,
    /// Standard error of kurtosis $SE_{G_2}$.
    pub se_kurtosis: Option<f64>,
    /// Minimum value.
    pub min: Option<f64>,
    /// Maximum value.
    pub max: Option<f64>,
    /// Range (`max - min`).
    pub range: Option<f64>,
    /// Centered sum of squares $M_2 = \sum w_i (x_i - \bar{x})^2$.
    pub m2: f64,
}

/// Computes numerically stable weighted moments matching IBM SPSS definitions.
pub fn weighted_moments(samples: &[(f64, f64)]) -> WeightedMoments {
    let mut w_sum = 0.0_f64;
    let mut raw_count = 0usize;
    let mut sum = 0.0_f64;
    let mut mean_acc = 0.0_f64;
    let mut min_val = f64::INFINITY;
    let mut max_val = f64::NEG_INFINITY;

    // Pass 1: Welford weighted mean, sum, min, max
    for &(x, w) in samples {
        if !x.is_finite() || !w.is_finite() || w <= 0.0 {
            continue;
        }
        raw_count += 1;
        w_sum += w;
        sum += w * x;
        mean_acc += (w / w_sum) * (x - mean_acc);
        if x < min_val {
            min_val = x;
        }
        if x > max_val {
            max_val = x;
        }
    }

    if raw_count == 0 || w_sum <= 0.0 {
        return WeightedMoments::default();
    }

    // Pass 2: compensated central moments around Welford mean
    let mean = mean_acc;
    let mut m2 = 0.0_f64;
    let mut m3 = 0.0_f64;
    let mut m4 = 0.0_f64;
    let mut comp = 0.0_f64;
    for &(x, w) in samples {
        if !x.is_finite() || !w.is_finite() || w <= 0.0 {
            continue;
        }
        let d = x - mean;
        comp += w * d;
        let d2 = d * d;
        m2 += w * d2;
        m3 += w * d2 * d;
        m4 += w * d2 * d2;
    }
    // Two-pass correction for M2
    m2 = (m2 - (comp * comp) / w_sum).max(0.0);

    let variance = if w_sum > 1.0 {
        Some(m2 / (w_sum - 1.0))
    } else {
        None
    };
    let std_dev = variance.map(f64::sqrt);
    let sem = std_dev.map(|s| s / w_sum.sqrt());

    let se_skewness = if w_sum > 2.0 {
        let num = 6.0 * w_sum * (w_sum - 1.0);
        let den = (w_sum - 2.0) * (w_sum + 1.0) * (w_sum + 3.0);
        if den > 0.0 {
            Some((num / den).sqrt())
        } else {
            None
        }
    } else {
        None
    };

    let skewness = match (std_dev, w_sum > 2.0) {
        (Some(s), true) if s > 0.0 => {
            let s3 = s * s * s;
            let g1 = (w_sum / ((w_sum - 1.0) * (w_sum - 2.0))) * (m3 / s3);
            if g1.is_finite() {
                Some(g1)
            } else {
                None
            }
        }
        _ => None,
    };

    let se_kurtosis = match (se_skewness, w_sum > 3.0) {
        (Some(ses), true) => {
            let num = 4.0 * (w_sum * w_sum - 1.0) * ses * ses;
            let den = (w_sum - 3.0) * (w_sum + 5.0);
            if den > 0.0 {
                Some((num / den).sqrt())
            } else {
                None
            }
        }
        _ => None,
    };

    let kurtosis = match (variance, w_sum > 3.0) {
        (Some(v), true) if v > 0.0 => {
            let s4 = v * v;
            let term1 = (w_sum * (w_sum + 1.0)) / ((w_sum - 1.0) * (w_sum - 2.0) * (w_sum - 3.0))
                * (m4 / s4);
            let term2 = (3.0 * (w_sum - 1.0) * (w_sum - 1.0)) / ((w_sum - 2.0) * (w_sum - 3.0));
            let g2 = term1 - term2;
            if g2.is_finite() {
                Some(g2)
            } else {
                None
            }
        }
        _ => None,
    };

    WeightedMoments {
        weight_sum: w_sum,
        raw_count,
        sum,
        mean: Some(mean),
        variance,
        std_dev,
        sem,
        skewness,
        se_skewness,
        kurtosis,
        se_kurtosis,
        min: Some(min_val),
        max: Some(max_val),
        range: Some(max_val - min_val),
        m2,
    }
}

/// Computes weighted moments on unweighted slice `&[f64]`.
pub fn unweighted_moments(values: &[f64]) -> WeightedMoments {
    let pairs: Vec<(f64, f64)> = values.iter().map(|&v| (v, 1.0)).collect();
    weighted_moments(&pairs)
}

// ---------------------------------------------------------------------------
// SPSS HAVERAGE Quantiles & Weighted Mode / Trimmed Mean
// ---------------------------------------------------------------------------

/// Sorts `(value, weight)` pairs ascending by value, collapsing exact duplicates by summing weights.
pub fn sorted_weighted_values(samples: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut items: Vec<(f64, f64)> = samples
        .iter()
        .copied()
        .filter(|&(x, w)| x.is_finite() && w.is_finite() && w > 0.0)
        .collect();
    items.sort_by(|a, b| a.0.total_cmp(&b.0));
    items
}

/// Computes the SPSS `HAVERAGE` (Weighted Average at $X_{(t)}$, $t = (W+1)p$) quantile.
/// `p` is in `[0.0, 1.0]`.
pub fn spss_haverage_quantile(sorted: &[(f64, f64)], p: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let w_total: f64 = sorted.iter().map(|&(_, w)| w).sum();
    if w_total <= 0.0 {
        return None;
    }
    if sorted.len() == 1 {
        return Some(sorted[0].0);
    }

    let p = p.clamp(0.0, 1.0);
    let tc = (w_total + 1.0) * p;
    if tc <= sorted[0].1 {
        return Some(sorted[0].0);
    }
    if tc >= w_total {
        return Some(sorted[sorted.len() - 1].0);
    }

    // SPSS HAVERAGE algorithm over distinct ordered values with cumulative weights:
    // Collapse identical values first so tie weights aggregate cleanly.
    let mut distinct: Vec<(f64, f64)> = Vec::with_capacity(sorted.len());
    for &(x, w) in sorted {
        if let Some(last) = distinct.last_mut() {
            if (last.0 - x).abs() <= 1e-15 {
                last.1 += w;
                continue;
            }
        }
        distinct.push((x, w));
    }

    if distinct.len() == 1 {
        return Some(distinct[0].0);
    }

    let mut cc_prev = 0.0_f64;
    for i in 0..distinct.len() {
        let (x_i, c_i) = distinct[i];
        let cc_i = cc_prev + c_i;
        if tc < cc_i {
            if i == 0 {
                return Some(x_i);
            }
            let x_prev = distinct[i - 1].0;
            let g_star = tc - cc_prev;
            if g_star >= 1.0 {
                return Some(x_i);
            }
            return Some((1.0 - g_star) * x_prev + g_star * x_i);
        }
        if (tc - cc_i).abs() <= 1e-12 {
            return Some(x_i);
        }
        cc_prev = cc_i;
    }
    Some(distinct[distinct.len() - 1].0)
}

/// Computes the 5% trimmed mean (SPSS `EXAMINE` definition) on sorted `(value, weight)` pairs.
pub fn spss_trimmed_mean(sorted: &[(f64, f64)], trim_fraction: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let w_total: f64 = sorted.iter().map(|&(_, w)| w).sum();
    if w_total <= 0.0 {
        return None;
    }
    let trim_w = w_total * trim_fraction;
    let remaining_w = w_total - 2.0 * trim_w;
    if remaining_w <= 0.0 {
        return None;
    }

    let lo_cut = trim_w;
    let hi_cut = w_total - trim_w;
    let mut cum = 0.0_f64;
    let mut sum = 0.0_f64;
    for &(x, w) in sorted {
        let start = cum;
        let end = cum + w;
        cum = end;
        let overlap_start = start.max(lo_cut);
        let overlap_end = end.min(hi_cut);
        if overlap_end > overlap_start {
            sum += (overlap_end - overlap_start) * x;
        }
    }
    Some(sum / remaining_w)
}

/// Computes the mode (smallest mode if multimodal) and whether multiple modes exist.
pub fn weighted_mode(sorted: &[(f64, f64)]) -> Option<(f64, bool)> {
    if sorted.is_empty() {
        return None;
    }
    let mut counts: Vec<(f64, f64)> = Vec::new();
    for &(x, w) in sorted {
        if let Some(last) = counts.last_mut() {
            if (last.0 - x).abs() <= 1e-12 {
                last.1 += w;
                continue;
            }
        }
        counts.push((x, w));
    }
    let mut best_val = counts[0].0;
    let mut best_w = counts[0].1;
    let mut multi = false;
    for &(x, w) in counts.iter().skip(1) {
        if w > best_w + 1e-12 {
            best_w = w;
            best_val = x;
            multi = false;
        } else if (w - best_w).abs() <= 1e-12 {
            multi = true;
        }
    }
    Some((best_val, multi))
}

// ---------------------------------------------------------------------------
// Ranks with tie correction
// ---------------------------------------------------------------------------

/// Computes 1-based mid-ranks for `values` and the tie correction sum $\sum (t_j^3 - t_j)$.
pub fn average_ranks_with_ties(values: &[f64]) -> (Vec<f64>, f64) {
    let n = values.len();
    if n == 0 {
        return (Vec::new(), 0.0);
    }
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| values[a].total_cmp(&values[b]));

    let mut ranks = vec![0.0_f64; n];
    let mut tie_sum = 0.0_f64;
    let mut i = 0usize;
    while i < n {
        let mut j = i + 1;
        while j < n && (values[order[j]] - values[order[i]]).abs() <= 1e-12 {
            j += 1;
        }
        let t = (j - i) as f64;
        let avg_rank = 0.5 * ((i + 1) as f64 + j as f64);
        for &idx in &order[i..j] {
            ranks[idx] = avg_rank;
        }
        if j - i > 1 {
            tie_sum += t * t * t - t;
        }
        i = j;
    }
    (ranks, tie_sum)
}

// ---------------------------------------------------------------------------
// Probability distributions & p-values
// ---------------------------------------------------------------------------

/// Standard normal CDF $\Phi(z)$.
pub fn normal_cdf(z: f64) -> f64 {
    if !z.is_finite() {
        return if z.is_sign_positive() { 1.0 } else { 0.0 };
    }
    match Normal::new(0.0, 1.0) {
        Ok(n) => n.cdf(z),
        Err(_) => f64::NAN,
    }
}

/// Standard normal PDF $\phi(z)$.
pub fn normal_pdf(z: f64) -> f64 {
    if !z.is_finite() {
        return 0.0;
    }
    match Normal::new(0.0, 1.0) {
        Ok(n) => n.pdf(z),
        Err(_) => f64::NAN,
    }
}

/// Standard normal inverse CDF $\Phi^{-1}(p)$ for $p \in (0, 1)$.
pub fn normal_inv_cdf(p: f64) -> f64 {
    if !p.is_finite() || p <= 0.0 || p >= 1.0 {
        return f64::NAN;
    }
    match Normal::new(0.0, 1.0) {
        Ok(n) => n.inverse_cdf(p),
        Err(_) => f64::NAN,
    }
}

/// Two-tailed p-value for Student's $t$ statistic with `df > 0`.
pub fn t_two_tailed_p(t: f64, df: f64) -> f64 {
    if !t.is_finite() || !df.is_finite() || df <= 0.0 {
        return f64::NAN;
    }
    match StudentsT::new(0.0, 1.0, df) {
        Ok(dist) => (2.0 * (1.0 - dist.cdf(t.abs()))).clamp(0.0, 1.0),
        Err(_) => f64::NAN,
    }
}

/// One-tailed upper p-value $P(T > |t|)$ for Student's $t$ statistic with `df > 0`.
pub fn t_one_tailed_p(t: f64, df: f64) -> f64 {
    0.5 * t_two_tailed_p(t, df)
}

/// Inverse CDF of Student's $t$ distribution at cumulative probability `p` in `(0, 1)`.
pub fn t_inv_cdf(p: f64, df: f64) -> f64 {
    if !p.is_finite() || p <= 0.0 || p >= 1.0 || !df.is_finite() || df <= 0.0 {
        return f64::NAN;
    }
    match StudentsT::new(0.0, 1.0, df) {
        Ok(dist) => dist.inverse_cdf(p),
        Err(_) => f64::NAN,
    }
}

/// Upper-tail p-value $P(F_{df_1, df_2} \ge f)$ for the $F$ distribution.
pub fn f_upper_p(f: f64, df1: f64, df2: f64) -> f64 {
    if !f.is_finite() || !df1.is_finite() || !df2.is_finite() || df1 <= 0.0 || df2 <= 0.0 {
        return f64::NAN;
    }
    if f <= 0.0 {
        return 1.0;
    }
    match FisherSnedecor::new(df1, df2) {
        Ok(dist) => (1.0 - dist.cdf(f)).clamp(0.0, 1.0),
        Err(_) => f64::NAN,
    }
}

/// Inverse CDF of the $F$ distribution at cumulative probability `p` in `(0, 1)`.
pub fn f_inv_cdf(p: f64, df1: f64, df2: f64) -> f64 {
    if !p.is_finite()
        || p <= 0.0
        || p >= 1.0
        || !df1.is_finite()
        || !df2.is_finite()
        || df1 <= 0.0
        || df2 <= 0.0
    {
        return f64::NAN;
    }
    match FisherSnedecor::new(df1, df2) {
        Ok(dist) => dist.inverse_cdf(p),
        Err(_) => f64::NAN,
    }
}

/// Upper-tail p-value $P(\chi^2_{df} \ge \text{chi2})$ for the Chi-Square distribution.
pub fn chi2_upper_p(chi2: f64, df: f64) -> f64 {
    if !chi2.is_finite() || !df.is_finite() || df <= 0.0 {
        return f64::NAN;
    }
    if chi2 <= 0.0 {
        return 1.0;
    }
    match ChiSquared::new(df) {
        Ok(dist) => (1.0 - dist.cdf(chi2)).clamp(0.0, 1.0),
        Err(_) => f64::NAN,
    }
}

/// Computes $\ln \binom{n}{k}$ safely using `ln_gamma`.
pub fn ln_choose(n: usize, k: usize) -> f64 {
    if k > n {
        return f64::NEG_INFINITY;
    }
    ln_gamma((n + 1) as f64) - ln_gamma((k + 1) as f64) - ln_gamma((n - k + 1) as f64)
}

/// Exact binomial PMF $P(X = k)$ for $X \sim \text{Binomial}(n, p)$.
pub fn binomial_pmf(n: usize, k: usize, p: f64) -> f64 {
    if k > n || !(0.0..=1.0).contains(&p) {
        return 0.0;
    }
    if p == 0.0 {
        return if k == 0 { 1.0 } else { 0.0 };
    }
    if p == 1.0 {
        return if k == n { 1.0 } else { 0.0 };
    }
    let log_p = ln_choose(n, k) + (k as f64) * p.ln() + ((n - k) as f64) * (1.0 - p).ln();
    log_p.exp()
}

// ---------------------------------------------------------------------------
// Studentized Range Q distribution (Gauss-Legendre 32-point quadrature)
// ---------------------------------------------------------------------------

/// 32-point Gauss-Legendre nodes (positive half of symmetric `[-1, 1]` rule).
const GL32_NODES: [f64; 16] = [
    0.048_307_665_687_738_32,
    0.144_471_961_582_796_5,
    0.239_287_362_252_137_07,
    0.331_868_602_282_127_65,
    0.421_351_276_130_635_35,
    0.506_899_908_932_229_4,
    0.587_715_757_240_762_3,
    0.663_044_266_930_215_2,
    0.732_182_118_740_289_7,
    0.794_483_795_967_942_4,
    0.849_367_613_732_57,
    0.896_321_155_766_052_1,
    0.934_906_075_937_739_7,
    0.964_762_255_587_506_4,
    0.985_611_511_545_268_3,
    0.997_263_861_849_481_6,
];

/// Corresponding 32-point Gauss-Legendre weights.
const GL32_WEIGHTS: [f64; 16] = [
    0.096_540_088_514_727_8,
    0.095_638_720_079_274_86,
    0.093_844_399_080_804_57,
    0.091_173_878_695_763_88,
    0.087_652_093_004_403_81,
    0.083_311_924_226_946_76,
    0.078_193_895_787_070_3,
    0.072_345_794_108_848_5,
    0.065_822_222_776_361_85,
    0.058_684_093_478_535_55,
    0.050_998_059_262_376_176,
    0.042_835_898_022_226_68,
    0.034_273_862_913_021_43,
    0.025_392_065_309_262_06,
    0.016_274_394_730_905_67,
    0.007_018_610_009_470_097,
];

/// Integrates `f` over `[a, b]` using 32-point Gauss-Legendre quadrature.
fn gl32_integrate<F: Fn(f64) -> f64>(a: f64, b: f64, f: F) -> f64 {
    let mid = 0.5 * (a + b);
    let half = 0.5 * (b - a);
    let mut sum = 0.0_f64;
    for i in 0..16 {
        let dx = half * GL32_NODES[i];
        sum += GL32_WEIGHTS[i] * (f(mid - dx) + f(mid + dx));
    }
    half * sum
}

/// CDF of the range of `k` i.i.d. standard normal variables evaluated at `w >= 0`.
fn normal_range_cdf(w: f64, k: usize) -> f64 {
    if w <= 0.0 {
        return 0.0;
    }
    if k <= 1 {
        return 1.0;
    }
    let kf = k as f64;
    let km1 = (k - 1) as i32;
    // Integrate z over [-8.5, 8.5] split at 0 for maximum accuracy
    let integrand = |z: f64| {
        let diff = (normal_cdf(z + w) - normal_cdf(z)).max(0.0);
        if diff == 0.0 {
            0.0
        } else {
            normal_pdf(z) * diff.powi(km1)
        }
    };
    let val = kf * (gl32_integrate(-8.5, 0.0, integrand) + gl32_integrate(0.0, 8.5, integrand));
    val.clamp(0.0, 1.0)
}

/// Cumulative distribution function $P(Q_{k, \text{df}} \le q)$ of the Studentized Range.
pub fn studentized_range_cdf(q: f64, k: usize, df: f64) -> f64 {
    if !q.is_finite() || q <= 0.0 {
        return 0.0;
    }
    if k <= 1 {
        return 1.0;
    }
    if !df.is_finite() || df <= 0.0 {
        return f64::NAN;
    }
    if k == 2 {
        // Exact identity: Q_{2, df} = sqrt(2) * |T_df|
        return (1.0 - t_two_tailed_p(q / std::f64::consts::SQRT_2, df)).clamp(0.0, 1.0);
    }
    if df > 5000.0 {
        return normal_range_cdf(q, k);
    }

    // Substitute u = chi2 / 2 ~ Gamma(a = df/2, rate = 1), s = sqrt(2*u / df)
    let a = 0.5 * df;
    let log_gamma_a = ln_gamma(a);
    let mu = a;
    let sigma = a.sqrt();
    let u_lo = (mu - 10.0 * sigma).max(1e-12);
    let u_hi = mu + 14.0 * sigma;

    let integrand = |u: f64| {
        if u <= 0.0 {
            return 0.0;
        }
        let log_pdf = (a - 1.0) * u.ln() - u - log_gamma_a;
        if log_pdf < -700.0 {
            return 0.0;
        }
        let s = (2.0 * u / df).sqrt();
        log_pdf.exp() * normal_range_cdf(q * s, k)
    };

    // Split around the peak `mu` for sharp concentration when `df` is large
    let mid = mu.clamp(u_lo + 1e-6, u_hi - 1e-6);
    let total = if a < 2.0 {
        // Near 0 density varies rapidly; subdivide [0, mid] further
        let q1 = 0.1 * mid;
        gl32_integrate(0.0, q1, integrand)
            + gl32_integrate(q1, mid, integrand)
            + gl32_integrate(mid, u_hi, integrand)
    } else {
        gl32_integrate(u_lo, mid, integrand) + gl32_integrate(mid, u_hi, integrand)
    };
    total.clamp(0.0, 1.0)
}

/// Upper-tail p-value $P(Q_{k, \text{df}} \ge q)$ of the Studentized Range distribution.
pub fn studentized_range_p(q: f64, k: usize, df: f64) -> f64 {
    if !q.is_finite() || !df.is_finite() || df <= 0.0 || k < 2 {
        return f64::NAN;
    }
    if q <= 0.0 {
        return 1.0;
    }
    (1.0 - studentized_range_cdf(q, k, df)).clamp(0.0, 1.0)
}

/// Upper critical value $q_{\alpha; k, \text{df}}$ such that $P(Q_{k, \text{df}} \ge q) = \alpha$.
pub fn studentized_range_crit(alpha: f64, k: usize, df: f64) -> f64 {
    if !alpha.is_finite() || alpha <= 0.0 || alpha >= 1.0 || k < 2 || !df.is_finite() || df <= 0.0 {
        return f64::NAN;
    }
    if k == 2 {
        return std::f64::consts::SQRT_2 * t_inv_cdf(1.0 - 0.5 * alpha, df);
    }
    let target = 1.0 - alpha;
    let mut lo = 0.0_f64;
    let mut hi = 4.0_f64;
    while studentized_range_cdf(hi, k, df) < target && hi < 500.0 {
        hi *= 2.0;
    }
    for _ in 0..56 {
        let mid = 0.5 * (lo + hi);
        if studentized_range_cdf(mid, k, df) < target {
            lo = mid;
        } else {
            hi = mid;
        }
        if (hi - lo) <= 1e-8 {
            break;
        }
    }
    0.5 * (lo + hi)
}

/// Utility for sorting floats safely without panicking.
pub fn cmp_f64(a: f64, b: f64) -> Ordering {
    a.total_cmp(&b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moments_match_spss_reference() {
        // [1, 2, 3, 4]: mean=2.5, var=5/3, skew=0, kurt=-1.2
        let m = unweighted_moments(&[1.0, 2.0, 3.0, 4.0]);
        assert!((m.mean.unwrap() - 2.5).abs() < 1e-12);
        assert!((m.variance.unwrap() - 5.0 / 3.0).abs() < 1e-12);
        assert!(m.skewness.unwrap().abs() < 1e-12);
        assert!((m.kurtosis.unwrap() - (-1.2)).abs() < 1e-12);
    }

    #[test]
    fn studentized_range_matches_k2_and_tukey_table() {
        // For k=2, Q_{2, 12} critical at alpha=0.05 equals sqrt(2) * t_{0.975, 12}
        let expected_k2 = std::f64::consts::SQRT_2 * t_inv_cdf(0.975, 12.0);
        let q_k2 = studentized_range_crit(0.05, 2, 12.0);
        assert!((q_k2 - expected_k2).abs() < 1e-6);

        // Classic Tukey Q table: k=3, df=12, alpha=0.05 -> 3.7729
        let q_3_12 = studentized_range_crit(0.05, 3, 12.0);
        assert!(
            (q_3_12 - 3.7729).abs() < 1e-3,
            "expected ~3.7729, got {q_3_12}"
        );
        let p_3_12 = studentized_range_p(3.7729, 3, 12.0);
        assert!((p_3_12 - 0.05).abs() < 1e-3, "expected ~0.05, got {p_3_12}");
    }
}
