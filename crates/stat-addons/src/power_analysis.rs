//! Power Analysis (`addons.power_analysis`):
//! - `EstimateSampleSize` & `EstimatePower` (runs even on empty 0-row datasets!)
//! - Tests: One-Sample T, Independent T, Paired T, One-Way ANOVA (non-central F),
//!   1/2 Proportions, McNemar, Pearson/Spearman Correlation, Linear Regression (R^2 / f^2)
//! - Chart: Power Curve (`ChartType::Line`)

use serde_json::json;
use stat_base::common::{cell_int, cell_num, f_inv_cdf, f_upper_p, normal_cdf, normal_inv_cdf};
use stat_core::prelude::{
    CellValue, ChartType, Dataset, ExecutionContext, OutputItem, PivotTable, ProcedureCategory,
    ProcedureMetadata, ProcedureOutput, ProcedureParams, StatResult, StatisticalProcedure,
};
use statrs::distribution::{ContinuousCDF, StudentsT};

use crate::common::make_chart;

/// Power & Sample Size Analysis (`addons.power_analysis`).
pub struct PowerAnalysisProcedure;

impl StatisticalProcedure for PowerAnalysisProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.power_analysis".into(),
            name: "Power Analysis".into(),
            category: ProcedureCategory::CompareMeans,
            description: "A priori sample size and achieved power estimation for Means, ANOVA, Proportions, Correlations, and Regression (works on empty datasets).".into(),
            version: "1.0.0".into(),
            supports_split_file: false,
            supports_weights: false,
        }
    }

    fn validate(&self, _dataset: &Dataset, _params: &ProcedureParams) -> StatResult<()> {
        Ok(())
    }

    fn execute(
        &self,
        _dataset: &mut Dataset,
        params: &ProcedureParams,
        _ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let test = params
            .get_string("test_type")
            .unwrap_or("independent_t")
            .to_ascii_lowercase();
        let goal = params
            .get_string("goal")
            .unwrap_or("sample_size")
            .to_ascii_lowercase();
        let alpha = params.get_f64("alpha").unwrap_or(0.05).clamp(1e-5, 0.5);
        let target_power = params.get_f64("power").unwrap_or(0.80).clamp(0.05, 0.9999);
        let effect_size = params
            .get_f64("effect_size")
            .unwrap_or(0.50)
            .abs()
            .max(1e-4);
        let two_sided = params.get_bool("two_sided").unwrap_or(true);
        let n_input = params
            .get_i64("sample_size")
            .unwrap_or(64)
            .clamp(2, 100_000) as usize;
        let k_groups = params.get_i64("n_groups").unwrap_or(3).clamp(2, 50) as usize;
        let n_predictors = params.get_i64("n_predictors").unwrap_or(2).clamp(1, 50) as usize;
        let p0 = params.get_f64("p0").unwrap_or(0.50).clamp(0.01, 0.99);
        let p1 = params.get_f64("p1").unwrap_or(0.65).clamp(0.01, 0.99);

        let eval_power = |n_per_unit: usize| -> f64 {
            match test.as_str() {
                "one_sample_t" | "paired_t" => t_test_power(
                    n_per_unit as f64,
                    (n_per_unit - 1) as f64,
                    effect_size,
                    alpha,
                    two_sided,
                ),
                "independent_t" => {
                    let nf = n_per_unit as f64;
                    let ncp = effect_size * (nf / 2.0).sqrt();
                    t_test_power_ncp(ncp, 2.0 * nf - 2.0, alpha, two_sided)
                }
                "oneway_anova" => {
                    let df1 = (k_groups - 1) as f64;
                    let n_tot = (n_per_unit * k_groups) as f64;
                    let df2 = (n_tot - (k_groups as f64)).max(1.0);
                    let lambda = n_tot * effect_size * effect_size;
                    noncentral_f_power(lambda, df1, df2, alpha)
                }
                "one_proportion" => {
                    let z_a = normal_inv_cdf(if two_sided {
                        1.0 - 0.5 * alpha
                    } else {
                        1.0 - alpha
                    });
                    let nf = n_per_unit as f64;
                    let se0 = (p0 * (1.0 - p0) / nf).sqrt().max(1e-12);
                    let se1 = (p1 * (1.0 - p1) / nf).sqrt().max(1e-12);
                    let z = ((p1 - p0).abs() - z_a * se0) / se1;
                    normal_cdf(z).clamp(0.0, 1.0)
                }
                "two_proportions" | "mcnemar" => {
                    let z_a = normal_inv_cdf(if two_sided {
                        1.0 - 0.5 * alpha
                    } else {
                        1.0 - alpha
                    });
                    let nf = n_per_unit as f64;
                    let pbar = 0.5 * (p0 + p1);
                    let se0 = (2.0 * pbar * (1.0 - pbar) / nf).sqrt().max(1e-12);
                    let se1 = ((p0 * (1.0 - p0) + p1 * (1.0 - p1)) / nf).sqrt().max(1e-12);
                    let z = ((p1 - p0).abs() - z_a * se0) / se1;
                    normal_cdf(z).clamp(0.0, 1.0)
                }
                "pearson_corr" | "spearman_corr" => {
                    let r = effect_size.min(0.999);
                    let z_r = 0.5 * ((1.0 + r) / (1.0 - r)).ln();
                    let z_a = normal_inv_cdf(if two_sided {
                        1.0 - 0.5 * alpha
                    } else {
                        1.0 - alpha
                    });
                    let se_adj = if test == "spearman_corr" { 1.06 } else { 1.0 };
                    let n_eff = ((n_per_unit as f64) - 3.0).max(1.0);
                    normal_cdf(z_r * (n_eff / se_adj).sqrt() - z_a).clamp(0.0, 1.0)
                }
                "linear_regression" => {
                    // effect_size = Cohen's f^2 (or R^2 / (1 - R^2))
                    let df1 = n_predictors as f64;
                    let df2 = (n_per_unit as f64 - df1 - 1.0).max(1.0);
                    let lambda = (n_per_unit as f64) * effect_size;
                    noncentral_f_power(lambda, df1, df2, alpha)
                }
                _ => t_test_power(
                    n_per_unit as f64,
                    (n_per_unit - 1) as f64,
                    effect_size,
                    alpha,
                    two_sided,
                ),
            }
        };

        let is_two_group = matches!(test.as_str(), "independent_t" | "two_proportions");
        let is_k_group = test == "oneway_anova";

        let (n_unit, achieved_power) = if goal == "power" || goal == "estimate_power" {
            (n_input, eval_power(n_input))
        } else {
            // Binary search for minimal n_unit achieving >= target_power
            let mut lo = if test == "linear_regression" {
                n_predictors + 3
            } else if test == "pearson_corr" || test == "spearman_corr" {
                5
            } else {
                2
            };
            let mut hi = lo;
            while hi < 100_000 && eval_power(hi) < target_power {
                hi *= 2;
            }
            hi = hi.min(100_000);
            while lo < hi {
                let mid = (lo + hi) / 2;
                if eval_power(mid) >= target_power {
                    hi = mid;
                } else {
                    lo = mid + 1;
                }
            }
            (lo, eval_power(lo))
        };

        let total_n = if is_two_group {
            n_unit * 2
        } else if is_k_group {
            n_unit * k_groups
        } else {
            n_unit
        };

        let mut output = ProcedureOutput::new("addons.power_analysis", "Power Analysis");
        output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
            "Power Analysis Summary",
            "Parameter",
            vec![
                "Test Type".into(),
                "Goal".into(),
                "Significance Level (Alpha)".into(),
                "Effect Size".into(),
                "Sample Size per Group / Unit".into(),
                "Total Sample Size (N)".into(),
                "Actual Power".into(),
            ],
            "Value",
            vec!["Estimate".into()],
            vec![
                vec![CellValue::Text(test.clone())],
                vec![CellValue::Text(goal)],
                vec![cell_num(alpha, 4)],
                vec![cell_num(effect_size, 4)],
                vec![cell_int(n_unit as i64)],
                vec![cell_int(total_n as i64)],
                vec![cell_num(achieved_power, 4)],
            ],
        )?));

        // Power Curve Chart across N from max(2, n_unit/4) to n_unit*2
        let n_start = (n_unit / 4).max(4);
        let n_end = (n_unit * 2).max(n_start + 10);
        let step = ((n_end - n_start) / 20).max(1);
        let mut pts = Vec::new();
        let mut cur = n_start;
        while cur <= n_end {
            pts.push(json!({
                "n_per_group": cur,
                "total_n": if is_two_group { cur * 2 } else if is_k_group { cur * k_groups } else { cur },
                "power": eval_power(cur),
            }));
            cur += step;
        }
        output.push_item(OutputItem::Chart(make_chart(
            ChartType::Line,
            format!("Power Curve ({test})"),
            Some(format!("Alpha = {alpha}, Effect Size = {effect_size}")),
            json!({"x_label": "Sample Size", "y_label": "Power", "points": pts}),
        )));

        Ok(output)
    }
}

fn t_test_power(n: f64, df: f64, d: f64, alpha: f64, two_sided: bool) -> f64 {
    t_test_power_ncp(d * n.sqrt(), df, alpha, two_sided)
}

fn t_test_power_ncp(ncp: f64, df: f64, alpha: f64, two_sided: bool) -> f64 {
    let df = df.max(1.0);
    let p_crit = if two_sided {
        1.0 - 0.5 * alpha
    } else {
        1.0 - alpha
    };
    let t_crit = StudentsT::new(0.0, 1.0, df)
        .map(|d| d.inverse_cdf(p_crit))
        .unwrap_or(1.96);
    // Exact shifted-t / Cornish-Fisher normal approximation for non-central t
    // Using the well-known accurate approximation: Z = (t_crit*(1 - 1/(4*df)) - ncp) / sqrt(1 + t_crit^2/(2*df))
    let denom = (1.0 + (t_crit * t_crit) / (2.0 * df)).sqrt();
    let z_upper = (ncp - t_crit * (1.0 - 1.0 / (4.0 * df))) / denom;
    let p_up = normal_cdf(z_upper);
    if two_sided {
        let z_lower = (-ncp - t_crit * (1.0 - 1.0 / (4.0 * df))) / denom;
        (p_up + normal_cdf(z_lower)).clamp(0.0, 1.0)
    } else {
        p_up.clamp(0.0, 1.0)
    }
}

fn noncentral_f_power(lambda: f64, df1: f64, df2: f64, alpha: f64) -> f64 {
    let f_crit = f_inv_cdf(1.0 - alpha, df1, df2);
    if !f_crit.is_finite() {
        return alpha;
    }
    let c = (df1 + 2.0 * lambda) / (df1 + lambda).max(1e-12);
    let df1_eff = ((df1 + lambda) * (df1 + lambda)) / (df1 + 2.0 * lambda).max(1e-12);
    f_upper_p(f_crit / c, df1_eff, df2).clamp(0.0, 1.0)
}
