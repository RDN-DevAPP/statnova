//! Complex Samples (Taylor Series Linearization):
//! - `ComplexSamplesPlan` (`.csaplan` JSON-serializable sampling design)
//! - `addons.cs_descriptives` (Means, Totals, Ratios + Design SE, 95% CI, DEFF, DEFT)
//! - `addons.cs_frequencies` (Category Proportions & Population Counts + DEFF)
//! - `addons.cs_crosstabs` (Rao-Scott Adjusted F / Chi-Square)
//! - `addons.cs_glm` (Complex Samples General Linear Model with Taylor Sandwich SE)
//! - `addons.cs_logistic` (Complex Samples Binary Logistic Regression with Taylor Sandwich SE)

use indexmap::IndexMap;
use nalgebra::{DMatrix, DVector};
use serde::{Deserialize, Serialize};
use stat_base::common::{
    cell_int, cell_num, cell_p, cell_pct, check_cancelled, chi2_upper_p, extract_category_column,
    f_upper_p, include_user_missing, partition_dataset, require_numeric_vars, t_two_tailed_p,
    title_with_split, CategorySortKey,
};
use stat_core::prelude::{
    Dataset, ExecutionContext, OutputItem, PivotTable, ProcedureCategory, ProcedureMetadata,
    ProcedureOutput, ProcedureParams, StatResult, StatisticalProcedure,
};

use crate::common::{safe_inv, solve_ridge, z_crit};

/// Complex Samples analysis plan (`.csaplan` JSON specification).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ComplexSamplesPlan {
    /// Stratification variable name (optional).
    pub strata_var: Option<String>,
    /// Cluster / Primary Sampling Unit (PSU) variable name (optional).
    pub cluster_var: Option<String>,
    /// Sampling weight variable name (optional; defaults to 1.0).
    pub weight_var: Option<String>,
    /// Finite Population Correction sampling fraction in `(0, 1]` (optional).
    pub fpc_rate: Option<f64>,
    /// Sampling with replacement (ignores FPC when `true`).
    pub with_replacement: bool,
}

impl ComplexSamplesPlan {
    fn from_params(params: &ProcedureParams) -> Self {
        if let Some(json_str) = params
            .get_string("plan_json")
            .filter(|s| !s.trim().is_empty())
        {
            if let Ok(plan) = serde_json::from_str::<Self>(json_str) {
                return plan;
            }
        }
        Self {
            strata_var: params
                .get_string("strata_var")
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            cluster_var: params
                .get_string("cluster_var")
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            weight_var: params
                .get_string("weight_var")
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            fpc_rate: params.get_f64("fpc_rate").filter(|&r| r > 0.0 && r <= 1.0),
            with_replacement: params.get_bool("with_replacement").unwrap_or(false),
        }
    }
}

struct DesignRecord {
    row: usize,
    stratum: usize,
    psu: usize,
    weight: f64,
}

fn extract_design_records(
    dataset: &Dataset,
    plan: &ComplexSamplesPlan,
    split_rows: &[usize],
    inc_um: bool,
) -> StatResult<Vec<DesignRecord>> {
    let s_col = match &plan.strata_var {
        Some(v) => Some(extract_category_column(dataset, v, inc_um)?),
        None => None,
    };
    let c_col = match &plan.cluster_var {
        Some(v) => Some(extract_category_column(dataset, v, inc_um)?),
        None => None,
    };
    let w_col = match &plan.weight_var {
        Some(v) => Some(dataset.extract_valid_f64(v, inc_um, false)?),
        None => None,
    };

    let mut s_map: IndexMap<CategorySortKey, usize> = IndexMap::new();
    let mut c_map: IndexMap<(usize, CategorySortKey), usize> = IndexMap::new();
    let mut out = Vec::new();

    for &r in split_rows {
        let w = match &w_col {
            Some(col) => match col.get(r).and_then(|v| *v) {
                Some(val) if val.is_finite() && val > 0.0 => val,
                _ => continue,
            },
            None => 1.0,
        };
        let stratum = match &s_col {
            Some(col) => match col.get(r).and_then(|x| x.as_ref()) {
                Some((sk, _)) => {
                    let nx = s_map.len();
                    *s_map.entry(sk.clone()).or_insert(nx)
                }
                None => continue,
            },
            None => 0,
        };
        let psu = match &c_col {
            Some(col) => match col.get(r).and_then(|x| x.as_ref()) {
                Some((ck, _)) => {
                    let nx = c_map.len();
                    *c_map.entry((stratum, ck.clone())).or_insert(nx)
                }
                None => continue,
            },
            None => r, // Each case is its own PSU when unclustered
        };
        out.push(DesignRecord {
            row: r,
            stratum,
            psu,
            weight: w,
        });
    }
    Ok(out)
}

/// Computes Taylor Series Linearized variance for score vector `z_i` (already weighted `w_i * e_i`)
/// across strata and PSUs, safely handling lonely PSUs (centered at grand PSU mean).
fn taylor_variance_scalar(
    records: &[DesignRecord],
    scores: &[f64],
    fpc_rate: Option<f64>,
    with_replacement: bool,
) -> (f64, usize) {
    // Aggregate scores by (stratum, psu)
    let mut strata_psus: IndexMap<usize, IndexMap<usize, f64>> = IndexMap::new();
    for (rec, &z) in records.iter().zip(scores) {
        *strata_psus
            .entry(rec.stratum)
            .or_default()
            .entry(rec.psu)
            .or_insert(0.0) += z;
    }

    // Grand mean across all PSUs (for lonely PSU safeguard)
    let mut all_psu_vals = Vec::new();
    for psu_map in strata_psus.values() {
        for &v in psu_map.values() {
            all_psu_vals.push(v);
        }
    }
    let total_psus = all_psu_vals.len();
    let grand_psu_mean = if total_psus > 0 {
        all_psu_vals.iter().sum::<f64>() / (total_psus as f64)
    } else {
        0.0
    };

    let fpc = if with_replacement {
        1.0
    } else {
        1.0 - fpc_rate.unwrap_or(0.0).clamp(0.0, 0.9999)
    };

    let mut var_total = 0.0_f64;
    for psu_map in strata_psus.values() {
        let m_h = psu_map.len();
        if m_h >= 2 {
            let mh_f = m_h as f64;
            let mean_h = psu_map.values().sum::<f64>() / mh_f;
            let s2_h: f64 =
                psu_map.values().map(|&v| (v - mean_h).powi(2)).sum::<f64>() / (mh_f - 1.0);
            var_total += fpc * mh_f * s2_h;
        } else if m_h == 1 {
            // Lonely PSU: conservative deviation from grand PSU mean
            if let Some(&only_v) = psu_map.values().next() {
                var_total += fpc * (only_v - grand_psu_mean).powi(2);
            }
        }
    }
    let df = total_psus.saturating_sub(strata_psus.len()).max(1);
    (var_total.max(0.0), df)
}

/// Taylor-linearized covariance matrix for vector-valued PSU scores `scores[i]` (length `p`).
fn taylor_covariance_matrix(
    records: &[DesignRecord],
    scores: &[DVector<f64>],
    p: usize,
    fpc_rate: Option<f64>,
    with_replacement: bool,
) -> (DMatrix<f64>, usize) {
    let mut strata_psus: IndexMap<usize, IndexMap<usize, DVector<f64>>> = IndexMap::new();
    for (rec, z) in records.iter().zip(scores) {
        let entry = strata_psus
            .entry(rec.stratum)
            .or_default()
            .entry(rec.psu)
            .or_insert_with(|| DVector::zeros(p));
        *entry += z;
    }

    let mut total_psus = 0usize;
    let mut grand_sum = DVector::<f64>::zeros(p);
    for psu_map in strata_psus.values() {
        for v in psu_map.values() {
            grand_sum += v;
            total_psus += 1;
        }
    }
    let grand_mean = if total_psus > 0 {
        grand_sum / (total_psus as f64)
    } else {
        DVector::zeros(p)
    };
    let fpc = if with_replacement {
        1.0
    } else {
        1.0 - fpc_rate.unwrap_or(0.0).clamp(0.0, 0.9999)
    };

    let mut cov = DMatrix::<f64>::zeros(p, p);
    for psu_map in strata_psus.values() {
        let m_h = psu_map.len();
        if m_h >= 2 {
            let mh_f = m_h as f64;
            let mut mean_h = DVector::<f64>::zeros(p);
            for v in psu_map.values() {
                mean_h += v;
            }
            mean_h /= mh_f;
            let mut s_h = DMatrix::<f64>::zeros(p, p);
            for v in psu_map.values() {
                let d = v - &mean_h;
                s_h += &d * d.transpose();
            }
            cov += s_h * (fpc * mh_f / (mh_f - 1.0));
        } else if m_h == 1 {
            if let Some(only_v) = psu_map.values().next() {
                let d = only_v - &grand_mean;
                cov += (&d * d.transpose()) * fpc;
            }
        }
    }
    let df = total_psus.saturating_sub(strata_psus.len()).max(1);
    (cov, df)
}

// ===========================================================================
// 1. CS DESCRIPTIVES (`addons.cs_descriptives`)
// ===========================================================================

/// Complex Samples Descriptives (`addons.cs_descriptives`).
pub struct CsDescriptivesProcedure;

impl StatisticalProcedure for CsDescriptivesProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.cs_descriptives".into(),
            name: "Complex Samples Descriptives".into(),
            category: ProcedureCategory::ComplexSamples,
            description: "Taylor Series Linearization means and totals with Design SE, 95% CI, DEFF, and DEFT.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let vars = params.require_string_list("variables", true)?;
        require_numeric_vars(dataset, vars)?;
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let vars = params.require_string_list("variables", true)?.to_vec();
        let plan = ComplexSamplesPlan::from_params(params);
        let zc = z_crit(ctx.confidence_level);
        let inc_um = include_user_missing(ctx);
        let partitions = partition_dataset(dataset)?;

        let mut output =
            ProcedureOutput::new("addons.cs_descriptives", "Complex Samples Descriptives");

        for split in &partitions {
            check_cancelled(ctx)?;
            let design = extract_design_records(dataset, &plan, &split.row_indices, inc_um)?;
            let mut rows = Vec::new();
            let mut r_lbls = Vec::new();

            for v in &vars {
                let col = dataset.extract_valid_f64(v, inc_um, false)?;
                let mut sub_rec = Vec::new();
                let mut y = Vec::new();
                for rec in &design {
                    if let Some(Some(val)) = col.get(rec.row) {
                        if val.is_finite() {
                            sub_rec.push(DesignRecord {
                                row: rec.row,
                                stratum: rec.stratum,
                                psu: rec.psu,
                                weight: rec.weight,
                            });
                            y.push(*val);
                        }
                    }
                }
                let n = y.len();
                if n < 2 {
                    continue;
                }
                let w_sum: f64 = sub_rec.iter().map(|r| r.weight).sum();
                let mean = sub_rec
                    .iter()
                    .zip(&y)
                    .map(|(r, &yi)| r.weight * yi)
                    .sum::<f64>()
                    / w_sum;
                // Linearized score for ratio estimator mean: z_i = w_i * (y_i - mean) / W
                let z_scores: Vec<f64> = sub_rec
                    .iter()
                    .zip(&y)
                    .map(|(r, &yi)| r.weight * (yi - mean) / w_sum)
                    .collect();
                let (var_design, _df) = taylor_variance_scalar(
                    &sub_rec,
                    &z_scores,
                    plan.fpc_rate,
                    plan.with_replacement,
                );
                let se_design = var_design.sqrt();

                // SRS variance for DEFF = Var_design / Var_SRS
                let s2_w = sub_rec
                    .iter()
                    .zip(&y)
                    .map(|(r, &yi)| r.weight * (yi - mean).powi(2))
                    .sum::<f64>()
                    / (w_sum - 1.0).max(1.0);
                let var_srs = s2_w / (n as f64);
                let deff = if var_srs > 1e-15 {
                    var_design / var_srs
                } else {
                    1.0
                };
                let deft = deff.max(0.0).sqrt();

                r_lbls.push(v.clone());
                rows.push(vec![
                    cell_num(mean, 4),
                    cell_num(se_design, 4),
                    cell_num(mean - zc * se_design, 4),
                    cell_num(mean + zc * se_design, 4),
                    cell_num(deff, 3),
                    cell_num(deft, 3),
                    cell_int(n as i64),
                    cell_num(w_sum, 1),
                ]);
            }

            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Univariate Statistics (Complex Samples)", split),
                "Variable",
                r_lbls,
                "Statistics",
                vec![
                    "Estimate (Mean)".into(),
                    "Std. Error".into(),
                    "95% CI Lower".into(),
                    "95% CI Upper".into(),
                    "Design Effect (DEFF)".into(),
                    "SqRt DEFF (DEFT)".into(),
                    "Unweighted N".into(),
                    "Population Size".into(),
                ],
                rows,
            )?));
        }
        Ok(output)
    }
}

// ===========================================================================
// 2. CS FREQUENCIES (`addons.cs_frequencies`)
// ===========================================================================

/// Complex Samples Frequencies (`addons.cs_frequencies`).
pub struct CsFrequenciesProcedure;

impl StatisticalProcedure for CsFrequenciesProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.cs_frequencies".into(),
            name: "Complex Samples Frequencies".into(),
            category: ProcedureCategory::ComplexSamples,
            description: "Taylor-linearized population proportions, counts, Design SE, and DEFF for categorical variables.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let vars = params.require_string_list("variables", true)?;
        for v in vars {
            dataset.require_variable(v)?;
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
        let plan = ComplexSamplesPlan::from_params(params);
        let zc = z_crit(ctx.confidence_level);
        let inc_um = include_user_missing(ctx);
        let partitions = partition_dataset(dataset)?;
        let mut output =
            ProcedureOutput::new("addons.cs_frequencies", "Complex Samples Frequencies");

        for split in &partitions {
            check_cancelled(ctx)?;
            let design = extract_design_records(dataset, &plan, &split.row_indices, inc_um)?;
            for v in &vars {
                let col = extract_category_column(dataset, v, inc_um)?;
                let mut cats: IndexMap<CategorySortKey, String> = IndexMap::new();
                let mut sub_rec = Vec::new();
                let mut keys = Vec::new();
                for rec in &design {
                    if let Some(Some((k, l))) = col.get(rec.row) {
                        cats.entry(k.clone()).or_insert_with(|| l.clone());
                        sub_rec.push(DesignRecord {
                            row: rec.row,
                            stratum: rec.stratum,
                            psu: rec.psu,
                            weight: rec.weight,
                        });
                        keys.push(k.clone());
                    }
                }
                let n = keys.len();
                if n < 2 {
                    continue;
                }
                let w_sum: f64 = sub_rec.iter().map(|r| r.weight).sum();
                let mut sorted: Vec<(CategorySortKey, String)> = cats.into_iter().collect();
                sorted.sort_by(|a, b| a.0.cmp(&b.0));

                let mut r_lbls = Vec::new();
                let mut rows = Vec::new();
                for (ck, clbl) in &sorted {
                    let pop_c: f64 = sub_rec
                        .iter()
                        .zip(&keys)
                        .filter(|&(_, k)| k == ck)
                        .map(|(r, _)| r.weight)
                        .sum();
                    let p_hat = pop_c / w_sum;
                    let z_scores: Vec<f64> = sub_rec
                        .iter()
                        .zip(&keys)
                        .map(|(r, k)| {
                            let ind = if k == ck { 1.0 } else { 0.0 };
                            r.weight * (ind - p_hat) / w_sum
                        })
                        .collect();
                    let (var_d, _) = taylor_variance_scalar(
                        &sub_rec,
                        &z_scores,
                        plan.fpc_rate,
                        plan.with_replacement,
                    );
                    let se_d = var_d.sqrt();
                    let var_srs = (p_hat * (1.0 - p_hat)) / (n as f64);
                    let deff = if var_srs > 1e-15 {
                        var_d / var_srs
                    } else {
                        1.0
                    };
                    r_lbls.push(clbl.clone());
                    rows.push(vec![
                        cell_num(pop_c, 1),
                        cell_pct(100.0 * p_hat, 1),
                        cell_pct(100.0 * se_d, 2),
                        cell_pct(100.0 * (p_hat - zc * se_d).clamp(0.0, 1.0), 1),
                        cell_pct(100.0 * (p_hat + zc * se_d).clamp(0.0, 1.0), 1),
                        cell_num(deff, 3),
                    ]);
                }
                output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                    title_with_split(&format!("Frequencies: {v}"), split),
                    v,
                    r_lbls,
                    "Statistics",
                    vec![
                        "Population Size".into(),
                        "Estimate %".into(),
                        "Std. Error %".into(),
                        "95% CI Lower".into(),
                        "95% CI Upper".into(),
                        "DEFF".into(),
                    ],
                    rows,
                )?));
            }
        }
        Ok(output)
    }
}

// ===========================================================================
// 3. CS CROSSTABS (`addons.cs_crosstabs`) — Rao-Scott Adjusted F / Chi-Square
// ===========================================================================

/// Complex Samples Crosstabs (`addons.cs_crosstabs`).
pub struct CsCrosstabsProcedure;

impl StatisticalProcedure for CsCrosstabsProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.cs_crosstabs".into(),
            name: "Complex Samples Crosstabs".into(),
            category: ProcedureCategory::ComplexSamples,
            description: "Complex Samples 2-way crosstabulation with Rao-Scott adjusted Chi-Square and F test of independence.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        dataset.require_variable(params.require_string("row_var")?)?;
        dataset.require_variable(params.require_string("col_var")?)?;
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let rv = params.require_string("row_var")?.to_string();
        let cv = params.require_string("col_var")?.to_string();
        let plan = ComplexSamplesPlan::from_params(params);
        let inc_um = include_user_missing(ctx);
        let partitions = partition_dataset(dataset)?;
        let rc = extract_category_column(dataset, &rv, inc_um)?;
        let cc = extract_category_column(dataset, &cv, inc_um)?;

        let mut output = ProcedureOutput::new("addons.cs_crosstabs", "Complex Samples Crosstabs");

        for split in &partitions {
            check_cancelled(ctx)?;
            let design = extract_design_records(dataset, &plan, &split.row_indices, inc_um)?;
            let mut r_map: IndexMap<CategorySortKey, usize> = IndexMap::new();
            let mut c_map: IndexMap<CategorySortKey, usize> = IndexMap::new();
            let mut sub_rec = Vec::new();
            let mut pairs = Vec::new();
            for rec in &design {
                if let (Some(Some((rk, _))), Some(Some((ck, _)))) =
                    (rc.get(rec.row), cc.get(rec.row))
                {
                    let ri = {
                        let nx = r_map.len();
                        *r_map.entry(rk.clone()).or_insert(nx)
                    };
                    let ci = {
                        let nx = c_map.len();
                        *c_map.entry(ck.clone()).or_insert(nx)
                    };
                    sub_rec.push(DesignRecord {
                        row: rec.row,
                        stratum: rec.stratum,
                        psu: rec.psu,
                        weight: rec.weight,
                    });
                    pairs.push((ri, ci));
                }
            }
            let nr = r_map.len();
            let nc = c_map.len();
            let n = pairs.len();
            if nr < 2 || nc < 2 || n < 4 {
                continue;
            }
            let w_sum: f64 = sub_rec.iter().map(|r| r.weight).sum();
            let mut p_mat = vec![vec![0.0_f64; nc]; nr];
            let mut p_r = vec![0.0_f64; nr];
            let mut p_c = vec![0.0_f64; nc];
            for (rec, &(ri, ci)) in sub_rec.iter().zip(&pairs) {
                let frac = rec.weight / w_sum;
                p_mat[ri][ci] += frac;
                p_r[ri] += frac;
                p_c[ci] += frac;
            }

            // Pearson X^2 on unweighted-equivalent n
            let mut x2 = 0.0_f64;
            let mut deff_sum = 0.0_f64;
            let mut cell_cnt = 0usize;
            for ri in 0..nr {
                for ci in 0..nc {
                    let exp = p_r[ri] * p_c[ci];
                    if exp > 1e-12 {
                        x2 += (n as f64) * (p_mat[ri][ci] - exp).powi(2) / exp;
                        let pij = p_mat[ri][ci];
                        let z_scores: Vec<f64> = sub_rec
                            .iter()
                            .zip(&pairs)
                            .map(|(rec, &(a, b))| {
                                let ind = if a == ri && b == ci { 1.0 } else { 0.0 };
                                rec.weight * (ind - pij) / w_sum
                            })
                            .collect();
                        let (var_d, _) = taylor_variance_scalar(
                            &sub_rec,
                            &z_scores,
                            plan.fpc_rate,
                            plan.with_replacement,
                        );
                        let var_srs = (pij * (1.0 - pij)).max(1e-12) / (n as f64);
                        deff_sum += var_d / var_srs;
                        cell_cnt += 1;
                    }
                }
            }
            let mean_deff = (deff_sum / (cell_cnt.max(1) as f64)).max(1e-6);
            let df1 = ((nr - 1) * (nc - 1)) as f64;
            let (_, df_design) = taylor_variance_scalar(
                &sub_rec,
                &vec![0.0; n],
                plan.fpc_rate,
                plan.with_replacement,
            );
            let rs_chi2 = x2 / mean_deff;
            let rs_f = rs_chi2 / df1;
            let df2 = df1 * (df_design as f64);
            let p_val = f_upper_p(rs_f, df1, df2);

            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split(&format!("Tests of Independence ({rv} * {cv})"), split),
                "Test",
                vec!["Rao-Scott Adjusted F".into(), "Pearson Chi-Square".into()],
                "Statistics",
                vec!["Value".into(), "df1".into(), "df2".into(), "Sig.".into()],
                vec![
                    vec![
                        cell_num(rs_f, 4),
                        cell_num(df1, 1),
                        cell_num(df2, 1),
                        cell_p(p_val),
                    ],
                    vec![
                        cell_num(x2, 4),
                        cell_num(df1, 1),
                        cell_num(mean_deff, 3),
                        cell_p(chi2_upper_p(rs_chi2, df1)),
                    ],
                ],
            )?));
        }
        Ok(output)
    }
}

// ===========================================================================
// 4. CS GLM (`addons.cs_glm`)
// ===========================================================================

/// Complex Samples General Linear Model (`addons.cs_glm`).
pub struct CsGlmProcedure;

impl StatisticalProcedure for CsGlmProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.cs_glm".into(),
            name: "Complex Samples General Linear Model".into(),
            category: ProcedureCategory::ComplexSamples,
            description: "Weighted linear regression with Taylor Series Linearized sandwich standard errors and DEFF.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        dataset.require_numeric(params.require_string("dependent_var")?)?;
        let covs = params.require_string_list("covariates", true)?;
        require_numeric_vars(dataset, covs)?;
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let dep = params.require_string("dependent_var")?.to_string();
        let covs = params.require_string_list("covariates", true)?.to_vec();
        let p = covs.len();
        let plan = ComplexSamplesPlan::from_params(params);
        let inc_um = include_user_missing(ctx);
        let partitions = partition_dataset(dataset)?;

        let y_col = dataset.extract_valid_f64(&dep, inc_um, false)?;
        let mut x_cols = Vec::with_capacity(p);
        for v in &covs {
            x_cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }

        let mut output =
            ProcedureOutput::new("addons.cs_glm", "Complex Samples General Linear Model");

        for split in &partitions {
            check_cancelled(ctx)?;
            let design = extract_design_records(dataset, &plan, &split.row_indices, inc_um)?;
            let mut sub_rec = Vec::new();
            let mut y_vals = Vec::new();
            let mut x_rows = Vec::new();
            for rec in design {
                let Some(Some(yv)) = y_col.get(rec.row) else {
                    continue;
                };
                if !yv.is_finite() {
                    continue;
                }
                let mut rx = Vec::with_capacity(p + 1);
                rx.push(1.0);
                let mut ok = true;
                for c in &x_cols {
                    match c.get(rec.row).and_then(|v| *v) {
                        Some(v) if v.is_finite() => rx.push(v),
                        _ => {
                            ok = false;
                            break;
                        }
                    }
                }
                if ok {
                    sub_rec.push(rec);
                    y_vals.push(*yv);
                    x_rows.push(rx);
                }
            }
            let n = y_vals.len();
            if n <= p + 2 {
                continue;
            }
            let k = p + 1;
            let x_w = DMatrix::from_fn(n, k, |i, j| sub_rec[i].weight.sqrt() * x_rows[i][j]);
            let y_w = DVector::from_fn(n, |i, _| sub_rec[i].weight.sqrt() * y_vals[i]);
            let beta = solve_ridge(&x_w, &y_w, 1e-10).unwrap_or_else(|| DVector::zeros(k));
            let bread =
                safe_inv(&(x_w.transpose() * &x_w)).unwrap_or_else(|| DMatrix::identity(k, k));

            // Case score vectors u_i = w_i * e_i * x_i
            let mut scores = Vec::with_capacity(n);
            for i in 0..n {
                let fit: f64 = (0..k).map(|j| x_rows[i][j] * beta[j]).sum();
                let e = y_vals[i] - fit;
                scores.push(DVector::from_fn(k, |j, _| {
                    sub_rec[i].weight * e * x_rows[i][j]
                }));
            }
            let (meat, df_d) = taylor_covariance_matrix(
                &sub_rec,
                &scores,
                k,
                plan.fpc_rate,
                plan.with_replacement,
            );
            let cov = &bread * meat * &bread;

            let mut lbls = vec!["(Intercept)".into()];
            lbls.extend(covs.clone());
            let mut rows = Vec::with_capacity(k);
            for j in 0..k {
                let se = cov[(j, j)].max(0.0).sqrt();
                let t = if se > 1e-15 { beta[j] / se } else { f64::NAN };
                let pval = t_two_tailed_p(t, df_d as f64);
                rows.push(vec![
                    cell_num(beta[j], 4),
                    cell_num(se, 4),
                    cell_num(t, 3),
                    cell_p(pval),
                ]);
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Parameter Estimates (CSGLM)", split),
                "Parameter",
                lbls,
                "Statistics",
                vec![
                    "Estimate".into(),
                    "Std. Error".into(),
                    "t".into(),
                    "Sig.".into(),
                ],
                rows,
            )?));
        }
        Ok(output)
    }
}

// ===========================================================================
// 5. CS LOGISTIC (`addons.cs_logistic`)
// ===========================================================================

/// Complex Samples Binary Logistic Regression (`addons.cs_logistic`).
pub struct CsLogisticProcedure;

impl StatisticalProcedure for CsLogisticProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.cs_logistic".into(),
            name: "Complex Samples Logistic Regression".into(),
            category: ProcedureCategory::ComplexSamples,
            description: "Weighted binary logistic regression with Taylor Series Linearized sandwich standard errors and Odds Ratios.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        dataset.require_variable(params.require_string("dependent_var")?)?;
        let covs = params.require_string_list("covariates", true)?;
        require_numeric_vars(dataset, covs)?;
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let dep = params.require_string("dependent_var")?.to_string();
        let covs = params.require_string_list("covariates", true)?.to_vec();
        let p = covs.len();
        let plan = ComplexSamplesPlan::from_params(params);
        let inc_um = include_user_missing(ctx);
        let partitions = partition_dataset(dataset)?;

        let y_col = extract_category_column(dataset, &dep, inc_um)?;
        let mut x_cols = Vec::with_capacity(p);
        for v in &covs {
            x_cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }

        let mut output =
            ProcedureOutput::new("addons.cs_logistic", "Complex Samples Logistic Regression");

        for split in &partitions {
            check_cancelled(ctx)?;
            let design = extract_design_records(dataset, &plan, &split.row_indices, inc_um)?;
            let mut sub_rec = Vec::new();
            let mut raw_keys = Vec::new();
            let mut x_rows = Vec::new();
            let mut distinct: IndexMap<CategorySortKey, String> = IndexMap::new();
            for rec in design {
                let Some(Some((yk, yl))) = y_col.get(rec.row) else {
                    continue;
                };
                let mut rx = Vec::with_capacity(p + 1);
                rx.push(1.0);
                let mut ok = true;
                for c in &x_cols {
                    match c.get(rec.row).and_then(|v| *v) {
                        Some(v) if v.is_finite() => rx.push(v),
                        _ => {
                            ok = false;
                            break;
                        }
                    }
                }
                if ok {
                    distinct.entry(yk.clone()).or_insert_with(|| yl.clone());
                    sub_rec.push(rec);
                    raw_keys.push(yk.clone());
                    x_rows.push(rx);
                }
            }
            let mut sorted_y: Vec<(CategorySortKey, String)> = distinct.into_iter().collect();
            sorted_y.sort_by(|a, b| a.0.cmp(&b.0));
            if sorted_y.len() < 2 || sub_rec.len() <= p + 2 {
                continue;
            }
            let pos_key = &sorted_y[1].0;
            let y_bin: Vec<f64> = raw_keys
                .iter()
                .map(|k| if k == pos_key { 1.0 } else { 0.0 })
                .collect();
            let n = y_bin.len();
            let k = p + 1;

            // Weighted Newton-Raphson (IRLS) with damping
            let mut beta = DVector::<f64>::zeros(k);
            let mut hess = DMatrix::<f64>::identity(k, k);
            for _ in 0..30 {
                let mut grad = DVector::<f64>::zeros(k);
                let mut h = DMatrix::<f64>::zeros(k, k);
                for i in 0..n {
                    let eta: f64 = (0..k).map(|j| x_rows[i][j] * beta[j]).sum();
                    let pr = 1.0 / (1.0 + (-eta.clamp(-30.0, 30.0)).exp());
                    let wi = sub_rec[i].weight;
                    let w_irls = wi * (pr * (1.0 - pr)).max(1e-8);
                    for a in 0..k {
                        grad[a] += wi * (y_bin[i] - pr) * x_rows[i][a];
                        for b in a..k {
                            let add = w_irls * x_rows[i][a] * x_rows[i][b];
                            h[(a, b)] += add;
                            if a != b {
                                h[(b, a)] += add;
                            }
                        }
                    }
                }
                hess = h + DMatrix::identity(k, k) * 1e-6;
                let Some(inv_h) = safe_inv(&hess) else {
                    break;
                };
                let step = inv_h * grad;
                beta += &step * 0.8;
                if step.norm() < 1e-6 {
                    break;
                }
            }

            let bread = safe_inv(&hess).unwrap_or_else(|| DMatrix::identity(k, k));
            let mut scores = Vec::with_capacity(n);
            for i in 0..n {
                let eta: f64 = (0..k).map(|j| x_rows[i][j] * beta[j]).sum();
                let pr = 1.0 / (1.0 + (-eta.clamp(-30.0, 30.0)).exp());
                let res = y_bin[i] - pr;
                scores.push(DVector::from_fn(k, |j, _| {
                    sub_rec[i].weight * res * x_rows[i][j]
                }));
            }
            let (meat, df_d) = taylor_covariance_matrix(
                &sub_rec,
                &scores,
                k,
                plan.fpc_rate,
                plan.with_replacement,
            );
            let cov = &bread * meat * &bread;

            let mut lbls = vec!["(Intercept)".into()];
            lbls.extend(covs.clone());
            let mut rows = Vec::with_capacity(k);
            for j in 0..k {
                let se = cov[(j, j)].max(0.0).sqrt();
                let t = if se > 1e-15 { beta[j] / se } else { f64::NAN };
                let pval = t_two_tailed_p(t, df_d as f64);
                rows.push(vec![
                    cell_num(beta[j], 4),
                    cell_num(se, 4),
                    cell_num(t, 3),
                    cell_p(pval),
                    cell_num(beta[j].clamp(-30.0, 30.0).exp(), 4),
                ]);
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Parameter Estimates (CSLOGISTIC)", split),
                "Parameter",
                lbls,
                "Statistics",
                vec![
                    "B".into(),
                    "Std. Error".into(),
                    "t".into(),
                    "Sig.".into(),
                    "Exp(B)".into(),
                ],
                rows,
            )?));
        }
        Ok(output)
    }
}
