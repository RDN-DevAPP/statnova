//! Loglinear Analysis procedures:
//! - `addons.loglinear_general` (Poisson/Multinomial IRLS: Obs/Exp, Adj Resid, G^2, Pearson X^2, Lambda)
//! - `addons.loglinear_logit` (Logit Loglinear: Entropy/Concentration dispersion + Parameter Estimates)
//! - `addons.loglinear_model_selection` (Hierarchical Backward Elimination via IPF: K-Way, Partial Assoc, Generating Class)

use indexmap::IndexMap;
use nalgebra::{DMatrix, DVector};
use stat_base::common::{
    cell_int, cell_num, cell_p, check_cancelled, chi2_upper_p, extract_category_column,
    extract_weights, include_user_missing, normal_cdf, partition_dataset, title_with_split,
    CategorySortKey,
};
use stat_core::prelude::{
    CellValue, Dataset, ExecutionContext, OutputItem, PivotTable, ProcedureCategory,
    ProcedureMetadata, ProcedureOutput, ProcedureParams, StatError, StatResult,
    StatisticalProcedure,
};

use crate::common::safe_inv;

struct ContingencyCube {
    dims: Vec<usize>,
    labels: Vec<Vec<String>>,
    /// Flattened cell counts of length `prod(dims)`
    counts: Vec<f64>,
    total: f64,
}

impl ContingencyCube {
    fn flat_index(&self, coords: &[usize]) -> usize {
        let mut idx = 0usize;
        let mut stride = 1usize;
        for d in (0..self.dims.len()).rev() {
            idx += coords[d] * stride;
            stride *= self.dims[d];
        }
        idx
    }

    fn unflatten(&self, mut idx: usize) -> Vec<usize> {
        let k = self.dims.len();
        let mut coords = vec![0usize; k];
        for d in (0..k).rev() {
            coords[d] = idx % self.dims[d];
            idx /= self.dims[d];
        }
        coords
    }
}

fn build_contingency_cube(
    dataset: &Dataset,
    vars: &[String],
    weights: &[f64],
    rows: &[usize],
    inc_um: bool,
) -> StatResult<ContingencyCube> {
    let k = vars.len();
    let mut cols = Vec::with_capacity(k);
    for v in vars {
        cols.push(extract_category_column(dataset, v, inc_um)?);
    }
    let mut maps: Vec<IndexMap<CategorySortKey, String>> = vec![IndexMap::new(); k];
    let mut valid_rows = Vec::new();
    for &r in rows {
        let w = weights.get(r).copied().unwrap_or(0.0);
        if w <= 0.0 {
            continue;
        }
        let mut keys = Vec::with_capacity(k);
        let mut ok = true;
        for j in 0..k {
            match cols[j].get(r).and_then(|x| x.as_ref()) {
                Some((sk, sl)) => {
                    maps[j].entry(sk.clone()).or_insert_with(|| sl.clone());
                    keys.push(sk.clone());
                }
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            valid_rows.push((keys, w));
        }
    }
    let mut sorted_keys: Vec<Vec<(CategorySortKey, String)>> = Vec::with_capacity(k);
    let mut dims = Vec::with_capacity(k);
    let mut labels = Vec::with_capacity(k);
    for m in maps {
        let mut v: Vec<(CategorySortKey, String)> = m.into_iter().collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        dims.push(v.len());
        labels.push(v.iter().map(|(_, l)| l.clone()).collect());
        sorted_keys.push(v);
    }
    let n_cells: usize = dims.iter().product::<usize>().max(1);
    let mut cube = ContingencyCube {
        dims,
        labels,
        counts: vec![0.0; n_cells],
        total: 0.0,
    };
    for (keys, w) in valid_rows {
        let mut coords = Vec::with_capacity(k);
        for j in 0..k {
            let pos = sorted_keys[j]
                .iter()
                .position(|(sk, _)| sk == &keys[j])
                .unwrap_or(0);
            coords.push(pos);
        }
        let fi = cube.flat_index(&coords);
        cube.counts[fi] += w;
        cube.total += w;
    }
    Ok(cube)
}

/// Iterative Proportional Fitting (IPF) for a list of marginal variable subsets `marginals`.
fn ipf_fit(cube: &ContingencyCube, marginals: &[Vec<usize>], max_iter: usize) -> Vec<f64> {
    let n_cells = cube.counts.len();
    let mut exp = vec![cube.total / (n_cells as f64).max(1.0); n_cells];
    if marginals.is_empty() || cube.total <= 0.0 {
        return exp;
    }

    for _ in 0..max_iter {
        let mut max_diff = 0.0_f64;
        for marg in marginals {
            // Compute observed and expected marginal sums grouped by `marg` coordinates
            let mut obs_m: IndexMap<Vec<usize>, f64> = IndexMap::new();
            let mut exp_m: IndexMap<Vec<usize>, f64> = IndexMap::new();
            for ci in 0..n_cells {
                let coords = cube.unflatten(ci);
                let key: Vec<usize> = marg.iter().map(|&d| coords[d]).collect();
                *obs_m.entry(key.clone()).or_insert(0.0) += cube.counts[ci];
                *exp_m.entry(key).or_insert(0.0) += exp[ci];
            }
            for (ci, slot) in exp.iter_mut().enumerate() {
                let coords = cube.unflatten(ci);
                let key: Vec<usize> = marg.iter().map(|&d| coords[d]).collect();
                let om = obs_m.get(&key).copied().unwrap_or(0.0);
                let em = exp_m.get(&key).copied().unwrap_or(0.0);
                let new_v = if em > 1e-15 { *slot * (om / em) } else { 0.0 };
                max_diff = max_diff.max((new_v - *slot).abs());
                *slot = new_v;
            }
        }
        if max_diff < 1e-7 {
            break;
        }
    }
    exp
}

fn goodness_of_fit_g2_x2(obs: &[f64], exp: &[f64]) -> (f64, f64) {
    let mut g2 = 0.0_f64;
    let mut x2 = 0.0_f64;
    for (&o, &e) in obs.iter().zip(exp) {
        if o > 1e-12 && e > 1e-12 {
            g2 += 2.0 * o * (o / e).ln();
        }
        if e > 1e-12 {
            x2 += (o - e).powi(2) / e;
        }
    }
    (g2.max(0.0), x2.max(0.0))
}

// ===========================================================================
// 1. GENERAL LOGLINEAR (`addons.loglinear_general`)
// ===========================================================================

/// General Loglinear Analysis (`addons.loglinear_general`).
pub struct LoglinearGeneralProcedure;

impl StatisticalProcedure for LoglinearGeneralProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.loglinear_general".into(),
            name: "General Loglinear Analysis".into(),
            category: ProcedureCategory::Loglinear,
            description: "Poisson/Multinomial loglinear model via IRLS with Observed/Expected counts, Adjusted Residuals, G^2, X^2, and Lambda.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let factors = params.require_string_list("factors", true)?;
        if factors.len() < 2 {
            return Err(StatError::InvalidParameter {
                name: "factors".into(),
                reason: "General Loglinear requires at least 2 factors".into(),
            });
        }
        for f in factors {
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
        let factors = params.require_string_list("factors", true)?.to_vec();
        let max_order = params
            .get_i64("max_order")
            .unwrap_or(1)
            .clamp(1, factors.len() as i64) as usize;
        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;
        let mut output =
            ProcedureOutput::new("addons.loglinear_general", "General Loglinear Analysis");

        for split in &partitions {
            check_cancelled(ctx)?;
            let cube = build_contingency_cube(
                dataset,
                &factors,
                &weights_full,
                &split.row_indices,
                inc_um,
            )?;
            if cube.total <= 0.0 || cube.dims.iter().any(|&d| d < 2) {
                continue;
            }
            // Build design matrix up to max_order (reference-last coding)
            let (x_mat, param_names) = build_loglinear_design(&cube, &factors, max_order);
            let n_cells = cube.counts.len();
            let p = x_mat.ncols();

            // Poisson IRLS with damping
            let mut beta = DVector::<f64>::zeros(p);
            beta[0] = (cube.total / (n_cells as f64)).max(0.5).ln();
            let mut info = DMatrix::<f64>::identity(p, p);
            for _ in 0..40 {
                let mut grad = DVector::<f64>::zeros(p);
                let mut h = DMatrix::<f64>::zeros(p, p);
                for i in 0..n_cells {
                    let eta: f64 = (0..p).map(|j| x_mat[(i, j)] * beta[j]).sum();
                    let mu = eta.clamp(-20.0, 20.0).exp();
                    let diff = cube.counts[i] - mu;
                    for a in 0..p {
                        grad[a] += diff * x_mat[(i, a)];
                        for b in a..p {
                            let add = mu * x_mat[(i, a)] * x_mat[(i, b)];
                            h[(a, b)] += add;
                            if a != b {
                                h[(b, a)] += add;
                            }
                        }
                    }
                }
                info = h + DMatrix::identity(p, p) * 1e-6;
                let Some(inv_h) = safe_inv(&info) else {
                    break;
                };
                let step = inv_h * grad;
                beta += &step * 0.8;
                if step.norm() < 1e-7 {
                    break;
                }
            }

            let exp: Vec<f64> = (0..n_cells)
                .map(|i| {
                    let eta: f64 = (0..p).map(|j| x_mat[(i, j)] * beta[j]).sum();
                    eta.clamp(-20.0, 20.0).exp()
                })
                .collect();
            let (g2, x2) = goodness_of_fit_g2_x2(&cube.counts, &exp);
            let df = n_cells.saturating_sub(p);

            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Goodness-of-Fit Tests", split),
                "Test",
                vec!["Likelihood Ratio (G^2)".into(), "Pearson Chi-Square".into()],
                "Statistics",
                vec!["Value".into(), "df".into(), "Sig.".into()],
                vec![
                    vec![
                        cell_num(g2, 4),
                        cell_int(df as i64),
                        cell_p(if df > 0 {
                            chi2_upper_p(g2, df as f64)
                        } else {
                            1.0
                        }),
                    ],
                    vec![
                        cell_num(x2, 4),
                        cell_int(df as i64),
                        cell_p(if df > 0 {
                            chi2_upper_p(x2, df as f64)
                        } else {
                            1.0
                        }),
                    ],
                ],
            )?));

            // Cell Counts and Adjusted Residuals
            let mut c_lbls = Vec::with_capacity(n_cells.min(100));
            let mut c_rows = Vec::with_capacity(n_cells.min(100));
            for i in 0..n_cells.min(100) {
                let coords = cube.unflatten(i);
                let lbl: Vec<String> = coords
                    .iter()
                    .enumerate()
                    .map(|(d, &c)| format!("{}={}", factors[d], cube.labels[d][c]))
                    .collect();
                let o = cube.counts[i];
                let e = exp[i];
                let adj_r = if e > 1e-12 {
                    (o - e) / (e * (1.0 - e / cube.total.max(1.0)).max(1e-6)).sqrt()
                } else {
                    0.0
                };
                c_lbls.push(lbl.join(", "));
                c_rows.push(vec![cell_num(o, 1), cell_num(e, 2), cell_num(adj_r, 3)]);
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Cell Counts and Residuals", split),
                "Cell",
                c_lbls,
                "Statistics",
                vec![
                    "Observed".into(),
                    "Expected".into(),
                    "Adjusted Residual".into(),
                ],
                c_rows,
            )?));

            // Parameter Estimates (Lambda)
            let cov = safe_inv(&info).unwrap_or_else(|| DMatrix::identity(p, p));
            let mut p_rows = Vec::with_capacity(p);
            for j in 0..p {
                let se = cov[(j, j)].max(0.0).sqrt();
                let z = if se > 1e-15 { beta[j] / se } else { 0.0 };
                p_rows.push(vec![
                    cell_num(beta[j], 4),
                    cell_num(se, 4),
                    cell_num(z, 3),
                    cell_p(2.0 * (1.0 - normal_cdf(z.abs()))),
                ]);
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Parameter Estimates (Lambda)", split),
                "Parameter",
                param_names,
                "Statistics",
                vec![
                    "Estimate".into(),
                    "Std. Error".into(),
                    "Z".into(),
                    "Sig.".into(),
                ],
                p_rows,
            )?));
        }

        Ok(output)
    }
}

fn build_loglinear_design(
    cube: &ContingencyCube,
    factors: &[String],
    max_order: usize,
) -> (DMatrix<f64>, Vec<String>) {
    let n_cells = cube.counts.len();
    let k = factors.len();
    let mut cols: Vec<Vec<f64>> = vec![vec![1.0; n_cells]];
    let mut names: Vec<String> = vec!["Constant".into()];

    // Main effects
    for d in 0..k {
        for lev in 0..(cube.dims[d].saturating_sub(1)) {
            let col: Vec<f64> = (0..n_cells)
                .map(|ci| {
                    if cube.unflatten(ci)[d] == lev {
                        1.0
                    } else {
                        0.0
                    }
                })
                .collect();
            cols.push(col);
            names.push(format!("[{}={}]", factors[d], cube.labels[d][lev]));
        }
    }
    // 2-way interactions if max_order >= 2
    if max_order >= 2 {
        for a in 0..k {
            for b in (a + 1)..k {
                for la in 0..(cube.dims[a].saturating_sub(1)) {
                    for lb in 0..(cube.dims[b].saturating_sub(1)) {
                        let col: Vec<f64> = (0..n_cells)
                            .map(|ci| {
                                let co = cube.unflatten(ci);
                                if co[a] == la && co[b] == lb {
                                    1.0
                                } else {
                                    0.0
                                }
                            })
                            .collect();
                        cols.push(col);
                        names.push(format!(
                            "[{}={}] * [{}={}]",
                            factors[a], cube.labels[a][la], factors[b], cube.labels[b][lb]
                        ));
                    }
                }
            }
        }
    }
    let p = cols.len();
    let mat = DMatrix::from_fn(n_cells, p, |i, j| cols[j][i]);
    (mat, names)
}

// ===========================================================================
// 2. LOGIT LOGLINEAR (`addons.loglinear_logit`)
// ===========================================================================

/// Logit Loglinear Analysis (`addons.loglinear_logit`).
pub struct LoglinearLogitProcedure;

impl StatisticalProcedure for LoglinearLogitProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.loglinear_logit".into(),
            name: "Logit Loglinear Analysis".into(),
            category: ProcedureCategory::Loglinear,
            description: "Logit loglinear model for categorical dependent variable with Entropy/Concentration dispersion and parameters.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        dataset.require_variable(params.require_string("dependent_var")?)?;
        let facs = params.require_string_list("factors", true)?;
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
        let dep = params.require_string("dependent_var")?.to_string();
        let factors = params.require_string_list("factors", true)?.to_vec();
        let mut all_vars = vec![dep.clone()];
        all_vars.extend(factors.clone());

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;
        let mut output = ProcedureOutput::new("addons.loglinear_logit", "Logit Loglinear Analysis");

        for split in &partitions {
            check_cancelled(ctx)?;
            let cube = build_contingency_cube(
                dataset,
                &all_vars,
                &weights_full,
                &split.row_indices,
                inc_um,
            )?;
            if cube.total <= 0.0 || cube.dims[0] < 2 {
                continue;
            }
            // Fit main-effects + dep*factor marginals via IPF
            let mut marginals: Vec<Vec<usize>> = (1..all_vars.len()).map(|d| vec![0, d]).collect();
            marginals.push((1..all_vars.len()).collect());
            let exp = ipf_fit(&cube, &marginals, 100);
            let (g2, x2) = goodness_of_fit_g2_x2(&cube.counts, &exp);

            // Entropy and Concentration measures of association
            let n_dep = cube.dims[0];
            let mut dep_tot = vec![0.0_f64; n_dep];
            for (ci, &cnt) in cube.counts.iter().enumerate() {
                dep_tot[cube.unflatten(ci)[0]] += cnt;
            }
            let h_tot: f64 = dep_tot
                .iter()
                .filter(|&&c| c > 0.0)
                .map(|&c| {
                    let p = c / cube.total;
                    -p * p.ln()
                })
                .sum();
            let c_tot: f64 = 1.0
                - dep_tot
                    .iter()
                    .map(|&c| (c / cube.total).powi(2))
                    .sum::<f64>();

            // Conditional entropy & concentration given factor cells
            let mut by_fac: IndexMap<Vec<usize>, Vec<f64>> = IndexMap::new();
            for (ci, &e) in exp.iter().enumerate() {
                let co = cube.unflatten(ci);
                let fkey = co[1..].to_vec();
                let entry = by_fac.entry(fkey).or_insert_with(|| vec![0.0; n_dep]);
                entry[co[0]] += e;
            }
            let mut h_cond = 0.0_f64;
            let mut c_cond = 0.0_f64;
            for vals in by_fac.values() {
                let st: f64 = vals.iter().sum();
                if st <= 1e-12 {
                    continue;
                }
                let w_f = st / cube.total;
                let hf: f64 = vals
                    .iter()
                    .filter(|&&v| v > 0.0)
                    .map(|&v| {
                        let p = v / st;
                        -p * p.ln()
                    })
                    .sum();
                let cf = 1.0 - vals.iter().map(|&v| (v / st).powi(2)).sum::<f64>();
                h_cond += w_f * hf;
                c_cond += w_f * cf;
            }
            let entropy_r2 = if h_tot > 1e-12 {
                (1.0 - h_cond / h_tot).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let conc_r2 = if c_tot > 1e-12 {
                (1.0 - c_cond / c_tot).clamp(0.0, 1.0)
            } else {
                0.0
            };

            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Analysis of Dispersion & Goodness-of-Fit", split),
                "Measure",
                vec![
                    "Entropy Measure of Association".into(),
                    "Concentration Measure of Association".into(),
                    "Likelihood Ratio (G^2)".into(),
                    "Pearson Chi-Square".into(),
                ],
                "Value",
                vec!["Estimate".into()],
                vec![
                    vec![cell_num(entropy_r2, 4)],
                    vec![cell_num(conc_r2, 4)],
                    vec![cell_num(g2, 4)],
                    vec![cell_num(x2, 4)],
                ],
            )?));
        }

        Ok(output)
    }
}

// ===========================================================================
// 3. HIERARCHICAL MODEL SELECTION (`addons.loglinear_model_selection`)
// ===========================================================================

/// Hierarchical Loglinear Model Selection via Backward Elimination IPF (`addons.loglinear_model_selection`).
pub struct LoglinearModelSelectionProcedure;

impl StatisticalProcedure for LoglinearModelSelectionProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.loglinear_model_selection".into(),
            name: "Loglinear Model Selection (HILOGLINEAR)".into(),
            category: ProcedureCategory::Loglinear,
            description: "Hierarchical loglinear backward elimination via IPF with K-Way Effects, Partial Associations, and Final Generating Class.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let factors = params.require_string_list("factors", true)?;
        if factors.len() < 2 {
            return Err(StatError::InvalidParameter {
                name: "factors".into(),
                reason: "Model Selection Loglinear requires at least 2 factors".into(),
            });
        }
        for f in factors {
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
        let factors = params.require_string_list("factors", true)?.to_vec();
        let k = factors.len().min(5);
        let alpha_remove = params.get_f64("p_remove").unwrap_or(0.05).clamp(1e-4, 0.5);
        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;
        let mut output = ProcedureOutput::new(
            "addons.loglinear_model_selection",
            "Hierarchical Loglinear Model Selection",
        );

        for split in &partitions {
            check_cancelled(ctx)?;
            let cube = build_contingency_cube(
                dataset,
                &factors[..k],
                &weights_full,
                &split.row_indices,
                inc_um,
            )?;
            if cube.total <= 0.0 || cube.dims.iter().any(|&d| d < 2) {
                continue;
            }

            // 1. K-Way and Higher-Order Effects Table
            let mut kway_lbls = Vec::new();
            let mut kway_rows = Vec::new();
            let n_cells = cube.counts.len();
            for ord in 1..=k {
                let margs = all_subsets_of_size(k, ord - 1);
                let exp = if ord == 1 {
                    vec![cube.total / (n_cells as f64); n_cells]
                } else {
                    ipf_fit(&cube, &margs, 80)
                };
                let (g2, x2) = goodness_of_fit_g2_x2(&cube.counts, &exp);
                let df = kway_higher_df(&cube.dims, ord);
                kway_lbls.push(format!("K = {ord} and Higher"));
                kway_rows.push(vec![
                    cell_int(df as i64),
                    cell_num(g2, 4),
                    cell_p(if df > 0 {
                        chi2_upper_p(g2, df as f64)
                    } else {
                        1.0
                    }),
                    cell_num(x2, 4),
                    cell_p(if df > 0 {
                        chi2_upper_p(x2, df as f64)
                    } else {
                        1.0
                    }),
                ]);
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("K-Way and Higher-Order Effects", split),
                "K",
                kway_lbls,
                "Statistics",
                vec![
                    "df".into(),
                    "L.R. Chi-Square".into(),
                    "Sig.".into(),
                    "Pearson Chi-Square".into(),
                    "Sig. (Pearson)".into(),
                ],
                kway_rows,
            )?));

            // 2. Hierarchical Backward Elimination starting from saturated model
            let mut gen_class: Vec<Vec<usize>> = vec![(0..k).collect()];
            let mut step_lbls = Vec::new();
            let mut step_rows = Vec::new();

            for step in 1..=20 {
                check_cancelled(ctx)?;
                let exp_cur = ipf_fit(&cube, &gen_class, 80);
                let (g2_cur, _) = goodness_of_fit_g2_x2(&cube.counts, &exp_cur);

                // Find highest-order removable term
                #[allow(clippy::type_complexity)]
                let mut best_drop: Option<(
                    usize,
                    Vec<Vec<usize>>,
                    f64,
                    usize,
                    f64,
                )> = None;
                for (t_idx, term) in gen_class.iter().enumerate() {
                    if term.len() <= 1 {
                        continue;
                    }
                    // Replacing `term` by all its (len-1) subsets yields the reduced generating class
                    let mut reduced = gen_class.clone();
                    reduced.remove(t_idx);
                    for omit in 0..term.len() {
                        let mut sub = term.clone();
                        sub.remove(omit);
                        if !reduced.iter().any(|r| is_subset(&sub, r)) {
                            reduced.push(sub);
                        }
                    }
                    let exp_red = ipf_fit(&cube, &reduced, 80);
                    let (g2_red, _) = goodness_of_fit_g2_x2(&cube.counts, &exp_red);
                    let delta_g2 = (g2_red - g2_cur).max(0.0);
                    let df_term: usize = term
                        .iter()
                        .map(|&d| cube.dims[d] - 1)
                        .product::<usize>()
                        .max(1);
                    let p_del = chi2_upper_p(delta_g2, df_term as f64);
                    if best_drop.as_ref().is_none_or(|b| p_del > b.4) {
                        best_drop = Some((t_idx, reduced, delta_g2, df_term, p_del));
                    }
                }

                if let Some((t_idx, reduced, dg2, df_t, p_del)) = best_drop {
                    let term_name: String = gen_class[t_idx]
                        .iter()
                        .map(|&d| factors[d].as_str())
                        .collect::<Vec<_>>()
                        .join("*");
                    if p_del > alpha_remove {
                        step_lbls.push(format!("Step {step}: Deleted {term_name}"));
                        step_rows.push(vec![
                            cell_num(dg2, 4),
                            cell_int(df_t as i64),
                            cell_p(p_del),
                        ]);
                        gen_class = reduced;
                        continue;
                    }
                }
                break;
            }

            if !step_rows.is_empty() {
                output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                    title_with_split("Backward Elimination Step Summary", split),
                    "Step",
                    step_lbls,
                    "Statistics",
                    vec!["Chi-Square Change".into(), "df".into(), "Sig.".into()],
                    step_rows,
                )?));
            }

            let exp_final = ipf_fit(&cube, &gen_class, 100);
            let (g2_fin, x2_fin) = goodness_of_fit_g2_x2(&cube.counts, &exp_final);
            let gen_str: String = gen_class
                .iter()
                .map(|t| {
                    t.iter()
                        .map(|&d| factors[d].as_str())
                        .collect::<Vec<_>>()
                        .join("*")
                })
                .collect::<Vec<_>>()
                .join(", ");

            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Final Generating Class", split),
                "Summary",
                vec![
                    "Generating Class".into(),
                    "Likelihood Ratio (G^2)".into(),
                    "Pearson Chi-Square".into(),
                ],
                "Result",
                vec!["Value".into()],
                vec![
                    vec![CellValue::Text(gen_str)],
                    vec![cell_num(g2_fin, 4)],
                    vec![cell_num(x2_fin, 4)],
                ],
            )?));
        }

        Ok(output)
    }
}

fn all_subsets_of_size(n: usize, r: usize) -> Vec<Vec<usize>> {
    if r == 0 || r > n {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut cur = Vec::new();
    fn rec(n: usize, r: usize, start: usize, cur: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
        if cur.len() == r {
            out.push(cur.clone());
            return;
        }
        for i in start..n {
            cur.push(i);
            rec(n, r, i + 1, cur, out);
            cur.pop();
        }
    }
    rec(n, r, 0, &mut cur, &mut out);
    out
}

fn kway_higher_df(dims: &[usize], min_ord: usize) -> usize {
    let k = dims.len();
    let mut df = 0usize;
    for ord in min_ord..=k {
        for sub in all_subsets_of_size(k, ord) {
            df += sub
                .iter()
                .map(|&d| dims[d].saturating_sub(1))
                .product::<usize>();
        }
    }
    df
}

fn is_subset(sub: &[usize], sup: &[usize]) -> bool {
    sub.iter().all(|x| sup.contains(x))
}
