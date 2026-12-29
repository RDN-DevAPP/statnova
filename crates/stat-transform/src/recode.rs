//! Recode (Same / Different), Automatic Recode, Dummy Variables, Visual Binning,
//! and MDLP Optimal Binning.

use std::collections::{BTreeMap, BTreeSet};

use indexmap::IndexMap;
use ordered_float::OrderedFloat;
use serde::{Deserialize, Serialize};
use stat_core::prelude::{
    validate_variable_name, Dataset, MeasureLevel, ValueKey, VariableMetadata, VariableType,
};

use crate::compute::{unique_var_name, upsert_numeric_column, upsert_string_column};
use crate::error::{TransformError, TransformResult};
use crate::expr::evaluate_if_mask;
use crate::TransformReport;

// ---------------------------------------------------------------------------
// 1. Recode Rules
// ---------------------------------------------------------------------------

/// Old-value matching specification in an SPSS Recode rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OldValueSpec {
    /// Exact numeric or string value.
    Value { value: ValueKey },
    /// System-missing (`null` / `NaN`).
    SystemMissing,
    /// System-missing or user-missing.
    SystemOrUserMissing,
    /// Inclusive numeric range `low..=high`.
    Range { low: f64, high: f64 },
    /// Numeric value `<= high` (`LO THRU high`).
    LowestThru { high: f64 },
    /// Numeric value `>= low` (`low THRU HI`).
    ThruHighest { low: f64 },
    /// Catch-all (`ELSE`), always evaluated after all specific rules.
    Else,
}

/// Output value specification in an SPSS Recode rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NewValueSpec {
    /// Assign a literal numeric or string value.
    Value { value: ValueKey },
    /// Assign system-missing (`SYSMIS`).
    SystemMissing,
    /// Copy the original value unchanged.
    CopyOldValue,
}

/// One `(old -> new)` recode mapping rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecodeRule {
    /// Condition on the original value.
    pub old: OldValueSpec,
    /// Replacement value.
    pub new: NewValueSpec,
}

fn order_rules(rules: &[RecodeRule]) -> Vec<&RecodeRule> {
    let mut specific: Vec<&RecodeRule> = rules
        .iter()
        .filter(|r| !matches!(r.old, OldValueSpec::Else))
        .collect();
    specific.extend(rules.iter().filter(|r| matches!(r.old, OldValueSpec::Else)));
    specific
}

fn match_old_num(spec: &OldValueSpec, raw: Option<f64>, is_user_missing: bool) -> bool {
    match spec {
        OldValueSpec::SystemMissing => raw.is_none(),
        OldValueSpec::SystemOrUserMissing => raw.is_none() || is_user_missing,
        OldValueSpec::Value {
            value: ValueKey::Numeric(k),
        } => raw.is_some_and(|v| (v - k.0).abs() == 0.0),
        OldValueSpec::Range { low, high } => raw.is_some_and(|v| v >= *low && v <= *high),
        OldValueSpec::LowestThru { high } => raw.is_some_and(|v| v <= *high),
        OldValueSpec::ThruHighest { low } => raw.is_some_and(|v| v >= *low),
        OldValueSpec::Else => true,
        _ => false,
    }
}

fn match_old_str(spec: &OldValueSpec, raw: Option<&str>, is_user_missing: bool) -> bool {
    match spec {
        OldValueSpec::SystemMissing => raw.is_none(),
        OldValueSpec::SystemOrUserMissing => raw.is_none() || is_user_missing,
        OldValueSpec::Value {
            value: ValueKey::String(k),
        } => raw.is_some_and(|s| s.trim_end_matches(' ') == k.trim_end_matches(' ')),
        OldValueSpec::Else => true,
        _ => false,
    }
}

fn apply_new_num(spec: &NewValueSpec, old_num: Option<f64>, old_str: Option<&str>) -> Option<f64> {
    match spec {
        NewValueSpec::SystemMissing => None,
        NewValueSpec::Value {
            value: ValueKey::Numeric(v),
        } => Some(v.0),
        NewValueSpec::Value {
            value: ValueKey::String(s),
        } => s.trim().parse::<f64>().ok().filter(|x| x.is_finite()),
        NewValueSpec::CopyOldValue => {
            old_num.or_else(|| old_str.and_then(|s| s.trim().parse::<f64>().ok()))
        }
    }
}

fn apply_new_str(
    spec: &NewValueSpec,
    old_num: Option<f64>,
    old_str: Option<&str>,
) -> Option<String> {
    match spec {
        NewValueSpec::SystemMissing => None,
        NewValueSpec::Value {
            value: ValueKey::String(s),
        } => Some(s.clone()),
        NewValueSpec::Value {
            value: ValueKey::Numeric(v),
        } => Some(format!("{}", v.0)),
        NewValueSpec::CopyOldValue => old_str
            .map(str::to_string)
            .or_else(|| old_num.map(|v| format!("{v}"))),
    }
}

// ---------------------------------------------------------------------------
// 2. Recode into Same Variables
// ---------------------------------------------------------------------------

/// Configuration for [`recode_into_same`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecodeSameConfig {
    /// Variables to recode in place.
    pub variables: Vec<String>,
    /// Ordered recode rules (`Else` is always evaluated last).
    pub rules: Vec<RecodeRule>,
    /// Optional SPSS boolean `IF` condition.
    pub if_condition: Option<String>,
}

/// Recodes one or more variables in place according to `cfg.rules`.
pub fn recode_into_same(
    dataset: &mut Dataset,
    cfg: &RecodeSameConfig,
) -> TransformResult<TransformReport> {
    if cfg.variables.is_empty() {
        return Err(TransformError::InvalidConfig(
            "select at least one variable for Recode into Same Variables".into(),
        ));
    }
    if cfg.rules.is_empty() {
        return Err(TransformError::InvalidConfig(
            "define at least one Old -> New recode rule".into(),
        ));
    }

    let ordered_rules = order_rules(&cfg.rules);
    let mask = evaluate_if_mask(dataset, cfg.if_condition.as_deref(), None)?;
    let n = dataset.row_count();
    let mut modified = Vec::new();
    let mut cells_changed = 0usize;

    for var_name in &cfg.variables {
        let meta = dataset
            .get_variable(var_name)
            .cloned()
            .ok_or_else(|| stat_core::error::StatError::VariableNotFound(var_name.clone()))?;

        if meta.var_type.is_string() {
            let mut vals = dataset.extract_valid_str(var_name, true, false)?;
            let max_bytes = match meta.var_type {
                VariableType::String { max_bytes } => max_bytes,
                _ => 64,
            };
            for i in 0..n {
                if !mask[i] {
                    continue;
                }
                let raw = vals[i].as_deref();
                let is_user_mis = raw.is_some_and(|s| meta.missing_values.is_user_missing_str(s));
                if let Some(rule) = ordered_rules
                    .iter()
                    .find(|r| match_old_str(&r.old, raw, is_user_mis))
                {
                    vals[i] = apply_new_str(&rule.new, None, raw);
                    cells_changed += 1;
                }
            }
            upsert_string_column(dataset, var_name, vals, max_bytes, None)?;
        } else {
            let mut vals = dataset.extract_valid_f64(var_name, true, false)?;
            for i in 0..n {
                if !mask[i] {
                    continue;
                }
                let raw = vals[i];
                let is_user_mis = raw.is_some_and(|v| meta.missing_values.is_user_missing_f64(v));
                if let Some(rule) = ordered_rules
                    .iter()
                    .find(|r| match_old_num(&r.old, raw, is_user_mis))
                {
                    vals[i] = apply_new_num(&rule.new, raw, None);
                    cells_changed += 1;
                }
            }
            upsert_numeric_column(dataset, var_name, vals, None, None, None)?;
        }
        modified.push(var_name.clone());
    }

    dataset.validate_integrity()?;
    Ok(TransformReport {
        operation: "Recode into Same Variables".into(),
        summary: format!(
            "Recoded {} variable(s) in place ({cells_changed} cell updates)",
            modified.len()
        ),
        created_variables: Vec::new(),
        modified_variables: modified,
        cases_affected: cells_changed,
        warnings: Vec::new(),
        details: None,
    })
}

// ---------------------------------------------------------------------------
// 3. Recode into Different Variables
// ---------------------------------------------------------------------------

/// Input -> output variable pair for [`recode_into_different`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecodeDiffMapping {
    /// Source variable name.
    pub source_variable: String,
    /// Target variable name.
    pub target_variable: String,
    /// Optional target label (defaults to source label if omitted).
    pub target_label: Option<String>,
}

/// Configuration for [`recode_into_different`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecodeDifferentConfig {
    /// Input-to-output variable mappings.
    pub mappings: Vec<RecodeDiffMapping>,
    /// Recode rules.
    pub rules: Vec<RecodeRule>,
    /// Output variable type (defaults to `Numeric`; pass `String { max_bytes }` for string outputs).
    pub output_type: Option<VariableType>,
    /// Optional SPSS boolean `IF` condition.
    pub if_condition: Option<String>,
}

/// Recodes variables into new (or distinct existing) output variables.
pub fn recode_into_different(
    dataset: &mut Dataset,
    cfg: &RecodeDifferentConfig,
) -> TransformResult<TransformReport> {
    if cfg.mappings.is_empty() {
        return Err(TransformError::InvalidConfig(
            "add at least one source -> target variable mapping".into(),
        ));
    }
    if cfg.rules.is_empty() {
        return Err(TransformError::InvalidConfig(
            "define at least one Old -> New recode rule".into(),
        ));
    }

    let ordered_rules = order_rules(&cfg.rules);
    let mask = evaluate_if_mask(dataset, cfg.if_condition.as_deref(), None)?;
    let n = dataset.row_count();
    let output_is_string = cfg
        .output_type
        .as_ref()
        .is_some_and(VariableType::is_string);
    let out_max_bytes = match &cfg.output_type {
        Some(VariableType::String { max_bytes }) => *max_bytes,
        _ => 32,
    };

    let mut created = Vec::new();
    let mut modified = Vec::new();
    let mut cases_affected = 0usize;

    for map in &cfg.mappings {
        validate_variable_name(&map.target_variable)?;
        let src_meta = dataset
            .get_variable(&map.source_variable)
            .cloned()
            .ok_or_else(|| {
                stat_core::error::StatError::VariableNotFound(map.source_variable.clone())
            })?;
        let exists = dataset.get_variable(&map.target_variable).is_some();
        let label = map.target_label.clone().or_else(|| src_meta.label.clone());

        if output_is_string {
            let mut out = if exists {
                dataset.extract_valid_str(&map.target_variable, true, false)?
            } else {
                vec![None; n]
            };
            if src_meta.var_type.is_string() {
                let src_vals = dataset.extract_valid_str(&map.source_variable, true, false)?;
                for i in 0..n {
                    if !mask[i] {
                        continue;
                    }
                    let raw = src_vals[i].as_deref();
                    let um = raw.is_some_and(|s| src_meta.missing_values.is_user_missing_str(s));
                    if let Some(rule) = ordered_rules
                        .iter()
                        .find(|r| match_old_str(&r.old, raw, um))
                    {
                        out[i] = apply_new_str(&rule.new, None, raw);
                        cases_affected += 1;
                    }
                }
            } else {
                let src_vals = dataset.extract_valid_f64(&map.source_variable, true, false)?;
                for i in 0..n {
                    if !mask[i] {
                        continue;
                    }
                    let raw = src_vals[i];
                    let um = raw.is_some_and(|v| src_meta.missing_values.is_user_missing_f64(v));
                    if let Some(rule) = ordered_rules
                        .iter()
                        .find(|r| match_old_num(&r.old, raw, um))
                    {
                        out[i] = apply_new_str(&rule.new, raw, None);
                        cases_affected += 1;
                    }
                }
            }
            upsert_string_column(dataset, &map.target_variable, out, out_max_bytes, label)?;
        } else {
            let mut out = if exists {
                dataset.extract_valid_f64(&map.target_variable, true, false)?
            } else {
                vec![None; n]
            };
            if src_meta.var_type.is_string() {
                let src_vals = dataset.extract_valid_str(&map.source_variable, true, false)?;
                for i in 0..n {
                    if !mask[i] {
                        continue;
                    }
                    let raw = src_vals[i].as_deref();
                    let um = raw.is_some_and(|s| src_meta.missing_values.is_user_missing_str(s));
                    if let Some(rule) = ordered_rules
                        .iter()
                        .find(|r| match_old_str(&r.old, raw, um))
                    {
                        out[i] = apply_new_num(&rule.new, None, raw);
                        cases_affected += 1;
                    }
                }
            } else {
                let src_vals = dataset.extract_valid_f64(&map.source_variable, true, false)?;
                for i in 0..n {
                    if !mask[i] {
                        continue;
                    }
                    let raw = src_vals[i];
                    let um = raw.is_some_and(|v| src_meta.missing_values.is_user_missing_f64(v));
                    if let Some(rule) = ordered_rules
                        .iter()
                        .find(|r| match_old_num(&r.old, raw, um))
                    {
                        out[i] = apply_new_num(&rule.new, raw, None);
                        cases_affected += 1;
                    }
                }
            }
            upsert_numeric_column(dataset, &map.target_variable, out, label, None, None)?;
        }

        if exists {
            modified.push(map.target_variable.clone());
        } else {
            created.push(map.target_variable.clone());
        }
    }

    dataset.validate_integrity()?;
    Ok(TransformReport {
        operation: "Recode into Different Variables".into(),
        summary: format!(
            "Recoded {} variable mapping(s) ({} created, {} updated)",
            cfg.mappings.len(),
            created.len(),
            modified.len()
        ),
        created_variables: created,
        modified_variables: modified,
        cases_affected,
        warnings: Vec::new(),
        details: None,
    })
}

// ---------------------------------------------------------------------------
// 4. Automatic Recode
// ---------------------------------------------------------------------------

/// Sort order for assigning integer codes in [`automatic_recode`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AutoRecodeOrder {
    /// Lowest / A->Z gets code `1`.
    #[default]
    Ascending,
    /// Highest / Z->A gets code `1`.
    Descending,
}

/// Source -> target variable pair for [`automatic_recode`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoRecodeMapping {
    /// Source variable.
    pub source_variable: String,
    /// New numeric output variable name.
    pub target_variable: String,
}

/// Configuration for [`automatic_recode`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoRecodeConfig {
    /// Variables to automatically recode.
    pub mappings: Vec<AutoRecodeMapping>,
    /// Ascending or descending code assignment.
    pub order: AutoRecodeOrder,
    /// Treat empty/whitespace-only string cells as system-missing.
    pub treat_blank_string_as_missing: bool,
    /// Share one unified code dictionary across all mapped variables.
    pub same_scheme_for_all_vars: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum RecodeAtom {
    Num(OrderedFloat<f64>),
    Str(String),
}

impl RecodeAtom {
    fn label(&self) -> String {
        match self {
            RecodeAtom::Num(v) => format!("{}", v.0),
            RecodeAtom::Str(s) => s.clone(),
        }
    }
}

/// Converts string or numeric variables into sequential integer codes (`1, 2, ...`)
/// and populates `VariableMetadata.value_labels` automatically.
pub fn automatic_recode(
    dataset: &mut Dataset,
    cfg: &AutoRecodeConfig,
) -> TransformResult<TransformReport> {
    if cfg.mappings.is_empty() {
        return Err(TransformError::InvalidConfig(
            "add at least one variable for Automatic Recode".into(),
        ));
    }

    let n = dataset.row_count();
    let mut extracted: Vec<(AutoRecodeMapping, VariableMetadata, Vec<Option<RecodeAtom>>)> =
        Vec::with_capacity(cfg.mappings.len());

    for m in &cfg.mappings {
        validate_variable_name(&m.target_variable)?;
        let meta = dataset
            .get_variable(&m.source_variable)
            .cloned()
            .ok_or_else(|| {
                stat_core::error::StatError::VariableNotFound(m.source_variable.clone())
            })?;
        let atoms: Vec<Option<RecodeAtom>> = if meta.var_type.is_string() {
            dataset
                .extract_valid_str(&m.source_variable, false, false)?
                .into_iter()
                .map(|opt| {
                    opt.and_then(|s| {
                        let trimmed = s.trim_end_matches(' ').to_string();
                        if cfg.treat_blank_string_as_missing && trimmed.trim().is_empty() {
                            None
                        } else {
                            Some(RecodeAtom::Str(trimmed))
                        }
                    })
                })
                .collect()
        } else {
            dataset
                .extract_valid_f64(&m.source_variable, false, false)?
                .into_iter()
                .map(|opt| opt.map(|v| RecodeAtom::Num(OrderedFloat(v))))
                .collect()
        };
        extracted.push((m.clone(), meta, atoms));
    }

    let build_code_map = |atoms_iter: Vec<&RecodeAtom>| -> BTreeMap<RecodeAtom, (f64, String)> {
        let unique: BTreeSet<RecodeAtom> = atoms_iter.into_iter().cloned().collect();
        let ordered: Vec<RecodeAtom> = match cfg.order {
            AutoRecodeOrder::Ascending => unique.into_iter().collect(),
            AutoRecodeOrder::Descending => unique.into_iter().rev().collect(),
        };
        ordered
            .into_iter()
            .enumerate()
            .map(|(i, atom)| {
                let lbl = atom.label();
                (atom, ((i + 1) as f64, lbl))
            })
            .collect()
    };

    let shared_map = if cfg.same_scheme_for_all_vars {
        let all: Vec<&RecodeAtom> = extracted
            .iter()
            .flat_map(|(_, _, atoms)| atoms.iter().flatten())
            .collect();
        Some(build_code_map(all))
    } else {
        None
    };

    let mut created = Vec::new();
    for (mapping, src_meta, atoms) in extracted {
        let code_map = match &shared_map {
            Some(m) => m.clone(),
            None => build_code_map(atoms.iter().flatten().collect()),
        };

        let out_vals: Vec<Option<f64>> = atoms
            .iter()
            .map(|opt| opt.as_ref().and_then(|a| code_map.get(a).map(|(c, _)| *c)))
            .collect();

        upsert_numeric_column(
            dataset,
            &mapping.target_variable,
            out_vals,
            src_meta.label.clone(),
            Some(MeasureLevel::Nominal),
            Some(0),
        )?;

        dataset.update_metadata(&mapping.target_variable, |m| {
            m.value_labels = stat_core::metadata::ValueLabels::new();
            let mut pairs: Vec<(f64, String)> = code_map.values().cloned().collect();
            pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (code, lbl) in pairs {
                m.value_labels.insert(ValueKey::num(code), lbl);
            }
            Ok(())
        })?;
        created.push(mapping.target_variable);
    }

    dataset.validate_integrity()?;
    Ok(TransformReport {
        operation: "Automatic Recode".into(),
        summary: format!(
            "Auto-recoded {} variable(s) with sequential codes and value labels",
            created.len()
        ),
        created_variables: created,
        modified_variables: Vec::new(),
        cases_affected: n,
        warnings: Vec::new(),
        details: None,
    })
}

// ---------------------------------------------------------------------------
// 5. Create Dummy Variables
// ---------------------------------------------------------------------------

/// Configuration for [`create_dummy_variables`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DummyVarsConfig {
    /// Categorical variables to expand into 0/1 indicator columns.
    pub variables: Vec<String>,
    /// Root name prefixes (one per variable; falls back to source variable name if shorter).
    pub root_names: Vec<String>,
    /// If `true`, omits the first category as the reference group (avoids dummy variable trap).
    pub drop_first_reference: bool,
}

/// Creates 0/1 dummy indicator variables with automatic descriptive variable labels.
pub fn create_dummy_variables(
    dataset: &mut Dataset,
    cfg: &DummyVarsConfig,
) -> TransformResult<TransformReport> {
    if cfg.variables.is_empty() {
        return Err(TransformError::InvalidConfig(
            "select at least one variable for Create Dummy Variables".into(),
        ));
    }

    let n = dataset.row_count();
    let mut created = Vec::new();

    for (v_idx, var_name) in cfg.variables.iter().enumerate() {
        let meta = dataset
            .get_variable(var_name)
            .cloned()
            .ok_or_else(|| stat_core::error::StatError::VariableNotFound(var_name.clone()))?;
        let root = cfg
            .root_names
            .get(v_idx)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or(var_name.as_str());

        let atoms: Vec<Option<RecodeAtom>> = if meta.var_type.is_string() {
            dataset
                .extract_valid_str(var_name, false, false)?
                .into_iter()
                .map(|opt| opt.map(|s| RecodeAtom::Str(s.trim_end_matches(' ').to_string())))
                .collect()
        } else {
            dataset
                .extract_valid_f64(var_name, false, false)?
                .into_iter()
                .map(|opt| opt.map(|v| RecodeAtom::Num(OrderedFloat(v))))
                .collect()
        };

        let unique: BTreeSet<RecodeAtom> = atoms.iter().flatten().cloned().collect();
        let categories: Vec<RecodeAtom> = if cfg.drop_first_reference {
            unique.into_iter().skip(1).collect()
        } else {
            unique.into_iter().collect()
        };

        for (c_idx, cat) in categories.iter().enumerate() {
            let dummy_name = unique_var_name(dataset, &format!("{root}_{}", c_idx + 1));
            let cat_text = match cat {
                RecodeAtom::Num(v) => meta
                    .value_labels
                    .get_f64(v.0)
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("{}", v.0)),
                RecodeAtom::Str(s) => meta
                    .value_labels
                    .get_str(s)
                    .map(str::to_string)
                    .unwrap_or_else(|| s.clone()),
            };
            let vals: Vec<Option<f64>> = atoms
                .iter()
                .map(|opt| opt.as_ref().map(|a| if a == cat { 1.0 } else { 0.0 }))
                .collect();

            upsert_numeric_column(
                dataset,
                &dummy_name,
                vals,
                Some(format!("{var_name} = {cat_text}")),
                Some(MeasureLevel::Nominal),
                Some(0),
            )?;
            created.push(dummy_name);
        }
    }

    dataset.validate_integrity()?;
    Ok(TransformReport {
        operation: "Create Dummy Variables".into(),
        summary: format!("Created {} dummy indicator variable(s)", created.len()),
        created_variables: created,
        modified_variables: Vec::new(),
        cases_affected: n,
        warnings: Vec::new(),
        details: None,
    })
}

// ---------------------------------------------------------------------------
// 6. Visual Binning
// ---------------------------------------------------------------------------

/// Cutpoint generation strategy for [`visual_binning`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BinningMethod {
    /// Explicit ascending numeric cutpoints.
    CustomCutpoints { cutpoints: Vec<f64> },
    /// Divide `[min, max]` into `num_bins` equal-width intervals.
    EqualWidth { num_bins: usize },
    /// Divide valid observations into `num_bins` equal-percentile bins.
    EqualPercentiles { num_bins: usize },
    /// Cutpoints placed at `mean + m * sd` for each multiple `m`.
    MeanAndStdDev { sd_multiples: Vec<f64> },
}

/// Endpoint inclusion rule matching IBM SPSS Visual Binning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum UpperEndpointMode {
    /// Upper cutpoint is included (`<= cutpoint`).
    #[default]
    UpperIncluded,
    /// Upper cutpoint is excluded (`< cutpoint`).
    UpperExcluded,
}

/// Configuration for [`visual_binning`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VisualBinningConfig {
    /// Numeric source variable.
    pub source_variable: String,
    /// Output binned variable name.
    pub target_variable: String,
    /// Optional descriptive label.
    pub target_label: Option<String>,
    /// Cutpoint strategy.
    pub method: BinningMethod,
    /// Upper endpoint inclusion (`<=` vs `<`).
    pub upper_endpoint: UpperEndpointMode,
    /// Reverse bin code numbering (`1` = highest bin).
    pub reverse_order: bool,
}

fn assign_bin(value: f64, cutpoints: &[f64], mode: UpperEndpointMode) -> usize {
    for (idx, &cp) in cutpoints.iter().enumerate() {
        let below = match mode {
            UpperEndpointMode::UpperIncluded => value <= cp,
            UpperEndpointMode::UpperExcluded => value < cp,
        };
        if below {
            return idx;
        }
    }
    cutpoints.len()
}

fn make_bin_labels(cutpoints: &[f64], mode: UpperEndpointMode) -> Vec<String> {
    if cutpoints.is_empty() {
        return vec!["All Values".into()];
    }
    let mut labels = Vec::with_capacity(cutpoints.len() + 1);
    let le = match mode {
        UpperEndpointMode::UpperIncluded => "<=",
        UpperEndpointMode::UpperExcluded => "<",
    };
    let gt = match mode {
        UpperEndpointMode::UpperIncluded => ">",
        UpperEndpointMode::UpperExcluded => ">=",
    };
    labels.push(format!("{le} {:.2}", cutpoints[0]));
    for w in cutpoints.windows(2) {
        labels.push(format!("{:.2} - {:.2}", w[0], w[1]));
    }
    if let Some(&last) = cutpoints.last() {
        labels.push(format!("{gt} {last:.2}"));
    }
    labels
}

/// Bins a continuous numeric variable into ordered integer categories and attaches
/// automatic `ValueLabels`.
pub fn visual_binning(
    dataset: &mut Dataset,
    cfg: &VisualBinningConfig,
) -> TransformResult<TransformReport> {
    validate_variable_name(&cfg.target_variable)?;
    let vals = dataset.extract_valid_f64(&cfg.source_variable, false, false)?;
    let mut valid: Vec<f64> = vals.iter().copied().flatten().collect();
    if valid.is_empty() {
        return Err(TransformError::EmptyResult(format!(
            "variable '{}' has no valid numeric cases to bin",
            cfg.source_variable
        )));
    }
    valid.sort_by(f64::total_cmp);

    let mut cutpoints: Vec<f64> = match &cfg.method {
        BinningMethod::CustomCutpoints { cutpoints } => {
            if cutpoints.is_empty() {
                return Err(TransformError::InvalidConfig(
                    "provide at least one cutpoint".into(),
                ));
            }
            let mut cps: Vec<f64> = cutpoints
                .iter()
                .copied()
                .filter(|x| x.is_finite())
                .collect();
            cps.sort_by(f64::total_cmp);
            cps.dedup();
            cps
        }
        BinningMethod::EqualWidth { num_bins } => {
            if *num_bins < 2 {
                return Err(TransformError::InvalidConfig(
                    "num_bins must be at least 2".into(),
                ));
            }
            let min_v = valid[0];
            let max_v = valid[valid.len() - 1];
            if (max_v - min_v).abs() == 0.0 {
                return Err(TransformError::InvalidConfig(
                    "cannot create equal-width bins for a constant variable".into(),
                ));
            }
            let step = (max_v - min_v) / (*num_bins as f64);
            (1..*num_bins).map(|k| min_v + step * k as f64).collect()
        }
        BinningMethod::EqualPercentiles { num_bins } => {
            if *num_bins < 2 {
                return Err(TransformError::InvalidConfig(
                    "num_bins must be at least 2".into(),
                ));
            }
            let m = valid.len();
            let mut cps = Vec::new();
            for k in 1..*num_bins {
                let pos = (k as f64 / *num_bins as f64) * (m.saturating_sub(1) as f64);
                let lo = pos.floor() as usize;
                let hi = (lo + 1).min(m - 1);
                let frac = pos - lo as f64;
                let q = valid[lo] + frac * (valid[hi] - valid[lo]);
                if cps
                    .last()
                    .is_none_or(|&prev: &f64| (q - prev).abs() > 1e-12)
                {
                    cps.push(q);
                }
            }
            cps
        }
        BinningMethod::MeanAndStdDev { sd_multiples } => {
            if sd_multiples.is_empty() {
                return Err(TransformError::InvalidConfig(
                    "provide at least one SD multiple".into(),
                ));
            }
            let m = valid.len() as f64;
            let mean = valid.iter().sum::<f64>() / m;
            let sd = if valid.len() >= 2 {
                let ss: f64 = valid.iter().map(|x| (x - mean).powi(2)).sum();
                (ss / (m - 1.0)).sqrt()
            } else {
                0.0
            };
            let mut cps: Vec<f64> = sd_multiples.iter().map(|&k| mean + k * sd).collect();
            cps.sort_by(f64::total_cmp);
            cps.dedup();
            cps
        }
    };
    cutpoints.sort_by(f64::total_cmp);
    cutpoints.dedup();

    let total_bins = cutpoints.len() + 1;
    let labels = make_bin_labels(&cutpoints, cfg.upper_endpoint);

    let binned: Vec<Option<f64>> = vals
        .iter()
        .map(|opt| {
            opt.map(|v| {
                let raw_bin = assign_bin(v, &cutpoints, cfg.upper_endpoint);
                let code = if cfg.reverse_order {
                    total_bins - raw_bin
                } else {
                    raw_bin + 1
                };
                code as f64
            })
        })
        .collect();

    let label = cfg
        .target_label
        .clone()
        .or_else(|| Some(format!("{} (Binned)", cfg.source_variable)));

    upsert_numeric_column(
        dataset,
        &cfg.target_variable,
        binned,
        label,
        Some(MeasureLevel::Ordinal),
        Some(0),
    )?;

    dataset.update_metadata(&cfg.target_variable, |m| {
        m.value_labels = stat_core::metadata::ValueLabels::new();
        for (idx, lbl) in labels.iter().enumerate() {
            let code = if cfg.reverse_order {
                total_bins - idx
            } else {
                idx + 1
            };
            m.value_labels
                .insert(ValueKey::num(code as f64), lbl.clone());
        }
        Ok(())
    })?;

    dataset.validate_integrity()?;
    Ok(TransformReport {
        operation: "Visual Binning".into(),
        summary: format!(
            "Created binned variable '{}' with {total_bins} bins",
            cfg.target_variable
        ),
        created_variables: vec![cfg.target_variable.clone()],
        modified_variables: Vec::new(),
        cases_affected: vals.len(),
        warnings: Vec::new(),
        details: Some(serde_json::json!({
            "cutpoints": cutpoints,
            "num_bins": total_bins,
        })),
    })
}

// ---------------------------------------------------------------------------
// 7. Optimal Binning (MDLP / Fayyad-Irani Supervised Discretization)
// ---------------------------------------------------------------------------

/// Configuration for [`optimal_binning`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OptimalBinningConfig {
    /// Continuous numeric variable to discretize.
    pub source_variable: String,
    /// Categorical target/guide variable supervising the entropy splits.
    pub guide_variable: String,
    /// Output binned variable name.
    pub target_variable: String,
    /// Optional descriptive label.
    pub target_label: Option<String>,
    /// Minimum number of cases required in each bin (default >= 1).
    pub min_bin_size: usize,
    /// Maximum number of output bins (`>= 2`).
    pub max_bins: usize,
}

fn shannon_entropy(counts: &IndexMap<String, usize>, total: usize) -> f64 {
    if total == 0 {
        return 0.0;
    }
    let n = total as f64;
    let mut h = 0.0;
    for &c in counts.values() {
        if c > 0 {
            let p = c as f64 / n;
            h -= p * p.log2();
        }
    }
    h
}

fn mdlp_best_split(slice: &[(f64, String)], min_bin_size: usize) -> Option<(usize, f64, f64)> {
    let n = slice.len();
    if n < min_bin_size.saturating_mul(2) {
        return None;
    }

    let mut total_counts: IndexMap<String, usize> = IndexMap::new();
    for (_, cls) in slice {
        *total_counts.entry(cls.clone()).or_insert(0) += 1;
    }
    let k = total_counts.len();
    if k <= 1 {
        return None;
    }
    let h_total = shannon_entropy(&total_counts, n);

    let mut left_counts: IndexMap<String, usize> = IndexMap::new();
    let mut right_counts = total_counts;
    let mut best: Option<(usize, f64, f64)> = None;

    for i in 0..(n - 1) {
        let cls = &slice[i].1;
        *left_counts.entry(cls.clone()).or_insert(0) += 1;
        if let Some(rc) = right_counts.get_mut(cls) {
            *rc -= 1;
            if *rc == 0 {
                right_counts.swap_remove(cls);
            }
        }

        let left_n = i + 1;
        let right_n = n - left_n;
        if left_n < min_bin_size || right_n < min_bin_size {
            continue;
        }
        // Only split between distinct feature values.
        if (slice[i + 1].0 - slice[i].0).abs() <= 1e-12 {
            continue;
        }

        let h_left = shannon_entropy(&left_counts, left_n);
        let h_right = shannon_entropy(&right_counts, right_n);
        let split_ent = (left_n as f64 / n as f64) * h_left + (right_n as f64 / n as f64) * h_right;
        let gain = h_total - split_ent;

        let k1 = left_counts.len();
        let k2 = right_counts.len();
        let delta = ((3.0_f64.powi(k as i32) - 2.0).max(1.0)).log2()
            - (k as f64 * h_total - k1 as f64 * h_left - k2 as f64 * h_right);
        let threshold = (((n - 1) as f64).log2() + delta) / (n as f64);

        if gain > threshold && best.is_none_or(|(_, _, bg)| gain > bg) {
            let cutpoint = 0.5 * (slice[i].0 + slice[i + 1].0);
            best = Some((left_n, cutpoint, gain));
        }
    }

    best
}

/// Supervised optimal binning using the Fayyad-Irani MDLP entropy criterion.
pub fn optimal_binning(
    dataset: &mut Dataset,
    cfg: &OptimalBinningConfig,
) -> TransformResult<TransformReport> {
    validate_variable_name(&cfg.target_variable)?;
    let min_bin = cfg.min_bin_size.max(1);
    let max_bins = cfg.max_bins.max(2);

    let x_vals = dataset.extract_valid_f64(&cfg.source_variable, false, false)?;
    let guide_meta = dataset
        .get_variable(&cfg.guide_variable)
        .cloned()
        .ok_or_else(|| stat_core::error::StatError::VariableNotFound(cfg.guide_variable.clone()))?;

    let guide_strs: Vec<Option<String>> = if guide_meta.var_type.is_string() {
        dataset.extract_valid_str(&cfg.guide_variable, false, false)?
    } else {
        dataset
            .extract_valid_f64(&cfg.guide_variable, false, false)?
            .into_iter()
            .map(|opt| opt.map(|v| format!("{v}")))
            .collect()
    };

    let mut pairs: Vec<(f64, String)> = x_vals
        .iter()
        .zip(guide_strs.iter())
        .filter_map(|(x, g)| match (x, g) {
            (Some(xv), Some(gv)) => Some((*xv, gv.clone())),
            _ => None,
        })
        .collect();

    if pairs.is_empty() {
        return Err(TransformError::EmptyResult(
            "no valid paired cases found for Optimal Binning".into(),
        ));
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));

    // Recursive priority-like split loop up to `max_bins - 1` cutpoints.
    let mut intervals: Vec<(usize, usize)> = vec![(0, pairs.len())];
    let mut cutpoints: Vec<f64> = Vec::new();
    let mut total_gain = 0.0_f64;

    while cutpoints.len() + 1 < max_bins {
        let mut best_interval: Option<(usize, usize, f64, f64)> = None;
        for (idx, &(start, end)) in intervals.iter().enumerate() {
            if let Some((rel_split, cp, gain)) = mdlp_best_split(&pairs[start..end], min_bin) {
                if best_interval.is_none_or(|(_, _, _, bg)| gain > bg) {
                    best_interval = Some((idx, start + rel_split, cp, gain));
                }
            }
        }
        let Some((iv_idx, abs_split, cp, gain)) = best_interval else {
            break;
        };
        let (start, end) = intervals.remove(iv_idx);
        intervals.push((start, abs_split));
        intervals.push((abs_split, end));
        cutpoints.push(cp);
        total_gain += gain;
    }

    cutpoints.sort_by(f64::total_cmp);
    cutpoints.dedup();
    let num_bins = cutpoints.len() + 1;
    let labels = make_bin_labels(&cutpoints, UpperEndpointMode::UpperIncluded);

    let binned: Vec<Option<f64>> = x_vals
        .iter()
        .map(|opt| {
            opt.map(|v| (assign_bin(v, &cutpoints, UpperEndpointMode::UpperIncluded) + 1) as f64)
        })
        .collect();

    let label = cfg
        .target_label
        .clone()
        .or_else(|| Some(format!("{} (Optimal Binned)", cfg.source_variable)));

    upsert_numeric_column(
        dataset,
        &cfg.target_variable,
        binned,
        label,
        Some(MeasureLevel::Ordinal),
        Some(0),
    )?;
    dataset.update_metadata(&cfg.target_variable, |m| {
        m.value_labels = stat_core::metadata::ValueLabels::new();
        for (i, lbl) in labels.iter().enumerate() {
            m.value_labels
                .insert(ValueKey::num((i + 1) as f64), lbl.clone());
        }
        Ok(())
    })?;

    dataset.validate_integrity()?;
    Ok(TransformReport {
        operation: "Optimal Binning (MDLP)".into(),
        summary: format!(
            "Discretized '{}' using guide '{}' into {num_bins} bin(s)",
            cfg.source_variable, cfg.guide_variable
        ),
        created_variables: vec![cfg.target_variable.clone()],
        modified_variables: Vec::new(),
        cases_affected: x_vals.len(),
        warnings: Vec::new(),
        details: Some(serde_json::json!({
            "cutpoints": cutpoints,
            "num_bins": num_bins,
            "total_entropy_gain": total_gain,
        })),
    })
}
