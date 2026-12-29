//! Direct Marketing & Conjoint Analysis procedures:
//! - `addons.rfm` (RFM 1-5 nested/independent scoring, RFM_Score, customer segments)
//! - `addons.direct_marketing` (Prospect Profiles, Control Package Test Chi2, Propensity to Purchase lift)
//! - `addons.orthogonal_design` (ORTHOPLAN fractional factorial orthogonal array + holdouts -> dataset)
//! - `addons.conjoint` (Part-worth utilities, Attribute Importance %, Pearson r & Kendall tau)

use indexmap::IndexMap;
use nalgebra::{DMatrix, DVector};
use polars::prelude::{Column, DataFrame, NamedFrom, PlSmallStr, Series};
use rand::RngExt;
use serde::{Deserialize, Serialize};
use stat_base::common::{
    cell_int, cell_num, cell_p, cell_pct, check_cancelled, chi2_upper_p, extract_category_column,
    include_user_missing, partition_dataset, title_with_split, CategorySortKey,
};
use stat_core::prelude::{
    CellValue, Dataset, DatasetParts, ExecutionContext, MeasureLevel, OutputItem, PivotTable,
    ProcedureCategory, ProcedureMetadata, ProcedureOutput, ProcedureParams, SplitFileConfig,
    StatError, StatResult, StatisticalProcedure, VariableMetadata,
};

use crate::common::{make_rng, save_numeric_column, save_string_column, slice_mean, solve_ridge};

// ===========================================================================
// 1. RFM ANALYSIS (`addons.rfm`)
// ===========================================================================

/// RFM (Recency, Frequency, Monetary) Analysis (`addons.rfm`).
pub struct RfmProcedure;

impl StatisticalProcedure for RfmProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.rfm".into(),
            name: "RFM Analysis".into(),
            category: ProcedureCategory::DirectMarketing,
            description: "Recency-Frequency-Monetary 1-5 scoring (nested or independent), composite RFM_Score, and customer segmentation.".into(),
            version: "1.0.0".into(),
            supports_split_file: false,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        dataset.require_numeric(params.require_string("recency_var")?)?;
        dataset.require_numeric(params.require_string("frequency_var")?)?;
        dataset.require_numeric(params.require_string("monetary_var")?)?;
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let r_var = params.require_string("recency_var")?.to_string();
        let f_var = params.require_string("frequency_var")?.to_string();
        let m_var = params.require_string("monetary_var")?.to_string();
        let nested = params.get_bool("nested").unwrap_or(true);
        let lower_recency_better = params.get_bool("lower_recency_better").unwrap_or(true);
        let save_scores = params.get_bool("save_scores").unwrap_or(true);

        let inc_um = include_user_missing(ctx);
        let r_col = dataset.extract_valid_f64(&r_var, inc_um, false)?;
        let f_col = dataset.extract_valid_f64(&f_var, inc_um, false)?;
        let m_col = dataset.extract_valid_f64(&m_var, inc_um, false)?;
        let mask = dataset.active_row_mask()?;

        let mut rows = Vec::new();
        let mut rv = Vec::new();
        let mut fv = Vec::new();
        let mut mv = Vec::new();
        for (i, &keep) in mask.iter().enumerate() {
            if !keep {
                continue;
            }
            if let (Some(Some(r)), Some(Some(f)), Some(Some(m))) =
                (r_col.get(i), f_col.get(i), m_col.get(i))
            {
                if r.is_finite() && f.is_finite() && m.is_finite() {
                    rows.push(i);
                    rv.push(*r);
                    fv.push(*f);
                    mv.push(*m);
                }
            }
        }
        let n = rows.len();
        if n < 5 {
            return Err(StatError::ComputationError(
                "RFM requires at least 5 valid cases".into(),
            ));
        }

        // Assign 1..5 quintile scores
        let r_key: Vec<f64> = if lower_recency_better {
            rv.iter().map(|&x| -x).collect()
        } else {
            rv.clone()
        };
        let r_score = quintile_scores(&r_key);
        let (f_score, m_score) = if nested {
            let mut fs = vec![1usize; n];
            let mut ms = vec![1usize; n];
            for r_bin in 1..=5 {
                let idx_r: Vec<usize> = (0..n).filter(|&i| r_score[i] == r_bin).collect();
                let sub_f: Vec<f64> = idx_r.iter().map(|&i| fv[i]).collect();
                let sc_f = quintile_scores(&sub_f);
                for (&orig_i, s) in idx_r.iter().zip(sc_f) {
                    fs[orig_i] = s;
                }
                for f_bin in 1..=5 {
                    let idx_rf: Vec<usize> =
                        idx_r.iter().copied().filter(|&i| fs[i] == f_bin).collect();
                    let sub_m: Vec<f64> = idx_rf.iter().map(|&i| mv[i]).collect();
                    let sc_m = quintile_scores(&sub_m);
                    for (&orig_i, s) in idx_rf.iter().zip(sc_m) {
                        ms[orig_i] = s;
                    }
                }
            }
            (fs, ms)
        } else {
            (quintile_scores(&fv), quintile_scores(&mv))
        };

        let comp: Vec<f64> = (0..n)
            .map(|i| (r_score[i] * 100 + f_score[i] * 10 + m_score[i]) as f64)
            .collect();
        let segments: Vec<String> = (0..n)
            .map(|i| rfm_segment_label(r_score[i], f_score[i], m_score[i]).to_string())
            .collect();

        // Segment Summary Table
        let mut seg_counts: IndexMap<String, (usize, f64)> = IndexMap::new();
        for i in 0..n {
            let e = seg_counts.entry(segments[i].clone()).or_insert((0, 0.0));
            e.0 += 1;
            e.1 += mv[i];
        }
        let s_lbls: Vec<String> = seg_counts.keys().cloned().collect();
        let s_rows: Vec<Vec<CellValue>> = seg_counts
            .values()
            .map(|&(cnt, m_sum)| {
                vec![
                    cell_int(cnt as i64),
                    cell_pct(100.0 * (cnt as f64) / (n as f64), 1),
                    cell_num(m_sum / (cnt.max(1) as f64), 2),
                ]
            })
            .collect();

        let mut output = ProcedureOutput::new("addons.rfm", "RFM Analysis");
        output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
            "RFM Segment Distribution",
            "Segment",
            s_lbls,
            "Summary",
            vec![
                "Customers".into(),
                "% of Total".into(),
                "Mean Monetary".into(),
            ],
            s_rows,
        )?));

        if save_scores {
            let rf: Vec<f64> = r_score.iter().map(|&s| s as f64).collect();
            let ff: Vec<f64> = f_score.iter().map(|&s| s as f64).collect();
            let mf: Vec<f64> = m_score.iter().map(|&s| s as f64).collect();
            let n1 = save_numeric_column(
                dataset,
                "RFM_R",
                "Recency Score",
                &rows,
                &rf,
                0,
                MeasureLevel::Ordinal,
            )?;
            let n2 = save_numeric_column(
                dataset,
                "RFM_F",
                "Frequency Score",
                &rows,
                &ff,
                0,
                MeasureLevel::Ordinal,
            )?;
            let n3 = save_numeric_column(
                dataset,
                "RFM_M",
                "Monetary Score",
                &rows,
                &mf,
                0,
                MeasureLevel::Ordinal,
            )?;
            let n4 = save_numeric_column(
                dataset,
                "RFM_Score",
                "Composite RFM Score",
                &rows,
                &comp,
                0,
                MeasureLevel::Ordinal,
            )?;
            let n5 =
                save_string_column(dataset, "RFM_Seg", "RFM Customer Segment", &rows, &segments)?;
            output.push_item(OutputItem::Notes(vec![(
                "Saved Variables".into(),
                format!("{n1}, {n2}, {n3}, {n4}, {n5}"),
            )]));
        }

        Ok(output)
    }
}

fn quintile_scores(vals: &[f64]) -> Vec<usize> {
    let n = vals.len();
    if n == 0 {
        return Vec::new();
    }
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| vals[a].total_cmp(&vals[b]));
    let mut scores = vec![1usize; n];
    for (rank, &idx) in order.iter().enumerate() {
        let bin = ((rank * 5) / n).min(4) + 1;
        scores[idx] = bin;
    }
    scores
}

fn rfm_segment_label(r: usize, f: usize, m: usize) -> &'static str {
    let fm = (f + m) / 2;
    if r >= 4 && fm >= 4 {
        "Champions"
    } else if r >= 3 && fm >= 4 {
        "Loyal Customers"
    } else if r >= 4 && fm >= 2 {
        "Potential Loyalist"
    } else if r <= 2 && fm >= 4 {
        "At Risk"
    } else if r <= 2 && fm <= 2 {
        "Lost / Hibernating"
    } else {
        "Need Attention"
    }
}

// ===========================================================================
// 2. DIRECT MARKETING (`addons.direct_marketing`)
// ===========================================================================

/// Direct Marketing (`addons.direct_marketing`): Prospect Profiles, Control Package Test, Propensity Lift.
pub struct DirectMarketingProcedure;

impl StatisticalProcedure for DirectMarketingProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.direct_marketing".into(),
            name: "Direct Marketing".into(),
            category: ProcedureCategory::DirectMarketing,
            description: "Prospect Profiles, Control Package Test (Chi-Square), and Propensity-to-Purchase decile lift.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        dataset.require_variable(params.require_string("response_var")?)?;
        let mode = params
            .get_string("mode")
            .unwrap_or("prospect_profiles")
            .to_ascii_lowercase();
        if mode == "propensity" {
            dataset.require_numeric(params.require_string("score_var")?)?;
        } else {
            dataset.require_variable(params.require_string("group_var")?)?;
        }
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let mode = params
            .get_string("mode")
            .unwrap_or("prospect_profiles")
            .to_ascii_lowercase();
        let resp_var = params.require_string("response_var")?.to_string();
        let pos_val = params.get_string("positive_value").unwrap_or("1");
        let pos_num = pos_val.trim().parse::<f64>().ok();
        let inc_um = include_user_missing(ctx);
        let partitions = partition_dataset(dataset)?;
        let resp_col = extract_category_column(dataset, &resp_var, inc_um)?;

        let is_pos = |pair: &(CategorySortKey, String)| -> bool {
            match &pair.0 {
                CategorySortKey::Num(of) => pos_num.is_some_and(|pn| (of.0 - pn).abs() <= 1e-9),
                CategorySortKey::Str(s) => {
                    s.eq_ignore_ascii_case(pos_val) || pair.1.eq_ignore_ascii_case(pos_val)
                }
            }
        };

        let mut output =
            ProcedureOutput::new("addons.direct_marketing", "Direct Marketing Analysis");

        for split in &partitions {
            check_cancelled(ctx)?;
            if mode == "propensity" {
                let sv = params.require_string("score_var")?;
                let sc = dataset.extract_valid_f64(sv, inc_um, false)?;
                let mut pairs = Vec::new();
                for &r in &split.row_indices {
                    if let (Some(Some(s)), Some(Some(rp))) = (sc.get(r), resp_col.get(r)) {
                        if s.is_finite() {
                            pairs.push((*s, is_pos(rp)));
                        }
                    }
                }
                if pairs.len() < 10 {
                    continue;
                }
                pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
                let n = pairs.len();
                let tot_pos = pairs.iter().filter(|p| p.1).count().max(1) as f64;
                let base_rate = tot_pos / (n as f64);

                let mut d_lbls = Vec::with_capacity(10);
                let mut d_rows = Vec::with_capacity(10);
                let mut cum_pos = 0.0_f64;
                let mut cum_n = 0.0_f64;
                for dec in 0..10 {
                    let lo = (dec * n) / 10;
                    let hi = ((dec + 1) * n) / 10;
                    let slice = &pairs[lo..hi];
                    let dn = slice.len().max(1) as f64;
                    let dp = slice.iter().filter(|p| p.1).count() as f64;
                    cum_pos += dp;
                    cum_n += dn;
                    let rate = dp / dn;
                    let lift = rate / base_rate;
                    let cum_gain = 100.0 * cum_pos / tot_pos;
                    d_lbls.push(format!("Decile {}", dec + 1));
                    d_rows.push(vec![
                        cell_int(slice.len() as i64),
                        cell_int(dp as i64),
                        cell_pct(100.0 * rate, 1),
                        cell_num(lift, 3),
                        cell_pct(cum_gain, 1),
                        cell_num((cum_pos / cum_n) / base_rate, 3),
                    ]);
                }
                output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                    title_with_split("Propensity to Purchase (Decile Lift)", split),
                    "Decile",
                    d_lbls,
                    "Metrics",
                    vec![
                        "N".into(),
                        "Responses".into(),
                        "Response Rate".into(),
                        "Lift".into(),
                        "Cumulative Gain %".into(),
                        "Cumulative Lift".into(),
                    ],
                    d_rows,
                )?));
            } else {
                let gv = params.require_string("group_var")?;
                let gc = extract_category_column(dataset, gv, inc_um)?;
                let mut grp_stats: IndexMap<String, (usize, usize)> = IndexMap::new();
                for &r in &split.row_indices {
                    if let (Some(Some((_, gl))), Some(Some(rp))) = (gc.get(r), resp_col.get(r)) {
                        let e = grp_stats.entry(gl.clone()).or_insert((0, 0));
                        e.0 += 1;
                        if is_pos(rp) {
                            e.1 += 1;
                        }
                    }
                }
                let tot_n: usize = grp_stats.values().map(|(n, _)| *n).sum();
                let tot_p: usize = grp_stats.values().map(|(_, p)| *p).sum();
                let base_r = (tot_p as f64) / (tot_n.max(1) as f64);

                let mut chi2 = 0.0_f64;
                let mut rows = Vec::new();
                let mut lbls = Vec::new();
                for (gl, &(gn, gp)) in &grp_stats {
                    let rate = (gp as f64) / (gn.max(1) as f64);
                    let exp_p = (gn as f64) * base_r;
                    let exp_n = (gn as f64) * (1.0 - base_r);
                    if exp_p > 1e-12 {
                        chi2 += ((gp as f64) - exp_p).powi(2) / exp_p;
                    }
                    if exp_n > 1e-12 {
                        chi2 += (((gn - gp) as f64) - exp_n).powi(2) / exp_n;
                    }
                    lbls.push(gl.clone());
                    rows.push(vec![
                        cell_int(gn as i64),
                        cell_int(gp as i64),
                        cell_pct(100.0 * rate, 2),
                        cell_num(if base_r > 1e-12 { rate / base_r } else { 1.0 }, 3),
                    ]);
                }
                output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                    title_with_split(
                        if mode == "control_package" {
                            "Control Package Test"
                        } else {
                            "Prospect Profiles"
                        },
                        split,
                    ),
                    gv,
                    lbls,
                    "Response",
                    vec![
                        "N".into(),
                        "Responses".into(),
                        "Response Rate".into(),
                        "Index (Lift)".into(),
                    ],
                    rows,
                )?));
                if grp_stats.len() >= 2 {
                    let df = (grp_stats.len() - 1) as f64;
                    output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                        title_with_split("Chi-Square Test Across Packages/Profiles", split),
                        "Test",
                        vec!["Pearson Chi-Square".into()],
                        "Statistics",
                        vec!["Value".into(), "df".into(), "Sig.".into()],
                        vec![vec![
                            cell_num(chi2, 4),
                            cell_int(df as i64),
                            cell_p(chi2_upper_p(chi2, df)),
                        ]],
                    )?));
                }
            }
        }
        Ok(output)
    }
}

// ===========================================================================
// 3. ORTHOGONAL DESIGN (`addons.orthogonal_design`)
// ===========================================================================

/// Factor specification for Orthogonal Design (`ORTHOPLAN`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrthoFactorSpec {
    /// Factor name (variable name in generated dataset).
    pub name: String,
    /// Number of levels (>= 2) or level labels.
    pub levels: Vec<String>,
}

/// Orthogonal Design (`addons.orthogonal_design` / `ORTHOPLAN`).
pub struct OrthogonalDesignProcedure;

impl StatisticalProcedure for OrthogonalDesignProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.orthogonal_design".into(),
            name: "Orthogonal Design (ORTHOPLAN)".into(),
            category: ProcedureCategory::DirectMarketing,
            description: "Generates a balanced fractional factorial orthogonal design with optional holdout cards into the dataset.".into(),
            version: "1.0.0".into(),
            supports_split_file: false,
            supports_weights: false,
        }
    }

    fn validate(&self, _dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let factors = parse_ortho_factors(params)?;
        if factors.is_empty() {
            return Err(StatError::InvalidParameter {
                name: "factors_json".into(),
                reason: "At least one factor is required".into(),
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
        let factors = parse_ortho_factors(params)?;
        let n_holdouts = params.get_i64("holdout_cases").unwrap_or(0).clamp(0, 20) as usize;
        let min_cases = params.get_i64("min_cases").unwrap_or(0).clamp(0, 256) as usize;

        // Build balanced fractional factorial via prime-power / mixed-radix orthogonal array
        let max_l = factors.iter().map(|f| f.levels.len()).max().unwrap_or(2);
        let q = next_prime(max_l);
        // Number of main-effect df + 1
        let min_df: usize = 1 + factors
            .iter()
            .map(|f| f.levels.len().saturating_sub(1))
            .sum::<usize>();
        let mut n_design = q * q;
        while n_design < min_df || n_design < min_cases {
            n_design *= q;
            if n_design >= 128 {
                break;
            }
        }
        // Full factorial if smaller than orthogonal array
        let full_prod: usize = factors.iter().map(|f| f.levels.len()).product();
        let mut design_codes: Vec<Vec<usize>> = Vec::new();
        if full_prod <= n_design && full_prod <= 64 {
            for r in 0..full_prod {
                let mut rem = r;
                let mut row = Vec::with_capacity(factors.len());
                for f in &factors {
                    let l = f.levels.len();
                    row.push(rem % l);
                    rem /= l;
                }
                design_codes.push(row);
            }
        } else {
            // Bose / Bush linear construction over GF(q): row (a, b) -> col j has (a + j*b) mod q mod L_j
            let base = q * q;
            for r in 0..base {
                let a = r / q;
                let b = r % q;
                let mut row = Vec::with_capacity(factors.len());
                for (j, f) in factors.iter().enumerate() {
                    let val = if j == 0 {
                        a
                    } else if j == 1 {
                        b
                    } else {
                        (a + (j - 1) * b) % q
                    };
                    row.push(val % f.levels.len());
                }
                design_codes.push(row);
            }
        }

        let n_design_cards = design_codes.len();
        let mut rng = make_rng(ctx.random_seed);
        let mut status_vals = vec![0.0_f64; n_design_cards]; // 0 = Design
        for _ in 0..n_holdouts {
            let row: Vec<usize> = factors
                .iter()
                .map(|f| rng.random_range(0..f.levels.len()))
                .collect();
            design_codes.push(row);
            status_vals.push(1.0); // 1 = Holdout
        }
        let total = design_codes.len();

        // Write generated cards into dataset
        let card_ids: Vec<Option<f64>> = (1..=total).map(|i| Some(i as f64)).collect();
        let status_opt: Vec<Option<f64>> = status_vals.iter().map(|&v| Some(v)).collect();
        let mut cols = vec![
            Column::from(Series::new(PlSmallStr::from("CARD_"), card_ids)),
            Column::from(Series::new(PlSmallStr::from("STATUS_"), status_opt)),
        ];
        let mut var_map = IndexMap::new();
        let mut m_card = VariableMetadata::new_numeric("CARD_")?;
        m_card.decimals = 0;
        var_map.insert("CARD_".into(), m_card);
        let mut m_stat = VariableMetadata::new_numeric("STATUS_")?;
        m_stat.decimals = 0;
        var_map.insert("STATUS_".into(), m_stat);

        for (j, f) in factors.iter().enumerate() {
            let vals: Vec<Option<f64>> = design_codes
                .iter()
                .map(|r| Some((r[j] + 1) as f64))
                .collect();
            cols.push(Column::from(Series::new(
                PlSmallStr::from(f.name.as_str()),
                vals,
            )));
            let mut fm = VariableMetadata::new_numeric(&f.name)?;
            fm.decimals = 0;
            fm.measure = MeasureLevel::Nominal;
            var_map.insert(f.name.clone(), fm);
        }

        let df = DataFrame::new(total, cols)?;
        *dataset = Dataset::from_parts(DatasetParts {
            name: "OrthoPlan".into(),
            file_path: None,
            df,
            variables: var_map,
            multiple_response_sets: IndexMap::new(),
            weight_variable: None,
            filter_variable: None,
            split_file: SplitFileConfig::Off,
            custom_attributes: IndexMap::new(),
        })?;

        let mut output =
            ProcedureOutput::new("addons.orthogonal_design", "Orthogonal Design (ORTHOPLAN)");
        let r_lbls: Vec<String> = (1..=total).map(|i| format!("Card {i}")).collect();
        let mut c_hdrs = vec!["Status".into()];
        c_hdrs.extend(factors.iter().map(|f| f.name.clone()));
        let t_rows: Vec<Vec<CellValue>> = (0..total)
            .map(|r| {
                let mut row = vec![CellValue::Text(if status_vals[r] == 0.0 {
                    "Design".into()
                } else {
                    "Holdout".into()
                })];
                for (j, f) in factors.iter().enumerate() {
                    row.push(CellValue::Text(f.levels[design_codes[r][j]].clone()));
                }
                row
            })
            .collect();
        output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
            "Generated Orthogonal Plan",
            "Card",
            r_lbls,
            "Factors",
            c_hdrs,
            t_rows,
        )?));

        Ok(output)
    }
}

fn parse_ortho_factors(params: &ProcedureParams) -> StatResult<Vec<OrthoFactorSpec>> {
    if let Some(raw) = params
        .get_string("factors_json")
        .filter(|s| !s.trim().is_empty())
    {
        return serde_json::from_str::<Vec<OrthoFactorSpec>>(raw).map_err(|e| {
            StatError::InvalidParameter {
                name: "factors_json".into(),
                reason: format!("Invalid factors_json: {e}"),
            }
        });
    }
    Err(StatError::InvalidParameter {
        name: "factors_json".into(),
        reason: "Missing factors_json".into(),
    })
}

fn next_prime(mut n: usize) -> usize {
    if n <= 2 {
        return 2;
    }
    loop {
        let mut is_p = true;
        let mut d = 2;
        while d * d <= n {
            if n.is_multiple_of(d) {
                is_p = false;
                break;
            }
            d += 1;
        }
        if is_p {
            return n;
        }
        n += 1;
    }
}

// ===========================================================================
// 4. CONJOINT ANALYSIS (`addons.conjoint`)
// ===========================================================================

/// Conjoint Analysis (`addons.conjoint`).
pub struct ConjointProcedure;

impl StatisticalProcedure for ConjointProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.conjoint".into(),
            name: "Conjoint Analysis".into(),
            category: ProcedureCategory::DirectMarketing,
            description: "Part-worth utilities (Discrete/Linear/Ideal), Attribute Importance %, and Pearson r / Kendall tau fit.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        dataset.require_numeric(params.require_string("score_var")?)?;
        let facs = params.require_string_list("factor_vars", true)?;
        for f in facs {
            dataset.require_variable(f)?;
        }
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let score_var = params.require_string("score_var")?.to_string();
        let factor_vars = params.require_string_list("factor_vars", true)?.to_vec();
        let inc_um = include_user_missing(ctx);
        let partitions = partition_dataset(dataset)?;

        let y_col = dataset.extract_valid_f64(&score_var, inc_um, false)?;
        let mut f_cols = Vec::with_capacity(factor_vars.len());
        for f in &factor_vars {
            f_cols.push(extract_category_column(dataset, f, inc_um)?);
        }

        let mut output = ProcedureOutput::new("addons.conjoint", "Conjoint Analysis");

        for split in &partitions {
            check_cancelled(ctx)?;
            let mut y = Vec::new();
            let mut f_keys: Vec<Vec<(CategorySortKey, String)>> =
                vec![Vec::new(); factor_vars.len()];
            for &r in &split.row_indices {
                let Some(Some(yv)) = y_col.get(r) else {
                    continue;
                };
                if !yv.is_finite() {
                    continue;
                }
                let mut ok = true;
                let mut row_f = Vec::with_capacity(factor_vars.len());
                for c in &f_cols {
                    match c.get(r).and_then(|x| x.as_ref()) {
                        Some(p) => row_f.push(p.clone()),
                        None => {
                            ok = false;
                            break;
                        }
                    }
                }
                if ok {
                    y.push(*yv);
                    for (j, p) in row_f.into_iter().enumerate() {
                        f_keys[j].push(p);
                    }
                }
            }
            let n = y.len();
            if n < 3 {
                continue;
            }

            // Build effects-coded (sum-to-zero) design matrix for exact part-worth utilities
            let mut level_lists: Vec<Vec<(CategorySortKey, String)>> = Vec::new();
            let mut cols: Vec<Vec<f64>> = vec![vec![1.0; n]];
            let mut col_ranges: Vec<(usize, usize)> = Vec::new();

            for f_col_k in &f_keys {
                let mut distinct: IndexMap<CategorySortKey, String> = IndexMap::new();
                for (k, l) in f_col_k {
                    distinct.entry(k.clone()).or_insert_with(|| l.clone());
                }
                let mut sorted: Vec<(CategorySortKey, String)> = distinct.into_iter().collect();
                sorted.sort_by(|a, b| a.0.cmp(&b.0));
                let l = sorted.len();
                let start = cols.len();
                for lev in 0..l.saturating_sub(1) {
                    let mut col = vec![0.0_f64; n];
                    for (i, (k, _)) in f_col_k.iter().enumerate() {
                        let pos = sorted.iter().position(|(sk, _)| sk == k).unwrap_or(0);
                        if pos == lev {
                            col[i] = 1.0;
                        } else if pos == l - 1 {
                            col[i] = -1.0;
                        }
                    }
                    cols.push(col);
                }
                col_ranges.push((start, cols.len()));
                level_lists.push(sorted);
            }

            let p = cols.len();
            let x_mat = DMatrix::from_fn(n, p, |i, j| cols[j][i]);
            let y_vec = DVector::from_column_slice(&y);
            let beta = solve_ridge(&x_mat, &y_vec, 1e-8).unwrap_or_else(|| DVector::zeros(p));
            let fitted = &x_mat * &beta;
            let fitted_v: Vec<f64> = fitted.iter().copied().collect();

            // Compute Part-Worth Utilities (with last level = -sum of others) & Attribute Importance %
            let mut u_lbls = Vec::new();
            let mut u_rows = Vec::new();
            let mut ranges = Vec::with_capacity(factor_vars.len());

            for (fi, fname) in factor_vars.iter().enumerate() {
                let (s, e) = col_ranges[fi];
                let mut utils = Vec::new();
                let mut sum_u = 0.0;
                for c in s..e {
                    utils.push(beta[c]);
                    sum_u += beta[c];
                }
                utils.push(-sum_u);
                let u_min = utils.iter().copied().fold(f64::INFINITY, f64::min);
                let u_max = utils.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                ranges.push((u_max - u_min).max(0.0));
                for (li, &u) in utils.iter().enumerate() {
                    let lvl_name = level_lists[fi]
                        .get(li)
                        .map(|(_, l)| l.as_str())
                        .unwrap_or("?");
                    u_lbls.push(format!("{fname}: {lvl_name}"));
                    u_rows.push(vec![cell_num(u, 4)]);
                }
            }
            u_lbls.push("(Constant)".into());
            u_rows.push(vec![cell_num(beta[0], 4)]);

            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Utilities (Part-Worth Estimates)", split),
                "Factor : Level",
                u_lbls,
                "Estimate",
                vec!["Utility Estimate".into()],
                u_rows,
            )?));

            let tot_range: f64 = ranges.iter().sum::<f64>().max(1e-12);
            let imp_rows: Vec<Vec<CellValue>> = ranges
                .iter()
                .map(|&rg| vec![cell_pct(100.0 * rg / tot_range, 2)])
                .collect();
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Importance Values", split),
                "Factor",
                factor_vars.clone(),
                "Importance",
                vec!["Averaged Importance Score".into()],
                imp_rows,
            )?));

            // Correlations (Pearson r, R^2, Kendall tau)
            let ym = slice_mean(&y);
            let fm = slice_mean(&fitted_v);
            let cov: f64 = y
                .iter()
                .zip(&fitted_v)
                .map(|(&a, &b)| (a - ym) * (b - fm))
                .sum();
            let vy: f64 = y.iter().map(|&a| (a - ym).powi(2)).sum();
            let vf: f64 = fitted_v.iter().map(|&b| (b - fm).powi(2)).sum();
            let r = if vy * vf > 1e-15 {
                (cov / (vy * vf).sqrt()).clamp(-1.0, 1.0)
            } else {
                0.0
            };
            let tau = kendall_tau_b(&y, &fitted_v);

            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Correlations", split),
                "Measure",
                vec![
                    "Pearson's R".into(),
                    "R Square".into(),
                    "Kendall's tau".into(),
                ],
                "Value",
                vec!["Estimate".into()],
                vec![
                    vec![cell_num(r, 4)],
                    vec![cell_num(r * r, 4)],
                    vec![cell_num(tau, 4)],
                ],
            )?));
        }

        Ok(output)
    }
}

fn kendall_tau_b(x: &[f64], y: &[f64]) -> f64 {
    let n = x.len();
    let mut conc = 0i64;
    let mut disc = 0i64;
    let mut tx = 0i64;
    let mut ty = 0i64;
    for i in 0..n {
        for j in (i + 1)..n {
            let dx = x[i] - x[j];
            let dy = y[i] - y[j];
            if dx.abs() <= 1e-12 && dy.abs() <= 1e-12 {
                continue;
            } else if dx.abs() <= 1e-12 {
                tx += 1;
            } else if dy.abs() <= 1e-12 {
                ty += 1;
            } else if dx * dy > 0.0 {
                conc += 1;
            } else {
                disc += 1;
            }
        }
    }
    let denom = (((conc + disc + tx) as f64) * ((conc + disc + ty) as f64)).sqrt();
    if denom > 0.0 {
        ((conc - disc) as f64) / denom
    } else {
        0.0
    }
}
