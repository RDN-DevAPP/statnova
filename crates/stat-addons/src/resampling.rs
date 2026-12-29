//! Resampling & Exact Tests:
//! - `addons.bootstrap_runner` (Simple/Stratified, Percentile & BCa with Jackknife acceleration)
//! - `addons.exact_tests` (Monte Carlo Exact p-values + 99% MC CI: Fisher-Freeman-Halton RxC,
//!   Mann-Whitney/Kruskal-Wallis, Pearson/Spearman permutation)

use indexmap::IndexMap;
use nalgebra::{DMatrix, DVector};
use rand::seq::SliceRandom;
use rand::RngExt;
use rayon::prelude::*;
use stat_base::common::{
    average_ranks_with_ties, cell_int, cell_num, cell_p, check_cancelled, extract_category_column,
    extract_weights, include_user_missing, normal_cdf, normal_inv_cdf, partition_dataset,
    require_numeric_vars, title_with_split, CategorySortKey,
};
use stat_core::prelude::{
    CellValue, Dataset, ExecutionContext, OutputItem, PivotTable, ProcedureCategory,
    ProcedureMetadata, ProcedureOutput, ProcedureParams, StatError, StatResult,
    StatisticalProcedure,
};

use crate::common::{make_rng, slice_mean, slice_quantile, slice_var, solve_ridge};

// ===========================================================================
// 1. BOOTSTRAP RUNNER (`addons.bootstrap_runner`)
// ===========================================================================

/// Bootstrap Resampling (`addons.bootstrap_runner`).
pub struct BootstrapRunnerProcedure;

impl StatisticalProcedure for BootstrapRunnerProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.bootstrap_runner".into(),
            name: "Bootstrap Resampling".into(),
            category: ProcedureCategory::DescriptiveStatistics,
            description: "Simple or Stratified Bootstrap (BCa with Jackknife acceleration or Percentile CI) for means, correlations, t-tests, and regression.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let vars = params.require_string_list("variables", true)?;
        require_numeric_vars(dataset, vars)?;
        if let Some(s) = params.get_string("strata_var").filter(|x| !x.is_empty()) {
            dataset.require_variable(s)?;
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
        let target = params
            .get_string("statistic")
            .unwrap_or("mean")
            .to_ascii_lowercase();
        let n_samples = params
            .get_i64("n_samples")
            .unwrap_or(1000)
            .clamp(50, 20_000) as usize;
        let use_bca = !params
            .get_string("ci_method")
            .map(|s| s.to_ascii_lowercase().starts_with("perc"))
            .unwrap_or(false);
        let strata_var = params
            .get_string("strata_var")
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let conf = ctx.confidence_level.clamp(0.5, 0.999);
        let alpha = 1.0 - conf;

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;

        let mut cols = Vec::with_capacity(vars.len());
        for v in &vars {
            cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }
        let strata_col = match &strata_var {
            Some(s) => Some(extract_category_column(dataset, s, inc_um)?),
            None => None,
        };

        let mut output = ProcedureOutput::new("addons.bootstrap_runner", "Bootstrap Resampling");

        for split in &partitions {
            check_cancelled(ctx)?;
            // Extract listwise valid cases
            let mut data: Vec<Vec<f64>> = Vec::new();
            let mut strata_ids: Vec<usize> = Vec::new();
            let mut s_map: IndexMap<CategorySortKey, usize> = IndexMap::new();

            for &r in &split.row_indices {
                if weights_full.get(r).copied().unwrap_or(0.0) <= 0.0 {
                    continue;
                }
                let mut rx = Vec::with_capacity(vars.len());
                let mut ok = true;
                for c in &cols {
                    match c.get(r).and_then(|v| *v) {
                        Some(v) if v.is_finite() => rx.push(v),
                        _ => {
                            ok = false;
                            break;
                        }
                    }
                }
                if !ok {
                    continue;
                }
                let sid = if let Some(sc) = &strata_col {
                    let Some((sk, _)) = sc.get(r).and_then(|x| x.as_ref()) else {
                        continue;
                    };
                    let next = s_map.len();
                    *s_map.entry(sk.clone()).or_insert(next)
                } else {
                    0
                };
                data.push(rx);
                strata_ids.push(sid);
            }

            let n = data.len();
            if n < 4 {
                output.warnings.push(format!(
                    "{}: insufficient cases ({n}) for bootstrap.",
                    split.label
                ));
                continue;
            }

            // Group indices by stratum for stratified sampling
            let n_strata = s_map.len().max(1);
            let mut strata_groups: Vec<Vec<usize>> = vec![Vec::new(); n_strata];
            for (i, &sid) in strata_ids.iter().enumerate() {
                strata_groups[sid].push(i);
            }

            // Compute target statistic vector given a resampled index slice
            let stat_labels: Vec<String> = match target.as_str() {
                "correlation" if vars.len() >= 2 => vec![format!("r({}, {})", vars[0], vars[1])],
                "regression" if vars.len() >= 2 => {
                    let mut l = vec!["(Intercept)".into()];
                    l.extend(vars[1..].iter().cloned());
                    l
                }
                _ => vars.iter().map(|v| format!("Mean({v})")).collect(),
            };

            let eval_stat =
                |idxs: &[usize]| -> Vec<f64> {
                    match target.as_str() {
                        "correlation" if vars.len() >= 2 => {
                            let xs: Vec<f64> = idxs.iter().map(|&i| data[i][0]).collect();
                            let ys: Vec<f64> = idxs.iter().map(|&i| data[i][1]).collect();
                            let mx = slice_mean(&xs);
                            let my = slice_mean(&ys);
                            let cov: f64 =
                                xs.iter().zip(&ys).map(|(&x, &y)| (x - mx) * (y - my)).sum();
                            let vx: f64 = xs.iter().map(|&x| (x - mx).powi(2)).sum();
                            let vy: f64 = ys.iter().map(|&y| (y - my).powi(2)).sum();
                            let r = if vx * vy > 1e-15 {
                                (cov / (vx * vy).sqrt()).clamp(-1.0, 1.0)
                            } else {
                                0.0
                            };
                            vec![r]
                        }
                        "regression" if vars.len() >= 2 => {
                            let p = vars.len() - 1;
                            let m = idxs.len();
                            let x_mat = DMatrix::from_fn(m, p + 1, |r, c| {
                                if c == 0 {
                                    1.0
                                } else {
                                    data[idxs[r]][c]
                                }
                            });
                            let y_vec = DVector::from_fn(m, |r, _| data[idxs[r]][0]);
                            let b = solve_ridge(&x_mat, &y_vec, 1e-8)
                                .unwrap_or_else(|| DVector::zeros(p + 1));
                            b.iter().copied().collect()
                        }
                        _ => (0..vars.len())
                            .map(|j| {
                                idxs.iter().map(|&i| data[i][j]).sum::<f64>()
                                    / (idxs.len().max(1) as f64)
                            })
                            .collect(),
                    }
                };

            let all_idx: Vec<usize> = (0..n).collect();
            let orig = eval_stat(&all_idx);
            let k_stats = orig.len();

            // Deterministic parallel bootstrap replicates via rayon (per-replicate seeded RNG)
            let base_seed = ctx.random_seed.unwrap_or(2026_0101);
            let is_stratified = strata_col.is_some();
            let replicates: Vec<Vec<f64>> = (0..n_samples)
                .into_par_iter()
                .map(|b| -> StatResult<Vec<f64>> {
                    if ctx.is_cancelled() {
                        return Err(StatError::Cancelled);
                    }
                    let rep_seed =
                        base_seed.wrapping_add((b as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
                    let mut rng = make_rng(Some(rep_seed));
                    let mut sample_idx = Vec::with_capacity(n);
                    if is_stratified {
                        for grp in &strata_groups {
                            let gn = grp.len();
                            for _ in 0..gn {
                                sample_idx.push(grp[rng.random_range(0..gn)]);
                            }
                        }
                    } else {
                        for _ in 0..n {
                            sample_idx.push(rng.random_range(0..n));
                        }
                    }
                    Ok(eval_stat(&sample_idx))
                })
                .collect::<StatResult<Vec<Vec<f64>>>>()?;

            let mut boot_vals: Vec<Vec<f64>> = vec![Vec::with_capacity(n_samples); k_stats];
            for st in replicates {
                for (j, &v) in st.iter().enumerate() {
                    boot_vals[j].push(v);
                }
            }

            // Jackknife replicates for BCa acceleration
            let mut jack_vals: Vec<Vec<f64>> = vec![Vec::with_capacity(n); k_stats];
            if use_bca {
                let mut jack_idx = Vec::with_capacity(n - 1);
                for omit in 0..n {
                    jack_idx.clear();
                    for i in 0..n {
                        if i != omit {
                            jack_idx.push(i);
                        }
                    }
                    let st = eval_stat(&jack_idx);
                    for (j, &v) in st.iter().enumerate() {
                        jack_vals[j].push(v);
                    }
                }
            }

            // Bootstrap Specifications Table
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Bootstrap Specifications", split),
                "Specification",
                vec![
                    "Sampling Method".into(),
                    "Number of Samples".into(),
                    "Confidence Interval Level".into(),
                    "Confidence Interval Type".into(),
                ],
                "Value",
                vec!["Details".into()],
                vec![
                    vec![CellValue::Text(if strata_col.is_some() {
                        "Stratified".into()
                    } else {
                        "Simple".into()
                    })],
                    vec![cell_int(n_samples as i64)],
                    vec![cell_num(conf * 100.0, 1)],
                    vec![CellValue::Text(if use_bca {
                        "Bias-corrected and accelerated (BCa)".into()
                    } else {
                        "Percentile".into()
                    })],
                ],
            )?));

            // Bootstrap Results Table
            let z_lo = normal_inv_cdf(0.5 * alpha);
            let z_hi = normal_inv_cdf(1.0 - 0.5 * alpha);
            let mut res_rows = Vec::with_capacity(k_stats);

            for j in 0..k_stats {
                let b_mean = slice_mean(&boot_vals[j]);
                let bias = b_mean - orig[j];
                let boot_se = slice_var(&boot_vals[j]).sqrt();

                let (ci_lo, ci_hi) = if use_bca {
                    let prop_less = (boot_vals[j].iter().filter(|&&v| v < orig[j]).count() as f64)
                        / (n_samples as f64);
                    let z0 = normal_inv_cdf(prop_less.clamp(1e-6, 1.0 - 1e-6));
                    let jm = slice_mean(&jack_vals[j]);
                    let mut num = 0.0_f64;
                    let mut den = 0.0_f64;
                    for &jv in &jack_vals[j] {
                        let d = jm - jv;
                        num += d * d * d;
                        den += d * d;
                    }
                    let acc = if den > 1e-15 {
                        num / (6.0 * den.powf(1.5))
                    } else {
                        0.0
                    };
                    let a1 = normal_cdf(z0 + (z0 + z_lo) / (1.0 - acc * (z0 + z_lo)).max(0.1));
                    let a2 = normal_cdf(z0 + (z0 + z_hi) / (1.0 - acc * (z0 + z_hi)).max(0.1));
                    (
                        slice_quantile(&boot_vals[j], a1),
                        slice_quantile(&boot_vals[j], a2),
                    )
                } else {
                    (
                        slice_quantile(&boot_vals[j], 0.5 * alpha),
                        slice_quantile(&boot_vals[j], 1.0 - 0.5 * alpha),
                    )
                };

                res_rows.push(vec![
                    cell_num(orig[j], 4),
                    cell_num(bias, 4),
                    cell_num(boot_se, 4),
                    cell_num(ci_lo, 4),
                    cell_num(ci_hi, 4),
                ]);
            }

            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Bootstrap Results", split),
                "Statistic",
                stat_labels,
                "Bootstrap",
                vec![
                    "Original".into(),
                    "Bias".into(),
                    "Std. Error".into(),
                    "95% CI Lower".into(),
                    "95% CI Upper".into(),
                ],
                res_rows,
            )?));
        }

        Ok(output)
    }
}

// ===========================================================================
// 2. EXACT / MONTE CARLO TESTS (`addons.exact_tests`)
// ===========================================================================

/// Monte Carlo Exact Tests (`addons.exact_tests`).
pub struct ExactTestsProcedure;

impl StatisticalProcedure for ExactTestsProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.exact_tests".into(),
            name: "Exact / Monte Carlo Tests".into(),
            category: ProcedureCategory::NonparametricTests,
            description: "Monte Carlo exact p-values with 99% MC CI for Fisher-Freeman-Halton RxC, Mann-Whitney/Kruskal-Wallis, and Spearman/Pearson.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let test = params
            .get_string("test")
            .unwrap_or("fisher_rxc")
            .to_ascii_lowercase();
        match test.as_str() {
            "fisher_rxc" | "contingency" => {
                dataset.require_variable(params.require_string("row_var")?)?;
                dataset.require_variable(params.require_string("col_var")?)?;
            }
            "mann_whitney" | "kruskal_wallis" => {
                dataset.require_numeric(params.require_string("test_var")?)?;
                dataset.require_variable(params.require_string("grouping_var")?)?;
            }
            _ => {
                dataset.require_numeric(params.require_string("var1")?)?;
                dataset.require_numeric(params.require_string("var2")?)?;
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
        let test = params
            .get_string("test")
            .unwrap_or("fisher_rxc")
            .to_ascii_lowercase();
        let n_mc = params
            .get_i64("n_samples")
            .unwrap_or(10_000)
            .clamp(200, 50_000) as usize;
        let z99 = 2.575_829_3_f64;

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;
        let mut output = ProcedureOutput::new("addons.exact_tests", "Exact / Monte Carlo Tests");

        for split in &partitions {
            check_cancelled(ctx)?;
            let mut rng = make_rng(ctx.random_seed);

            let (test_label, obs_stat, exceed_cnt) = match test.as_str() {
                "fisher_rxc" | "contingency" => {
                    let rv = params.require_string("row_var")?;
                    let cv = params.require_string("col_var")?;
                    let rc = extract_category_column(dataset, rv, inc_um)?;
                    let cc = extract_category_column(dataset, cv, inc_um)?;
                    let mut r_map: IndexMap<CategorySortKey, usize> = IndexMap::new();
                    let mut c_map: IndexMap<CategorySortKey, usize> = IndexMap::new();
                    let mut r_vec = Vec::new();
                    let mut c_vec = Vec::new();
                    for &r in &split.row_indices {
                        if weights_full.get(r).copied().unwrap_or(0.0) <= 0.0 {
                            continue;
                        }
                        if let (Some(Some((rk, _))), Some(Some((ck, _)))) = (rc.get(r), cc.get(r)) {
                            let ri = {
                                let nx = r_map.len();
                                *r_map.entry(rk.clone()).or_insert(nx)
                            };
                            let ci = {
                                let nx = c_map.len();
                                *c_map.entry(ck.clone()).or_insert(nx)
                            };
                            r_vec.push(ri);
                            c_vec.push(ci);
                        }
                    }
                    let nr = r_map.len();
                    let nc = c_map.len();
                    if nr < 2 || nc < 2 {
                        continue;
                    }
                    let obs_chi2 = chi2_from_vectors(&r_vec, &c_vec, nr, nc);
                    let mut c_perm = c_vec.clone();
                    let mut hits = 0usize;
                    for _ in 0..n_mc {
                        c_perm.shuffle(&mut rng);
                        let s = chi2_from_vectors(&r_vec, &c_perm, nr, nc);
                        if s >= obs_chi2 - 1e-12 {
                            hits += 1;
                        }
                    }
                    (
                        format!("Fisher-Freeman-Halton ({rv} * {cv})"),
                        obs_chi2,
                        hits,
                    )
                }
                "mann_whitney" | "kruskal_wallis" => {
                    let tv = params.require_string("test_var")?;
                    let gv = params.require_string("grouping_var")?;
                    let tc = dataset.extract_valid_f64(tv, inc_um, false)?;
                    let gc = extract_category_column(dataset, gv, inc_um)?;
                    let mut g_map: IndexMap<CategorySortKey, usize> = IndexMap::new();
                    let mut vals = Vec::new();
                    let mut grps = Vec::new();
                    for &r in &split.row_indices {
                        if weights_full.get(r).copied().unwrap_or(0.0) <= 0.0 {
                            continue;
                        }
                        if let (Some(Some(x)), Some(Some((gk, _)))) = (tc.get(r), gc.get(r)) {
                            if x.is_finite() {
                                let gi = {
                                    let nx = g_map.len();
                                    *g_map.entry(gk.clone()).or_insert(nx)
                                };
                                vals.push(*x);
                                grps.push(gi);
                            }
                        }
                    }
                    let k = g_map.len();
                    if k < 2 || vals.len() < 3 {
                        continue;
                    }
                    let (ranks, _) = average_ranks_with_ties(&vals);
                    let obs_h = kruskal_h_from_ranks(&ranks, &grps, k);
                    let mut g_perm = grps.clone();
                    let mut hits = 0usize;
                    for _ in 0..n_mc {
                        g_perm.shuffle(&mut rng);
                        if kruskal_h_from_ranks(&ranks, &g_perm, k) >= obs_h - 1e-12 {
                            hits += 1;
                        }
                    }
                    (format!("Monte Carlo {test} ({tv} by {gv})"), obs_h, hits)
                }
                _ => {
                    let v1 = params.require_string("var1")?;
                    let v2 = params.require_string("var2")?;
                    let c1 = dataset.extract_valid_f64(v1, inc_um, false)?;
                    let c2 = dataset.extract_valid_f64(v2, inc_um, false)?;
                    let mut xs = Vec::new();
                    let mut ys = Vec::new();
                    for &r in &split.row_indices {
                        if weights_full.get(r).copied().unwrap_or(0.0) <= 0.0 {
                            continue;
                        }
                        if let (Some(Some(a)), Some(Some(b))) = (c1.get(r), c2.get(r)) {
                            if a.is_finite() && b.is_finite() {
                                xs.push(*a);
                                ys.push(*b);
                            }
                        }
                    }
                    if xs.len() < 3 {
                        continue;
                    }
                    let (a_vec, b_vec) = if test == "spearman" {
                        (
                            average_ranks_with_ties(&xs).0,
                            average_ranks_with_ties(&ys).0,
                        )
                    } else {
                        (xs, ys)
                    };
                    let obs_r = pearson_r(&a_vec, &b_vec);
                    let mut b_perm = b_vec.clone();
                    let mut hits = 0usize;
                    for _ in 0..n_mc {
                        b_perm.shuffle(&mut rng);
                        if pearson_r(&a_vec, &b_perm).abs() >= obs_r.abs() - 1e-12 {
                            hits += 1;
                        }
                    }
                    (format!("Permutation {test} ({v1}, {v2})"), obs_r, hits)
                }
            };

            let mc_p = ((exceed_cnt + 1) as f64) / ((n_mc + 1) as f64);
            let se_p = (mc_p * (1.0 - mc_p) / (n_mc as f64)).sqrt();
            let lo = (mc_p - z99 * se_p).clamp(0.0, 1.0);
            let hi = (mc_p + z99 * se_p).clamp(0.0, 1.0);

            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Monte Carlo Exact Test Results", split),
                "Test",
                vec![test_label],
                "Statistics",
                vec![
                    "Statistic".into(),
                    "MC Samples".into(),
                    "Monte Carlo Sig.".into(),
                    "99% CI Lower".into(),
                    "99% CI Upper".into(),
                ],
                vec![vec![
                    cell_num(obs_stat, 4),
                    cell_int(n_mc as i64),
                    cell_p(mc_p),
                    cell_num(lo, 4),
                    cell_num(hi, 4),
                ]],
            )?));
        }

        Ok(output)
    }
}

fn chi2_from_vectors(r_vec: &[usize], c_vec: &[usize], nr: usize, nc: usize) -> f64 {
    let n = r_vec.len() as f64;
    let mut obs = vec![0.0_f64; nr * nc];
    let mut r_sum = vec![0.0_f64; nr];
    let mut c_sum = vec![0.0_f64; nc];
    for (&r, &c) in r_vec.iter().zip(c_vec) {
        obs[r * nc + c] += 1.0;
        r_sum[r] += 1.0;
        c_sum[c] += 1.0;
    }
    let mut chi2 = 0.0_f64;
    for r in 0..nr {
        for c in 0..nc {
            let exp = r_sum[r] * c_sum[c] / n;
            if exp > 1e-12 {
                let d = obs[r * nc + c] - exp;
                chi2 += d * d / exp;
            }
        }
    }
    chi2
}

fn kruskal_h_from_ranks(ranks: &[f64], grps: &[usize], k: usize) -> f64 {
    let n = ranks.len() as f64;
    let mut sums = vec![0.0_f64; k];
    let mut cnts = vec![0.0_f64; k];
    for (&rk, &g) in ranks.iter().zip(grps) {
        sums[g] += rk;
        cnts[g] += 1.0;
    }
    let mut s = 0.0_f64;
    for g in 0..k {
        if cnts[g] > 0.0 {
            s += (sums[g] * sums[g]) / cnts[g];
        }
    }
    (12.0 / (n * (n + 1.0)) * s - 3.0 * (n + 1.0)).max(0.0)
}

fn pearson_r(x: &[f64], y: &[f64]) -> f64 {
    let mx = slice_mean(x);
    let my = slice_mean(y);
    let mut cov = 0.0;
    let mut vx = 0.0;
    let mut vy = 0.0;
    for (&a, &b) in x.iter().zip(y) {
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
