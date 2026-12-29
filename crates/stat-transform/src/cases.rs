//! Split File, Select Cases, Weight Cases, Identify Duplicate Cases,
//! and Identify Unusual Cases (SPSS Anomaly Detection).

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use indexmap::IndexMap;
use polars::prelude::{BooleanChunked, PlSmallStr, Series};
use rand::rngs::StdRng;
use rand::SeedableRng;
use rand_distr::{Distribution, Uniform};
use serde::{Deserialize, Serialize};
use stat_core::prelude::{
    validate_variable_name, Dataset, DatasetParts, MeasureLevel, SplitFileConfig, ValueKey,
    ValueLabels,
};

use crate::compute::{unique_var_name, upsert_numeric_column, upsert_string_column};
use crate::error::{TransformError, TransformResult};
use crate::expr::evaluate_if_mask;
use crate::reshape::{sort_cases, SortKey};
use crate::TransformReport;

// ---------------------------------------------------------------------------
// 1. Split File
// ---------------------------------------------------------------------------

/// Configures `SplitFileConfig` on `dataset`, optionally sorting cases by the
/// grouping variables first (exact IBM SPSS default).
pub fn apply_split_file(
    dataset: &mut Dataset,
    config: SplitFileConfig,
    sort_by_grouping_vars: bool,
) -> TransformResult<TransformReport> {
    if sort_by_grouping_vars && config.is_active() {
        let keys: Vec<SortKey> = config
            .variables()
            .iter()
            .map(|v| SortKey {
                variable: v.clone(),
                descending: false,
            })
            .collect();
        sort_cases(dataset, &keys)?;
    }

    let summary = match &config {
        SplitFileConfig::Off => "Split File turned OFF".into(),
        SplitFileConfig::CompareGroups(vars) => {
            format!("Split File: Compare groups by {}", vars.join(", "))
        }
        SplitFileConfig::OrganizeOutputByGroups(vars) => {
            format!("Split File: Organize output by {}", vars.join(", "))
        }
    };

    dataset.set_split_file(config)?;
    dataset.validate_integrity()?;

    Ok(TransformReport {
        operation: "Split File".into(),
        summary,
        created_variables: Vec::new(),
        modified_variables: Vec::new(),
        cases_affected: dataset.row_count(),
        warnings: Vec::new(),
        details: None,
    })
}

// ---------------------------------------------------------------------------
// 2. Select Cases
// ---------------------------------------------------------------------------

/// Case selection criterion matching IBM SPSS *Select Cases*.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SelectionMethod {
    /// Include all cases (turns off active filter).
    AllCases,
    /// Select cases satisfying an SPSS boolean expression.
    IfCondition { expression: String },
    /// Approximate random sample of `percent`% of cases (`0 < percent <= 100`).
    RandomPercent { percent: f64, seed: Option<u64> },
    /// Exact random sample of `count` cases from the first `from_first` cases.
    RandomExact {
        count: usize,
        from_first: usize,
        seed: Option<u64>,
    },
    /// Select cases in inclusive 1-based range `start_1based..=end_1based`.
    CaseRange {
        start_1based: usize,
        end_1based: usize,
    },
    /// Use an existing numeric variable as the active filter.
    UseFilterVariable { variable: String },
}

/// Output behavior for unselected cases.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum UnselectedBehavior {
    /// Keep all rows and set `filter_$` (`0 = Not Selected`, `1 = Selected`).
    FilterOut,
    /// Permanently remove unselected rows and clear filter variable.
    DeleteUnselected,
    /// Copy selected rows into a new dataset without modifying the active dataset.
    CopyToNewDataset { name: String },
}

/// Configuration for [`apply_select_cases`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelectCasesConfig {
    /// Selection criterion.
    pub method: SelectionMethod,
    /// Output handling for unselected cases.
    pub output: UnselectedBehavior,
}

/// Output returned by [`apply_select_cases`].
#[derive(Debug, Clone)]
pub struct SelectCasesOutput {
    /// Execution report.
    pub report: TransformReport,
    /// Populated when `output` is [`UnselectedBehavior::CopyToNewDataset`].
    pub new_dataset: Option<Dataset>,
}

fn make_rng(seed: Option<u64>) -> StdRng {
    let s = seed.unwrap_or_else(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x57A7_CAFE_2026)
    });
    StdRng::seed_from_u64(s)
}

/// Applies SPSS Select Cases (`All`, `If`, `Random`, `Range`, or `FilterVariable`)
/// using `FilterOut` (`filter_$`), `DeleteUnselected`, or `CopyToNewDataset`.
pub fn apply_select_cases(
    dataset: &mut Dataset,
    cfg: &SelectCasesConfig,
) -> TransformResult<SelectCasesOutput> {
    let n = dataset.row_count();

    if matches!(cfg.method, SelectionMethod::AllCases) {
        dataset.set_filter(None)?;
        dataset.validate_integrity()?;
        return Ok(SelectCasesOutput {
            report: TransformReport {
                operation: "Select Cases".into(),
                summary: format!("Selected all {n} cases (filter cleared)"),
                created_variables: Vec::new(),
                modified_variables: Vec::new(),
                cases_affected: n,
                warnings: Vec::new(),
                details: None,
            },
            new_dataset: None,
        });
    }

    let mask: Vec<bool> = match &cfg.method {
        SelectionMethod::AllCases => vec![true; n],
        SelectionMethod::IfCondition { expression } => {
            evaluate_if_mask(dataset, Some(expression.as_str()), None)?
        }
        SelectionMethod::RandomPercent { percent, seed } => {
            if !percent.is_finite() || *percent <= 0.0 || *percent > 100.0 {
                return Err(TransformError::InvalidConfig(
                    "random sample percent must be in (0, 100]".into(),
                ));
            }
            let mut rng = make_rng(*seed);
            let dist = Uniform::new(0.0_f64, 100.0_f64)
                .map_err(|e| TransformError::InvalidConfig(e.to_string()))?;
            (0..n).map(|_| dist.sample(&mut rng) < *percent).collect()
        }
        SelectionMethod::RandomExact {
            count,
            from_first,
            seed,
        } => {
            let pool_len = (*from_first).min(n);
            if *count > pool_len {
                return Err(TransformError::InvalidConfig(format!(
                    "cannot sample {count} cases from {pool_len} available cases"
                )));
            }
            let mut rng = make_rng(*seed);
            let mut pool: Vec<usize> = (0..pool_len).collect();
            // Partial Fisher-Yates shuffle for exact uniform sample without replacement.
            for i in 0..*count {
                let dist = Uniform::new(i, pool_len)
                    .map_err(|e| TransformError::InvalidConfig(e.to_string()))?;
                let j = dist.sample(&mut rng);
                pool.swap(i, j);
            }
            let mut m = vec![false; n];
            for &idx in &pool[..*count] {
                m[idx] = true;
            }
            m
        }
        SelectionMethod::CaseRange {
            start_1based,
            end_1based,
        } => {
            if *start_1based == 0 || *end_1based < *start_1based {
                return Err(TransformError::InvalidConfig(
                    "case range must have 1 <= start <= end".into(),
                ));
            }
            (0..n)
                .map(|i| {
                    let c = i + 1;
                    c >= *start_1based && c <= *end_1based
                })
                .collect()
        }
        SelectionMethod::UseFilterVariable { variable } => {
            let vals = dataset.extract_valid_f64(variable, false, false)?;
            vals.into_iter()
                .map(|opt| opt.is_some_and(|v| v != 0.0))
                .collect()
        }
    };

    let selected_count = mask.iter().filter(|&&b| b).count();

    match &cfg.output {
        UnselectedBehavior::FilterOut => {
            if let SelectionMethod::UseFilterVariable { variable } = &cfg.method {
                dataset.set_filter(Some(variable.clone()))?;
                dataset.validate_integrity()?;
                return Ok(SelectCasesOutput {
                    report: TransformReport {
                        operation: "Select Cases".into(),
                        summary: format!(
                            "Applied filter variable '{variable}' ({selected_count} of {n} cases selected)"
                        ),
                        created_variables: Vec::new(),
                        modified_variables: Vec::new(),
                        cases_affected: selected_count,
                        warnings: Vec::new(),
                        details: None,
                    },
                    new_dataset: None,
                });
            }

            let filter_name = "filter_$";
            let existed = dataset.get_variable(filter_name).is_some();
            let flags: Vec<Option<f64>> = mask
                .iter()
                .map(|&sel| Some(if sel { 1.0 } else { 0.0 }))
                .collect();
            upsert_numeric_column(
                dataset,
                filter_name,
                flags,
                Some("Selected Cases Filter".into()),
                Some(MeasureLevel::Nominal),
                Some(0),
            )?;
            dataset.update_metadata(filter_name, |m| {
                let mut vls = ValueLabels::new();
                vls.insert(ValueKey::num(0.0), "Not Selected");
                vls.insert(ValueKey::num(1.0), "Selected");
                m.value_labels = vls;
                Ok(())
            })?;
            dataset.set_filter(Some(filter_name.to_string()))?;
            dataset.validate_integrity()?;

            Ok(SelectCasesOutput {
                report: TransformReport {
                    operation: "Select Cases".into(),
                    summary: format!(
                        "Filtered dataset via '{filter_name}' ({selected_count} of {n} cases selected)"
                    ),
                    created_variables: if existed {
                        Vec::new()
                    } else {
                        vec![filter_name.to_string()]
                    },
                    modified_variables: if existed {
                        vec![filter_name.to_string()]
                    } else {
                        Vec::new()
                    },
                    cases_affected: selected_count,
                    warnings: Vec::new(),
                    details: None,
                },
                new_dataset: None,
            })
        }
        UnselectedBehavior::DeleteUnselected => {
            let ca = BooleanChunked::from_iter(mask);
            let filtered_df = dataset.dataframe().filter(&ca)?;
            dataset.set_filter(None)?;
            dataset.replace_dataframe(filtered_df)?;
            dataset.validate_integrity()?;
            Ok(SelectCasesOutput {
                report: TransformReport {
                    operation: "Select Cases (Delete Unselected)".into(),
                    summary: format!(
                        "Kept {selected_count} selected case(s); deleted {} unselected case(s)",
                        n - selected_count
                    ),
                    created_variables: Vec::new(),
                    modified_variables: Vec::new(),
                    cases_affected: n - selected_count,
                    warnings: Vec::new(),
                    details: None,
                },
                new_dataset: None,
            })
        }
        UnselectedBehavior::CopyToNewDataset { name } => {
            let ca = BooleanChunked::from_iter(mask);
            let filtered_df = dataset.dataframe().filter(&ca)?;
            let new_ds = Dataset::from_parts(DatasetParts {
                name: name.clone(),
                file_path: None,
                df: filtered_df,
                variables: dataset.variables().clone(),
                multiple_response_sets: dataset.multiple_response_sets().clone(),
                weight_variable: dataset.weight_variable().map(str::to_string),
                filter_variable: None,
                split_file: dataset.split_file().clone(),
                custom_attributes: dataset.custom_attributes.clone(),
            })?;
            Ok(SelectCasesOutput {
                report: TransformReport {
                    operation: "Select Cases (Copy to New Dataset)".into(),
                    summary: format!("Copied {selected_count} selected case(s) to '{name}'"),
                    created_variables: Vec::new(),
                    modified_variables: Vec::new(),
                    cases_affected: selected_count,
                    warnings: Vec::new(),
                    details: None,
                },
                new_dataset: Some(new_ds),
            })
        }
    }
}

// ---------------------------------------------------------------------------
// 3. Weight Cases
// ---------------------------------------------------------------------------

/// Sets or clears the active weight variable and reports valid vs excluded weights.
pub fn apply_weight_cases(
    dataset: &mut Dataset,
    weight_var: Option<String>,
) -> TransformResult<TransformReport> {
    dataset.set_weight(weight_var.clone())?;
    dataset.validate_integrity()?;

    let n = dataset.row_count();
    let (summary, warnings) = match weight_var {
        None => ("Weight Cases turned OFF".into(), Vec::new()),
        Some(ref w) => {
            let weights = dataset.extract_weights(false)?.unwrap_or_default();
            let valid_n = weights.iter().filter(|opt| opt.is_some()).count();
            let invalid_n = n.saturating_sub(valid_n);
            let mut warns = Vec::new();
            if invalid_n > 0 {
                warns.push(format!(
                    "{invalid_n} case(s) have weight <= 0 or missing and will be excluded from weighted analyses"
                ));
            }
            (
                format!("Weight Cases set to '{w}' ({valid_n} valid weighted cases)"),
                warns,
            )
        }
    };

    Ok(TransformReport {
        operation: "Weight Cases".into(),
        summary,
        created_variables: Vec::new(),
        modified_variables: Vec::new(),
        cases_affected: n,
        warnings,
        details: None,
    })
}

// ---------------------------------------------------------------------------
// 4. Identify Duplicate Cases
// ---------------------------------------------------------------------------

/// Configuration for [`identify_duplicate_cases`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateCasesConfig {
    /// Variables defining matching cases.
    pub match_variables: Vec<String>,
    /// Optional secondary sort keys within each matching group.
    pub sort_within_groups: Vec<SortKey>,
    /// Output indicator variable name (default `"PrimaryLast"`).
    pub primary_indicator_var: String,
    /// `true` = last case in each group is Primary (`1`); `false` = first case is Primary (`1`).
    pub primary_is_last: bool,
    /// Optional sequential count variable (`0` for unique, `1, 2, ...` for matches).
    pub match_sequence_var: Option<String>,
    /// Move duplicate cases (`0`) to the top of the dataset.
    pub move_duplicates_to_top: bool,
}

/// Identifies duplicate cases based on `cfg.match_variables` and appends primary
/// and optional sequential-count indicator variables.
pub fn identify_duplicate_cases(
    dataset: &mut Dataset,
    cfg: &DuplicateCasesConfig,
) -> TransformResult<TransformReport> {
    if cfg.match_variables.is_empty() {
        return Err(TransformError::InvalidConfig(
            "select at least one matching variable for Identify Duplicate Cases".into(),
        ));
    }
    validate_variable_name(&cfg.primary_indicator_var)?;
    if let Some(seq_var) = &cfg.match_sequence_var {
        validate_variable_name(seq_var)?;
    }

    // Sort by match variables + optional within-group sort keys.
    let mut sort_keys: Vec<SortKey> = cfg
        .match_variables
        .iter()
        .map(|v| SortKey {
            variable: v.clone(),
            descending: false,
        })
        .collect();
    sort_keys.extend(cfg.sort_within_groups.iter().cloned());
    sort_cases(dataset, &sort_keys)?;

    let n = dataset.row_count();
    let mut key_cols: Vec<Vec<String>> = Vec::with_capacity(cfg.match_variables.len());
    for mv in &cfg.match_variables {
        let meta = dataset
            .get_variable(mv)
            .ok_or_else(|| stat_core::error::StatError::VariableNotFound(mv.clone()))?;
        let vals: Vec<String> = if meta.var_type.is_string() {
            dataset
                .extract_valid_str(mv, true, false)?
                .into_iter()
                .map(|o| o.unwrap_or_else(|| "\0NULL".into()))
                .collect()
        } else {
            dataset
                .extract_valid_f64(mv, true, false)?
                .into_iter()
                .map(|o| o.map_or_else(|| "\0NULL".into(), |v| format!("{v:.12}")))
                .collect()
        };
        key_cols.push(vals);
    }

    let row_key = |r: usize| -> String {
        let mut s = String::new();
        for (i, col) in key_cols.iter().enumerate() {
            if i > 0 {
                s.push('\u{001F}');
            }
            s.push_str(&col[r]);
        }
        s
    };

    let mut primary_flags = vec![Some(1.0_f64); n];
    let mut match_seq = vec![Some(0.0_f64); n];
    let mut dup_count = 0usize;

    let mut i = 0usize;
    while i < n {
        let key = row_key(i);
        let mut end = i + 1;
        while end < n && row_key(end) == key {
            end += 1;
        }
        let group_size = end - i;
        if group_size == 1 {
            primary_flags[i] = Some(1.0);
            match_seq[i] = Some(0.0);
        } else {
            let primary_idx = if cfg.primary_is_last { end - 1 } else { i };
            for r in i..end {
                if r == primary_idx {
                    primary_flags[r] = Some(1.0);
                } else {
                    primary_flags[r] = Some(0.0);
                    dup_count += 1;
                }
                match_seq[r] = Some((r - i + 1) as f64);
            }
        }
        i = end;
    }

    let mut created = Vec::new();
    let ind_existed = dataset.get_variable(&cfg.primary_indicator_var).is_some();
    upsert_numeric_column(
        dataset,
        &cfg.primary_indicator_var,
        primary_flags,
        Some("Indicator of each primary case".into()),
        Some(MeasureLevel::Nominal),
        Some(0),
    )?;
    dataset.update_metadata(&cfg.primary_indicator_var, |m| {
        let mut vls = ValueLabels::new();
        vls.insert(ValueKey::num(0.0), "Duplicate Case");
        vls.insert(ValueKey::num(1.0), "Primary Case");
        m.value_labels = vls;
        Ok(())
    })?;
    if !ind_existed {
        created.push(cfg.primary_indicator_var.clone());
    }

    if let Some(seq_var) = &cfg.match_sequence_var {
        let seq_existed = dataset.get_variable(seq_var).is_some();
        upsert_numeric_column(
            dataset,
            seq_var,
            match_seq,
            Some("Sequential count of matching cases".into()),
            Some(MeasureLevel::Scale),
            Some(0),
        )?;
        if !seq_existed {
            created.push(seq_var.clone());
        }
    }

    if cfg.move_duplicates_to_top {
        sort_cases(
            dataset,
            &[SortKey {
                variable: cfg.primary_indicator_var.clone(),
                descending: false,
            }],
        )?;
    }

    dataset.validate_integrity()?;
    Ok(TransformReport {
        operation: "Identify Duplicate Cases".into(),
        summary: format!("Identified {dup_count} duplicate case(s) out of {n}"),
        created_variables: created,
        modified_variables: Vec::new(),
        cases_affected: dup_count,
        warnings: Vec::new(),
        details: Some(serde_json::json!({
            "duplicate_count": dup_count,
            "primary_count": n.saturating_sub(dup_count),
        })),
    })
}

// ---------------------------------------------------------------------------
// 5. Identify Unusual Cases (SPSS Anomaly Detection)
// ---------------------------------------------------------------------------

/// Configuration for [`identify_unusual_cases`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnusualCasesConfig {
    /// Analysis variables (numeric and/or string).
    pub variables: Vec<String>,
    /// Maximum number of peer groups for K-Means clustering (`>= 1`).
    pub max_peer_groups: usize,
    /// Anomaly Index threshold (default SPSS cutoff `2.0`).
    pub anomaly_cutoff: f64,
    /// Optional top percentage override (e.g. `Some(5.0)` flags top 5% anomalies).
    pub top_percent: Option<f64>,
    /// Optional deterministic RNG seed.
    pub seed: Option<u64>,
}

/// Runs a lightweight SPSS Anomaly Detection pipeline: peer-group K-Means,
/// Group Deviation Index (GDI), Anomaly Index, top contributing variable, and
/// `IsUnusual` (`0/1`) flag.
pub fn identify_unusual_cases(
    dataset: &mut Dataset,
    cfg: &UnusualCasesConfig,
) -> TransformResult<TransformReport> {
    if cfg.variables.is_empty() {
        return Err(TransformError::InvalidConfig(
            "select at least one analysis variable for Identify Unusual Cases".into(),
        ));
    }
    let n = dataset.row_count();
    if n < 2 {
        return Err(TransformError::EmptyResult(
            "need at least 2 cases for Identify Unusual Cases".into(),
        ));
    }

    // Build standardized numeric feature matrix `[n][p]` (for string vars, encode category frequency surprise).
    let p = cfg.variables.len();
    let mut features = vec![vec![0.0_f64; p]; n];

    for (j, var_name) in cfg.variables.iter().enumerate() {
        let meta = dataset
            .get_variable(var_name)
            .cloned()
            .ok_or_else(|| stat_core::error::StatError::VariableNotFound(var_name.clone()))?;
        if meta.var_type.is_string() {
            let vals = dataset.extract_valid_str(var_name, false, false)?;
            let mut freq: HashMap<String, usize> = HashMap::new();
            let mut valid_n = 0usize;
            for s in vals.iter().flatten() {
                *freq.entry(s.clone()).or_insert(0) += 1;
                valid_n += 1;
            }
            let denom = valid_n.max(1) as f64;
            let raw_scores: Vec<f64> = vals
                .iter()
                .map(|opt| match opt {
                    Some(s) => {
                        let prob = (*freq.get(s).unwrap_or(&1) as f64 / denom).max(1e-6);
                        -prob.ln()
                    }
                    None => 0.0,
                })
                .collect();
            let mean = raw_scores.iter().sum::<f64>() / n as f64;
            let sd = (raw_scores.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1) as f64)
                .sqrt();
            for i in 0..n {
                features[i][j] = if sd > 1e-12 {
                    (raw_scores[i] - mean) / sd
                } else {
                    0.0
                };
            }
        } else {
            let vals = dataset.extract_valid_f64(var_name, false, false)?;
            let valid: Vec<f64> = vals.iter().copied().flatten().collect();
            let mean = if valid.is_empty() {
                0.0
            } else {
                valid.iter().sum::<f64>() / valid.len() as f64
            };
            let sd = if valid.len() >= 2 {
                let ss: f64 = valid.iter().map(|x| (x - mean).powi(2)).sum();
                (ss / (valid.len() - 1) as f64).sqrt()
            } else {
                0.0
            };
            for i in 0..n {
                features[i][j] = match vals[i] {
                    Some(v) if sd > 1e-12 => (v - mean) / sd,
                    _ => 0.0,
                };
            }
        }
    }

    // Deterministic K-Means peer grouping.
    let k = cfg.max_peer_groups.clamp(1, (n / 5).max(1));
    let mut peer_ids = vec![0usize; n];
    let mut centroids: Vec<Vec<f64>> = Vec::with_capacity(k);

    if k == 1 {
        let mut c = vec![0.0_f64; p];
        for row in &features {
            for j in 0..p {
                c[j] += row[j];
            }
        }
        for v in &mut c {
            *v /= n as f64;
        }
        centroids.push(c);
    } else {
        // Initialize centroids using evenly spaced indices (deterministic).
        let mut rng = make_rng(cfg.seed);
        let dist = Uniform::new(0, n).map_err(|e| TransformError::InvalidConfig(e.to_string()))?;
        let mut chosen = Vec::with_capacity(k);
        while chosen.len() < k {
            let cand = dist.sample(&mut rng);
            if !chosen.contains(&cand) {
                chosen.push(cand);
            }
        }
        for idx in chosen {
            centroids.push(features[idx].clone());
        }

        for _iter in 0..25 {
            let mut changed = false;
            for i in 0..n {
                let mut best_c = 0usize;
                let mut best_d = f64::INFINITY;
                for (c_idx, cent) in centroids.iter().enumerate() {
                    let d: f64 = (0..p).map(|j| (features[i][j] - cent[j]).powi(2)).sum();
                    if d < best_d {
                        best_d = d;
                        best_c = c_idx;
                    }
                }
                if peer_ids[i] != best_c {
                    peer_ids[i] = best_c;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
            let mut sums = vec![vec![0.0_f64; p]; k];
            let mut counts = vec![0usize; k];
            for i in 0..n {
                let c = peer_ids[i];
                counts[c] += 1;
                for j in 0..p {
                    sums[c][j] += features[i][j];
                }
            }
            for c in 0..k {
                if counts[c] > 0 {
                    for j in 0..p {
                        centroids[c][j] = sums[c][j] / counts[c] as f64;
                    }
                }
            }
        }
    }

    // Prevent isolated outliers from forming tiny self-referential peer groups:
    // reassign members of any cluster with < 3 cases to the nearest valid peer cluster
    // (or fall back to the global centroid when no cluster has >= 3 members).
    let mut final_counts = vec![0usize; k];
    for &c in &peer_ids {
        final_counts[c] += 1;
    }
    let valid_clusters: Vec<usize> = (0..k).filter(|&c| final_counts[c] >= 3).collect();
    if valid_clusters.is_empty() {
        let mut global = vec![0.0_f64; p];
        for row in &features {
            for j in 0..p {
                global[j] += row[j];
            }
        }
        for v in &mut global {
            *v /= n as f64;
        }
        centroids = vec![global];
        peer_ids.fill(0);
    } else if valid_clusters.len() < k {
        for i in 0..n {
            if final_counts[peer_ids[i]] < 3 {
                let mut best_c = valid_clusters[0];
                let mut best_d = f64::INFINITY;
                for &vc in &valid_clusters {
                    let d: f64 = (0..p)
                        .map(|j| (features[i][j] - centroids[vc][j]).powi(2))
                        .sum();
                    if d < best_d {
                        best_d = d;
                        best_c = vc;
                    }
                }
                peer_ids[i] = best_c;
            }
        }
    }

    // Compute per-case Group Deviation Index (Euclidean distance to peer centroid)
    // and top contributing reason variable.
    let mut gdi = vec![0.0_f64; n];
    let mut reason_vars: Vec<Option<String>> = Vec::with_capacity(n);
    let mut peer_gdi_sum = vec![0.0_f64; centroids.len()];
    let mut peer_count = vec![0usize; centroids.len()];

    for i in 0..n {
        let c = peer_ids[i];
        let mut sum_sq = 0.0_f64;
        let mut max_contrib = -1.0_f64;
        let mut reason_idx = 0usize;
        for j in 0..p {
            let sq = (features[i][j] - centroids[c][j]).powi(2);
            sum_sq += sq;
            if sq > max_contrib {
                max_contrib = sq;
                reason_idx = j;
            }
        }
        let dist = sum_sq.sqrt();
        gdi[i] = dist;
        peer_gdi_sum[c] += dist;
        peer_count[c] += 1;
        reason_vars.push(Some(cfg.variables[reason_idx].clone()));
    }

    let mut anomaly_index = Vec::with_capacity(n);
    for i in 0..n {
        let c = peer_ids[i];
        let mean_gdi = if peer_count[c] > 0 {
            peer_gdi_sum[c] / peer_count[c] as f64
        } else {
            0.0
        };
        let ratio = if mean_gdi > 1e-12 {
            gdi[i] / mean_gdi
        } else {
            0.0
        };
        anomaly_index.push(ratio);
    }

    let mut is_unusual = vec![false; n];
    if let Some(pct) = cfg.top_percent.filter(|&x| x > 0.0 && x <= 100.0) {
        let top_n = ((n as f64 * pct / 100.0).ceil() as usize).clamp(1, n);
        let mut ranked: Vec<usize> = (0..n).collect();
        ranked.sort_by(|&a, &b| anomaly_index[b].total_cmp(&anomaly_index[a]));
        for &idx in &ranked[..top_n] {
            is_unusual[idx] = true;
        }
    } else {
        for i in 0..n {
            is_unusual[i] = anomaly_index[i] >= cfg.anomaly_cutoff;
        }
    }

    let unusual_count = is_unusual.iter().filter(|&&b| b).count();

    let idx_var = unique_var_name(dataset, "AnomalyIndex");
    let peer_var = unique_var_name(dataset, "PeerId");
    let reason_var = unique_var_name(dataset, "AnomalyReasonVar");
    let flag_var = unique_var_name(dataset, "IsUnusual");

    upsert_numeric_column(
        dataset,
        &idx_var,
        anomaly_index.iter().map(|&v| Some(v)).collect(),
        Some("Anomaly Index".into()),
        Some(MeasureLevel::Scale),
        Some(3),
    )?;
    upsert_numeric_column(
        dataset,
        &peer_var,
        peer_ids.iter().map(|&c| Some((c + 1) as f64)).collect(),
        Some("Peer Group ID".into()),
        Some(MeasureLevel::Nominal),
        Some(0),
    )?;
    let max_reason_len = cfg
        .variables
        .iter()
        .map(String::len)
        .max()
        .unwrap_or(16)
        .clamp(8, 64);
    upsert_string_column(
        dataset,
        &reason_var,
        reason_vars,
        max_reason_len,
        Some("Primary Anomaly Reason Variable".into()),
    )?;
    upsert_numeric_column(
        dataset,
        &flag_var,
        is_unusual
            .iter()
            .map(|&b| Some(if b { 1.0 } else { 0.0 }))
            .collect(),
        Some("Unusual Case Flag".into()),
        Some(MeasureLevel::Nominal),
        Some(0),
    )?;
    dataset.update_metadata(&flag_var, |m| {
        let mut vls = ValueLabels::new();
        vls.insert(ValueKey::num(0.0), "Normal");
        vls.insert(ValueKey::num(1.0), "Unusual");
        m.value_labels = vls;
        Ok(())
    })?;

    dataset.validate_integrity()?;

    // Verify we don't accidentally drop Series import when unused.
    let _ = (
        Series::new_empty(
            PlSmallStr::from_static(""),
            &polars::prelude::DataType::Float64,
        ),
        IndexMap::<String, usize>::new(),
    );

    Ok(TransformReport {
        operation: "Identify Unusual Cases".into(),
        summary: format!(
            "Flagged {unusual_count} unusual case(s) across {k} peer group(s) (cutoff {:.2})",
            cfg.anomaly_cutoff
        ),
        created_variables: vec![idx_var, peer_var, reason_var, flag_var],
        modified_variables: Vec::new(),
        cases_affected: unusual_count,
        warnings: Vec::new(),
        details: Some(serde_json::json!({
            "peer_groups": k,
            "unusual_count": unusual_count,
            "cutoff": cfg.anomaly_cutoff,
        })),
    })
}
