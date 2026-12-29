//! Sort Cases, Sort Variables, Transpose, Merge Files (Add Cases & Add Variables),
//! Restructure (Wide <-> Long), and Aggregate.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};

use indexmap::IndexMap;
use polars::prelude::{Column, DataFrame, NamedFrom, PlSmallStr, Series};
use serde::{Deserialize, Serialize};
use stat_core::prelude::{
    validate_variable_name, Dataset, DatasetParts, MeasureLevel, SplitFileConfig, ValueKey,
    ValueLabels, VariableMetadata, VariableType,
};

use crate::compute::{truncate_utf8, unique_var_name, upsert_numeric_column};
use crate::error::{TransformError, TransformResult};
use crate::TransformReport;

// ---------------------------------------------------------------------------
// 1. Sort Cases
// ---------------------------------------------------------------------------

/// One sort criterion for [`sort_cases`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SortKey {
    /// Variable name to sort by.
    pub variable: String,
    /// `false` = Ascending (A->Z, smallest first), `true` = Descending.
    pub descending: bool,
}

enum SortColumn {
    Numeric(Vec<Option<f64>>),
    String(Vec<Option<String>>),
}

fn compare_row_by_sort_cols(cols: &[(SortColumn, bool)], a: usize, b: usize) -> Ordering {
    for (col, descending) in cols {
        let ord = match col {
            SortColumn::Numeric(vals) => match (vals[a], vals[b]) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Less,
                (Some(_), None) => Ordering::Greater,
                (Some(x), Some(y)) => x.total_cmp(&y),
            },
            SortColumn::String(vals) => match (&vals[a], &vals[b]) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Less,
                (Some(_), None) => Ordering::Greater,
                (Some(x), Some(y)) => x.trim_end_matches(' ').cmp(y.trim_end_matches(' ')),
            },
        };
        let adjusted = if *descending { ord.reverse() } else { ord };
        if adjusted != Ordering::Equal {
            return adjusted;
        }
    }
    a.cmp(&b)
}

/// Sorts cases in place by one or more variables while preserving all dictionary metadata.
pub fn sort_cases(dataset: &mut Dataset, keys: &[SortKey]) -> TransformResult<TransformReport> {
    if keys.is_empty() {
        return Err(TransformError::InvalidConfig(
            "select at least one variable for Sort Cases".into(),
        ));
    }

    let mut cols = Vec::with_capacity(keys.len());
    for k in keys {
        let meta = dataset
            .get_variable(&k.variable)
            .cloned()
            .ok_or_else(|| stat_core::error::StatError::VariableNotFound(k.variable.clone()))?;
        let col = if meta.var_type.is_string() {
            SortColumn::String(dataset.extract_valid_str(&k.variable, true, false)?)
        } else {
            SortColumn::Numeric(dataset.extract_valid_f64(&k.variable, true, false)?)
        };
        cols.push((col, k.descending));
    }

    let n = dataset.row_count();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| compare_row_by_sort_cols(&cols, a, b));

    dataset.take_rows(&order)?;
    dataset.validate_integrity()?;

    Ok(TransformReport {
        operation: "Sort Cases".into(),
        summary: format!(
            "Sorted {n} cases by {}",
            keys.iter()
                .map(|k| format!(
                    "{} ({})",
                    k.variable,
                    if k.descending { "DESC" } else { "ASC" }
                ))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        created_variables: Vec::new(),
        modified_variables: Vec::new(),
        cases_affected: n,
        warnings: Vec::new(),
        details: None,
    })
}

// ---------------------------------------------------------------------------
// 2. Sort Variables
// ---------------------------------------------------------------------------

/// Variable View attribute by which to sort columns in [`sort_variables`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortVariableBy {
    Name,
    Type,
    Width,
    Decimals,
    Label,
    Values,
    Missing,
    Columns,
    Align,
    Measure,
    Role,
}

/// Reorders columns in `dataset` according to a Variable View property.
pub fn sort_variables(
    dataset: &mut Dataset,
    by: SortVariableBy,
    descending: bool,
) -> TransformResult<TransformReport> {
    let mut vars: Vec<VariableMetadata> = dataset.variables().values().cloned().collect();
    vars.sort_by(|a, b| {
        let ord = match by {
            SortVariableBy::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            SortVariableBy::Type => a.var_type.describe().cmp(b.var_type.describe()),
            SortVariableBy::Width => a.width.cmp(&b.width),
            SortVariableBy::Decimals => a.decimals.cmp(&b.decimals),
            SortVariableBy::Label => a
                .label
                .as_deref()
                .unwrap_or("")
                .to_lowercase()
                .cmp(&b.label.as_deref().unwrap_or("").to_lowercase()),
            SortVariableBy::Values => a.value_labels.len().cmp(&b.value_labels.len()),
            SortVariableBy::Missing => {
                let ma = !matches!(a.missing_values, stat_core::metadata::MissingValues::None);
                let mb = !matches!(b.missing_values, stat_core::metadata::MissingValues::None);
                ma.cmp(&mb)
            }
            SortVariableBy::Columns => a.columns.cmp(&b.columns),
            SortVariableBy::Align => format!("{:?}", a.align).cmp(&format!("{:?}", b.align)),
            SortVariableBy::Measure => format!("{:?}", a.measure).cmp(&format!("{:?}", b.measure)),
            SortVariableBy::Role => format!("{:?}", a.role).cmp(&format!("{:?}", b.role)),
        };
        if descending { ord.reverse() } else { ord }
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    let ordered: Vec<String> = vars.into_iter().map(|m| m.name).collect();
    let count = ordered.len();
    dataset.reorder_variables(&ordered)?;
    dataset.validate_integrity()?;

    Ok(TransformReport {
        operation: "Sort Variables".into(),
        summary: format!(
            "Reordered {count} variables by {:?} ({})",
            by,
            if descending { "DESC" } else { "ASC" }
        ),
        created_variables: Vec::new(),
        modified_variables: Vec::new(),
        cases_affected: 0,
        warnings: Vec::new(),
        details: None,
    })
}

// ---------------------------------------------------------------------------
// 3. Transpose
// ---------------------------------------------------------------------------

/// Configuration for [`transpose_dataset`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransposeConfig {
    /// Variables to transpose into rows (empty = all variables except `name_variable`).
    pub variables: Vec<String>,
    /// Optional variable whose values supply the new column names.
    pub name_variable: Option<String>,
    /// Optional display name for the transposed dataset.
    pub new_dataset_name: Option<String>,
}

fn sanitize_spss_ident(raw: &str, used: &mut HashSet<String>, fallback_idx: usize) -> String {
    let mut cleaned: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '_' | '.' | '$' | '#' | '@') {
                c
            } else {
                '_'
            }
        })
        .collect();
    while cleaned.ends_with('.') || cleaned.ends_with('_') {
        cleaned.pop();
    }
    if cleaned.is_empty() {
        cleaned = format!("VAR{:03}", fallback_idx + 1);
    } else if !cleaned
        .chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '@')
    {
        cleaned.insert(0, 'V');
    }
    let base = truncate_utf8(&cleaned, 56);
    let candidate =
        if validate_variable_name(&base).is_ok() && !used.contains(&base.to_ascii_uppercase()) {
            base
        } else {
            let mut idx = 1usize;
            loop {
                let c = format!("{base}_{idx}");
                if validate_variable_name(&c).is_ok() && !used.contains(&c.to_ascii_uppercase()) {
                    break c;
                }
                idx += 1;
            }
        };
    used.insert(candidate.to_ascii_uppercase());
    candidate
}

/// Transposes rows and columns, creating `CASE_LBL` plus one column per source case.
pub fn transpose_dataset(dataset: &Dataset, cfg: &TransposeConfig) -> TransformResult<Dataset> {
    let selected: Vec<String> = if cfg.variables.is_empty() {
        dataset
            .variable_names()
            .into_iter()
            .filter(|n| cfg.name_variable.as_deref() != Some(*n))
            .map(str::to_string)
            .collect()
    } else {
        cfg.variables.clone()
    };

    if selected.is_empty() {
        return Err(TransformError::InvalidConfig(
            "select at least one variable to transpose".into(),
        ));
    }

    let mut any_string = false;
    for v in &selected {
        let meta = dataset
            .get_variable(v)
            .ok_or_else(|| stat_core::error::StatError::VariableNotFound(v.clone()))?;
        if meta.var_type.is_string() {
            any_string = true;
        }
    }

    let n_cases = dataset.row_count();
    let n_vars = selected.len();

    let raw_col_names: Vec<String> = if let Some(nv) = &cfg.name_variable {
        let meta = dataset
            .get_variable(nv)
            .ok_or_else(|| stat_core::error::StatError::VariableNotFound(nv.clone()))?;
        if meta.var_type.is_string() {
            dataset
                .extract_valid_str(nv, true, false)?
                .into_iter()
                .enumerate()
                .map(|(i, o)| o.unwrap_or_else(|| format!("VAR{:03}", i + 1)))
                .collect()
        } else {
            dataset
                .extract_valid_f64(nv, true, false)?
                .into_iter()
                .enumerate()
                .map(|(i, o)| o.map_or_else(|| format!("VAR{:03}", i + 1), |v| format!("V{v}")))
                .collect()
        }
    } else {
        (0..n_cases).map(|i| format!("VAR{:03}", i + 1)).collect()
    };

    let mut used = HashSet::new();
    used.insert("CASE_LBL".to_string());
    let col_names: Vec<String> = raw_col_names
        .iter()
        .enumerate()
        .map(|(i, raw)| sanitize_spss_ident(raw, &mut used, i))
        .collect();

    let mut columns: Vec<Column> = Vec::with_capacity(n_cases + 1);
    let mut variables: IndexMap<String, VariableMetadata> = IndexMap::with_capacity(n_cases + 1);

    let max_lbl_len = selected.iter().map(String::len).max().unwrap_or(8).max(8);
    columns.push(Column::from(Series::new(
        PlSmallStr::from_static("CASE_LBL"),
        selected.as_slice(),
    )));
    variables.insert(
        "CASE_LBL".to_string(),
        VariableMetadata::new_string("CASE_LBL", max_lbl_len)?,
    );

    if any_string {
        let mut matrix: Vec<Vec<Option<String>>> = Vec::with_capacity(n_vars);
        for v in &selected {
            let meta = dataset
                .get_variable(v)
                .ok_or_else(|| stat_core::error::StatError::VariableNotFound(v.clone()))?;
            if meta.var_type.is_string() {
                matrix.push(dataset.extract_valid_str(v, true, false)?);
            } else {
                matrix.push(
                    dataset
                        .extract_valid_f64(v, true, false)?
                        .into_iter()
                        .map(|o| o.map(|x| format!("{x}")))
                        .collect(),
                );
            }
        }
        for (c_idx, cname) in col_names.iter().enumerate() {
            let vals: Vec<Option<String>> = (0..n_vars).map(|r| matrix[r][c_idx].clone()).collect();
            let width = vals
                .iter()
                .flatten()
                .map(String::len)
                .max()
                .unwrap_or(8)
                .clamp(8, 255);
            columns.push(Column::from(Series::new(
                PlSmallStr::from(cname.as_str()),
                vals,
            )));
            variables.insert(cname.clone(), VariableMetadata::new_string(cname, width)?);
        }
    } else {
        let mut matrix: Vec<Vec<Option<f64>>> = Vec::with_capacity(n_vars);
        for v in &selected {
            matrix.push(dataset.extract_valid_f64(v, true, false)?);
        }
        for (c_idx, cname) in col_names.iter().enumerate() {
            let vals: Vec<Option<f64>> = (0..n_vars).map(|r| matrix[r][c_idx]).collect();
            columns.push(Column::from(Series::new(
                PlSmallStr::from(cname.as_str()),
                vals,
            )));
            variables.insert(cname.clone(), VariableMetadata::new_numeric(cname)?);
        }
    }

    let df = DataFrame::new(n_vars, columns)?;
    let name = cfg
        .new_dataset_name
        .clone()
        .unwrap_or_else(|| format!("{}_Transposed", dataset.name));

    let out = Dataset::from_parts(DatasetParts {
        name,
        file_path: None,
        df,
        variables,
        multiple_response_sets: IndexMap::new(),
        weight_variable: None,
        filter_variable: None,
        split_file: SplitFileConfig::Off,
        custom_attributes: IndexMap::new(),
    })?;
    Ok(out)
}

// ---------------------------------------------------------------------------
// 4. Merge Files: Add Cases
// ---------------------------------------------------------------------------

/// Configuration for [`merge_add_cases`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddCasesConfig {
    /// Include columns that appear in only one of the two datasets (padded with `SYSMIS`).
    pub include_unpaired: bool,
    /// Optional variable indicating source dataset (`0 = Primary`, `1 = Secondary`).
    pub source_indicator_var: Option<String>,
    /// Optional display name for the merged dataset.
    pub new_dataset_name: Option<String>,
}

/// Appends cases from `secondary` onto `primary`, preserving metadata and validating types.
pub fn merge_add_cases(
    primary: &Dataset,
    secondary: &Dataset,
    cfg: &AddCasesConfig,
) -> TransformResult<Dataset> {
    let n1 = primary.row_count();
    let n2 = secondary.row_count();
    let total = n1 + n2;

    let mut ordered_vars: Vec<(String, VariableMetadata, bool, bool)> = Vec::new();
    for (name, p_meta) in primary.variables() {
        let in_sec = secondary.get_variable(name);
        if let Some(s_meta) = in_sec {
            if p_meta.var_type.is_string() != s_meta.var_type.is_string() {
                return Err(TransformError::IncompatibleDatasets(format!(
                    "variable '{name}' has incompatible types between datasets"
                )));
            }
            ordered_vars.push((name.clone(), p_meta.clone(), true, true));
        } else if cfg.include_unpaired {
            ordered_vars.push((name.clone(), p_meta.clone(), true, false));
        }
    }
    if cfg.include_unpaired {
        for (name, s_meta) in secondary.variables() {
            if primary.get_variable(name).is_none() {
                ordered_vars.push((name.clone(), s_meta.clone(), false, true));
            }
        }
    }

    if ordered_vars.is_empty() {
        return Err(TransformError::IncompatibleDatasets(
            "no matching or unpaired variables available for Add Cases".into(),
        ));
    }

    let mut columns = Vec::with_capacity(ordered_vars.len() + 1);
    let mut variables = IndexMap::with_capacity(ordered_vars.len() + 1);

    for (name, mut meta, in_p, in_s) in ordered_vars {
        if meta.var_type.is_string() {
            let mut combined = Vec::with_capacity(total);
            if in_p {
                combined.extend(primary.extract_valid_str(&name, true, false)?);
            } else {
                combined.extend(std::iter::repeat_n(None, n1));
            }
            if in_s {
                combined.extend(secondary.extract_valid_str(&name, true, false)?);
            } else {
                combined.extend(std::iter::repeat_n(None, n2));
            }
            let max_len = combined
                .iter()
                .flatten()
                .map(String::len)
                .max()
                .unwrap_or(1)
                .max(match meta.var_type {
                    VariableType::String { max_bytes } => max_bytes,
                    _ => 1,
                });
            meta.var_type = VariableType::String { max_bytes: max_len };
            meta.width = u32::try_from(max_len).unwrap_or(u32::MAX);
            columns.push(Column::from(Series::new(
                PlSmallStr::from(name.as_str()),
                combined,
            )));
            variables.insert(name, meta);
        } else {
            let mut combined = Vec::with_capacity(total);
            if in_p {
                combined.extend(primary.extract_valid_f64(&name, true, false)?);
            } else {
                combined.extend(std::iter::repeat_n(None, n1));
            }
            if in_s {
                combined.extend(secondary.extract_valid_f64(&name, true, false)?);
            } else {
                combined.extend(std::iter::repeat_n(None, n2));
            }
            columns.push(Column::from(Series::new(
                PlSmallStr::from(name.as_str()),
                combined,
            )));
            variables.insert(name, meta);
        }
    }

    if let Some(ind_name) = &cfg.source_indicator_var {
        let trimmed = ind_name.trim();
        if !trimmed.is_empty() {
            validate_variable_name(trimmed)?;
            if variables.contains_key(trimmed) {
                return Err(TransformError::InvalidConfig(format!(
                    "source indicator variable '{trimmed}' already exists"
                )));
            }
            let mut src_flags = Vec::with_capacity(total);
            src_flags.extend(std::iter::repeat_n(Some(0.0_f64), n1));
            src_flags.extend(std::iter::repeat_n(Some(1.0_f64), n2));
            let mut meta = VariableMetadata::new_numeric(trimmed)?;
            meta.decimals = 0;
            meta.measure = MeasureLevel::Nominal;
            meta.label = Some("Case Source Dataset".into());
            meta.value_labels
                .insert(ValueKey::num(0.0), primary.name.clone());
            meta.value_labels
                .insert(ValueKey::num(1.0), secondary.name.clone());
            columns.push(Column::from(Series::new(
                PlSmallStr::from(trimmed),
                src_flags,
            )));
            variables.insert(trimmed.to_string(), meta);
        }
    }

    let df = DataFrame::new(total, columns)?;
    let name = cfg
        .new_dataset_name
        .clone()
        .unwrap_or_else(|| format!("{}_AddCases", primary.name));
    Ok(Dataset::from_parts(DatasetParts {
        name,
        file_path: None,
        df,
        variables,
        multiple_response_sets: IndexMap::new(),
        weight_variable: None,
        filter_variable: None,
        split_file: SplitFileConfig::Off,
        custom_attributes: IndexMap::new(),
    })?)
}

// ---------------------------------------------------------------------------
// 5. Merge Files: Add Variables
// ---------------------------------------------------------------------------

/// Join cardinality mode for [`merge_add_variables`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MergeJoinMode {
    /// Positional join by row index.
    #[default]
    NonKeyed,
    /// Keyed 1:1 merge (unique keys in both datasets).
    OneToOne,
    /// Keyed 1:M merge (primary is keyed lookup table, secondary has many rows).
    OneToManyPrimaryTable,
    /// Keyed M:1 merge (secondary is keyed lookup table, primary has many rows).
    ManyToOneSecondaryTable,
}

/// Configuration for [`merge_add_variables`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddVariablesConfig {
    /// Join strategy.
    pub mode: MergeJoinMode,
    /// Key variables used when `mode != NonKeyed`.
    pub key_variables: Vec<String>,
    /// If `true`, duplicate non-key variable names from secondary are excluded.
    pub keep_primary_on_conflict: bool,
    /// Suffix appended to conflicting secondary variable names when `keep_primary_on_conflict == false`.
    pub conflict_suffix: Option<String>,
    /// Optional display name for the merged dataset.
    pub new_dataset_name: Option<String>,
}

fn extract_composite_keys(ds: &Dataset, key_vars: &[String]) -> TransformResult<Vec<String>> {
    let n = ds.row_count();
    let mut cols: Vec<Vec<String>> = Vec::with_capacity(key_vars.len());
    for k in key_vars {
        let meta = ds
            .get_variable(k)
            .ok_or_else(|| stat_core::error::StatError::VariableNotFound(k.clone()))?;
        let vals: Vec<String> = if meta.var_type.is_string() {
            ds.extract_valid_str(k, true, false)?
                .into_iter()
                .map(|o| o.map_or_else(|| "\0NULL".into(), |s| s.trim_end_matches(' ').to_string()))
                .collect()
        } else {
            ds.extract_valid_f64(k, true, false)?
                .into_iter()
                .map(|o| o.map_or_else(|| "\0NULL".into(), |v| format!("{v:.12}")))
                .collect()
        };
        cols.push(vals);
    }
    let mut keys = Vec::with_capacity(n);
    for r in 0..n {
        let mut buf = String::new();
        for (c, col) in cols.iter().enumerate() {
            if c > 0 {
                buf.push('\u{001F}');
            }
            buf.push_str(&col[r]);
        }
        keys.push(buf);
    }
    Ok(keys)
}

/// Merges variables from `secondary` into `primary` positionally or via keyed lookup.
pub fn merge_add_variables(
    primary: &Dataset,
    secondary: &Dataset,
    cfg: &AddVariablesConfig,
) -> TransformResult<Dataset> {
    if cfg.mode != MergeJoinMode::NonKeyed && cfg.key_variables.is_empty() {
        return Err(TransformError::InvalidConfig(
            "keyed merge requires at least one key variable".into(),
        ));
    }

    // Validate key existence and type compatibility in both datasets.
    for kv in &cfg.key_variables {
        let pm = primary
            .get_variable(kv)
            .ok_or_else(|| stat_core::error::StatError::VariableNotFound(kv.clone()))?;
        let sm = secondary
            .get_variable(kv)
            .ok_or_else(|| stat_core::error::StatError::VariableNotFound(kv.clone()))?;
        if pm.var_type.is_string() != sm.var_type.is_string() {
            return Err(TransformError::IncompatibleDatasets(format!(
                "key variable '{kv}' has mismatched types between datasets"
            )));
        }
    }

    // Compute row alignment pairs: `(Option<primary_row>, Option<secondary_row>)`.
    let row_pairs: Vec<(Option<usize>, Option<usize>)> = match cfg.mode {
        MergeJoinMode::NonKeyed => {
            let max_rows = primary.row_count().max(secondary.row_count());
            (0..max_rows)
                .map(|r| {
                    (
                        (r < primary.row_count()).then_some(r),
                        (r < secondary.row_count()).then_some(r),
                    )
                })
                .collect()
        }
        MergeJoinMode::ManyToOneSecondaryTable => {
            let p_keys = extract_composite_keys(primary, &cfg.key_variables)?;
            let s_keys = extract_composite_keys(secondary, &cfg.key_variables)?;
            let mut sec_map: HashMap<&str, usize> = HashMap::with_capacity(s_keys.len());
            for (r, k) in s_keys.iter().enumerate() {
                if sec_map.insert(k.as_str(), r).is_some() {
                    return Err(TransformError::DuplicateKey(format!(
                        "secondary lookup table contains duplicate key at case {}",
                        r + 1
                    )));
                }
            }
            p_keys
                .iter()
                .enumerate()
                .map(|(r, k)| (Some(r), sec_map.get(k.as_str()).copied()))
                .collect()
        }
        MergeJoinMode::OneToManyPrimaryTable => {
            let p_keys = extract_composite_keys(primary, &cfg.key_variables)?;
            let s_keys = extract_composite_keys(secondary, &cfg.key_variables)?;
            let mut pri_map: HashMap<&str, usize> = HashMap::with_capacity(p_keys.len());
            for (r, k) in p_keys.iter().enumerate() {
                if pri_map.insert(k.as_str(), r).is_some() {
                    return Err(TransformError::DuplicateKey(format!(
                        "primary lookup table contains duplicate key at case {}",
                        r + 1
                    )));
                }
            }
            s_keys
                .iter()
                .enumerate()
                .map(|(r, k)| (pri_map.get(k.as_str()).copied(), Some(r)))
                .collect()
        }
        MergeJoinMode::OneToOne => {
            let p_keys = extract_composite_keys(primary, &cfg.key_variables)?;
            let s_keys = extract_composite_keys(secondary, &cfg.key_variables)?;
            let mut pri_map: HashMap<&str, usize> = HashMap::with_capacity(p_keys.len());
            for (r, k) in p_keys.iter().enumerate() {
                if pri_map.insert(k.as_str(), r).is_some() {
                    return Err(TransformError::DuplicateKey(format!(
                        "primary dataset has duplicate key at case {}",
                        r + 1
                    )));
                }
            }
            let mut sec_map: HashMap<&str, usize> = HashMap::with_capacity(s_keys.len());
            for (r, k) in s_keys.iter().enumerate() {
                if sec_map.insert(k.as_str(), r).is_some() {
                    return Err(TransformError::DuplicateKey(format!(
                        "secondary dataset has duplicate key at case {}",
                        r + 1
                    )));
                }
            }
            let mut pairs = Vec::with_capacity(p_keys.len().max(s_keys.len()));
            let mut matched_sec = HashSet::new();
            for (r, k) in p_keys.iter().enumerate() {
                let s_idx = sec_map.get(k.as_str()).copied();
                if let Some(si) = s_idx {
                    matched_sec.insert(si);
                }
                pairs.push((Some(r), s_idx));
            }
            for r in 0..secondary.row_count() {
                if !matched_sec.contains(&r) {
                    pairs.push((None, Some(r)));
                }
            }
            pairs
        }
    };

    let out_rows = row_pairs.len();
    let mut columns = Vec::new();
    let mut variables: IndexMap<String, VariableMetadata> = IndexMap::new();
    let key_set: HashSet<&str> = cfg.key_variables.iter().map(String::as_str).collect();

    // Primary columns first (for key columns, fall back to secondary value when primary row is None).
    for (name, p_meta) in primary.variables() {
        let is_key = key_set.contains(name.as_str());
        if p_meta.var_type.is_string() {
            let p_vals = primary.extract_valid_str(name, true, false)?;
            let s_vals = if is_key {
                Some(secondary.extract_valid_str(name, true, false)?)
            } else {
                None
            };
            let out: Vec<Option<String>> = row_pairs
                .iter()
                .map(|&(pr, sr)| match (pr, sr, &s_vals) {
                    (Some(i), _, _) => p_vals[i].clone(),
                    (None, Some(j), Some(sv)) => sv[j].clone(),
                    _ => None,
                })
                .collect();
            columns.push(Column::from(Series::new(
                PlSmallStr::from(name.as_str()),
                out,
            )));
            variables.insert(name.clone(), p_meta.clone());
        } else {
            let p_vals = primary.extract_valid_f64(name, true, false)?;
            let s_vals = if is_key {
                Some(secondary.extract_valid_f64(name, true, false)?)
            } else {
                None
            };
            let out: Vec<Option<f64>> = row_pairs
                .iter()
                .map(|&(pr, sr)| match (pr, sr, &s_vals) {
                    (Some(i), _, _) => p_vals[i],
                    (None, Some(j), Some(sv)) => sv[j],
                    _ => None,
                })
                .collect();
            columns.push(Column::from(Series::new(
                PlSmallStr::from(name.as_str()),
                out,
            )));
            variables.insert(name.clone(), p_meta.clone());
        }
    }

    // Secondary non-key columns.
    let suffix = cfg.conflict_suffix.as_deref().unwrap_or("_2");
    for (name, s_meta) in secondary.variables() {
        if key_set.contains(name.as_str()) {
            continue;
        }
        let target_name = if variables.contains_key(name) {
            if cfg.keep_primary_on_conflict {
                continue;
            }
            let mut used: HashSet<String> =
                variables.keys().map(|k| k.to_ascii_uppercase()).collect();
            sanitize_spss_ident(&format!("{name}{suffix}"), &mut used, variables.len())
        } else {
            name.clone()
        };
        let mut meta = s_meta.clone();
        meta.name = target_name.clone();
        if meta.var_type.is_string() {
            let s_vals = secondary.extract_valid_str(name, true, false)?;
            let out: Vec<Option<String>> = row_pairs
                .iter()
                .map(|&(_, sr)| sr.and_then(|j| s_vals[j].clone()))
                .collect();
            columns.push(Column::from(Series::new(
                PlSmallStr::from(target_name.as_str()),
                out,
            )));
        } else {
            let s_vals = secondary.extract_valid_f64(name, true, false)?;
            let out: Vec<Option<f64>> = row_pairs
                .iter()
                .map(|&(_, sr)| sr.and_then(|j| s_vals[j]))
                .collect();
            columns.push(Column::from(Series::new(
                PlSmallStr::from(target_name.as_str()),
                out,
            )));
        }
        variables.insert(target_name, meta);
    }

    let df = DataFrame::new(out_rows, columns)?;
    let name = cfg
        .new_dataset_name
        .clone()
        .unwrap_or_else(|| format!("{}_AddVars", primary.name));
    Ok(Dataset::from_parts(DatasetParts {
        name,
        file_path: None,
        df,
        variables,
        multiple_response_sets: IndexMap::new(),
        weight_variable: None,
        filter_variable: None,
        split_file: SplitFileConfig::Off,
        custom_attributes: IndexMap::new(),
    })?)
}

// ---------------------------------------------------------------------------
// 6. Restructure: Wide to Long (Vars to Cases)
// ---------------------------------------------------------------------------

/// One repeated-measure variable group to stack into a single long column.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WideToLongGroup {
    /// Name of the stacked variable in the output dataset.
    pub target_variable: String,
    /// Ordered source columns (one per timepoint/condition).
    pub source_variables: Vec<String>,
}

/// Configuration for [`restructure_wide_to_long`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WideToLongConfig {
    /// Optional auto-generated case ID variable name (when no existing ID is fixed).
    pub id_variable: Option<String>,
    /// Variables kept unchanged and replicated for each stacked row.
    pub fixed_variables: Vec<String>,
    /// Variable groups to stack vertically.
    pub groups: Vec<WideToLongGroup>,
    /// Name of the generated index variable (`1, 2, ...` or source variable names).
    pub index_variable: String,
    /// If `true`, index variable stores the source column name (`String`); else `1..=K` (`Numeric`).
    pub use_source_var_names_as_index: bool,
    /// If `true`, omit output rows where every stacked target value is system-missing.
    pub drop_empty_rows: bool,
    /// Optional display name for the restructured dataset.
    pub new_dataset_name: Option<String>,
}

/// Reshapes selected wide column groups into long format (SPSS *Restructure: Variables to Cases*).
pub fn restructure_wide_to_long(
    dataset: &Dataset,
    cfg: &WideToLongConfig,
) -> TransformResult<Dataset> {
    if cfg.groups.is_empty() {
        return Err(TransformError::InvalidConfig(
            "define at least one variable group for Wide-to-Long restructure".into(),
        ));
    }
    validate_variable_name(&cfg.index_variable)?;
    if let Some(idv) = &cfg.id_variable {
        validate_variable_name(idv)?;
    }
    let k = cfg.groups[0].source_variables.len();
    if k == 0 {
        return Err(TransformError::InvalidConfig(
            "variable group must contain at least one source variable".into(),
        ));
    }
    for g in &cfg.groups {
        validate_variable_name(&g.target_variable)?;
        if g.source_variables.len() != k {
            return Err(TransformError::InvalidConfig(format!(
                "group '{}' has {} variables, expected {k}",
                g.target_variable,
                g.source_variables.len()
            )));
        }
    }

    let n = dataset.row_count();

    enum GroupCache {
        Num(Vec<Vec<Option<f64>>>, VariableMetadata),
        Str(Vec<Vec<Option<String>>>, VariableMetadata),
    }

    let mut group_caches = Vec::with_capacity(cfg.groups.len());
    for g in &cfg.groups {
        let first_meta = dataset
            .get_variable(&g.source_variables[0])
            .cloned()
            .ok_or_else(|| {
                stat_core::error::StatError::VariableNotFound(g.source_variables[0].clone())
            })?;
        let is_str = first_meta.var_type.is_string();
        let mut target_meta = first_meta.clone();
        target_meta.name = g.target_variable.clone();
        if is_str {
            let mut cols = Vec::with_capacity(k);
            let mut max_b = 8usize;
            for sv in &g.source_variables {
                let m = dataset
                    .get_variable(sv)
                    .ok_or_else(|| stat_core::error::StatError::VariableNotFound(sv.clone()))?;
                if !m.var_type.is_string() {
                    return Err(TransformError::InvalidConfig(format!(
                        "all variables in group '{}' must share numeric or string type",
                        g.target_variable
                    )));
                }
                if let VariableType::String { max_bytes } = m.var_type {
                    max_b = max_b.max(max_bytes);
                }
                cols.push(dataset.extract_valid_str(sv, true, false)?);
            }
            target_meta.var_type = VariableType::String { max_bytes: max_b };
            target_meta.width = u32::try_from(max_b).unwrap_or(u32::MAX);
            group_caches.push(GroupCache::Str(cols, target_meta));
        } else {
            let mut cols = Vec::with_capacity(k);
            for sv in &g.source_variables {
                let m = dataset
                    .get_variable(sv)
                    .ok_or_else(|| stat_core::error::StatError::VariableNotFound(sv.clone()))?;
                if m.var_type.is_string() {
                    return Err(TransformError::InvalidConfig(format!(
                        "all variables in group '{}' must share numeric or string type",
                        g.target_variable
                    )));
                }
                cols.push(dataset.extract_valid_f64(sv, true, false)?);
            }
            group_caches.push(GroupCache::Num(cols, target_meta));
        }
    }

    // Decide which `(orig_row, slot_idx)` pairs to emit.
    let mut emitted: Vec<(usize, usize)> = Vec::with_capacity(n * k);
    for r in 0..n {
        for slot in 0..k {
            if cfg.drop_empty_rows {
                let all_missing = group_caches.iter().all(|gc| match gc {
                    GroupCache::Num(cols, _) => cols[slot][r].is_none(),
                    GroupCache::Str(cols, _) => cols[slot][r].is_none(),
                });
                if all_missing {
                    continue;
                }
            }
            emitted.push((r, slot));
        }
    }

    let out_rows = emitted.len();
    let mut columns = Vec::new();
    let mut variables = IndexMap::new();

    if let Some(idv) = &cfg.id_variable {
        let ids: Vec<Option<f64>> = emitted.iter().map(|&(r, _)| Some((r + 1) as f64)).collect();
        let mut meta = VariableMetadata::new_numeric(idv)?;
        meta.decimals = 0;
        columns.push(Column::from(Series::new(
            PlSmallStr::from(idv.as_str()),
            ids,
        )));
        variables.insert(idv.clone(), meta);
    }

    for fv in &cfg.fixed_variables {
        let meta = dataset
            .get_variable(fv)
            .cloned()
            .ok_or_else(|| stat_core::error::StatError::VariableNotFound(fv.clone()))?;
        if meta.var_type.is_string() {
            let src = dataset.extract_valid_str(fv, true, false)?;
            let out: Vec<Option<String>> = emitted.iter().map(|&(r, _)| src[r].clone()).collect();
            columns.push(Column::from(Series::new(
                PlSmallStr::from(fv.as_str()),
                out,
            )));
        } else {
            let src = dataset.extract_valid_f64(fv, true, false)?;
            let out: Vec<Option<f64>> = emitted.iter().map(|&(r, _)| src[r]).collect();
            columns.push(Column::from(Series::new(
                PlSmallStr::from(fv.as_str()),
                out,
            )));
        }
        variables.insert(fv.clone(), meta);
    }

    // Index variable.
    if cfg.use_source_var_names_as_index {
        let idx_names = &cfg.groups[0].source_variables;
        let max_len = idx_names.iter().map(String::len).max().unwrap_or(8).max(8);
        let out: Vec<Option<String>> = emitted
            .iter()
            .map(|&(_, slot)| Some(idx_names[slot].clone()))
            .collect();
        columns.push(Column::from(Series::new(
            PlSmallStr::from(cfg.index_variable.as_str()),
            out,
        )));
        variables.insert(
            cfg.index_variable.clone(),
            VariableMetadata::new_string(&cfg.index_variable, max_len)?,
        );
    } else {
        let out: Vec<Option<f64>> = emitted
            .iter()
            .map(|&(_, slot)| Some((slot + 1) as f64))
            .collect();
        let mut meta = VariableMetadata::new_numeric(&cfg.index_variable)?;
        meta.decimals = 0;
        meta.measure = MeasureLevel::Nominal;
        let mut vls = ValueLabels::new();
        for (slot, sname) in cfg.groups[0].source_variables.iter().enumerate() {
            vls.insert(ValueKey::num((slot + 1) as f64), sname.clone());
        }
        meta.value_labels = vls;
        columns.push(Column::from(Series::new(
            PlSmallStr::from(cfg.index_variable.as_str()),
            out,
        )));
        variables.insert(cfg.index_variable.clone(), meta);
    }

    // Stacked target columns.
    for gc in group_caches {
        match gc {
            GroupCache::Num(cols, meta) => {
                let out: Vec<Option<f64>> =
                    emitted.iter().map(|&(r, slot)| cols[slot][r]).collect();
                columns.push(Column::from(Series::new(
                    PlSmallStr::from(meta.name.as_str()),
                    out,
                )));
                variables.insert(meta.name.clone(), meta);
            }
            GroupCache::Str(cols, meta) => {
                let out: Vec<Option<String>> = emitted
                    .iter()
                    .map(|&(r, slot)| cols[slot][r].clone())
                    .collect();
                columns.push(Column::from(Series::new(
                    PlSmallStr::from(meta.name.as_str()),
                    out,
                )));
                variables.insert(meta.name.clone(), meta);
            }
        }
    }

    let df = DataFrame::new(out_rows, columns)?;
    let name = cfg
        .new_dataset_name
        .clone()
        .unwrap_or_else(|| format!("{}_Long", dataset.name));
    Ok(Dataset::from_parts(DatasetParts {
        name,
        file_path: None,
        df,
        variables,
        multiple_response_sets: IndexMap::new(),
        weight_variable: None,
        filter_variable: None,
        split_file: SplitFileConfig::Off,
        custom_attributes: IndexMap::new(),
    })?)
}

// ---------------------------------------------------------------------------
// 7. Restructure: Long to Wide (Cases to Vars)
// ---------------------------------------------------------------------------

/// Configuration for [`restructure_long_to_wide`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LongToWideConfig {
    /// Identifier variables defining each output row.
    pub id_variables: Vec<String>,
    /// Index variable whose distinct values create wide column suffixes.
    pub index_variable: String,
    /// Value variables to pivot into wide columns (empty = all non-ID, non-index variables).
    pub value_variables: Vec<String>,
    /// Optional display name for the restructured dataset.
    pub new_dataset_name: Option<String>,
}

/// Reshapes a long dataset into wide format (SPSS *Restructure: Cases to Variables*).
pub fn restructure_long_to_wide(
    dataset: &Dataset,
    cfg: &LongToWideConfig,
) -> TransformResult<Dataset> {
    if cfg.id_variables.is_empty() {
        return Err(TransformError::InvalidConfig(
            "select at least one ID variable for Long-to-Wide restructure".into(),
        ));
    }
    let idx_meta = dataset
        .get_variable(&cfg.index_variable)
        .cloned()
        .ok_or_else(|| stat_core::error::StatError::VariableNotFound(cfg.index_variable.clone()))?;

    let excluded: HashSet<&str> = cfg
        .id_variables
        .iter()
        .map(String::as_str)
        .chain(std::iter::once(cfg.index_variable.as_str()))
        .collect();
    let val_vars: Vec<String> = if cfg.value_variables.is_empty() {
        dataset
            .variable_names()
            .into_iter()
            .filter(|v| !excluded.contains(*v))
            .map(str::to_string)
            .collect()
    } else {
        cfg.value_variables.clone()
    };
    if val_vars.is_empty() {
        return Err(TransformError::InvalidConfig(
            "no value variables available to pivot into wide columns".into(),
        ));
    }

    let n = dataset.row_count();
    let id_keys = extract_composite_keys(dataset, &cfg.id_variables)?;
    let idx_labels: Vec<String> = if idx_meta.var_type.is_string() {
        dataset
            .extract_valid_str(&cfg.index_variable, true, false)?
            .into_iter()
            .map(|o| o.unwrap_or_else(|| "MISSING".into()).trim().to_string())
            .collect()
    } else {
        dataset
            .extract_valid_f64(&cfg.index_variable, true, false)?
            .into_iter()
            .map(|o| match o {
                Some(v) if (v - v.round()).abs() < 1e-12 => format!("{}", v.round() as i64),
                Some(v) => format!("{v}"),
                None => "MISSING".into(),
            })
            .collect()
    };

    // Preserve first-seen ID order and sorted/first-seen distinct index labels.
    let mut unique_ids: IndexMap<String, usize> = IndexMap::new();
    let mut distinct_indices: IndexMap<String, usize> = IndexMap::new();
    let mut cell_row_lookup: HashMap<(usize, usize), usize> = HashMap::new();

    for r in 0..n {
        let next_id_slot = unique_ids.len();
        let id_slot = *unique_ids.entry(id_keys[r].clone()).or_insert(next_id_slot);
        let next_idx_slot = distinct_indices.len();
        let idx_slot = *distinct_indices
            .entry(idx_labels[r].clone())
            .or_insert(next_idx_slot);
        cell_row_lookup.insert((id_slot, idx_slot), r);
    }

    // Map each id_slot -> representative first row in source dataset for copying ID values.
    let mut id_first_row = vec![0usize; unique_ids.len()];
    let mut seen_id_slot = vec![false; unique_ids.len()];
    for (r, key) in id_keys.iter().enumerate() {
        if let Some(&slot) = unique_ids.get(key) {
            if !seen_id_slot[slot] {
                id_first_row[slot] = r;
                seen_id_slot[slot] = true;
            }
        }
    }

    let out_rows = unique_ids.len();
    let mut columns = Vec::new();
    let mut variables: IndexMap<String, VariableMetadata> = IndexMap::new();
    let mut used_names = HashSet::new();

    for idv in &cfg.id_variables {
        let meta = dataset
            .get_variable(idv)
            .cloned()
            .ok_or_else(|| stat_core::error::StatError::VariableNotFound(idv.clone()))?;
        used_names.insert(idv.to_ascii_uppercase());
        if meta.var_type.is_string() {
            let src = dataset.extract_valid_str(idv, true, false)?;
            let out: Vec<Option<String>> = id_first_row.iter().map(|&r| src[r].clone()).collect();
            columns.push(Column::from(Series::new(
                PlSmallStr::from(idv.as_str()),
                out,
            )));
        } else {
            let src = dataset.extract_valid_f64(idv, true, false)?;
            let out: Vec<Option<f64>> = id_first_row.iter().map(|&r| src[r]).collect();
            columns.push(Column::from(Series::new(
                PlSmallStr::from(idv.as_str()),
                out,
            )));
        }
        variables.insert(idv.clone(), meta);
    }

    let idx_list: Vec<String> = distinct_indices.keys().cloned().collect();
    for vv in &val_vars {
        let base_meta = dataset
            .get_variable(vv)
            .cloned()
            .ok_or_else(|| stat_core::error::StatError::VariableNotFound(vv.clone()))?;
        if base_meta.var_type.is_string() {
            let src = dataset.extract_valid_str(vv, true, false)?;
            for (idx_slot, idx_lbl) in idx_list.iter().enumerate() {
                let col_name =
                    sanitize_spss_ident(&format!("{vv}.{idx_lbl}"), &mut used_names, idx_slot);
                let out: Vec<Option<String>> = (0..out_rows)
                    .map(|id_slot| {
                        cell_row_lookup
                            .get(&(id_slot, idx_slot))
                            .and_then(|&r| src[r].clone())
                    })
                    .collect();
                let mut m = base_meta.clone();
                m.name = col_name.clone();
                columns.push(Column::from(Series::new(
                    PlSmallStr::from(col_name.as_str()),
                    out,
                )));
                variables.insert(col_name, m);
            }
        } else {
            let src = dataset.extract_valid_f64(vv, true, false)?;
            for (idx_slot, idx_lbl) in idx_list.iter().enumerate() {
                let col_name =
                    sanitize_spss_ident(&format!("{vv}.{idx_lbl}"), &mut used_names, idx_slot);
                let out: Vec<Option<f64>> = (0..out_rows)
                    .map(|id_slot| {
                        cell_row_lookup
                            .get(&(id_slot, idx_slot))
                            .and_then(|&r| src[r])
                    })
                    .collect();
                let mut m = base_meta.clone();
                m.name = col_name.clone();
                columns.push(Column::from(Series::new(
                    PlSmallStr::from(col_name.as_str()),
                    out,
                )));
                variables.insert(col_name, m);
            }
        }
    }

    let df = DataFrame::new(out_rows, columns)?;
    let name = cfg
        .new_dataset_name
        .clone()
        .unwrap_or_else(|| format!("{}_Wide", dataset.name));
    Ok(Dataset::from_parts(DatasetParts {
        name,
        file_path: None,
        df,
        variables,
        multiple_response_sets: IndexMap::new(),
        weight_variable: None,
        filter_variable: None,
        split_file: SplitFileConfig::Off,
        custom_attributes: IndexMap::new(),
    })?)
}

// ---------------------------------------------------------------------------
// 8. Aggregate
// ---------------------------------------------------------------------------

/// Summary aggregation function matching IBM SPSS *Aggregate Data*.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AggregateFunc {
    Mean,
    Median,
    Sum,
    StdDev,
    Min,
    Max,
    First,
    Last,
    ValidN,
    MissingN,
    TotalN,
    PctAbove { value: f64 },
    PctBelow { value: f64 },
    PctInside { low: f64, high: f64 },
}

/// One aggregated column specification inside [`AggregateConfig`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AggregateSpec {
    /// Source numeric variable (or any variable for `ValidN`/`MissingN`/`TotalN`).
    pub source_variable: String,
    /// Output aggregated variable name.
    pub target_variable: String,
    /// Aggregation function.
    pub func: AggregateFunc,
    /// Optional descriptive label.
    pub target_label: Option<String>,
}

/// Where to place the aggregated columns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum AggregateOutputMode {
    /// Attach aggregated values back onto every matching row of the active dataset.
    AddToActiveDataset,
    /// Create a brand-new summary dataset with one row per break group.
    CreateNewDataset { name: String },
}

/// Configuration for [`aggregate_dataset`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AggregateConfig {
    /// Break (grouping) variables; empty = global aggregation across all cases.
    pub break_variables: Vec<String>,
    /// Aggregated summary specifications.
    pub aggregations: Vec<AggregateSpec>,
    /// Target output mode.
    pub output_mode: AggregateOutputMode,
}

/// Output returned by [`aggregate_dataset`].
#[derive(Debug, Clone)]
pub struct AggregateOutput {
    /// Execution report.
    pub report: TransformReport,
    /// Populated when `output_mode` is [`AggregateOutputMode::CreateNewDataset`].
    pub new_dataset: Option<Dataset>,
}

fn eval_agg_numeric(vals: &[Option<f64>], rows: &[usize], func: AggregateFunc) -> Option<f64> {
    let total = rows.len();
    let valid: Vec<f64> = rows.iter().filter_map(|&r| vals[r]).collect();
    let vn = valid.len();
    match func {
        AggregateFunc::TotalN => Some(total as f64),
        AggregateFunc::ValidN => Some(vn as f64),
        AggregateFunc::MissingN => Some((total - vn) as f64),
        AggregateFunc::First => valid.first().copied(),
        AggregateFunc::Last => valid.last().copied(),
        AggregateFunc::Sum => (!valid.is_empty()).then(|| valid.iter().sum()),
        AggregateFunc::Mean => (!valid.is_empty()).then(|| valid.iter().sum::<f64>() / vn as f64),
        AggregateFunc::Min => valid.iter().copied().reduce(f64::min),
        AggregateFunc::Max => valid.iter().copied().reduce(f64::max),
        AggregateFunc::Median => {
            if valid.is_empty() {
                return None;
            }
            let mut s = valid;
            s.sort_by(f64::total_cmp);
            let mid = s.len() / 2;
            Some(if s.len() % 2 == 1 {
                s[mid]
            } else {
                0.5 * (s[mid - 1] + s[mid])
            })
        }
        AggregateFunc::StdDev => {
            if vn < 2 {
                return None;
            }
            let mean = valid.iter().sum::<f64>() / vn as f64;
            let ss: f64 = valid.iter().map(|x| (x - mean).powi(2)).sum();
            Some((ss / (vn - 1) as f64).sqrt())
        }
        AggregateFunc::PctAbove { value } => (!valid.is_empty()).then(|| {
            let cnt = valid.iter().filter(|&&x| x > value).count();
            100.0 * cnt as f64 / vn as f64
        }),
        AggregateFunc::PctBelow { value } => (!valid.is_empty()).then(|| {
            let cnt = valid.iter().filter(|&&x| x < value).count();
            100.0 * cnt as f64 / vn as f64
        }),
        AggregateFunc::PctInside { low, high } => (!valid.is_empty()).then(|| {
            let cnt = valid.iter().filter(|&&x| x >= low && x <= high).count();
            100.0 * cnt as f64 / vn as f64
        }),
    }
}

/// Aggregates data by `cfg.break_variables`, either adding summary variables to
/// the active dataset or producing a new summary dataset.
pub fn aggregate_dataset(
    dataset: &mut Dataset,
    cfg: &AggregateConfig,
) -> TransformResult<AggregateOutput> {
    if cfg.aggregations.is_empty() {
        return Err(TransformError::InvalidConfig(
            "specify at least one aggregated summary variable".into(),
        ));
    }
    for spec in &cfg.aggregations {
        validate_variable_name(&spec.target_variable)?;
        if dataset.get_variable(&spec.source_variable).is_none() {
            return Err(TransformError::Core(
                stat_core::error::StatError::VariableNotFound(spec.source_variable.clone()),
            ));
        }
    }

    let n = dataset.row_count();
    let group_keys: Vec<String> = if cfg.break_variables.is_empty() {
        vec![String::new(); n]
    } else {
        extract_composite_keys(dataset, &cfg.break_variables)?
    };

    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (r, key) in group_keys.iter().enumerate() {
        groups.entry(key.clone()).or_default().push(r);
    }

    match &cfg.output_mode {
        AggregateOutputMode::AddToActiveDataset => {
            let mut created = Vec::new();
            for spec in &cfg.aggregations {
                let meta = dataset
                    .get_variable(&spec.source_variable)
                    .cloned()
                    .ok_or_else(|| {
                        stat_core::error::StatError::VariableNotFound(spec.source_variable.clone())
                    })?;
                let mut col_out = vec![None; n];

                if meta.var_type.is_string() {
                    let s_vals = dataset.extract_valid_str(&spec.source_variable, false, false)?;
                    for rows in groups.values() {
                        let valid_n = rows.iter().filter(|&&r| s_vals[r].is_some()).count();
                        let val = match spec.func {
                            AggregateFunc::TotalN => Some(rows.len() as f64),
                            AggregateFunc::ValidN => Some(valid_n as f64),
                            AggregateFunc::MissingN => Some((rows.len() - valid_n) as f64),
                            _ => {
                                return Err(TransformError::InvalidConfig(format!(
                                    "aggregation {:?} requires numeric variable '{}'",
                                    spec.func, spec.source_variable
                                )));
                            }
                        };
                        for &r in rows {
                            col_out[r] = val;
                        }
                    }
                } else {
                    let f_vals = dataset.extract_valid_f64(&spec.source_variable, false, false)?;
                    for rows in groups.values() {
                        let val = eval_agg_numeric(&f_vals, rows, spec.func);
                        for &r in rows {
                            col_out[r] = val;
                        }
                    }
                }

                let target_name = if dataset.get_variable(&spec.target_variable).is_some() {
                    spec.target_variable.clone()
                } else {
                    unique_var_name(dataset, &spec.target_variable)
                };
                upsert_numeric_column(
                    dataset,
                    &target_name,
                    col_out,
                    spec.target_label
                        .clone()
                        .or_else(|| Some(format!("{:?}({})", spec.func, spec.source_variable))),
                    Some(MeasureLevel::Scale),
                    None,
                )?;
                created.push(target_name);
            }
            dataset.validate_integrity()?;
            Ok(AggregateOutput {
                report: TransformReport {
                    operation: "Aggregate".into(),
                    summary: format!(
                        "Added {} aggregated variable(s) across {} group(s)",
                        created.len(),
                        groups.len()
                    ),
                    created_variables: created,
                    modified_variables: Vec::new(),
                    cases_affected: n,
                    warnings: Vec::new(),
                    details: None,
                },
                new_dataset: None,
            })
        }
        AggregateOutputMode::CreateNewDataset { name } => {
            let group_list: Vec<&Vec<usize>> = groups.values().collect();
            let out_rows = group_list.len();
            let mut columns = Vec::new();
            let mut variables = IndexMap::new();

            for bv in &cfg.break_variables {
                let meta = dataset
                    .get_variable(bv)
                    .cloned()
                    .ok_or_else(|| stat_core::error::StatError::VariableNotFound(bv.clone()))?;
                if meta.var_type.is_string() {
                    let src = dataset.extract_valid_str(bv, true, false)?;
                    let vals: Vec<Option<String>> = group_list
                        .iter()
                        .map(|rows| rows.first().and_then(|&r| src[r].clone()))
                        .collect();
                    columns.push(Column::from(Series::new(
                        PlSmallStr::from(bv.as_str()),
                        vals,
                    )));
                } else {
                    let src = dataset.extract_valid_f64(bv, true, false)?;
                    let vals: Vec<Option<f64>> = group_list
                        .iter()
                        .map(|rows| rows.first().and_then(|&r| src[r]))
                        .collect();
                    columns.push(Column::from(Series::new(
                        PlSmallStr::from(bv.as_str()),
                        vals,
                    )));
                }
                variables.insert(bv.clone(), meta);
            }

            let mut created = Vec::new();
            for spec in &cfg.aggregations {
                let meta = dataset
                    .get_variable(&spec.source_variable)
                    .cloned()
                    .ok_or_else(|| {
                        stat_core::error::StatError::VariableNotFound(spec.source_variable.clone())
                    })?;
                let vals: Vec<Option<f64>> = if meta.var_type.is_string() {
                    let s_vals = dataset.extract_valid_str(&spec.source_variable, false, false)?;
                    let mut out = Vec::with_capacity(out_rows);
                    for rows in &group_list {
                        let valid_n = rows.iter().filter(|&&r| s_vals[r].is_some()).count();
                        let val = match spec.func {
                            AggregateFunc::TotalN => Some(rows.len() as f64),
                            AggregateFunc::ValidN => Some(valid_n as f64),
                            AggregateFunc::MissingN => Some((rows.len() - valid_n) as f64),
                            _ => {
                                return Err(TransformError::InvalidConfig(format!(
                                    "aggregation {:?} requires numeric variable '{}'",
                                    spec.func, spec.source_variable
                                )));
                            }
                        };
                        out.push(val);
                    }
                    out
                } else {
                    let f_vals = dataset.extract_valid_f64(&spec.source_variable, false, false)?;
                    group_list
                        .iter()
                        .map(|rows| eval_agg_numeric(&f_vals, rows, spec.func))
                        .collect()
                };

                let mut out_meta = VariableMetadata::new_numeric(&spec.target_variable)?;
                out_meta.label = spec
                    .target_label
                    .clone()
                    .or_else(|| Some(format!("{:?}({})", spec.func, spec.source_variable)));
                columns.push(Column::from(Series::new(
                    PlSmallStr::from(spec.target_variable.as_str()),
                    vals,
                )));
                variables.insert(spec.target_variable.clone(), out_meta);
                created.push(spec.target_variable.clone());
            }

            let df = DataFrame::new(out_rows, columns)?;
            let new_ds = Dataset::from_parts(DatasetParts {
                name: name.clone(),
                file_path: None,
                df,
                variables,
                multiple_response_sets: IndexMap::new(),
                weight_variable: None,
                filter_variable: None,
                split_file: SplitFileConfig::Off,
                custom_attributes: IndexMap::new(),
            })?;

            Ok(AggregateOutput {
                report: TransformReport {
                    operation: "Aggregate".into(),
                    summary: format!(
                        "Created aggregated dataset '{name}' with {out_rows} group row(s)"
                    ),
                    created_variables: created,
                    modified_variables: Vec::new(),
                    cases_affected: out_rows,
                    warnings: Vec::new(),
                    details: None,
                },
                new_dataset: Some(new_ds),
            })
        }
    }
}
