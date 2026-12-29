//! Meta-Analysis procedures:
//! - `addons.meta_continuous` (MeanDiff, Cohen's d, Hedges' g)
//! - `addons.meta_binary` (LogOR, LogRR, Risk Difference with 0.5 zero-cell correction)
//! - `addons.meta_precalculated` (Pre-calculated effect sizes & SE/Variance)
//! - `addons.meta_regression` (Mixed-effects meta-regression: Q_model, Q_resid, I^2_resid, R^2)
//!
//! All support Fixed & Random (DL, REML, PM, HS) + Knapp-Hartung, Subgroups, Egger's test,
//! Trim-and-Fill, ForestPlot, and FunnelPlot.

use indexmap::IndexMap;
use nalgebra::{DMatrix, DVector};
use serde_json::json;
use stat_base::common::{
    cell_int, cell_num, cell_p, cell_pct, check_cancelled, chi2_upper_p, extract_category_column,
    include_user_missing, normal_cdf, partition_dataset, require_numeric_vars, t_two_tailed_p,
    title_with_split,
};
use stat_core::prelude::{
    ChartType, Dataset, ExecutionContext, OutputItem, PivotTable, ProcedureCategory,
    ProcedureMetadata, ProcedureOutput, ProcedureParams, StatError, StatResult,
    StatisticalProcedure,
};
use statrs::distribution::{ContinuousCDF, StudentsT};

use crate::common::{make_chart, safe_inv, solve_ridge, z_crit};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TauMethod {
    Fixed,
    DerSimonianLaird,
    Reml,
    PauleMandel,
    HunterSchmidt,
}

impl TauMethod {
    fn from_param(s: Option<&str>) -> Self {
        match s.map(|v| v.to_ascii_lowercase()).as_deref() {
            Some("fixed") => Self::Fixed,
            Some("reml") => Self::Reml,
            Some("pm") | Some("paule_mandel") => Self::PauleMandel,
            Some("hs") | Some("hunter_schmidt") => Self::HunterSchmidt,
            _ => Self::DerSimonianLaird,
        }
    }
}

struct StudyEffect {
    label: String,
    yi: f64,
    vi: f64,
    subgroup: Option<String>,
}

struct MetaSummary {
    theta: f64,
    se: f64,
    ci_lo: f64,
    ci_hi: f64,
    z_or_t: f64,
    p_val: f64,
    q: f64,
    q_df: usize,
    q_p: f64,
    tau2: f64,
    i2: f64,
    h2: f64,
    weights: Vec<f64>,
}

fn fit_meta_pool(
    studies: &[StudyEffect],
    method: TauMethod,
    knapp_hartung: bool,
    conf_level: f64,
) -> MetaSummary {
    let k = studies.len();
    let w_fe: Vec<f64> = studies.iter().map(|s| 1.0 / s.vi.max(1e-12)).collect();
    let sum_w: f64 = w_fe.iter().sum();
    let theta_fe = studies
        .iter()
        .zip(&w_fe)
        .map(|(s, &w)| w * s.yi)
        .sum::<f64>()
        / sum_w.max(1e-12);
    let q: f64 = studies
        .iter()
        .zip(&w_fe)
        .map(|(s, &w)| w * (s.yi - theta_fe).powi(2))
        .sum();
    let df = k.saturating_sub(1);
    let q_p = if df > 0 {
        chi2_upper_p(q, df as f64)
    } else {
        1.0
    };

    let sum_w2: f64 = w_fe.iter().map(|&w| w * w).sum();
    let c_dl = (sum_w - sum_w2 / sum_w.max(1e-12)).max(1e-12);

    let tau2 = match method {
        TauMethod::Fixed => 0.0,
        TauMethod::DerSimonianLaird => ((q - (df as f64)) / c_dl).max(0.0),
        TauMethod::HunterSchmidt => ((q - (k as f64)) / sum_w.max(1e-12)).max(0.0),
        TauMethod::PauleMandel => {
            // Solve Q(tau2) = k - 1 via bisection
            if q <= df as f64 || df == 0 {
                0.0
            } else {
                let q_at = |t2: f64| -> f64 {
                    let ws: Vec<f64> = studies
                        .iter()
                        .map(|s| 1.0 / (s.vi + t2).max(1e-12))
                        .collect();
                    let sw: f64 = ws.iter().sum();
                    let th = studies.iter().zip(&ws).map(|(s, &w)| w * s.yi).sum::<f64>() / sw;
                    studies
                        .iter()
                        .zip(&ws)
                        .map(|(s, &w)| w * (s.yi - th).powi(2))
                        .sum()
                };
                let mut lo = 0.0_f64;
                let mut hi = ((q - df as f64) / c_dl).max(1.0) * 10.0;
                for _ in 0..50 {
                    let mid = 0.5 * (lo + hi);
                    if q_at(mid) > df as f64 {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                0.5 * (lo + hi)
            }
        }
        TauMethod::Reml => {
            // Iterative Fisher scoring / EM for REML tau^2
            let mut t2 = ((q - (df as f64)) / c_dl).max(0.0);
            for _ in 0..50 {
                let ws: Vec<f64> = studies
                    .iter()
                    .map(|s| 1.0 / (s.vi + t2).max(1e-12))
                    .collect();
                let sw: f64 = ws.iter().sum();
                let th = studies.iter().zip(&ws).map(|(s, &w)| w * s.yi).sum::<f64>() / sw;
                // Derivative of REML log-likelihood wrt tau^2
                let mut score = 0.0;
                let mut info = 0.0;
                for (s, &w) in studies.iter().zip(&ws) {
                    let p_ii = w - (w * w) / sw;
                    let r = s.yi - th;
                    score += 0.5 * (w * w * r * r - p_ii);
                    info += 0.5 * p_ii * p_ii;
                }
                let step = if info > 1e-12 { score / info } else { 0.0 };
                let next = (t2 + 0.5 * step).max(0.0);
                if (next - t2).abs() < 1e-7 {
                    t2 = next;
                    break;
                }
                t2 = next;
            }
            t2
        }
    };

    let w_re: Vec<f64> = studies
        .iter()
        .map(|s| 1.0 / (s.vi + tau2).max(1e-12))
        .collect();
    let sw_re: f64 = w_re.iter().sum();
    let theta = studies
        .iter()
        .zip(&w_re)
        .map(|(s, &w)| w * s.yi)
        .sum::<f64>()
        / sw_re.max(1e-12);

    let mut se = (1.0 / sw_re.max(1e-12)).sqrt();
    let (crit, p_val) = if knapp_hartung && df >= 1 {
        let q_re: f64 = studies
            .iter()
            .zip(&w_re)
            .map(|(s, &w)| w * (s.yi - theta).powi(2))
            .sum();
        let kh_scale = (q_re / (df as f64)).max(1.0).sqrt();
        se *= kh_scale;
        let t_stat = if se > 1e-15 { theta / se } else { 0.0 };
        let alpha = 1.0 - conf_level.clamp(0.5, 0.999);
        let tc = StudentsT::new(0.0, 1.0, df as f64)
            .map(|d| d.inverse_cdf(1.0 - 0.5 * alpha))
            .unwrap_or(1.96);
        (tc, t_two_tailed_p(t_stat, df as f64))
    } else {
        let z_stat = if se > 1e-15 { theta / se } else { 0.0 };
        (z_crit(conf_level), 2.0 * (1.0 - normal_cdf(z_stat.abs())))
    };

    let h2 = if df > 0 {
        (q / (df as f64)).max(1.0)
    } else {
        1.0
    };
    let i2 = if q > df as f64 && q > 0.0 {
        100.0 * (q - (df as f64)) / q
    } else {
        0.0
    };

    MetaSummary {
        theta,
        se,
        ci_lo: theta - crit * se,
        ci_hi: theta + crit * se,
        z_or_t: if se > 1e-15 { theta / se } else { 0.0 },
        p_val: p_val.clamp(0.0, 1.0),
        q,
        q_df: df,
        q_p,
        tau2,
        i2,
        h2,
        weights: w_re,
    }
}

fn emit_meta_outputs(
    studies: &[StudyEffect],
    method: TauMethod,
    knapp_hartung: bool,
    conf_level: f64,
    split: &stat_base::common::SplitPartition,
    output: &mut ProcedureOutput,
) -> StatResult<()> {
    if studies.len() < 2 {
        output
            .warnings
            .push(format!("{}: need at least 2 studies.", split.label));
        return Ok(());
    }
    let res = fit_meta_pool(studies, method, knapp_hartung, conf_level);
    let zc = z_crit(conf_level);
    let sw_tot: f64 = res.weights.iter().sum::<f64>().max(1e-12);

    // 1. Effect Size Estimates Table (Overall + Individual Studies)
    let mut e_lbls = Vec::with_capacity(studies.len() + 1);
    let mut e_rows = Vec::with_capacity(studies.len() + 1);
    let mut forest_studies = Vec::with_capacity(studies.len());
    let mut funnel_pts = Vec::with_capacity(studies.len());

    for (s, &w) in studies.iter().zip(&res.weights) {
        let se_i = s.vi.max(0.0).sqrt();
        let lo = s.yi - zc * se_i;
        let hi = s.yi + zc * se_i;
        let w_pct = 100.0 * w / sw_tot;
        e_lbls.push(s.label.clone());
        e_rows.push(vec![
            cell_num(s.yi, 4),
            cell_num(se_i, 4),
            cell_num(lo, 4),
            cell_num(hi, 4),
            cell_pct(w_pct, 1),
        ]);
        forest_studies.push(json!({
            "study": s.label,
            "effect": s.yi,
            "se": se_i,
            "ci_lower": lo,
            "ci_upper": hi,
            "weight_pct": w_pct,
        }));
        funnel_pts.push(json!({"study": s.label, "effect": s.yi, "se": se_i}));
    }
    e_lbls.push("Overall".into());
    e_rows.push(vec![
        cell_num(res.theta, 4),
        cell_num(res.se, 4),
        cell_num(res.ci_lo, 4),
        cell_num(res.ci_hi, 4),
        cell_pct(100.0, 1),
    ]);

    output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
        title_with_split("Effect Size Estimates", split),
        "Study",
        e_lbls,
        "Statistics",
        vec![
            "Effect Size".into(),
            "Std. Error".into(),
            "95% CI Lower".into(),
            "95% CI Upper".into(),
            "Weight %".into(),
        ],
        e_rows,
    )?));

    // 2. Overall Summary & Heterogeneity Table
    output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
        title_with_split("Heterogeneity & Overall Effect", split),
        "Statistic",
        vec![
            "Overall Effect".into(),
            "Std. Error".into(),
            "Z / t".into(),
            "Sig.".into(),
            "Cochran's Q".into(),
            "Q df".into(),
            "Q Sig.".into(),
            "Tau-squared".into(),
            "I-squared (%)".into(),
            "H-squared".into(),
        ],
        "Value",
        vec!["Estimate".into()],
        vec![
            vec![cell_num(res.theta, 4)],
            vec![cell_num(res.se, 4)],
            vec![cell_num(res.z_or_t, 4)],
            vec![cell_p(res.p_val)],
            vec![cell_num(res.q, 4)],
            vec![cell_int(res.q_df as i64)],
            vec![cell_p(res.q_p)],
            vec![cell_num(res.tau2, 4)],
            vec![cell_pct(res.i2, 2)],
            vec![cell_num(res.h2, 3)],
        ],
    )?));

    // 3. Subgroup Analysis (if subgroup_var present)
    if studies.iter().any(|s| s.subgroup.is_some()) {
        let mut by_sub: IndexMap<String, Vec<StudyEffect>> = IndexMap::new();
        for s in studies {
            let key = s.subgroup.clone().unwrap_or_else(|| "Unknown".into());
            by_sub.entry(key).or_default().push(StudyEffect {
                label: s.label.clone(),
                yi: s.yi,
                vi: s.vi,
                subgroup: s.subgroup.clone(),
            });
        }
        if by_sub.len() >= 2 {
            let mut q_within = 0.0_f64;
            let mut s_lbls = Vec::new();
            let mut s_rows = Vec::new();
            for (g_lbl, g_studies) in &by_sub {
                let gm = fit_meta_pool(g_studies, method, knapp_hartung, conf_level);
                q_within += gm.q;
                s_lbls.push(g_lbl.clone());
                s_rows.push(vec![
                    cell_int(g_studies.len() as i64),
                    cell_num(gm.theta, 4),
                    cell_num(gm.se, 4),
                    cell_num(gm.q, 3),
                    cell_pct(gm.i2, 1),
                ]);
            }
            let q_between = (res.q - q_within).max(0.0);
            let df_b = (by_sub.len() - 1) as f64;
            s_lbls.push("Test of Subgroup Differences (Q_between)".into());
            s_rows.push(vec![
                cell_int(df_b as i64),
                cell_num(q_between, 4),
                cell_p(chi2_upper_p(q_between, df_b)),
                cell_num(q_within, 3),
                cell_pct(res.i2, 1),
            ]);
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Subgroup Analysis", split),
                "Subgroup",
                s_lbls,
                "Statistics",
                vec![
                    "k / df".into(),
                    "Effect / Q_b".into(),
                    "SE / Sig.".into(),
                    "Q_w".into(),
                    "I^2".into(),
                ],
                s_rows,
            )?));
        }
    }

    // 4. Publication Bias: Egger's Regression Test + Duval-Tweedie Trim-and-Fill (L0 estimator)
    if studies.len() >= 3 {
        let k = studies.len();
        let x_eg = DMatrix::from_fn(k, 2, |i, j| {
            if j == 0 {
                1.0
            } else {
                1.0 / studies[i].vi.max(1e-12).sqrt()
            }
        });
        let y_eg = DVector::from_fn(k, |i, _| studies[i].yi / studies[i].vi.max(1e-12).sqrt());
        let beta = solve_ridge(&x_eg, &y_eg, 1e-10).unwrap_or_else(|| DVector::zeros(2));
        let res_eg = &y_eg - &x_eg * &beta;
        let mse = res_eg.dot(&res_eg) / ((k - 2) as f64);
        let cov = safe_inv(&(x_eg.transpose() * &x_eg))
            .map(|m| m * mse)
            .unwrap_or_else(|| DMatrix::identity(2, 2));
        let se_int = cov[(0, 0)].max(0.0).sqrt();
        let t_eg = if se_int > 1e-15 {
            beta[0] / se_int
        } else {
            0.0
        };
        let p_eg = t_two_tailed_p(t_eg, (k - 2) as f64);

        // Trim-and-Fill L0 estimate of missing studies
        let mut dev_ranks: Vec<(f64, bool)> = studies
            .iter()
            .map(|s| ((s.yi - res.theta).abs(), s.yi > res.theta))
            .collect();
        dev_ranks.sort_by(|a, b| a.0.total_cmp(&b.0));
        let t_n: f64 = dev_ranks
            .iter()
            .enumerate()
            .filter(|(_, (_, pos))| *pos)
            .map(|(idx, _)| (idx + 1) as f64)
            .sum();
        let kf = k as f64;
        let k0 = ((4.0 * t_n - kf * (kf + 1.0)) / (2.0 * kf - 1.0))
            .round()
            .max(0.0) as usize;

        output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
            title_with_split("Publication Bias (Egger's Test & Trim-and-Fill)", split),
            "Statistic",
            vec![
                "Egger's Intercept".into(),
                "Egger's SE".into(),
                "Egger's t".into(),
                "Egger's Sig.".into(),
                "Trim-and-Fill Imputed Studies (k0)".into(),
            ],
            "Value",
            vec!["Result".into()],
            vec![
                vec![cell_num(beta[0], 4)],
                vec![cell_num(se_int, 4)],
                vec![cell_num(t_eg, 4)],
                vec![cell_p(p_eg)],
                vec![cell_int(k0 as i64)],
            ],
        )?));
    }

    // 5. ForestPlot & FunnelPlot ChartSpecs
    output.push_item(OutputItem::Chart(make_chart(
        ChartType::ForestPlot,
        title_with_split("Forest Plot", split),
        Some(format!("Method: {method:?}, I^2 = {:.1}%", res.i2)),
        json!({
            "studies": forest_studies,
            "overall": {
                "effect": res.theta,
                "ci_lower": res.ci_lo,
                "ci_upper": res.ci_hi,
            }
        }),
    )));
    output.push_item(OutputItem::Chart(make_chart(
        ChartType::FunnelPlot,
        title_with_split("Funnel Plot", split),
        None,
        json!({
            "overall_effect": res.theta,
            "points": funnel_pts,
        }),
    )));

    Ok(())
}

// ===========================================================================
// 1. META CONTINUOUS (`addons.meta_continuous`)
// ===========================================================================

/// Meta-Analysis for Continuous Outcomes (`addons.meta_continuous`).
pub struct MetaContinuousProcedure;

impl StatisticalProcedure for MetaContinuousProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.meta_continuous".into(),
            name: "Meta-Analysis: Continuous Outcomes".into(),
            category: ProcedureCategory::MetaAnalysis,
            description: "Fixed/Random-Effects meta-analysis for continuous outcomes (Mean Difference, Cohen's d, Hedges' g) with Forest/Funnel plots.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        for key in [
            "n1_var",
            "mean1_var",
            "sd1_var",
            "n2_var",
            "mean2_var",
            "sd2_var",
        ] {
            dataset.require_numeric(params.require_string(key)?)?;
        }
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let n1_c = dataset.extract_valid_f64(
            params.require_string("n1_var")?,
            include_user_missing(ctx),
            false,
        )?;
        let m1_c = dataset.extract_valid_f64(
            params.require_string("mean1_var")?,
            include_user_missing(ctx),
            false,
        )?;
        let s1_c = dataset.extract_valid_f64(
            params.require_string("sd1_var")?,
            include_user_missing(ctx),
            false,
        )?;
        let n2_c = dataset.extract_valid_f64(
            params.require_string("n2_var")?,
            include_user_missing(ctx),
            false,
        )?;
        let m2_c = dataset.extract_valid_f64(
            params.require_string("mean2_var")?,
            include_user_missing(ctx),
            false,
        )?;
        let s2_c = dataset.extract_valid_f64(
            params.require_string("sd2_var")?,
            include_user_missing(ctx),
            false,
        )?;
        let study_col = params
            .get_string("study_var")
            .filter(|s| !s.is_empty())
            .map(|v| extract_category_column(dataset, v, include_user_missing(ctx)))
            .transpose()?;
        let sub_col = params
            .get_string("subgroup_var")
            .filter(|s| !s.is_empty())
            .map(|v| extract_category_column(dataset, v, include_user_missing(ctx)))
            .transpose()?;

        let es_type = params
            .get_string("effect_size")
            .unwrap_or("hedges_g")
            .to_ascii_lowercase();
        let method = TauMethod::from_param(params.get_string("estimator"));
        let kh = params.get_bool("knapp_hartung").unwrap_or(false);
        let partitions = partition_dataset(dataset)?;
        let mut output = ProcedureOutput::new(
            "addons.meta_continuous",
            "Meta-Analysis: Continuous Outcomes",
        );

        for split in &partitions {
            check_cancelled(ctx)?;
            let mut studies = Vec::new();
            for (idx, &r) in split.row_indices.iter().enumerate() {
                let (
                    Some(Some(n1)),
                    Some(Some(m1)),
                    Some(Some(s1)),
                    Some(Some(n2)),
                    Some(Some(m2)),
                    Some(Some(s2)),
                ) = (
                    n1_c.get(r),
                    m1_c.get(r),
                    s1_c.get(r),
                    n2_c.get(r),
                    m2_c.get(r),
                    s2_c.get(r),
                )
                else {
                    continue;
                };
                if *n1 < 2.0 || *n2 < 2.0 || *s1 <= 0.0 || *s2 <= 0.0 {
                    continue;
                }
                let (yi, vi) = match es_type.as_str() {
                    "mean_diff" | "md" => (m1 - m2, (s1 * s1) / n1 + (s2 * s2) / n2),
                    "cohen_d" => {
                        let df = n1 + n2 - 2.0;
                        let sp = (((n1 - 1.0) * s1 * s1 + (n2 - 1.0) * s2 * s2) / df).sqrt();
                        let d = (m1 - m2) / sp.max(1e-12);
                        let v = (n1 + n2) / (n1 * n2) + (d * d) / (2.0 * (n1 + n2));
                        (d, v)
                    }
                    _ => {
                        let df = n1 + n2 - 2.0;
                        let sp = (((n1 - 1.0) * s1 * s1 + (n2 - 1.0) * s2 * s2) / df).sqrt();
                        let d = (m1 - m2) / sp.max(1e-12);
                        let j = 1.0 - 3.0 / (4.0 * df - 1.0).max(1.0);
                        let g = j * d;
                        let v = (n1 + n2) / (n1 * n2) + (g * g) / (2.0 * (n1 + n2));
                        (g, v)
                    }
                };
                let label = study_col
                    .as_ref()
                    .and_then(|c| c.get(r))
                    .and_then(|x| x.as_ref())
                    .map(|(_, l)| l.clone())
                    .unwrap_or_else(|| format!("Study {}", idx + 1));
                let subgroup = sub_col
                    .as_ref()
                    .and_then(|c| c.get(r))
                    .and_then(|x| x.as_ref())
                    .map(|(_, l)| l.clone());
                studies.push(StudyEffect {
                    label,
                    yi,
                    vi,
                    subgroup,
                });
            }
            emit_meta_outputs(
                &studies,
                method,
                kh,
                ctx.confidence_level,
                split,
                &mut output,
            )?;
        }
        Ok(output)
    }
}

// ===========================================================================
// 2. META BINARY (`addons.meta_binary`)
// ===========================================================================

/// Meta-Analysis for Binary Outcomes (`addons.meta_binary`).
pub struct MetaBinaryProcedure;

impl StatisticalProcedure for MetaBinaryProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.meta_binary".into(),
            name: "Meta-Analysis: Binary Outcomes".into(),
            category: ProcedureCategory::MetaAnalysis,
            description: "Fixed/Random-Effects meta-analysis for binary outcomes (LogOR, LogRR, Risk Difference) with 0.5 zero-cell correction.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        for key in ["event1_var", "nonevent1_var", "event2_var", "nonevent2_var"] {
            dataset.require_numeric(params.require_string(key)?)?;
        }
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let inc_um = include_user_missing(ctx);
        let a_c = dataset.extract_valid_f64(params.require_string("event1_var")?, inc_um, false)?;
        let b_c =
            dataset.extract_valid_f64(params.require_string("nonevent1_var")?, inc_um, false)?;
        let c_c = dataset.extract_valid_f64(params.require_string("event2_var")?, inc_um, false)?;
        let d_c =
            dataset.extract_valid_f64(params.require_string("nonevent2_var")?, inc_um, false)?;
        let study_col = params
            .get_string("study_var")
            .filter(|s| !s.is_empty())
            .map(|v| extract_category_column(dataset, v, inc_um))
            .transpose()?;
        let es_type = params
            .get_string("effect_size")
            .unwrap_or("log_or")
            .to_ascii_lowercase();
        let method = TauMethod::from_param(params.get_string("estimator"));
        let kh = params.get_bool("knapp_hartung").unwrap_or(false);
        let partitions = partition_dataset(dataset)?;
        let mut output =
            ProcedureOutput::new("addons.meta_binary", "Meta-Analysis: Binary Outcomes");

        for split in &partitions {
            check_cancelled(ctx)?;
            let mut studies = Vec::new();
            for (idx, &r) in split.row_indices.iter().enumerate() {
                let (Some(Some(mut a)), Some(Some(mut b)), Some(Some(mut c)), Some(Some(mut d))) =
                    (a_c.get(r), b_c.get(r), c_c.get(r), d_c.get(r))
                else {
                    continue;
                };
                if a < 0.0 || b < 0.0 || c < 0.0 || d < 0.0 {
                    continue;
                }
                if a == 0.0 || b == 0.0 || c == 0.0 || d == 0.0 {
                    a += 0.5;
                    b += 0.5;
                    c += 0.5;
                    d += 0.5;
                }
                let n1 = a + b;
                let n2 = c + d;
                let (yi, vi) = match es_type.as_str() {
                    "log_rr" | "rr" => (
                        ((a / n1) / (c / n2)).ln(),
                        (1.0 / a - 1.0 / n1 + 1.0 / c - 1.0 / n2).max(1e-12),
                    ),
                    "rd" | "risk_diff" => {
                        let p1 = a / n1;
                        let p2 = c / n2;
                        (p1 - p2, p1 * (1.0 - p1) / n1 + p2 * (1.0 - p2) / n2)
                    }
                    _ => (
                        ((a * d) / (b * c)).ln(),
                        1.0 / a + 1.0 / b + 1.0 / c + 1.0 / d,
                    ),
                };
                let label = study_col
                    .as_ref()
                    .and_then(|col| col.get(r))
                    .and_then(|x| x.as_ref())
                    .map(|(_, l)| l.clone())
                    .unwrap_or_else(|| format!("Study {}", idx + 1));
                studies.push(StudyEffect {
                    label,
                    yi,
                    vi,
                    subgroup: None,
                });
            }
            emit_meta_outputs(
                &studies,
                method,
                kh,
                ctx.confidence_level,
                split,
                &mut output,
            )?;
        }
        Ok(output)
    }
}

// ===========================================================================
// 3. META PRE-CALCULATED (`addons.meta_precalculated`)
// ===========================================================================

/// Meta-Analysis for Pre-Calculated Effect Sizes (`addons.meta_precalculated`).
pub struct MetaPrecalculatedProcedure;

impl StatisticalProcedure for MetaPrecalculatedProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.meta_precalculated".into(),
            name: "Meta-Analysis: Pre-Calculated Effect Sizes".into(),
            category: ProcedureCategory::MetaAnalysis,
            description: "Fixed/Random-Effects meta-analysis on pre-calculated effect sizes and standard errors/variances.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        dataset.require_numeric(params.require_string("effect_var")?)?;
        if let Some(se) = params.get_string("se_var").filter(|s| !s.is_empty()) {
            dataset.require_numeric(se)?;
        } else if let Some(vv) = params.get_string("var_var").filter(|s| !s.is_empty()) {
            dataset.require_numeric(vv)?;
        } else {
            return Err(StatError::InvalidParameter {
                name: "se_var".into(),
                reason: "Either se_var or var_var must be specified".into(),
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
        let inc_um = include_user_missing(ctx);
        let eff_c =
            dataset.extract_valid_f64(params.require_string("effect_var")?, inc_um, false)?;
        let (prec_c, is_var) =
            if let Some(se) = params.get_string("se_var").filter(|s| !s.is_empty()) {
                (dataset.extract_valid_f64(se, inc_um, false)?, false)
            } else {
                (
                    dataset.extract_valid_f64(params.require_string("var_var")?, inc_um, false)?,
                    true,
                )
            };
        let study_col = params
            .get_string("study_var")
            .filter(|s| !s.is_empty())
            .map(|v| extract_category_column(dataset, v, inc_um))
            .transpose()?;
        let sub_col = params
            .get_string("subgroup_var")
            .filter(|s| !s.is_empty())
            .map(|v| extract_category_column(dataset, v, inc_um))
            .transpose()?;
        let method = TauMethod::from_param(params.get_string("estimator"));
        let kh = params.get_bool("knapp_hartung").unwrap_or(false);
        let partitions = partition_dataset(dataset)?;
        let mut output = ProcedureOutput::new(
            "addons.meta_precalculated",
            "Meta-Analysis: Pre-Calculated Effect Sizes",
        );

        for split in &partitions {
            check_cancelled(ctx)?;
            let mut studies = Vec::new();
            for (idx, &r) in split.row_indices.iter().enumerate() {
                let (Some(Some(yi)), Some(Some(pv))) = (eff_c.get(r), prec_c.get(r)) else {
                    continue;
                };
                if !yi.is_finite() || !pv.is_finite() || *pv <= 0.0 {
                    continue;
                }
                let vi = if is_var { *pv } else { pv * pv };
                let label = study_col
                    .as_ref()
                    .and_then(|col| col.get(r))
                    .and_then(|x| x.as_ref())
                    .map(|(_, l)| l.clone())
                    .unwrap_or_else(|| format!("Study {}", idx + 1));
                let subgroup = sub_col
                    .as_ref()
                    .and_then(|col| col.get(r))
                    .and_then(|x| x.as_ref())
                    .map(|(_, l)| l.clone());
                studies.push(StudyEffect {
                    label,
                    yi: *yi,
                    vi,
                    subgroup,
                });
            }
            emit_meta_outputs(
                &studies,
                method,
                kh,
                ctx.confidence_level,
                split,
                &mut output,
            )?;
        }
        Ok(output)
    }
}

// ===========================================================================
// 4. META-REGRESSION (`addons.meta_regression`)
// ===========================================================================

/// Mixed-Effects Meta-Regression (`addons.meta_regression`).
pub struct MetaRegressionProcedure;

impl StatisticalProcedure for MetaRegressionProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.meta_regression".into(),
            name: "Meta-Regression".into(),
            category: ProcedureCategory::MetaAnalysis,
            description: "Mixed-effects meta-regression reporting Q_model, Q_residual, I^2_residual, R^2 analog, and moderator estimates.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        dataset.require_numeric(params.require_string("effect_var")?)?;
        dataset.require_numeric(params.require_string("se_var")?)?;
        let mods = params.require_string_list("covariates", true)?;
        require_numeric_vars(dataset, mods)?;
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let inc_um = include_user_missing(ctx);
        let eff_c =
            dataset.extract_valid_f64(params.require_string("effect_var")?, inc_um, false)?;
        let se_c = dataset.extract_valid_f64(params.require_string("se_var")?, inc_um, false)?;
        let mods = params.require_string_list("covariates", true)?.to_vec();
        let p = mods.len();
        let mut x_cols = Vec::with_capacity(p);
        for m in &mods {
            x_cols.push(dataset.extract_valid_f64(m, inc_um, false)?);
        }
        let partitions = partition_dataset(dataset)?;
        let mut output = ProcedureOutput::new("addons.meta_regression", "Meta-Regression");

        for split in &partitions {
            check_cancelled(ctx)?;
            let mut y = Vec::new();
            let mut v = Vec::new();
            let mut x_rows = Vec::new();
            for &r in &split.row_indices {
                let (Some(Some(yi)), Some(Some(sei))) = (eff_c.get(r), se_c.get(r)) else {
                    continue;
                };
                if !yi.is_finite() || !sei.is_finite() || *sei <= 0.0 {
                    continue;
                }
                let mut rx = vec![1.0];
                let mut ok = true;
                for c in &x_cols {
                    match c.get(r).and_then(|val| *val) {
                        Some(val) if val.is_finite() => rx.push(val),
                        _ => {
                            ok = false;
                            break;
                        }
                    }
                }
                if ok {
                    y.push(*yi);
                    v.push(sei * sei);
                    x_rows.push(rx);
                }
            }
            let k = y.len();
            if k <= p + 2 {
                continue;
            }
            let n_par = p + 1;
            let x_mat = DMatrix::from_fn(k, n_par, |i, j| x_rows[i][j]);
            let y_vec = DVector::from_column_slice(&y);

            // Null tau^2 (without moderators)
            let null_studies: Vec<StudyEffect> = (0..k)
                .map(|i| StudyEffect {
                    label: format!("{i}"),
                    yi: y[i],
                    vi: v[i],
                    subgroup: None,
                })
                .collect();
            let null_meta = fit_meta_pool(
                &null_studies,
                TauMethod::DerSimonianLaird,
                false,
                ctx.confidence_level,
            );

            // Step 1: Fixed-effect WLS to estimate residual Q_e and DL tau^2_resid
            let xw0 = DMatrix::from_fn(k, n_par, |i, j| x_mat[(i, j)] / v[i].sqrt());
            let yw0 = DVector::from_fn(k, |i, _| y_vec[i] / v[i].sqrt());
            let b0 = solve_ridge(&xw0, &yw0, 1e-10).unwrap_or_else(|| DVector::zeros(n_par));
            let res0 = &yw0 - &xw0 * &b0;
            let q_resid = res0.dot(&res0);
            let df_res = (k - n_par) as f64;
            let w0_sum: f64 = v.iter().map(|&vi| 1.0 / vi).sum();
            let tau2_res = ((q_resid - df_res) / w0_sum.max(1e-12)).max(0.0);

            // Step 2: Mixed-effects WLS with weights 1 / (v_i + tau2_res)
            let w_re: Vec<f64> = v
                .iter()
                .map(|&vi| 1.0 / (vi + tau2_res).max(1e-12))
                .collect();
            let xw = DMatrix::from_fn(k, n_par, |i, j| x_mat[(i, j)] * w_re[i].sqrt());
            let yw = DVector::from_fn(k, |i, _| y_vec[i] * w_re[i].sqrt());
            let beta = solve_ridge(&xw, &yw, 1e-10).unwrap_or_else(|| DVector::zeros(n_par));
            let cov = safe_inv(&(xw.transpose() * &xw))
                .unwrap_or_else(|| DMatrix::identity(n_par, n_par));

            // Q_model = beta_mods^T Cov_mods^{-1} beta_mods
            let b_mod = DVector::from_fn(p, |i, _| beta[i + 1]);
            let cov_mod = DMatrix::from_fn(p, p, |i, j| cov[(i + 1, j + 1)]);
            let q_model = safe_inv(&cov_mod)
                .map(|inv| (b_mod.transpose() * inv * &b_mod)[(0, 0)].max(0.0))
                .unwrap_or(0.0);
            let i2_res = if q_resid > df_res && q_resid > 0.0 {
                100.0 * (q_resid - df_res) / q_resid
            } else {
                0.0
            };
            let r2_analog = if null_meta.tau2 > 1e-12 {
                (1.0 - tau2_res / null_meta.tau2).clamp(0.0, 1.0)
            } else {
                0.0
            };

            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Meta-Regression Model Summary", split),
                "Statistic",
                vec![
                    "Q_model".into(),
                    "Q_model Sig.".into(),
                    "Q_residual".into(),
                    "Q_residual Sig.".into(),
                    "Residual Tau-squared".into(),
                    "Residual I-squared (%)".into(),
                    "R-squared Analog".into(),
                ],
                "Value",
                vec!["Estimate".into()],
                vec![
                    vec![cell_num(q_model, 4)],
                    vec![cell_p(chi2_upper_p(q_model, p as f64))],
                    vec![cell_num(q_resid, 4)],
                    vec![cell_p(chi2_upper_p(q_resid, df_res))],
                    vec![cell_num(tau2_res, 4)],
                    vec![cell_pct(i2_res, 2)],
                    vec![cell_pct(100.0 * r2_analog, 1)],
                ],
            )?));

            let mut c_lbls = vec!["(Intercept)".into()];
            c_lbls.extend(mods.clone());
            let mut c_rows = Vec::with_capacity(n_par);
            for j in 0..n_par {
                let se = cov[(j, j)].max(0.0).sqrt();
                let z = if se > 1e-15 { beta[j] / se } else { 0.0 };
                let pv = 2.0 * (1.0 - normal_cdf(z.abs()));
                c_rows.push(vec![
                    cell_num(beta[j], 4),
                    cell_num(se, 4),
                    cell_num(z, 3),
                    cell_p(pv),
                ]);
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Parameter Estimates (Meta-Regression)", split),
                "Moderator",
                c_lbls,
                "Statistics",
                vec![
                    "Coefficient".into(),
                    "Std. Error".into(),
                    "z".into(),
                    "Sig.".into(),
                ],
                c_rows,
            )?));
        }

        Ok(output)
    }
}
