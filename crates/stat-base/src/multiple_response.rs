//! Multiple Response Analysis procedures (`stat-base`):
//!
//! - `base.mr_frequencies` (Multiple Response Frequencies: Responses N, % of Responses, % of Cases > 100%)
//! - `base.mr_crosstabs` (Multiple Response Crosstabs: MRSet x Regular Var or MRSet x MRSet)

use indexmap::IndexMap;
use stat_core::prelude::{
    CellValue, Dataset, ExecutionContext, MultipleResponseSet, MultipleResponseType, OutputItem,
    PivotTable, ProcedureCategory, ProcedureMetadata, ProcedureOutput, ProcedureParams, StatError,
    StatResult, StatisticalProcedure, TableStylePreset, ValueKey,
};

use crate::common::{
    cell_num, cell_pct, check_cancelled, extract_category_column, extract_weights,
    include_user_missing, partition_dataset, title_with_split, var_display_name, CategorySortKey,
};

// ===========================================================================
// Helper: extract per-row active categories for a MultipleResponseSet
// ===========================================================================

/// Per-row list of `(sort_key, display_label)` category hits.
type RowHitList = Vec<Vec<(CategorySortKey, String)>>;

/// For each row in the dataset, returns the list of `(CategorySortKey, display_label)` hits
/// belonging to `mr_set` (a row may have 0, 1, or multiple hits).
fn extract_mr_row_hits(
    dataset: &Dataset,
    mr_set: &MultipleResponseSet,
    inc_um: bool,
) -> StatResult<RowHitList> {
    let n_rows = dataset.row_count();
    let mut hits: Vec<Vec<(CategorySortKey, String)>> = vec![Vec::new(); n_rows];

    match &mr_set.set_type {
        MultipleResponseType::Dichotomy { counted_value } => {
            for (v_idx, var) in mr_set.variables.iter().enumerate() {
                let lbl = var_display_name(dataset, var);
                let key = CategorySortKey::Num(ordered_float::OrderedFloat(v_idx as f64));
                match counted_value {
                    ValueKey::Numeric(target) => {
                        let col = dataset.extract_valid_f64(var, inc_um, false)?;
                        for (r, opt) in col.into_iter().enumerate() {
                            if let Some(v) = opt {
                                if (v - target.0).abs() <= 1e-12 {
                                    hits[r].push((key.clone(), lbl.clone()));
                                }
                            }
                        }
                    }
                    ValueKey::String(target) => {
                        let col = dataset.extract_valid_str(var, inc_um, false)?;
                        let target_t = target.trim_end();
                        for (r, opt) in col.into_iter().enumerate() {
                            if let Some(s) = opt {
                                if s.trim_end() == target_t {
                                    hits[r].push((key.clone(), lbl.clone()));
                                }
                            }
                        }
                    }
                }
            }
        }
        MultipleResponseType::Category { min, max } => {
            for var in &mr_set.variables {
                let col = extract_category_column(dataset, var, inc_um)?;
                for (r, opt) in col.into_iter().enumerate() {
                    if let Some((sk, lbl)) = opt {
                        let in_range = match &sk {
                            CategorySortKey::Num(v) => {
                                min.is_none_or(|lo| v.0 >= lo as f64)
                                    && max.is_none_or(|hi| v.0 <= hi as f64)
                            }
                            CategorySortKey::Str(_) => true,
                        };
                        if in_range {
                            hits[r].push((sk, lbl));
                        }
                    }
                }
            }
        }
    }

    Ok(hits)
}

/// Extracts per-row hits for either a Multiple Response Set (`$name`) or a regular variable.
fn extract_ref_hits(
    dataset: &Dataset,
    name: &str,
    inc_um: bool,
) -> StatResult<(String, RowHitList)> {
    if let Some(mr_set) = dataset.multiple_response_sets().get(name) {
        let label = mr_set
            .label
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| mr_set.name.clone());
        let hits = extract_mr_row_hits(dataset, mr_set, inc_um)?;
        Ok((label, hits))
    } else {
        dataset.require_variable(name)?;
        let col = extract_category_column(dataset, name, inc_um)?;
        let hits: Vec<Vec<(CategorySortKey, String)>> = col
            .into_iter()
            .map(|opt| match opt {
                Some(pair) => vec![pair],
                None => Vec::new(),
            })
            .collect();
        Ok((var_display_name(dataset, name), hits))
    }
}

// ===========================================================================
// 1. base.mr_frequencies
// ===========================================================================

/// SPSS `MULT RESPONSE` Frequencies procedure.
pub struct MrFrequenciesProcedure;

impl StatisticalProcedure for MrFrequenciesProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "base.mr_frequencies".into(),
            name: "Multiple Response Frequencies".into(),
            category: ProcedureCategory::MultipleResponse,
            description: "Frequency tables for multiple dichotomy and multiple category sets (% of Responses and % of Cases).".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let sets = params.require_string_list("sets", true)?;
        for s in sets {
            if !dataset.multiple_response_sets().contains_key(s) {
                return Err(StatError::InvalidMultipleResponseSet {
                    name: s.clone(),
                    reason: "multiple response set is not defined on the active dataset".into(),
                });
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
        let sets = params.require_string_list("sets", true)?.to_vec();
        let inc_um = include_user_missing(ctx);

        let partitions = partition_dataset(dataset)?;
        let weights = extract_weights(dataset)?;

        let mut output =
            ProcedureOutput::new("base.mr_frequencies", "Multiple Response Frequencies");
        output.push_item(OutputItem::Title("Multiple Response".into()));

        for split in &partitions {
            check_cancelled(ctx)?;

            // Case Summary table across all requested sets
            let mut cs_rows = Vec::new();
            let mut cs_mat = Vec::new();

            for set_name in &sets {
                let mr_set = dataset
                    .multiple_response_sets()
                    .get(set_name)
                    .ok_or_else(|| StatError::InvalidMultipleResponseSet {
                        name: set_name.clone(),
                        reason: "set not found".into(),
                    })?
                    .clone();
                let row_hits = extract_mr_row_hits(dataset, &mr_set, inc_um)?;

                let mut valid_cases = 0.0_f64;
                let mut total_cases = 0.0_f64;
                let mut cat_counts: IndexMap<CategorySortKey, (String, f64)> = IndexMap::new();

                // Pre-seed dichotomy variables so 0-count items still appear
                if matches!(mr_set.set_type, MultipleResponseType::Dichotomy { .. }) {
                    for (idx, var) in mr_set.variables.iter().enumerate() {
                        cat_counts.insert(
                            CategorySortKey::Num(ordered_float::OrderedFloat(idx as f64)),
                            (var_display_name(dataset, var), 0.0),
                        );
                    }
                }

                for &r in &split.row_indices {
                    let w = weights.get(r).copied().unwrap_or(0.0);
                    if w <= 0.0 {
                        continue;
                    }
                    total_cases += w;
                    let rh = &row_hits[r];
                    if !rh.is_empty() {
                        valid_cases += w;
                        for (sk, lbl) in rh {
                            cat_counts
                                .entry(sk.clone())
                                .or_insert_with(|| (lbl.clone(), 0.0))
                                .1 += w;
                        }
                    }
                }
                let missing_cases = (total_cases - valid_cases).max(0.0);
                cs_rows.push(set_name.clone());
                cs_mat.push(vec![
                    cell_num(valid_cases, 0),
                    cell_pct(
                        if total_cases > 0.0 {
                            100.0 * valid_cases / total_cases
                        } else {
                            0.0
                        },
                        1,
                    ),
                    cell_num(missing_cases, 0),
                    cell_pct(
                        if total_cases > 0.0 {
                            100.0 * missing_cases / total_cases
                        } else {
                            0.0
                        },
                        1,
                    ),
                    cell_num(total_cases, 0),
                    cell_pct(if total_cases > 0.0 { 100.0 } else { 0.0 }, 1),
                ]);

                let mut entries: Vec<(CategorySortKey, String, f64)> = cat_counts
                    .into_iter()
                    .map(|(k, (l, c))| (k, l, c))
                    .collect();
                entries.sort_by(|a, b| a.0.cmp(&b.0));

                let total_responses: f64 = entries.iter().map(|(_, _, c)| *c).sum();
                let mut f_rows = Vec::with_capacity(entries.len() + 1);
                let mut f_mat = Vec::with_capacity(entries.len() + 1);
                for (_, lbl, cnt) in &entries {
                    let pct_resp = if total_responses > 0.0 {
                        100.0 * cnt / total_responses
                    } else {
                        0.0
                    };
                    let pct_cases = if valid_cases > 0.0 {
                        100.0 * cnt / valid_cases
                    } else {
                        0.0
                    };
                    f_rows.push(lbl.clone());
                    f_mat.push(vec![
                        cell_num(*cnt, 0),
                        cell_pct(pct_resp, 1),
                        cell_pct(pct_cases, 1),
                    ]);
                }
                f_rows.push("Total".into());
                f_mat.push(vec![
                    cell_num(total_responses, 0),
                    cell_pct(if total_responses > 0.0 { 100.0 } else { 0.0 }, 1),
                    cell_pct(
                        if valid_cases > 0.0 {
                            100.0 * total_responses / valid_cases
                        } else {
                            0.0
                        },
                        1,
                    ),
                ]);

                let set_title = mr_set
                    .label
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&mr_set.name);
                let mut f_tbl = PivotTable::new_simple_2d(
                    title_with_split(&format!("{set_title} Frequencies"), split),
                    "Category",
                    f_rows,
                    "Responses",
                    vec![
                        "Responses N".into(),
                        "Percent".into(),
                        "Percent of Cases".into(),
                    ],
                    f_mat,
                )?;
                f_tbl.style = TableStylePreset::ApaStyle;
                output.push_item(OutputItem::PivotTable(f_tbl));
            }

            if !cs_rows.is_empty() {
                let mut cs_tbl = PivotTable::new_simple_2d(
                    title_with_split("Case Summary", split),
                    "Set",
                    cs_rows,
                    "Cases",
                    vec![
                        "Valid N".into(),
                        "Valid %".into(),
                        "Missing N".into(),
                        "Missing %".into(),
                        "Total N".into(),
                        "Total %".into(),
                    ],
                    cs_mat,
                )?;
                cs_tbl.style = TableStylePreset::ApaStyle;
                output.push_item(OutputItem::PivotTable(cs_tbl));
            }
        }

        Ok(output)
    }
}

// ===========================================================================
// 2. base.mr_crosstabs
// ===========================================================================

/// SPSS `MULT RESPONSE` Crosstabs procedure (MRSet × Variable or MRSet × MRSet).
pub struct MrCrosstabsProcedure;

impl StatisticalProcedure for MrCrosstabsProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "base.mr_crosstabs".into(),
            name: "Multiple Response Crosstabs".into(),
            category: ProcedureCategory::MultipleResponse,
            description: "Cross-tabulation of multiple response sets against regular variables or other multiple response sets.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let row_ref = params.require_string("row_ref")?;
        let col_ref = params.require_string("col_ref")?;
        if !dataset.multiple_response_sets().contains_key(row_ref) {
            dataset.require_variable(row_ref)?;
        }
        if !dataset.multiple_response_sets().contains_key(col_ref) {
            dataset.require_variable(col_ref)?;
        }
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let row_ref = params.require_string("row_ref")?.to_string();
        let col_ref = params.require_string("col_ref")?.to_string();
        let show_pct = params.get_bool("show_row_pct").unwrap_or(false);
        let inc_um = include_user_missing(ctx);

        let (row_title, row_hits) = extract_ref_hits(dataset, &row_ref, inc_um)?;
        let (col_title, col_hits) = extract_ref_hits(dataset, &col_ref, inc_um)?;

        let partitions = partition_dataset(dataset)?;
        let weights = extract_weights(dataset)?;

        let mut output = ProcedureOutput::new("base.mr_crosstabs", "Multiple Response Crosstabs");
        output.push_item(OutputItem::Title("Multiple Response Crosstabs".into()));

        for split in &partitions {
            check_cancelled(ctx)?;

            let mut r_map: IndexMap<CategorySortKey, String> = IndexMap::new();
            let mut c_map: IndexMap<CategorySortKey, String> = IndexMap::new();
            let mut valid_cases = 0.0_f64;
            let mut total_cases = 0.0_f64;

            for &r in &split.row_indices {
                let w = weights.get(r).copied().unwrap_or(0.0);
                if w <= 0.0 {
                    continue;
                }
                total_cases += w;
                if !row_hits[r].is_empty() && !col_hits[r].is_empty() {
                    valid_cases += w;
                    for (rk, rl) in &row_hits[r] {
                        r_map.entry(rk.clone()).or_insert_with(|| rl.clone());
                    }
                    for (ck, cl) in &col_hits[r] {
                        c_map.entry(ck.clone()).or_insert_with(|| cl.clone());
                    }
                }
            }

            let mut r_levels: Vec<(CategorySortKey, String)> = r_map.into_iter().collect();
            r_levels.sort_by(|a, b| a.0.cmp(&b.0));
            let mut c_levels: Vec<(CategorySortKey, String)> = c_map.into_iter().collect();
            c_levels.sort_by(|a, b| a.0.cmp(&b.0));

            if r_levels.is_empty() || c_levels.is_empty() {
                output.push_item(OutputItem::Warning(format!(
                    "Multiple Response Crosstab {row_ref} * {col_ref}: no valid cases."
                )));
                continue;
            }

            let rl = r_levels.len();
            let cl = c_levels.len();
            let mut cell_counts = vec![vec![0.0_f64; cl]; rl];
            let mut row_case_totals = vec![0.0_f64; rl];
            let mut col_case_totals = vec![0.0_f64; cl];

            for &r in &split.row_indices {
                let w = weights.get(r).copied().unwrap_or(0.0);
                if w <= 0.0 || row_hits[r].is_empty() || col_hits[r].is_empty() {
                    continue;
                }
                let mut seen_r = vec![false; rl];
                let mut seen_c = vec![false; cl];
                for (rk, _) in &row_hits[r] {
                    if let Some(ri) = r_levels.iter().position(|(k, _)| k == rk) {
                        if !seen_r[ri] {
                            row_case_totals[ri] += w;
                            seen_r[ri] = true;
                        }
                        for (ck, _) in &col_hits[r] {
                            if let Some(ci) = c_levels.iter().position(|(k, _)| k == ck) {
                                cell_counts[ri][ci] += w;
                                if !seen_c[ci] {
                                    col_case_totals[ci] += w;
                                    seen_c[ci] = true;
                                }
                            }
                        }
                    }
                }
            }

            let mut r_labels: Vec<String> = Vec::new();
            let mut mat: Vec<Vec<CellValue>> = Vec::new();
            for ri in 0..rl {
                r_labels.push(r_levels[ri].1.clone());
                let mut row_vals: Vec<CellValue> =
                    (0..cl).map(|ci| cell_num(cell_counts[ri][ci], 0)).collect();
                row_vals.push(cell_num(row_case_totals[ri], 0));
                mat.push(row_vals);

                if show_pct {
                    r_labels.push(format!("  % within {}", r_levels[ri].1));
                    let mut pct_vals: Vec<CellValue> = (0..cl)
                        .map(|ci| {
                            cell_pct(
                                if row_case_totals[ri] > 0.0 {
                                    100.0 * cell_counts[ri][ci] / row_case_totals[ri]
                                } else {
                                    0.0
                                },
                                1,
                            )
                        })
                        .collect();
                    pct_vals.push(cell_pct(100.0, 1));
                    mat.push(pct_vals);
                }
            }

            r_labels.push("Total (Cases)".into());
            let mut tot_row: Vec<CellValue> =
                (0..cl).map(|ci| cell_num(col_case_totals[ci], 0)).collect();
            tot_row.push(cell_num(valid_cases, 0));
            mat.push(tot_row);

            let mut c_labels: Vec<String> = c_levels.iter().map(|(_, l)| l.clone()).collect();
            c_labels.push("Total".into());

            let mut tbl = PivotTable::new_simple_2d(
                title_with_split(&format!("{row_title} * {col_title} Crosstabulation"), split),
                &row_title,
                r_labels,
                &col_title,
                c_labels,
                mat,
            )?;
            tbl.style = TableStylePreset::ApaStyle;
            tbl.add_footnote(
                "a",
                format!(
                    "Percentages and totals are based on respondents (Valid N = {valid_cases:.0}, Total N = {total_cases:.0})."
                ),
            );
            output.push_item(OutputItem::PivotTable(tbl));
        }

        Ok(output)
    }
}
