//! SPSS Data Validation (Basic Checks, Single-Variable Rules, Cross-Variable Rules)
//! and Automated Data Preparation (ADP: Screening, Outliers, Imputation, Rescaling).

use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use polars::prelude::{Column, DataFrame, NamedFrom, PlSmallStr, Series};
use serde::{Deserialize, Serialize};
use stat_core::prelude::{
    validate_variable_name, Dataset, DatasetParts, MeasureLevel, SplitFileConfig, ValueKey,
    VariableMetadata, VariableType,
};

use crate::compute::{unique_var_name, upsert_numeric_column, upsert_string_column};
use crate::error::{TransformError, TransformResult};
use crate::expr::{evaluate_expression, validate_expression};

const MAX_VIOLATION_SAMPLES: usize = 1000;

// ---------------------------------------------------------------------------
// 1. Data Validation
// ---------------------------------------------------------------------------

/// Single-variable validation check rule.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SingleVarRuleKind {
    /// Numeric value must lie within `[min, max]` (open bounds allowed).
    NumericRange { min: Option<f64>, max: Option<f64> },
    /// Value must belong to the allowed set.
    AllowedValues { values: Vec<ValueKey> },
    /// System-missing and user-missing values are disallowed.
    DisallowMissing,
    /// Numeric value cannot exceed `max_decimals` decimal places.
    MaxDecimals { max_decimals: u8 },
}

/// A named single-variable validation rule bound to `variable`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SingleVarRule {
    /// Descriptive rule name.
    pub name: String,
    /// Target variable name.
    pub variable: String,
    /// Rule check definition.
    pub kind: SingleVarRuleKind,
}

/// A cross-variable SPSS boolean expression rule.
///
/// Following IBM SPSS Validation conventions, a case is flagged as a **violation**
/// whenever `expression` evaluates to `TRUE`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CrossVarRule {
    /// Descriptive rule name.
    pub name: String,
    /// Boolean expression identifying invalid combinations (e.g. `"usia < 17 AND status_nikah = 1"`).
    pub expression: String,
}

/// Configuration for [`validate_data`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DataValidationConfig {
    /// Optional case identifier variable checked for missing/duplicate IDs.
    pub id_variable: Option<String>,
    /// Maximum allowed percentage of missing values per case (e.g. `50.0`).
    pub max_missing_pct_per_case: Option<f64>,
    /// Flag variables whose valid values are constant (zero variance / single category).
    pub check_constant_vars: bool,
    /// Single-variable validation rules.
    pub single_rules: Vec<SingleVarRule>,
    /// Cross-variable validation rules.
    pub cross_rules: Vec<CrossVarRule>,
    /// Optional output variable storing the violation count per case (e.g. `"RuleViolations"`).
    pub add_violation_count_var: Option<String>,
}

/// One sample violation record inside [`ValidationReport`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidationViolation {
    /// 1-based case number (`0` for variable-level warnings such as constant columns).
    pub case_number: usize,
    /// Name of the rule that was triggered.
    pub rule_name: String,
    /// Associated variable, if applicable.
    pub variable: Option<String>,
    /// Diagnostic description.
    pub detail: String,
}

/// Aggregated violation count for a single rule.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuleSummary {
    /// Rule name.
    pub rule_name: String,
    /// Total violations detected.
    pub violation_count: usize,
}

/// Complete report returned by [`validate_data`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidationReport {
    /// Total cases inspected.
    pub total_cases: usize,
    /// Total violations across all rules.
    pub total_violations: usize,
    /// Number of cases with at least one violation.
    pub cases_with_violations: usize,
    /// Per-rule violation totals.
    pub rule_summaries: Vec<RuleSummary>,
    /// Constant / near-constant variables detected (when `check_constant_vars == true`).
    pub constant_variables: Vec<String>,
    /// Sample violation rows (capped at 1000 entries for UI responsiveness).
    pub violations: Vec<ValidationViolation>,
    /// Indicator variable added to the dataset, if requested.
    pub added_indicator_variable: Option<String>,
}

/// Executes SPSS-style basic, single-variable, and cross-variable validation checks.
pub fn validate_data(
    dataset: &mut Dataset,
    cfg: &DataValidationConfig,
) -> TransformResult<ValidationReport> {
    let n = dataset.row_count();
    let mut case_violations = vec![0usize; n];
    let mut rule_counts: IndexMap<String, usize> = IndexMap::new();
    let mut samples: Vec<ValidationViolation> = Vec::new();
    let mut constant_variables = Vec::new();

    let mut record =
        |row_opt: Option<usize>, rule_name: &str, variable: Option<String>, detail: String| {
            *rule_counts.entry(rule_name.to_string()).or_insert(0) += 1;
            if let Some(r) = row_opt {
                if r < case_violations.len() {
                    case_violations[r] += 1;
                }
            }
            if samples.len() < MAX_VIOLATION_SAMPLES {
                samples.push(ValidationViolation {
                    case_number: row_opt.map_or(0, |r| r + 1),
                    rule_name: rule_name.to_string(),
                    variable,
                    detail,
                });
            }
        };

    // 1. Basic check: Case ID missing / duplicate.
    if let Some(id_var) = &cfg.id_variable {
        let meta = dataset
            .get_variable(id_var)
            .cloned()
            .ok_or_else(|| stat_core::error::StatError::VariableNotFound(id_var.clone()))?;
        let mut seen = HashSet::new();
        let id_strs: Vec<Option<String>> = if meta.var_type.is_string() {
            dataset.extract_valid_str(id_var, false, false)?
        } else {
            dataset
                .extract_valid_f64(id_var, false, false)?
                .into_iter()
                .map(|o| o.map(|v| format!("{v:.12}")))
                .collect()
        };
        for (r, opt) in id_strs.iter().enumerate() {
            match opt {
                None => record(
                    Some(r),
                    "Missing Case ID",
                    Some(id_var.clone()),
                    format!("Case {} has a missing ID in '{id_var}'", r + 1),
                ),
                Some(s) => {
                    if !seen.insert(s.clone()) {
                        record(
                            Some(r),
                            "Duplicate Case ID",
                            Some(id_var.clone()),
                            format!("Duplicate ID '{s}' in '{id_var}'"),
                        );
                    }
                }
            }
        }
    }

    // 2. Basic check: Missing percentage per case.
    if let Some(max_pct) = cfg.max_missing_pct_per_case {
        let var_names: Vec<String> = dataset
            .variable_names()
            .into_iter()
            .map(str::to_string)
            .collect();
        let p = var_names.len();
        if p > 0 {
            let mut missing_per_row = vec![0usize; n];
            for v in &var_names {
                let meta = dataset
                    .get_variable(v)
                    .ok_or_else(|| stat_core::error::StatError::VariableNotFound(v.clone()))?;
                if meta.var_type.is_string() {
                    for (r, opt) in dataset
                        .extract_valid_str(v, false, false)?
                        .iter()
                        .enumerate()
                    {
                        if opt.is_none() {
                            missing_per_row[r] += 1;
                        }
                    }
                } else {
                    for (r, opt) in dataset
                        .extract_valid_f64(v, false, false)?
                        .iter()
                        .enumerate()
                    {
                        if opt.is_none() {
                            missing_per_row[r] += 1;
                        }
                    }
                }
            }
            for (r, &mc) in missing_per_row.iter().enumerate() {
                let pct = 100.0 * mc as f64 / p as f64;
                if pct > max_pct {
                    record(
                        Some(r),
                        "High Case Missing Percentage",
                        None,
                        format!("{pct:.1}% missing exceeds limit {max_pct:.1}%"),
                    );
                }
            }
        }
    }

    // 3. Basic check: Constant variables.
    if cfg.check_constant_vars {
        for (name, meta) in dataset.variables() {
            let is_const = if meta.var_type.is_string() {
                let vals = dataset.extract_valid_str(name, false, false)?;
                let uniq: HashSet<String> = vals.into_iter().flatten().collect();
                uniq.len() <= 1
            } else {
                let vals = dataset.extract_valid_f64(name, false, false)?;
                let valid: Vec<f64> = vals.into_iter().flatten().collect();
                match (
                    valid.iter().copied().reduce(f64::min),
                    valid.iter().copied().reduce(f64::max),
                ) {
                    (Some(lo), Some(hi)) => (hi - lo).abs() <= 1e-12,
                    _ => true,
                }
            };
            if is_const {
                constant_variables.push(name.clone());
                record(
                    None,
                    "Constant Variable",
                    Some(name.clone()),
                    format!("Variable '{name}' has <= 1 distinct valid value"),
                );
            }
        }
    }

    // 4. Single-variable rules.
    for rule in &cfg.single_rules {
        let meta = dataset
            .get_variable(&rule.variable)
            .cloned()
            .ok_or_else(|| stat_core::error::StatError::VariableNotFound(rule.variable.clone()))?;
        if meta.var_type.is_string() {
            let vals = dataset.extract_valid_str(&rule.variable, false, false)?;
            for (r, opt) in vals.iter().enumerate() {
                match &rule.kind {
                    SingleVarRuleKind::DisallowMissing => {
                        if opt.is_none() {
                            record(
                                Some(r),
                                &rule.name,
                                Some(rule.variable.clone()),
                                "Missing value not allowed".into(),
                            );
                        }
                    }
                    SingleVarRuleKind::AllowedValues { values } => {
                        if let Some(s) = opt {
                            let ok = values.iter().any(|vk| match vk {
                                ValueKey::String(allowed) => {
                                    s.trim_end_matches(' ') == allowed.trim_end_matches(' ')
                                }
                                _ => false,
                            });
                            if !ok {
                                record(
                                    Some(r),
                                    &rule.name,
                                    Some(rule.variable.clone()),
                                    format!("Value '{s}' is not in allowed list"),
                                );
                            }
                        }
                    }
                    _ => {}
                }
            }
        } else {
            let vals = dataset.extract_valid_f64(&rule.variable, false, false)?;
            for (r, opt) in vals.iter().enumerate() {
                match &rule.kind {
                    SingleVarRuleKind::DisallowMissing => {
                        if opt.is_none() {
                            record(
                                Some(r),
                                &rule.name,
                                Some(rule.variable.clone()),
                                "Missing value not allowed".into(),
                            );
                        }
                    }
                    SingleVarRuleKind::NumericRange { min, max } => {
                        if let Some(v) = *opt {
                            let too_low = min.is_some_and(|lo| v < lo);
                            let too_high = max.is_some_and(|hi| v > hi);
                            if too_low || too_high {
                                record(
                                    Some(r),
                                    &rule.name,
                                    Some(rule.variable.clone()),
                                    format!("Value {v} outside allowed range"),
                                );
                            }
                        }
                    }
                    SingleVarRuleKind::AllowedValues { values } => {
                        if let Some(v) = *opt {
                            let ok = values.iter().any(|vk| match vk {
                                ValueKey::Numeric(k) => (v - k.0).abs() <= 1e-12,
                                _ => false,
                            });
                            if !ok {
                                record(
                                    Some(r),
                                    &rule.name,
                                    Some(rule.variable.clone()),
                                    format!("Value {v} is not in allowed list"),
                                );
                            }
                        }
                    }
                    SingleVarRuleKind::MaxDecimals { max_decimals } => {
                        if let Some(v) = *opt {
                            let factor = 10.0_f64.powi(i32::from(*max_decimals));
                            let scaled = v * factor;
                            if (scaled - scaled.round()).abs() > 1e-6 {
                                record(
                                    Some(r),
                                    &rule.name,
                                    Some(rule.variable.clone()),
                                    format!(
                                        "Value {v} exceeds maximum {max_decimals} decimal place(s)"
                                    ),
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    // 5. Cross-variable expression rules.
    for rule in &cfg.cross_rules {
        let ast = validate_expression(dataset, &rule.expression)?;
        let evals = evaluate_expression(dataset, &ast, None)?;
        for (r, val) in evals.iter().enumerate() {
            if val.as_bool() == Some(true) {
                record(
                    Some(r),
                    &rule.name,
                    None,
                    format!("Triggered cross-variable rule: {}", rule.expression),
                );
            }
        }
    }

    let added_indicator = if let Some(var_name) = &cfg.add_violation_count_var {
        let trimmed = var_name.trim();
        if !trimmed.is_empty() {
            validate_variable_name(trimmed)?;
            let counts: Vec<Option<f64>> =
                case_violations.iter().map(|&c| Some(c as f64)).collect();
            upsert_numeric_column(
                dataset,
                trimmed,
                counts,
                Some("Validation Rule Violations Count".into()),
                Some(MeasureLevel::Scale),
                Some(0),
            )?;
            dataset.validate_integrity()?;
            Some(trimmed.to_string())
        } else {
            None
        }
    } else {
        None
    };

    let total_violations: usize = rule_counts.values().sum();
    let cases_with_violations = case_violations.iter().filter(|&&c| c > 0).count();
    let rule_summaries = rule_counts
        .into_iter()
        .map(|(rule_name, violation_count)| RuleSummary {
            rule_name,
            violation_count,
        })
        .collect();

    Ok(ValidationReport {
        total_cases: n,
        total_violations,
        cases_with_violations,
        rule_summaries,
        constant_variables,
        violations: samples,
        added_indicator_variable: added_indicator,
    })
}

// ---------------------------------------------------------------------------
// 2. Automated Data Preparation (ADP)
// ---------------------------------------------------------------------------

/// Outlier handling action in [`automated_data_preparation`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OutlierAction {
    /// Winsorize values exceeding `mean ± cutoff * sd` to the cutoff boundary.
    #[default]
    TrimToCutoff,
    /// Convert outliers to system-missing (subsequently imputed if imputation is enabled).
    SetMissing,
    /// Leave outliers untouched.
    None,
}

/// Numeric missing value imputation method in [`automated_data_preparation`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ImputeNumericMethod {
    Mean,
    #[default]
    Median,
    None,
}

/// Continuous variable rescaling method in [`automated_data_preparation`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RescaleMethod {
    /// Standardize to mean 0, SD 1.
    #[default]
    ZScore,
    /// Linearly scale to `[min, max]`.
    MinMax { min: f64, max: f64 },
    /// Keep original scale.
    None,
}

/// Configuration for [`automated_data_preparation`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdpConfig {
    /// Input variables to prepare (empty = all variables).
    pub variables: Vec<String>,
    /// Exclude variables whose missing percentage exceeds this threshold (default `50.0`).
    pub max_missing_pct: f64,
    /// Exclude constant variables (zero variance or <= 1 category).
    pub drop_constant_vars: bool,
    /// Z-score cutoff for outlier detection (default `3.0`).
    pub outlier_z_cutoff: f64,
    /// How to handle detected outliers.
    pub outlier_action: OutlierAction,
    /// Numeric missing value imputation method.
    pub impute_numeric: ImputeNumericMethod,
    /// Impute missing string / nominal fields with the mode.
    pub impute_nominal_mode: bool,
    /// Rescaling applied to continuous fields.
    pub rescale: RescaleMethod,
    /// Create a brand-new prepared dataset instead of appending `_transformed` columns.
    pub create_new_dataset: bool,
    /// Display name when `create_new_dataset == true`.
    pub new_dataset_name: Option<String>,
}

/// Action log for one variable inside [`AdpReport`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdpActionEntry {
    /// Original variable name.
    pub variable: String,
    /// Resulting prepared variable name (`None` if excluded during screening).
    pub output_variable: Option<String>,
    /// Summary of screening / transformation action.
    pub role_action: String,
    /// Missing value percentage before preparation.
    pub missing_pct: f64,
    /// Number of outlier values trimmed or cleared.
    pub outliers_handled: usize,
    /// Number of missing values imputed.
    pub imputed_count: usize,
    /// Rescaling applied (`"Z-Score"`, `"Min-Max"`, or `"None"`).
    pub rescaled: String,
}

/// Structured summary report returned by [`automated_data_preparation`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdpReport {
    /// High-level summary.
    pub summary: String,
    /// Per-variable action table.
    pub actions: Vec<AdpActionEntry>,
    /// Variables excluded by screening rules.
    pub excluded_variables: Vec<String>,
    /// Prepared variables created.
    pub created_variables: Vec<String>,
    /// Name of the created dataset if `create_new_dataset == true`.
    pub new_dataset_name: Option<String>,
}

/// Output returned by [`automated_data_preparation`].
#[derive(Debug, Clone)]
pub struct AdpOutput {
    /// Detailed ADP summary report.
    pub report: AdpReport,
    /// New prepared dataset when `cfg.create_new_dataset == true`.
    pub new_dataset: Option<Dataset>,
}

/// Executes the SPSS Automated Data Preparation (ADP) pipeline:
/// Screening -> Outlier Handling -> Imputation -> Rescaling.
pub fn automated_data_preparation(
    dataset: &mut Dataset,
    cfg: &AdpConfig,
) -> TransformResult<AdpOutput> {
    let target_vars: Vec<String> = if cfg.variables.is_empty() {
        dataset
            .variable_names()
            .into_iter()
            .map(str::to_string)
            .collect()
    } else {
        cfg.variables.clone()
    };

    if target_vars.is_empty() {
        return Err(TransformError::InvalidConfig(
            "no variables available for Automated Data Preparation".into(),
        ));
    }

    let n = dataset.row_count();
    let mut actions = Vec::with_capacity(target_vars.len());
    let mut excluded_variables = Vec::new();
    let mut created_variables = Vec::new();

    // Collectors used when `cfg.create_new_dataset == true`.
    let mut new_cols: Vec<Column> = Vec::new();
    let mut new_vars: IndexMap<String, VariableMetadata> = IndexMap::new();

    for var_name in &target_vars {
        let meta = dataset
            .get_variable(var_name)
            .cloned()
            .ok_or_else(|| stat_core::error::StatError::VariableNotFound(var_name.clone()))?;

        if meta.var_type.is_string() {
            let mut vals = dataset.extract_valid_str(var_name, false, false)?;
            let missing_n = vals.iter().filter(|o| o.is_none()).count();
            let missing_pct = if n > 0 {
                100.0 * missing_n as f64 / n as f64
            } else {
                0.0
            };

            let mut freq: HashMap<String, usize> = HashMap::new();
            for s in vals.iter().flatten() {
                *freq.entry(s.clone()).or_insert(0) += 1;
            }

            if missing_pct > cfg.max_missing_pct {
                excluded_variables.push(var_name.clone());
                actions.push(AdpActionEntry {
                    variable: var_name.clone(),
                    output_variable: None,
                    role_action: format!("Excluded (> {:.1}% missing)", cfg.max_missing_pct),
                    missing_pct,
                    outliers_handled: 0,
                    imputed_count: 0,
                    rescaled: "None".into(),
                });
                continue;
            }
            if cfg.drop_constant_vars && freq.len() <= 1 {
                excluded_variables.push(var_name.clone());
                actions.push(AdpActionEntry {
                    variable: var_name.clone(),
                    output_variable: None,
                    role_action: "Excluded (constant)".into(),
                    missing_pct,
                    outliers_handled: 0,
                    imputed_count: 0,
                    rescaled: "None".into(),
                });
                continue;
            }

            let mut imputed_count = 0usize;
            if cfg.impute_nominal_mode {
                if let Some((mode_str, _)) = freq
                    .iter()
                    .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
                {
                    let mode_clone = mode_str.clone();
                    for slot in &mut vals {
                        if slot.is_none() {
                            *slot = Some(mode_clone.clone());
                            imputed_count += 1;
                        }
                    }
                }
            }

            let out_name = if cfg.create_new_dataset {
                var_name.clone()
            } else {
                unique_var_name(dataset, &format!("{var_name}_transformed"))
            };
            let max_bytes = match meta.var_type {
                VariableType::String { max_bytes } => max_bytes,
                _ => 32,
            };

            if cfg.create_new_dataset {
                let mut m = meta.clone();
                m.name = out_name.clone();
                new_cols.push(Column::from(Series::new(
                    PlSmallStr::from(out_name.as_str()),
                    vals,
                )));
                new_vars.insert(out_name.clone(), m);
            } else {
                upsert_string_column(
                    dataset,
                    &out_name,
                    vals,
                    max_bytes,
                    Some(format!(
                        "{} (Prepared)",
                        meta.label.as_deref().unwrap_or(var_name)
                    )),
                )?;
            }

            created_variables.push(out_name.clone());
            actions.push(AdpActionEntry {
                variable: var_name.clone(),
                output_variable: Some(out_name),
                role_action: if imputed_count > 0 {
                    "Mode imputed".into()
                } else {
                    "Retained".into()
                },
                missing_pct,
                outliers_handled: 0,
                imputed_count,
                rescaled: "None".into(),
            });
            continue;
        }

        // Numeric field pipeline.
        let mut vals = dataset.extract_valid_f64(var_name, false, false)?;
        let missing_n = vals.iter().filter(|o| o.is_none()).count();
        let missing_pct = if n > 0 {
            100.0 * missing_n as f64 / n as f64
        } else {
            0.0
        };

        if missing_pct > cfg.max_missing_pct {
            excluded_variables.push(var_name.clone());
            actions.push(AdpActionEntry {
                variable: var_name.clone(),
                output_variable: None,
                role_action: format!("Excluded (> {:.1}% missing)", cfg.max_missing_pct),
                missing_pct,
                outliers_handled: 0,
                imputed_count: 0,
                rescaled: "None".into(),
            });
            continue;
        }

        let valid_init: Vec<f64> = vals.iter().copied().flatten().collect();
        let is_const = match (
            valid_init.iter().copied().reduce(f64::min),
            valid_init.iter().copied().reduce(f64::max),
        ) {
            (Some(lo), Some(hi)) => (hi - lo).abs() <= 1e-12,
            _ => true,
        };
        if cfg.drop_constant_vars && is_const {
            excluded_variables.push(var_name.clone());
            actions.push(AdpActionEntry {
                variable: var_name.clone(),
                output_variable: None,
                role_action: "Excluded (constant)".into(),
                missing_pct,
                outliers_handled: 0,
                imputed_count: 0,
                rescaled: "None".into(),
            });
            continue;
        }

        // Step A: Outlier detection & handling.
        let mut outliers_handled = 0usize;
        if cfg.outlier_action != OutlierAction::None
            && valid_init.len() >= 3
            && cfg.outlier_z_cutoff > 0.0
        {
            let m = valid_init.len() as f64;
            let mean = valid_init.iter().sum::<f64>() / m;
            let sd =
                (valid_init.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (m - 1.0)).sqrt();
            if sd > 1e-12 {
                let lo_cut = mean - cfg.outlier_z_cutoff * sd;
                let hi_cut = mean + cfg.outlier_z_cutoff * sd;
                for slot in &mut vals {
                    if let Some(v) = *slot {
                        if v < lo_cut || v > hi_cut {
                            outliers_handled += 1;
                            match cfg.outlier_action {
                                OutlierAction::TrimToCutoff => {
                                    *slot = Some(v.clamp(lo_cut, hi_cut));
                                }
                                OutlierAction::SetMissing => {
                                    *slot = None;
                                }
                                OutlierAction::None => {}
                            }
                        }
                    }
                }
            }
        }

        // Step B: Missing value imputation.
        let mut imputed_count = 0usize;
        if cfg.impute_numeric != ImputeNumericMethod::None {
            let mut valid_post: Vec<f64> = vals.iter().copied().flatten().collect();
            let fill_val = if valid_post.is_empty() {
                None
            } else {
                match cfg.impute_numeric {
                    ImputeNumericMethod::Mean => {
                        Some(valid_post.iter().sum::<f64>() / valid_post.len() as f64)
                    }
                    ImputeNumericMethod::Median => {
                        valid_post.sort_by(f64::total_cmp);
                        let mid = valid_post.len() / 2;
                        Some(if valid_post.len() % 2 == 1 {
                            valid_post[mid]
                        } else {
                            0.5 * (valid_post[mid - 1] + valid_post[mid])
                        })
                    }
                    ImputeNumericMethod::None => None,
                }
            };
            if let Some(fv) = fill_val {
                for slot in &mut vals {
                    if slot.is_none() {
                        *slot = Some(fv);
                        imputed_count += 1;
                    }
                }
            }
        }

        // Step C: Rescaling continuous (Scale) numeric fields.
        let mut rescaled_tag = "None".to_string();
        if meta.measure == MeasureLevel::Scale && cfg.rescale != RescaleMethod::None {
            let valid_final: Vec<f64> = vals.iter().copied().flatten().collect();
            match cfg.rescale {
                RescaleMethod::ZScore if valid_final.len() >= 2 => {
                    let m = valid_final.len() as f64;
                    let mean = valid_final.iter().sum::<f64>() / m;
                    let sd = (valid_final.iter().map(|x| (x - mean).powi(2)).sum::<f64>()
                        / (m - 1.0))
                        .sqrt();
                    if sd > 1e-12 {
                        for v in vals.iter_mut().flatten() {
                            *v = (*v - mean) / sd;
                        }
                        rescaled_tag = "Z-Score".into();
                    }
                }
                RescaleMethod::MinMax { min, max } if !valid_final.is_empty() && max > min => {
                    if let (Some(lo), Some(hi)) = (
                        valid_final.iter().copied().reduce(f64::min),
                        valid_final.iter().copied().reduce(f64::max),
                    ) {
                        if (hi - lo).abs() > 1e-12 {
                            for v in vals.iter_mut().flatten() {
                                *v = min + ((*v - lo) / (hi - lo)) * (max - min);
                            }
                            rescaled_tag = format!("Min-Max [{min}, {max}]");
                        }
                    }
                }
                _ => {}
            }
        }

        let out_name = if cfg.create_new_dataset {
            var_name.clone()
        } else {
            unique_var_name(dataset, &format!("{var_name}_transformed"))
        };

        if cfg.create_new_dataset {
            let mut m = meta.clone();
            m.name = out_name.clone();
            m.decimals = if rescaled_tag == "None" {
                m.decimals
            } else {
                4
            };
            new_cols.push(Column::from(Series::new(
                PlSmallStr::from(out_name.as_str()),
                vals,
            )));
            new_vars.insert(out_name.clone(), m);
        } else {
            upsert_numeric_column(
                dataset,
                &out_name,
                vals,
                Some(format!(
                    "{} (Prepared)",
                    meta.label.as_deref().unwrap_or(var_name)
                )),
                Some(meta.measure),
                Some(if rescaled_tag == "None" {
                    meta.decimals
                } else {
                    4
                }),
            )?;
        }

        created_variables.push(out_name.clone());
        actions.push(AdpActionEntry {
            variable: var_name.clone(),
            output_variable: Some(out_name),
            role_action: "Transformed".into(),
            missing_pct,
            outliers_handled,
            imputed_count,
            rescaled: rescaled_tag,
        });
    }

    let new_dataset = if cfg.create_new_dataset {
        if new_cols.is_empty() {
            return Err(TransformError::EmptyResult(
                "all variables were excluded during ADP screening".into(),
            ));
        }
        let ds_name = cfg
            .new_dataset_name
            .clone()
            .unwrap_or_else(|| format!("{}_Prepared", dataset.name));
        let df = DataFrame::new(n, new_cols)?;
        Some(Dataset::from_parts(DatasetParts {
            name: ds_name,
            file_path: None,
            df,
            variables: new_vars,
            multiple_response_sets: IndexMap::new(),
            weight_variable: None,
            filter_variable: None,
            split_file: SplitFileConfig::Off,
            custom_attributes: IndexMap::new(),
        })?)
    } else {
        dataset.validate_integrity()?;
        None
    };

    let summary = format!(
        "Prepared {} variable(s); excluded {} variable(s)",
        created_variables.len(),
        excluded_variables.len()
    );
    let new_dataset_name = new_dataset.as_ref().map(|d| d.name.clone());

    Ok(AdpOutput {
        report: AdpReport {
            summary,
            actions,
            excluded_variables,
            created_variables,
            new_dataset_name,
        },
        new_dataset,
    })
}
