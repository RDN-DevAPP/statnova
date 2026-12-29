//! Compute Variable, Count Values within Cases, Shift Values, and Replace Missing Values.

use polars::prelude::{NamedFrom, PlSmallStr, Series};
use serde::{Deserialize, Serialize};
use stat_core::prelude::{
    validate_variable_name, Dataset, MeasureLevel, ValueKey, VariableMetadata, VariableType,
};

use crate::error::{TransformError, TransformResult};
use crate::expr::{evaluate_expression, evaluate_if_mask, validate_expression, EvalValue};
use crate::TransformReport;

// ---------------------------------------------------------------------------
// Shared helper: upsert column safely
// ---------------------------------------------------------------------------

pub(crate) fn upsert_numeric_column(
    dataset: &mut Dataset,
    var_name: &str,
    values: Vec<Option<f64>>,
    label: Option<String>,
    measure: Option<MeasureLevel>,
    decimals: Option<u8>,
) -> TransformResult<()> {
    validate_variable_name(var_name)?;
    let series = Series::new(PlSmallStr::from(var_name), values);
    if dataset.get_variable(var_name).is_some() {
        dataset.replace_column_series(series)?;
        if label.is_some() || measure.is_some() || decimals.is_some() {
            dataset.update_metadata(var_name, |m| {
                if let Some(l) = label {
                    m.label = Some(l);
                }
                if let Some(ms) = measure {
                    m.measure = ms;
                }
                if let Some(d) = decimals {
                    m.decimals = d;
                    if u32::from(d) >= m.width {
                        m.width = u32::from(d) + 2;
                    }
                }
                Ok(())
            })?;
        }
    } else {
        let mut meta = VariableMetadata::new_numeric(var_name)?;
        if let Some(l) = label {
            meta.label = Some(l);
        }
        if let Some(ms) = measure {
            meta.measure = ms;
        }
        if let Some(d) = decimals {
            meta.decimals = d;
        }
        dataset.add_variable(series, meta)?;
    }
    Ok(())
}

pub(crate) fn upsert_string_column(
    dataset: &mut Dataset,
    var_name: &str,
    values: Vec<Option<String>>,
    max_bytes: usize,
    label: Option<String>,
) -> TransformResult<()> {
    validate_variable_name(var_name)?;
    let clamped_max = max_bytes.clamp(1, stat_core::metadata::MAX_STRING_BYTES);
    let truncated: Vec<Option<String>> = values
        .into_iter()
        .map(|opt| opt.map(|s| truncate_utf8(&s, clamped_max)))
        .collect();
    let series = Series::new(PlSmallStr::from(var_name), truncated);
    if dataset.get_variable(var_name).is_some() {
        dataset.replace_column_series(series)?;
        if let Some(l) = label {
            dataset.update_metadata(var_name, |m| {
                m.label = Some(l);
                Ok(())
            })?;
        }
    } else {
        let mut meta = VariableMetadata::new_string(var_name, clamped_max)?;
        meta.label = label;
        dataset.add_variable(series, meta)?;
    }
    Ok(())
}

pub(crate) fn truncate_utf8(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

pub(crate) fn unique_var_name(dataset: &Dataset, base: &str) -> String {
    let mut sanitized: String = base
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '_' | '.' | '$' | '#' | '@') {
                c
            } else {
                '_'
            }
        })
        .collect();
    while sanitized.ends_with('.') || sanitized.ends_with('_') {
        sanitized.pop();
    }
    if sanitized.is_empty()
        || !sanitized
            .chars()
            .next()
            .is_some_and(|c| c.is_alphabetic() || c == '@')
    {
        sanitized.insert(0, 'V');
    }
    let trimmed = truncate_utf8(&sanitized, 56);
    if validate_variable_name(&trimmed).is_ok()
        && !dataset
            .variable_names()
            .iter()
            .any(|v| v.eq_ignore_ascii_case(&trimmed))
    {
        return trimmed;
    }
    let mut idx = 1usize;
    loop {
        let cand = format!("{trimmed}_{idx}");
        if validate_variable_name(&cand).is_ok()
            && !dataset
                .variable_names()
                .iter()
                .any(|v| v.eq_ignore_ascii_case(&cand))
        {
            return cand;
        }
        idx += 1;
    }
}

// ---------------------------------------------------------------------------
// 1. Compute Variable
// ---------------------------------------------------------------------------

/// Configuration for [`compute_variable`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComputeConfig {
    /// Name of the target variable (created if absent, updated in place if present).
    pub target_variable: String,
    /// Optional descriptive variable label.
    pub target_label: Option<String>,
    /// Optional target variable type (defaults to `Numeric` when creating new).
    pub target_type: Option<VariableType>,
    /// SPSS expression evaluated for each case.
    pub expression: String,
    /// Optional SPSS boolean `IF` condition restricting which cases are computed.
    pub if_condition: Option<String>,
    /// Optional seed for deterministic random functions (`RV.*`).
    pub random_seed: Option<u64>,
}

/// Evaluates an SPSS expression and assigns the result to `cfg.target_variable`.
pub fn compute_variable(
    dataset: &mut Dataset,
    cfg: &ComputeConfig,
) -> TransformResult<TransformReport> {
    validate_variable_name(&cfg.target_variable)?;
    let ast = validate_expression(dataset, &cfg.expression)?;
    let mask = evaluate_if_mask(dataset, cfg.if_condition.as_deref(), cfg.random_seed)?;
    let results = evaluate_expression(dataset, &ast, cfg.random_seed)?;

    let existing_meta = dataset.get_variable(&cfg.target_variable).cloned();
    let is_target_string = match (&existing_meta, &cfg.target_type) {
        (Some(m), _) => m.var_type.is_string(),
        (None, Some(vt)) => vt.is_string(),
        (None, None) => results.iter().any(|v| matches!(v, EvalValue::String(_))),
    };

    let n = dataset.row_count();
    let mut cases_modified = 0usize;

    if is_target_string {
        let max_bytes = match (&existing_meta, &cfg.target_type) {
            (Some(m), _) => match m.var_type {
                VariableType::String { max_bytes } => max_bytes,
                _ => 64,
            },
            (None, Some(VariableType::String { max_bytes })) => *max_bytes,
            _ => results
                .iter()
                .filter_map(|v| v.as_str().map(str::len))
                .max()
                .unwrap_or(16)
                .clamp(8, 255),
        };
        let mut out = match &existing_meta {
            Some(_) => dataset.extract_valid_str(&cfg.target_variable, true, false)?,
            None => vec![None; n],
        };
        for i in 0..n {
            if mask[i] {
                out[i] = match &results[i] {
                    EvalValue::String(s) => Some(s.clone()),
                    EvalValue::Number(v) => Some(format!("{v}")),
                    EvalValue::Bool(b) => Some(if *b { "1".into() } else { "0".into() }),
                    EvalValue::Missing => None,
                };
                cases_modified += 1;
            }
        }
        upsert_string_column(
            dataset,
            &cfg.target_variable,
            out,
            max_bytes,
            cfg.target_label.clone(),
        )?;
    } else {
        let mut out = match &existing_meta {
            Some(_) => dataset.extract_valid_f64(&cfg.target_variable, true, false)?,
            None => vec![None; n],
        };
        for i in 0..n {
            if mask[i] {
                out[i] = results[i].as_f64();
                cases_modified += 1;
            }
        }
        upsert_numeric_column(
            dataset,
            &cfg.target_variable,
            out,
            cfg.target_label.clone(),
            None,
            None,
        )?;
        if existing_meta.is_none() {
            if let Some(vt) = &cfg.target_type {
                if vt.is_numeric() && *vt != VariableType::Numeric {
                    let meta = dataset.get_variable(&cfg.target_variable).cloned();
                    if let Some(m) = meta {
                        dataset.change_variable_type(
                            &cfg.target_variable,
                            vt.clone(),
                            m.width,
                            m.decimals,
                        )?;
                    }
                }
            }
        }
    }

    dataset.validate_integrity()?;
    let created = if existing_meta.is_none() {
        vec![cfg.target_variable.clone()]
    } else {
        Vec::new()
    };
    let modified = if existing_meta.is_some() {
        vec![cfg.target_variable.clone()]
    } else {
        Vec::new()
    };

    Ok(TransformReport {
        operation: "Compute Variable".into(),
        summary: format!(
            "Computed '{}' for {cases_modified} of {n} cases",
            cfg.target_variable
        ),
        created_variables: created,
        modified_variables: modified,
        cases_affected: cases_modified,
        warnings: Vec::new(),
        details: None,
    })
}

// ---------------------------------------------------------------------------
// 2. Count Values within Cases
// ---------------------------------------------------------------------------

/// Criterion for counting matching values across variables within a case.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CountCriterion {
    /// Exact numeric or string match.
    Exact { value: ValueKey },
    /// Inclusive numeric range `low..=high`.
    Range { low: f64, high: f64 },
    /// Numeric value `<= high`.
    LoThru { high: f64 },
    /// Numeric value `>= low`.
    ThruHi { low: f64 },
    /// System-missing (`null` / `NaN`).
    SysMis,
    /// System-missing or user-missing.
    Missing,
}

/// Configuration for [`count_values_within_cases`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CountValuesConfig {
    /// Name of the output count variable.
    pub target_variable: String,
    /// Optional label for the output variable.
    pub target_label: Option<String>,
    /// Variables to inspect within each case.
    pub source_variables: Vec<String>,
    /// List of matching value criteria.
    pub criteria: Vec<CountCriterion>,
    /// Optional SPSS boolean `IF` condition.
    pub if_condition: Option<String>,
}

/// Counts how many values in `cfg.source_variables` satisfy any criterion in
/// `cfg.criteria` for each case.
pub fn count_values_within_cases(
    dataset: &mut Dataset,
    cfg: &CountValuesConfig,
) -> TransformResult<TransformReport> {
    validate_variable_name(&cfg.target_variable)?;
    if cfg.source_variables.is_empty() {
        return Err(TransformError::InvalidConfig(
            "select at least one source variable to count".into(),
        ));
    }
    if cfg.criteria.is_empty() {
        return Err(TransformError::InvalidConfig(
            "specify at least one value criterion to count".into(),
        ));
    }

    let mask = evaluate_if_mask(dataset, cfg.if_condition.as_deref(), None)?;
    let n = dataset.row_count();
    let existing = dataset.get_variable(&cfg.target_variable).is_some();
    let mut counts = if existing {
        dataset.extract_valid_f64(&cfg.target_variable, true, false)?
    } else {
        vec![None; n]
    };

    enum SourceData {
        Numeric(Vec<Option<f64>>, VariableMetadata),
        String(Vec<Option<String>>, VariableMetadata),
    }

    let mut sources = Vec::with_capacity(cfg.source_variables.len());
    for v in &cfg.source_variables {
        let meta = dataset
            .get_variable(v)
            .cloned()
            .ok_or_else(|| stat_core::error::StatError::VariableNotFound(v.clone()))?;
        if meta.var_type.is_string() {
            sources.push(SourceData::String(
                dataset.extract_valid_str(v, true, false)?,
                meta,
            ));
        } else {
            sources.push(SourceData::Numeric(
                dataset.extract_valid_f64(v, true, false)?,
                meta,
            ));
        }
    }

    let mut affected = 0usize;
    for row in 0..n {
        if !mask[row] {
            continue;
        }
        let mut total = 0usize;
        for src in &sources {
            let matched = match src {
                SourceData::Numeric(vals, meta) => {
                    let raw = vals[row];
                    let is_sysmis = raw.is_none();
                    let is_user_mis =
                        raw.is_some_and(|x| meta.missing_values.is_user_missing_f64(x));
                    cfg.criteria.iter().any(|c| match c {
                        CountCriterion::SysMis => is_sysmis,
                        CountCriterion::Missing => is_sysmis || is_user_mis,
                        CountCriterion::Exact {
                            value: ValueKey::Numeric(k),
                        } => raw.is_some_and(|x| (x - k.0).abs() == 0.0),
                        CountCriterion::Range { low, high } => {
                            raw.is_some_and(|x| x >= *low && x <= *high)
                        }
                        CountCriterion::LoThru { high } => raw.is_some_and(|x| x <= *high),
                        CountCriterion::ThruHi { low } => raw.is_some_and(|x| x >= *low),
                        _ => false,
                    })
                }
                SourceData::String(vals, meta) => {
                    let raw = vals[row].as_deref();
                    let is_sysmis = raw.is_none();
                    let is_user_mis =
                        raw.is_some_and(|s| meta.missing_values.is_user_missing_str(s));
                    cfg.criteria.iter().any(|c| match c {
                        CountCriterion::SysMis => is_sysmis,
                        CountCriterion::Missing => is_sysmis || is_user_mis,
                        CountCriterion::Exact {
                            value: ValueKey::String(k),
                        } => {
                            raw.is_some_and(|s| s.trim_end_matches(' ') == k.trim_end_matches(' '))
                        }
                        _ => false,
                    })
                }
            };
            if matched {
                total += 1;
            }
        }
        counts[row] = Some(total as f64);
        affected += 1;
    }

    upsert_numeric_column(
        dataset,
        &cfg.target_variable,
        counts,
        cfg.target_label.clone(),
        Some(MeasureLevel::Scale),
        Some(0),
    )?;
    dataset.validate_integrity()?;

    Ok(TransformReport {
        operation: "Count Values within Cases".into(),
        summary: format!(
            "Counted occurrences into '{}' across {} variable(s)",
            cfg.target_variable,
            cfg.source_variables.len()
        ),
        created_variables: if existing {
            Vec::new()
        } else {
            vec![cfg.target_variable.clone()]
        },
        modified_variables: if existing {
            vec![cfg.target_variable.clone()]
        } else {
            Vec::new()
        },
        cases_affected: affected,
        warnings: Vec::new(),
        details: None,
    })
}

// ---------------------------------------------------------------------------
// 3. Shift Values (Lag / Lead)
// ---------------------------------------------------------------------------

/// Shift direction and step count for [`shift_values`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "steps", rename_all = "snake_case")]
pub enum ShiftDirection {
    /// Get value from `steps` previous cases (`row - steps`).
    Lag(usize),
    /// Get value from `steps` subsequent cases (`row + steps`).
    Lead(usize),
}

/// Configuration for [`shift_values`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShiftValuesConfig {
    /// Source variable name.
    pub source_variable: String,
    /// New or existing target variable name.
    pub target_variable: String,
    /// Shift direction and step count (`>= 1`).
    pub direction: ShiftDirection,
    /// Optional descriptive label.
    pub target_label: Option<String>,
}

/// Creates a lagged or led copy of `cfg.source_variable` with system-missing edge padding.
pub fn shift_values(
    dataset: &mut Dataset,
    cfg: &ShiftValuesConfig,
) -> TransformResult<TransformReport> {
    validate_variable_name(&cfg.target_variable)?;
    let steps = match cfg.direction {
        ShiftDirection::Lag(k) | ShiftDirection::Lead(k) => k,
    };
    if steps == 0 {
        return Err(TransformError::InvalidConfig(
            "shift steps must be at least 1".into(),
        ));
    }
    let meta = dataset
        .get_variable(&cfg.source_variable)
        .cloned()
        .ok_or_else(|| {
            stat_core::error::StatError::VariableNotFound(cfg.source_variable.clone())
        })?;
    let existing = dataset.get_variable(&cfg.target_variable).is_some();
    let n = dataset.row_count();
    let default_label = match cfg.direction {
        ShiftDirection::Lag(k) => format!("LAG({}, {k})", cfg.source_variable),
        ShiftDirection::Lead(k) => format!("LEAD({}, {k})", cfg.source_variable),
    };
    let label = cfg.target_label.clone().or(Some(default_label));

    if meta.var_type.is_string() {
        let src = dataset.extract_valid_str(&cfg.source_variable, true, false)?;
        let mut out = vec![None; n];
        for i in 0..n {
            out[i] = match cfg.direction {
                ShiftDirection::Lag(k) if i >= k => src[i - k].clone(),
                ShiftDirection::Lead(k) if i + k < n => src[i + k].clone(),
                _ => None,
            };
        }
        let max_bytes = match meta.var_type {
            VariableType::String { max_bytes } => max_bytes,
            _ => 32,
        };
        upsert_string_column(dataset, &cfg.target_variable, out, max_bytes, label)?;
    } else {
        let src = dataset.extract_valid_f64(&cfg.source_variable, true, false)?;
        let mut out = vec![None; n];
        for i in 0..n {
            out[i] = match cfg.direction {
                ShiftDirection::Lag(k) if i >= k => src[i - k],
                ShiftDirection::Lead(k) if i + k < n => src[i + k],
                _ => None,
            };
        }
        upsert_numeric_column(
            dataset,
            &cfg.target_variable,
            out,
            label,
            Some(meta.measure),
            Some(meta.decimals),
        )?;
    }

    dataset.validate_integrity()?;
    Ok(TransformReport {
        operation: "Shift Values".into(),
        summary: format!(
            "Created shifted variable '{}' from '{}'",
            cfg.target_variable, cfg.source_variable
        ),
        created_variables: if existing {
            Vec::new()
        } else {
            vec![cfg.target_variable.clone()]
        },
        modified_variables: if existing {
            vec![cfg.target_variable.clone()]
        } else {
            Vec::new()
        },
        cases_affected: n,
        warnings: Vec::new(),
        details: None,
    })
}

// ---------------------------------------------------------------------------
// 4. Replace Missing Values
// ---------------------------------------------------------------------------

/// Imputation methods matching IBM SPSS *Replace Missing Values*.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReplaceMissingMethod {
    /// Replace missing values with the overall series mean (`SMEAN`).
    SeriesMean,
    /// Mean of `span` valid points before and after (`None` = all valid points).
    MeanOfNearbyPoints { span: Option<usize> },
    /// Median of `span` valid points before and after (`None` = all valid points).
    MedianOfNearbyPoints { span: Option<usize> },
    /// Linear interpolation between nearest valid neighbors (`LINT`).
    LinearInterpolation,
    /// Simple linear regression trend on case index `1..=N` (`TREND`).
    LinearTrendAtPoint,
}

/// One variable entry inside [`ReplaceMissingConfig`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplaceMissingEntry {
    /// Numeric source variable.
    pub source_variable: String,
    /// Output variable name (defaults to `{source}_1` or unique variant).
    pub target_variable: Option<String>,
    /// Imputation method.
    pub method: ReplaceMissingMethod,
}

/// Configuration for [`replace_missing_values`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplaceMissingConfig {
    /// Variables and methods to process.
    pub entries: Vec<ReplaceMissingEntry>,
}

fn median_slice(vals: &mut [f64]) -> Option<f64> {
    if vals.is_empty() {
        return None;
    }
    vals.sort_by(f64::total_cmp);
    let mid = vals.len() / 2;
    Some(if vals.len() % 2 == 1 {
        vals[mid]
    } else {
        (vals[mid - 1] + vals[mid]) * 0.5
    })
}

fn collect_nearby(vals: &[Option<f64>], idx: usize, span: Option<usize>) -> Vec<f64> {
    let mut gathered = Vec::new();
    match span {
        None => {
            for (i, v) in vals.iter().enumerate() {
                if i != idx {
                    if let Some(x) = *v {
                        gathered.push(x);
                    }
                }
            }
        }
        Some(k) => {
            let mut before = 0usize;
            for j in (0..idx).rev() {
                if before >= k {
                    break;
                }
                if let Some(x) = vals[j] {
                    gathered.push(x);
                    before += 1;
                }
            }
            let mut after = 0usize;
            for val in vals.iter().skip(idx + 1) {
                if after >= k {
                    break;
                }
                if let Some(x) = *val {
                    gathered.push(x);
                    after += 1;
                }
            }
        }
    }
    gathered
}

/// Replaces system- and user-missing values in numeric variables, writing imputed
/// series to new variables without overwriting original data.
pub fn replace_missing_values(
    dataset: &mut Dataset,
    cfg: &ReplaceMissingConfig,
) -> TransformResult<TransformReport> {
    if cfg.entries.is_empty() {
        return Err(TransformError::InvalidConfig(
            "specify at least one variable for Replace Missing Values".into(),
        ));
    }
    let mut created = Vec::new();
    let mut total_replaced = 0usize;

    for entry in &cfg.entries {
        let meta = dataset
            .get_variable(&entry.source_variable)
            .cloned()
            .ok_or_else(|| {
                stat_core::error::StatError::VariableNotFound(entry.source_variable.clone())
            })?;
        if meta.var_type.is_string() {
            return Err(TransformError::InvalidConfig(format!(
                "variable '{}' must be numeric for Replace Missing Values",
                entry.source_variable
            )));
        }

        let target_name = match &entry.target_variable {
            Some(t) if !t.trim().is_empty() => {
                validate_variable_name(t.trim())?;
                t.trim().to_string()
            }
            _ => unique_var_name(dataset, &format!("{}_1", entry.source_variable)),
        };

        let valid_vals = dataset.extract_valid_f64(&entry.source_variable, false, false)?;
        let n = valid_vals.len();
        let mut out = valid_vals.clone();

        // Precompute global stats needed by SeriesMean or LinearTrendAtPoint.
        let valid_pairs: Vec<(f64, f64)> = valid_vals
            .iter()
            .enumerate()
            .filter_map(|(i, v)| v.map(|y| ((i + 1) as f64, y)))
            .collect();
        let series_mean = if valid_pairs.is_empty() {
            None
        } else {
            Some(valid_pairs.iter().map(|(_, y)| *y).sum::<f64>() / valid_pairs.len() as f64)
        };
        let trend_coeffs = if valid_pairs.len() >= 2 {
            let m = valid_pairs.len() as f64;
            let mean_x = valid_pairs.iter().map(|(x, _)| *x).sum::<f64>() / m;
            let mean_y = valid_pairs.iter().map(|(_, y)| *y).sum::<f64>() / m;
            let sxx: f64 = valid_pairs.iter().map(|(x, _)| (x - mean_x).powi(2)).sum();
            let sxy: f64 = valid_pairs
                .iter()
                .map(|(x, y)| (x - mean_x) * (y - mean_y))
                .sum();
            if sxx > 0.0 {
                let b1 = sxy / sxx;
                let b0 = mean_y - b1 * mean_x;
                Some((b0, b1))
            } else {
                Some((mean_y, 0.0))
            }
        } else {
            series_mean.map(|m| (m, 0.0))
        };

        for (i, slot) in out.iter_mut().enumerate().take(n) {
            if slot.is_some() {
                continue;
            }
            let imputed = match entry.method {
                ReplaceMissingMethod::SeriesMean => series_mean,
                ReplaceMissingMethod::MeanOfNearbyPoints { span } => {
                    let pts = collect_nearby(&valid_vals, i, span);
                    if pts.is_empty() {
                        None
                    } else {
                        Some(pts.iter().sum::<f64>() / pts.len() as f64)
                    }
                }
                ReplaceMissingMethod::MedianOfNearbyPoints { span } => {
                    let mut pts = collect_nearby(&valid_vals, i, span);
                    median_slice(&mut pts)
                }
                ReplaceMissingMethod::LinearInterpolation => {
                    let prev = (0..i).rev().find_map(|j| valid_vals[j].map(|v| (j, v)));
                    let next = ((i + 1)..n).find_map(|j| valid_vals[j].map(|v| (j, v)));
                    match (prev, next) {
                        (Some((p_idx, p_val)), Some((n_idx, n_val))) => {
                            let frac = (i - p_idx) as f64 / (n_idx - p_idx) as f64;
                            Some(p_val + frac * (n_val - p_val))
                        }
                        _ => None,
                    }
                }
                ReplaceMissingMethod::LinearTrendAtPoint => {
                    trend_coeffs.map(|(b0, b1)| b0 + b1 * ((i + 1) as f64))
                }
            };
            if let Some(val) = imputed.filter(|x| x.is_finite()) {
                *slot = Some(val);
                total_replaced += 1;
            }
        }

        let method_tag = match entry.method {
            ReplaceMissingMethod::SeriesMean => "SMEAN",
            ReplaceMissingMethod::MeanOfNearbyPoints { .. } => "MEAN",
            ReplaceMissingMethod::MedianOfNearbyPoints { .. } => "MEDIAN",
            ReplaceMissingMethod::LinearInterpolation => "LINT",
            ReplaceMissingMethod::LinearTrendAtPoint => "TREND",
        };
        let label = format!("{method_tag}({})", entry.source_variable);
        upsert_numeric_column(
            dataset,
            &target_name,
            out,
            Some(label),
            Some(meta.measure),
            Some(meta.decimals),
        )?;
        created.push(target_name);
    }

    dataset.validate_integrity()?;
    Ok(TransformReport {
        operation: "Replace Missing Values".into(),
        summary: format!(
            "Created {} imputed variable(s); replaced {total_replaced} missing value(s)",
            created.len()
        ),
        created_variables: created,
        modified_variables: Vec::new(),
        cases_affected: total_replaced,
        warnings: Vec::new(),
        details: None,
    })
}
