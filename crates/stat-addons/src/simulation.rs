//! Monte Carlo Simulation (`addons.monte_carlo_sim`):
//! - 9 distributions: Normal, Lognormal, Uniform, Triangular, Exponential, Binomial, Poisson, Categorical, FitFromDataset
//! - Iman-Conover rank correlation induction
//! - Target formula evaluation via `stat_transform::expr`
//! - Summary percentiles (5/25/50/75/95), Target Probability, Spearman Sensitivity Tornado, Histogram PDF

use indexmap::IndexMap;
use nalgebra::DMatrix;
use polars::prelude::{Column, DataFrame, NamedFrom, PlSmallStr, Series};
use rand::RngExt;
use rand_distr::{Binomial, Distribution, Exp, LogNormal, Normal, Poisson, Triangular, Uniform};
use serde::{Deserialize, Serialize};
use serde_json::json;
use stat_base::common::{average_ranks_with_ties, cell_int, cell_num, cell_pct, check_cancelled};
use stat_core::prelude::{
    ChartType, Dataset, DatasetParts, ExecutionContext, MeasureLevel, OutputItem, PivotTable,
    ProcedureCategory, ProcedureMetadata, ProcedureOutput, ProcedureParams, SplitFileConfig,
    StatError, StatResult, StatisticalProcedure, VariableMetadata,
};
use stat_transform::{evaluate_expression, parse_expression, EvalValue};

use crate::common::{make_chart, make_rng, slice_mean, slice_quantile, slice_var};

/// Specification of a single simulated input variable.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimInputSpec {
    /// Variable name used inside the target formula.
    pub name: String,
    /// Distribution family (`normal`, `lognormal`, `uniform`, `triangular`, `exponential`, `binomial`, `poisson`, `categorical`, `fit`).
    pub distribution: String,
    /// Distribution parameters (e.g. `[mean, sd]` for Normal, `[min, max]` for Uniform, `[min, mode, max]` for Triangular).
    #[serde(default)]
    pub params: Vec<f64>,
}

/// Monte Carlo Simulation (`addons.monte_carlo_sim`).
pub struct MonteCarloSimProcedure;

impl StatisticalProcedure for MonteCarloSimProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.monte_carlo_sim".into(),
            name: "Monte Carlo Simulation".into(),
            category: ProcedureCategory::Simulation,
            description: "Monte Carlo risk simulation with 9 distributions, Iman-Conover correlation induction, expression evaluation, and Tornado sensitivity.".into(),
            version: "1.0.0".into(),
            supports_split_file: false,
            supports_weights: false,
        }
    }

    fn validate(&self, _dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let formula = params.require_string("target_formula")?;
        parse_expression(formula).map_err(|e| StatError::InvalidParameter {
            name: "target_formula".into(),
            reason: e.to_string(),
        })?;
        let inputs = parse_sim_inputs(params)?;
        if inputs.is_empty() {
            return Err(StatError::InvalidParameter {
                name: "inputs_json".into(),
                reason: "At least one simulated input variable is required".into(),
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
        let formula = params.require_string("target_formula")?.to_string();
        let target_name = params
            .get_string("target_name")
            .unwrap_or("Y_Sim")
            .to_string();
        let n_trials = params
            .get_i64("n_trials")
            .unwrap_or(10_000)
            .clamp(100, 100_000) as usize;
        let threshold = params.get_f64("target_threshold");
        let save_dataset = params.get_bool("save_dataset").unwrap_or(false);
        let inputs = parse_sim_inputs(params)?;
        let k = inputs.len();

        let parsed_expr = parse_expression(&formula).map_err(|e| StatError::InvalidParameter {
            name: "target_formula".into(),
            reason: e.to_string(),
        })?;

        let mut rng = make_rng(ctx.random_seed);
        let mut draws: Vec<Vec<f64>> = Vec::with_capacity(k);

        for inp in &inputs {
            check_cancelled(ctx)?;
            let mut col = Vec::with_capacity(n_trials);
            let dist = inp.distribution.to_ascii_lowercase();
            match dist.as_str() {
                "fit" | "fit_from_dataset" => {
                    let vals: Vec<f64> = dataset
                        .extract_valid_f64(&inp.name, false, false)
                        .unwrap_or_default()
                        .into_iter()
                        .flatten()
                        .filter(|v| v.is_finite())
                        .collect();
                    let m = slice_mean(&vals);
                    let sd = slice_var(&vals).sqrt().max(1e-6);
                    let d = Normal::new(m, sd)
                        .map_err(|e| StatError::ComputationError(e.to_string()))?;
                    for _ in 0..n_trials {
                        col.push(d.sample(&mut rng));
                    }
                }
                "lognormal" => {
                    let mu = inp.params.first().copied().unwrap_or(0.0);
                    let sig = inp.params.get(1).copied().unwrap_or(1.0).max(1e-6);
                    let d = LogNormal::new(mu, sig)
                        .map_err(|e| StatError::ComputationError(e.to_string()))?;
                    for _ in 0..n_trials {
                        col.push(d.sample(&mut rng));
                    }
                }
                "uniform" => {
                    let lo = inp.params.first().copied().unwrap_or(0.0);
                    let hi = inp
                        .params
                        .get(1)
                        .copied()
                        .unwrap_or(lo + 1.0)
                        .max(lo + 1e-6);
                    let d = Uniform::new(lo, hi)
                        .map_err(|e| StatError::ComputationError(e.to_string()))?;
                    for _ in 0..n_trials {
                        col.push(d.sample(&mut rng));
                    }
                }
                "triangular" => {
                    let lo = inp.params.first().copied().unwrap_or(0.0);
                    let mode = inp.params.get(1).copied().unwrap_or(lo + 0.5);
                    let hi = inp
                        .params
                        .get(2)
                        .copied()
                        .unwrap_or(lo + 1.0)
                        .max(lo + 1e-6);
                    let clamped_mode = mode.clamp(lo, hi);
                    let d = Triangular::new(lo, hi, clamped_mode)
                        .map_err(|e| StatError::ComputationError(e.to_string()))?;
                    for _ in 0..n_trials {
                        col.push(d.sample(&mut rng));
                    }
                }
                "exponential" => {
                    let rate = inp.params.first().copied().unwrap_or(1.0).max(1e-6);
                    let d =
                        Exp::new(rate).map_err(|e| StatError::ComputationError(e.to_string()))?;
                    for _ in 0..n_trials {
                        col.push(d.sample(&mut rng));
                    }
                }
                "binomial" => {
                    let n_tr = inp.params.first().copied().unwrap_or(10.0).max(1.0) as u64;
                    let p_pr = inp.params.get(1).copied().unwrap_or(0.5).clamp(0.0, 1.0);
                    let d = Binomial::new(n_tr, p_pr)
                        .map_err(|e| StatError::ComputationError(e.to_string()))?;
                    for _ in 0..n_trials {
                        col.push(d.sample(&mut rng) as f64);
                    }
                }
                "poisson" => {
                    let lam = inp.params.first().copied().unwrap_or(3.0).max(1e-6);
                    let d = Poisson::new(lam)
                        .map_err(|e| StatError::ComputationError(e.to_string()))?;
                    for _ in 0..n_trials {
                        col.push(d.sample(&mut rng));
                    }
                }
                "categorical" => {
                    let probs: Vec<f64> = if inp.params.is_empty() {
                        vec![0.5, 0.5]
                    } else {
                        inp.params.iter().map(|&p| p.max(0.0)).collect()
                    };
                    let sum_p: f64 = probs.iter().sum::<f64>().max(1e-12);
                    for _ in 0..n_trials {
                        let u: f64 = rng.random_range(0.0..sum_p);
                        let mut acc = 0.0;
                        let mut cat = probs.len();
                        for (ci, &pr) in probs.iter().enumerate() {
                            acc += pr;
                            if u <= acc {
                                cat = ci + 1;
                                break;
                            }
                        }
                        col.push(cat as f64);
                    }
                }
                _ => {
                    let mean = inp.params.first().copied().unwrap_or(0.0);
                    let sd = inp.params.get(1).copied().unwrap_or(1.0).max(1e-6);
                    let d = Normal::new(mean, sd)
                        .map_err(|e| StatError::ComputationError(e.to_string()))?;
                    for _ in 0..n_trials {
                        col.push(d.sample(&mut rng));
                    }
                }
            }
            draws.push(col);
        }

        // Optional Iman-Conover rank correlation induction
        if let Some(corr_json) = params
            .get_string("correlations_json")
            .filter(|s| !s.trim().is_empty())
        {
            if let Ok(mat_vec) = serde_json::from_str::<Vec<Vec<f64>>>(corr_json) {
                if mat_vec.len() == k && mat_vec.iter().all(|r| r.len() == k) {
                    apply_iman_conover(&mut draws, &mat_vec, &mut rng);
                }
            }
        }

        // Build temporary simulation dataset and evaluate target expression
        let mut columns = Vec::with_capacity(k + 1);
        let mut var_map = IndexMap::new();
        for (j, inp) in inputs.iter().enumerate() {
            let opt: Vec<Option<f64>> = draws[j].iter().map(|&v| Some(v)).collect();
            columns.push(Column::from(Series::new(
                PlSmallStr::from(inp.name.as_str()),
                opt,
            )));
            var_map.insert(inp.name.clone(), VariableMetadata::new_numeric(&inp.name)?);
        }
        let sim_df = DataFrame::new(n_trials, columns.clone())?;
        let sim_ds = Dataset::from_parts(DatasetParts {
            name: "SimulationTrials".into(),
            file_path: None,
            df: sim_df,
            variables: var_map.clone(),
            multiple_response_sets: IndexMap::new(),
            weight_variable: None,
            filter_variable: None,
            split_file: SplitFileConfig::Off,
            custom_attributes: IndexMap::new(),
        })?;

        let evals = evaluate_expression(&sim_ds, &parsed_expr, ctx.random_seed)
            .map_err(|e| StatError::ComputationError(format!("Target formula error: {e}")))?;
        let y_vals: Vec<f64> = evals
            .into_iter()
            .filter_map(|v| match v {
                EvalValue::Number(x) if x.is_finite() => Some(x),
                _ => None,
            })
            .collect();
        if y_vals.is_empty() {
            return Err(StatError::ComputationError(
                "Simulation formula produced no finite values".into(),
            ));
        }

        let mean = slice_mean(&y_vals);
        let sd = slice_var(&y_vals).sqrt();
        let p05 = slice_quantile(&y_vals, 0.05);
        let p25 = slice_quantile(&y_vals, 0.25);
        let p50 = slice_quantile(&y_vals, 0.50);
        let p75 = slice_quantile(&y_vals, 0.75);
        let p95 = slice_quantile(&y_vals, 0.95);
        let min_v = y_vals.iter().copied().fold(f64::INFINITY, f64::min);
        let max_v = y_vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);

        let mut sum_lbls = vec![
            "Trials".into(),
            "Mean".into(),
            "Std. Deviation".into(),
            "Minimum".into(),
            "5th Percentile".into(),
            "25th Percentile".into(),
            "Median (50th)".into(),
            "75th Percentile".into(),
            "95th Percentile".into(),
            "Maximum".into(),
        ];
        let mut sum_rows = vec![
            vec![cell_int(y_vals.len() as i64)],
            vec![cell_num(mean, 4)],
            vec![cell_num(sd, 4)],
            vec![cell_num(min_v, 4)],
            vec![cell_num(p05, 4)],
            vec![cell_num(p25, 4)],
            vec![cell_num(p50, 4)],
            vec![cell_num(p75, 4)],
            vec![cell_num(p95, 4)],
            vec![cell_num(max_v, 4)],
        ];
        if let Some(thr) = threshold {
            let prob_ge = 100.0 * (y_vals.iter().filter(|&&v| v >= thr).count() as f64)
                / (y_vals.len() as f64);
            sum_lbls.push(format!("P({target_name} >= {thr:.2})"));
            sum_rows.push(vec![cell_pct(prob_ge, 2)]);
        }

        let mut output = ProcedureOutput::new("addons.monte_carlo_sim", "Monte Carlo Simulation");
        output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
            "Simulation Summary",
            "Statistic",
            sum_lbls,
            "Target",
            vec![target_name.clone()],
            sum_rows,
        )?));

        // Spearman Rank Sensitivity (Tornado)
        let (y_ranks, _) = average_ranks_with_ties(&y_vals);
        let mut sens: Vec<(String, f64)> = Vec::with_capacity(k);
        for (j, inp) in inputs.iter().enumerate() {
            if draws[j].len() == y_vals.len() {
                let (x_ranks, _) = average_ranks_with_ties(&draws[j]);
                let r = spearman_corr(&x_ranks, &y_ranks);
                sens.push((inp.name.clone(), r));
            }
        }
        sens.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
        let s_lbls: Vec<String> = sens.iter().map(|(n, _)| n.clone()).collect();
        let s_rows: Vec<Vec<_>> = sens.iter().map(|(_, r)| vec![cell_num(*r, 4)]).collect();
        output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
            "Sensitivity Analysis (Spearman Rank Correlation)",
            "Input Variable",
            s_lbls,
            "Correlation",
            vec!["Spearman rho".into()],
            s_rows,
        )?));

        // Histogram PDF Chart
        let n_bins = 25usize;
        let span = (max_v - min_v).max(1e-9);
        let mut counts = vec![0usize; n_bins];
        for &v in &y_vals {
            let b = (((v - min_v) / span) * (n_bins as f64)).floor() as usize;
            counts[b.min(n_bins - 1)] += 1;
        }
        let hist_bins: Vec<serde_json::Value> = (0..n_bins)
            .map(|b| {
                let lo = min_v + (b as f64) * span / (n_bins as f64);
                let hi = min_v + ((b + 1) as f64) * span / (n_bins as f64);
                json!({"bin_start": lo, "bin_end": hi, "count": counts[b]})
            })
            .collect();
        output.push_item(OutputItem::Chart(make_chart(
            ChartType::Histogram,
            format!("Probability Density: {target_name}"),
            Some(format!("{n_trials} Monte Carlo trials")),
            json!({"bins": hist_bins}),
        )));
        output.push_item(OutputItem::Chart(make_chart(
            ChartType::Bar,
            "Tornado Sensitivity Chart",
            None,
            json!({
                "bars": sens.iter().map(|(n, r)| json!({"input": n, "correlation": r})).collect::<Vec<_>>()
            }),
        )));

        if save_dataset && y_vals.len() == n_trials {
            let y_opt: Vec<Option<f64>> = y_vals.iter().map(|&v| Some(v)).collect();
            columns.push(Column::from(Series::new(
                PlSmallStr::from(target_name.as_str()),
                y_opt,
            )));
            let mut y_meta = VariableMetadata::new_numeric(&target_name)?;
            y_meta.measure = MeasureLevel::Scale;
            var_map.insert(target_name.clone(), y_meta);
            let out_df = DataFrame::new(n_trials, columns)?;
            *dataset = Dataset::from_parts(DatasetParts {
                name: format!("Sim_{target_name}"),
                file_path: None,
                df: out_df,
                variables: var_map,
                multiple_response_sets: IndexMap::new(),
                weight_variable: None,
                filter_variable: None,
                split_file: SplitFileConfig::Off,
                custom_attributes: IndexMap::new(),
            })?;
        }

        Ok(output)
    }
}

fn parse_sim_inputs(params: &ProcedureParams) -> StatResult<Vec<SimInputSpec>> {
    if let Some(raw) = params
        .get_string("inputs_json")
        .filter(|s| !s.trim().is_empty())
    {
        return serde_json::from_str::<Vec<SimInputSpec>>(raw).map_err(|e| {
            StatError::InvalidParameter {
                name: "inputs_json".into(),
                reason: format!("Invalid inputs_json: {e}"),
            }
        });
    }
    Err(StatError::InvalidParameter {
        name: "inputs_json".into(),
        reason: "Missing inputs_json parameter".into(),
    })
}

/// Iman-Conover (1982) rank correlation induction on `draws` (k columns x n_trials).
fn apply_iman_conover(
    draws: &mut [Vec<f64>],
    target_corr: &[Vec<f64>],
    rng: &mut rand::rngs::StdRng,
) {
    let k = draws.len();
    if k < 2 {
        return;
    }
    let n = draws[0].len();
    let c_mat = DMatrix::from_fn(k, k, |i, j| target_corr[i][j]);
    let Some(chol_c) = c_mat.cholesky() else {
        return;
    };
    let p_mat = chol_c.l();

    let Ok(std_n) = Normal::new(0.0, 1.0) else {
        return;
    };
    let mut r_mat = DMatrix::<f64>::zeros(n, k);
    for i in 0..n {
        for j in 0..k {
            r_mat[(i, j)] = std_n.sample(rng);
        }
    }
    let r_corr = (&r_mat.transpose() * &r_mat) / ((n - 1).max(1) as f64);
    let q_mat = r_corr
        .cholesky()
        .map(|ch| ch.l())
        .unwrap_or_else(|| DMatrix::identity(k, k));
    let q_inv = q_mat
        .try_inverse()
        .unwrap_or_else(|| DMatrix::identity(k, k));
    let scores = r_mat * (p_mat * q_inv).transpose();

    for (j, col) in draws.iter_mut().enumerate() {
        let mut sorted_vals = col.clone();
        sorted_vals.sort_by(f64::total_cmp);
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by(|&a, &b| scores[(a, j)].total_cmp(&scores[(b, j)]));
        for (rank_pos, &row_idx) in order.iter().enumerate() {
            col[row_idx] = sorted_vals[rank_pos];
        }
    }
}

fn spearman_corr(rx: &[f64], ry: &[f64]) -> f64 {
    let mx = slice_mean(rx);
    let my = slice_mean(ry);
    let mut cov = 0.0;
    let mut vx = 0.0;
    let mut vy = 0.0;
    for (&a, &b) in rx.iter().zip(ry) {
        let da = a - mx;
        let db = b - my;
        cov += da * db;
        vx += da * da;
        vy += db * db;
    }
    if vx * vy > 1e-15 {
        (cov / (vx * vy).sqrt()).clamp(-1.0, 1.0)
    } else {
        0.0
    }
}
