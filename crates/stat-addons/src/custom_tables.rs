//! Custom Tables (`addons.custom_tables`):
//! - Stacking (`+`) and Nesting (`>`) into hierarchical SPSS PivotTable
//! - Summary stats: Count, Row%, Col%, Total%, Mean, SD, Median, Min, Max, ValidN, Totals/Subtotals
//! - Column Proportions & Column Means Z-Test (Bonferroni adjusted, column markers A/B/C...)

use indexmap::IndexMap;
use stat_base::common::{
    cell_num, cell_pct, check_cancelled, extract_category_column, extract_weights,
    include_user_missing, normal_cdf, partition_dataset, title_with_split, CategorySortKey,
};
use stat_core::prelude::{
    CellValue, Dataset, ExecutionContext, OutputItem, PivotTable, ProcedureCategory,
    ProcedureMetadata, ProcedureOutput, ProcedureParams, StatError, StatResult,
    StatisticalProcedure,
};

use crate::common::{slice_mean, slice_quantile, slice_var};

/// Custom Tables (`addons.custom_tables`).
pub struct CustomTablesProcedure;

impl StatisticalProcedure for CustomTablesProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.custom_tables".into(),
            name: "Custom Tables".into(),
            category: ProcedureCategory::DescriptiveStatistics,
            description: "Hierarchical Custom Tables with stacking (+), nesting (>), Totals, and Column Proportions/Means Bonferroni Z-tests (A/B/C).".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let row_spec = resolve_spec_str(params, "row_spec", "row_vars");
        if row_spec.is_empty() {
            return Err(StatError::InvalidParameter {
                name: "row_spec".into(),
                reason: "Custom Tables requires at least one row variable or expression".into(),
            });
        }
        for tok in extract_var_names(&row_spec) {
            dataset.require_variable(&tok)?;
        }
        let col_spec = resolve_spec_str(params, "col_spec", "col_vars");
        for tok in extract_var_names(&col_spec) {
            dataset.require_variable(&tok)?;
        }
        if let Some(sv) = params.get_string("scale_var").filter(|s| !s.is_empty()) {
            dataset.require_numeric(sv)?;
        }
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let row_spec = resolve_spec_str(params, "row_spec", "row_vars");
        let col_spec = resolve_spec_str(params, "col_spec", "col_vars");
        let scale_var = params
            .get_string("scale_var")
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let stat_mode = params
            .get_string("summary_stat")
            .unwrap_or(if scale_var.is_some() {
                "mean"
            } else {
                "count_col_pct"
            })
            .to_ascii_lowercase();
        let show_totals = params.get_bool("show_totals").unwrap_or(true);
        let col_tests = params.get_bool("compare_columns").unwrap_or(true);
        let alpha = params.get_f64("alpha").unwrap_or(0.05).clamp(1e-4, 0.25);

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;

        // Parse stacking (+) and nesting (>) blocks
        let row_blocks = parse_stack_nest(&row_spec);
        let col_blocks = parse_stack_nest(&col_spec);

        let mut cat_cache: IndexMap<String, Vec<Option<(CategorySortKey, String)>>> =
            IndexMap::new();
        for v in extract_var_names(&row_spec)
            .into_iter()
            .chain(extract_var_names(&col_spec))
        {
            if !cat_cache.contains_key(&v) {
                cat_cache.insert(v.clone(), extract_category_column(dataset, &v, inc_um)?);
            }
        }
        let scale_col = match &scale_var {
            Some(sv) => Some(dataset.extract_valid_f64(sv, inc_um, false)?),
            None => None,
        };

        let mut output = ProcedureOutput::new("addons.custom_tables", "Custom Tables");

        for split in &partitions {
            check_cancelled(ctx)?;
            // Build row slices: each entry is (label, matching row indices)
            let row_slices =
                build_hierarchical_slices(&row_blocks, &cat_cache, &split.row_indices, show_totals);
            let col_slices = if col_blocks.is_empty() {
                vec![("Total".to_string(), split.row_indices.clone(), false)]
            } else {
                build_hierarchical_slices(&col_blocks, &cat_cache, &split.row_indices, show_totals)
            };

            let n_rows = row_slices.len();
            let n_cols = col_slices.len();
            if n_rows == 0 || n_cols == 0 {
                continue;
            }

            // Assign column letters A, B, C, ... to non-total columns
            let mut col_letters: Vec<Option<String>> = vec![None; n_cols];
            let mut letter_idx = 0usize;
            for (c, (_, _, is_tot)) in col_slices.iter().enumerate() {
                if !is_tot {
                    let ch = (b'A' + (letter_idx % 26) as u8) as char;
                    col_letters[c] = Some(ch.to_string());
                    letter_idx += 1;
                }
            }

            let col_headers: Vec<String> = col_slices
                .iter()
                .enumerate()
                .map(|(c, (lbl, _, _))| match &col_letters[c] {
                    Some(l) if col_tests && letter_idx >= 2 => format!("{lbl} ({l})"),
                    _ => lbl.clone(),
                })
                .collect();

            // Precompute cell row intersections, weighted counts, and scale values
            let mut cell_w = vec![vec![0.0_f64; n_cols]; n_rows];
            let mut cell_vals: Vec<Vec<Vec<f64>>> = vec![vec![Vec::new(); n_cols]; n_rows];
            let mut col_totals_w = vec![0.0_f64; n_cols];

            for (c, (_, c_rows, _)) in col_slices.iter().enumerate() {
                col_totals_w[c] = c_rows
                    .iter()
                    .map(|&r| weights_full.get(r).copied().unwrap_or(0.0).max(0.0))
                    .sum();
            }
            let grand_w: f64 = split
                .row_indices
                .iter()
                .map(|&r| weights_full.get(r).copied().unwrap_or(0.0).max(0.0))
                .sum::<f64>()
                .max(1e-12);

            for (r_idx, (_, r_rows, _)) in row_slices.iter().enumerate() {
                for (c_idx, (_, c_rows, _)) in col_slices.iter().enumerate() {
                    // Intersect sorted row indices
                    let inter = intersect_sorted(r_rows, c_rows);
                    let mut w_sum = 0.0_f64;
                    let mut s_vals = Vec::new();
                    for &row_id in &inter {
                        let w = weights_full.get(row_id).copied().unwrap_or(0.0);
                        if w <= 0.0 {
                            continue;
                        }
                        w_sum += w;
                        if let Some(sc) = &scale_col {
                            if let Some(Some(v)) = sc.get(row_id) {
                                if v.is_finite() {
                                    s_vals.push(*v);
                                }
                            }
                        }
                    }
                    cell_w[r_idx][c_idx] = w_sum;
                    cell_vals[r_idx][c_idx] = s_vals;
                }
            }

            // Build main Custom Table cells
            let row_labels: Vec<String> = row_slices.iter().map(|(l, _, _)| l.clone()).collect();
            let mut table_rows = Vec::with_capacity(n_rows);
            let mut sig_rows = Vec::with_capacity(n_rows);

            let active_cols: Vec<usize> =
                (0..n_cols).filter(|&c| col_letters[c].is_some()).collect();
            let n_pairs = active_cols
                .len()
                .saturating_mul(active_cols.len().saturating_sub(1))
                / 2;

            for r_idx in 0..n_rows {
                let row_tot: f64 = active_cols
                    .iter()
                    .map(|&c| cell_w[r_idx][c])
                    .sum::<f64>()
                    .max(1e-12);
                let mut t_row = Vec::with_capacity(n_cols);
                let mut s_row = Vec::with_capacity(n_cols);

                for c_idx in 0..n_cols {
                    let w = cell_w[r_idx][c_idx];
                    let vals = &cell_vals[r_idx][c_idx];
                    let cell = if scale_col.is_some() {
                        match stat_mode.as_str() {
                            "sd" => cell_num(slice_var(vals).sqrt(), 3),
                            "median" => cell_num(slice_quantile(vals, 0.5), 3),
                            "min" => {
                                cell_num(vals.iter().copied().fold(f64::INFINITY, f64::min), 3)
                            }
                            "max" => {
                                cell_num(vals.iter().copied().fold(f64::NEG_INFINITY, f64::max), 3)
                            }
                            "valid_n" => cell_num(vals.len() as f64, 0),
                            _ => cell_num(slice_mean(vals), 3),
                        }
                    } else {
                        match stat_mode.as_str() {
                            "count" => cell_num(w, 0),
                            "row_pct" => cell_pct(100.0 * w / row_tot, 1),
                            "col_pct" => cell_pct(100.0 * w / col_totals_w[c_idx].max(1e-12), 1),
                            "total_pct" => cell_pct(100.0 * w / grand_w, 1),
                            _ => {
                                let cp = 100.0 * w / col_totals_w[c_idx].max(1e-12);
                                CellValue::Text(format!("{w:.0} ({cp:.1}%)"))
                            }
                        }
                    };
                    t_row.push(cell);

                    // Column comparison Z-test markers (Bonferroni)
                    let mut markers = Vec::new();
                    if col_tests
                        && col_letters[c_idx].is_some()
                        && !row_slices[r_idx].2
                        && n_pairs > 0
                    {
                        for &other_c in &active_cols {
                            if other_c == c_idx {
                                continue;
                            }
                            let sig_greater = if scale_col.is_some() {
                                col_means_z_greater(
                                    &cell_vals[r_idx][c_idx],
                                    &cell_vals[r_idx][other_c],
                                    alpha / (n_pairs as f64),
                                )
                            } else {
                                col_props_z_greater(
                                    cell_w[r_idx][c_idx],
                                    col_totals_w[c_idx],
                                    cell_w[r_idx][other_c],
                                    col_totals_w[other_c],
                                    alpha / (n_pairs as f64),
                                )
                            };
                            if sig_greater {
                                if let Some(ref ltr) = col_letters[other_c] {
                                    markers.push(ltr.clone());
                                }
                            }
                        }
                    }
                    s_row.push(CellValue::Text(markers.join(" ")));
                }
                table_rows.push(t_row);
                sig_rows.push(s_row);
            }

            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Custom Table", split),
                &row_spec,
                row_labels.clone(),
                if col_spec.is_empty() {
                    "Summary"
                } else {
                    &col_spec
                },
                col_headers.clone(),
                table_rows,
            )?));

            if col_tests && active_cols.len() >= 2 {
                let mut z_tbl = PivotTable::new_simple_2d(
                    title_with_split(
                        if scale_col.is_some() {
                            "Comparisons of Column Means (Bonferroni Z-Test)"
                        } else {
                            "Comparisons of Column Proportions (Bonferroni Z-Test)"
                        },
                        split,
                    ),
                    &row_spec,
                    row_labels,
                    &col_spec,
                    col_headers,
                    sig_rows,
                )?;
                z_tbl.add_footnote(
                    "a",
                    format!(
                        "Results are based on two-sided tests assuming equal variances with significance level {alpha:.2} (Bonferroni adjusted). For each significant pair, the key of the smaller category appears under the category with the larger value."
                    ),
                );
                output.push_item(OutputItem::PivotTable(z_tbl));
            }
        }

        Ok(output)
    }
}

fn resolve_spec_str(params: &ProcedureParams, spec_key: &str, list_key: &str) -> String {
    if let Some(s) = params
        .get_string(spec_key)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return s.to_string();
    }
    params
        .get_string_list(list_key)
        .map(|l| l.join(" + "))
        .unwrap_or_default()
}

fn parse_stack_nest(spec: &str) -> Vec<Vec<String>> {
    spec.split('+')
        .map(|blk| {
            blk.split('>')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .filter(|v| !v.is_empty())
        .collect()
}

fn extract_var_names(spec: &str) -> Vec<String> {
    parse_stack_nest(spec).into_iter().flatten().collect()
}

fn build_hierarchical_slices(
    blocks: &[Vec<String>],
    cat_cache: &IndexMap<String, Vec<Option<(CategorySortKey, String)>>>,
    base_rows: &[usize],
    show_totals: bool,
) -> Vec<(String, Vec<usize>, bool)> {
    let mut out = Vec::new();
    for chain in blocks {
        let mut cur: Vec<(String, Vec<usize>)> = vec![(String::new(), base_rows.to_vec())];
        for var in chain {
            let Some(col) = cat_cache.get(var) else {
                continue;
            };
            let mut next = Vec::new();
            for (prefix, rows) in &cur {
                let mut groups: IndexMap<CategorySortKey, (String, Vec<usize>)> = IndexMap::new();
                for &r in rows {
                    if let Some(Some((k, l))) = col.get(r) {
                        groups
                            .entry(k.clone())
                            .or_insert_with(|| (l.clone(), Vec::new()))
                            .1
                            .push(r);
                    }
                }
                let mut sorted: Vec<(CategorySortKey, (String, Vec<usize>))> =
                    groups.into_iter().collect();
                sorted.sort_by(|a, b| a.0.cmp(&b.0));
                for (_, (lbl, g_rows)) in sorted {
                    let full_lbl = if prefix.is_empty() {
                        format!("{var}: {lbl}")
                    } else {
                        format!("{prefix} > {lbl}")
                    };
                    next.push((full_lbl, g_rows));
                }
            }
            cur = next;
        }
        for (lbl, rows) in cur {
            out.push((lbl, rows, false));
        }
        if show_totals {
            out.push((
                format!("Total ({})", chain.join(" > ")),
                base_rows.to_vec(),
                true,
            ));
        }
    }
    out
}

fn intersect_sorted(a: &[usize], b: &[usize]) -> Vec<usize> {
    let mut out = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            out.push(a[i]);
            i += 1;
            j += 1;
        } else if a[i] < b[j] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

fn col_props_z_greater(x1: f64, n1: f64, x2: f64, n2: f64, alpha_adj: f64) -> bool {
    if n1 < 1.0 || n2 < 1.0 {
        return false;
    }
    let p1 = x1 / n1;
    let p2 = x2 / n2;
    if p1 <= p2 {
        return false;
    }
    let p_pool = ((x1 + x2) / (n1 + n2)).clamp(1e-9, 1.0 - 1e-9);
    let se = (p_pool * (1.0 - p_pool) * (1.0 / n1 + 1.0 / n2)).sqrt();
    if se <= 1e-12 {
        return false;
    }
    let z = (p1 - p2) / se;
    let p_two = 2.0 * (1.0 - normal_cdf(z.abs()));
    p_two < alpha_adj
}

fn col_means_z_greater(v1: &[f64], v2: &[f64], alpha_adj: f64) -> bool {
    if v1.len() < 2 || v2.len() < 2 {
        return false;
    }
    let m1 = slice_mean(v1);
    let m2 = slice_mean(v2);
    if m1 <= m2 {
        return false;
    }
    let se = (slice_var(v1) / (v1.len() as f64) + slice_var(v2) / (v2.len() as f64)).sqrt();
    if se <= 1e-12 {
        return false;
    }
    let z = (m1 - m2) / se;
    let p_two = 2.0 * (1.0 - normal_cdf(z.abs()));
    p_two < alpha_adj
}
