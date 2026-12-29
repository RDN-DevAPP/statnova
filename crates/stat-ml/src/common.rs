//! Shared numerical, dataset-saving, deterministic RNG, optimal scaling (PAVA),
//! and chart-spec utilities for `stat-ml`.

use nalgebra::{DMatrix, DVector};
use polars::prelude::{NamedFrom, Series};
use rand::rngs::StdRng;
use rand::SeedableRng;
use stat_core::prelude::{
    ChartSpec, ChartType, Dataset, MeasureLevel, StatError, StatResult, VariableMetadata,
};
use uuid::Uuid;

/// Default deterministic seed used when `ExecutionContext::random_seed` is `None`.
pub const DEFAULT_SEED: u64 = 20_260_401;

/// Creates a deterministic PRNG from an optional seed.
pub fn make_rng(seed: Option<u64>) -> StdRng {
    StdRng::seed_from_u64(seed.unwrap_or(DEFAULT_SEED))
}

/// Builds a [`ChartSpec`] with a fresh UUID.
pub fn make_chart(
    chart_type: ChartType,
    title: impl Into<String>,
    subtitle: Option<String>,
    spec_json: serde_json::Value,
) -> ChartSpec {
    ChartSpec {
        id: Uuid::new_v4(),
        chart_type,
        title: title.into(),
        subtitle,
        spec_json,
    }
}

/// Generates a unique SPSS variable name starting from `prefix` (e.g. `FAC1_1`, `QCL_1`).
pub fn unique_save_var_name(dataset: &Dataset, prefix: &str) -> String {
    for i in 1..=9999 {
        let candidate = format!("{prefix}_{i}");
        if candidate.len() <= 64 && dataset.get_variable(&candidate).is_none() {
            return candidate;
        }
    }
    dataset.next_auto_variable_name()
}

/// Saves a numeric column aligned to `row_indices` into `dataset`, placing `None` on excluded rows.
pub fn save_numeric_column(
    dataset: &mut Dataset,
    prefix: &str,
    label: &str,
    row_indices: &[usize],
    values: &[f64],
    decimals: u8,
    measure: MeasureLevel,
) -> StatResult<String> {
    let n_total = dataset.row_count();
    let mut full: Vec<Option<f64>> = vec![None; n_total];
    for (&r, &v) in row_indices.iter().zip(values) {
        if r < n_total && v.is_finite() {
            full[r] = Some(v);
        }
    }
    let name = unique_save_var_name(dataset, prefix);
    let mut meta = VariableMetadata::new_numeric(&name)?;
    meta.label = Some(label.to_string());
    meta.decimals = decimals;
    meta.measure = measure;
    let series = Series::new(name.clone().into(), &full);
    dataset.add_variable(series, meta)?;
    Ok(name)
}

/// Saves a string column aligned to `row_indices` into `dataset`.
pub fn save_string_column(
    dataset: &mut Dataset,
    prefix: &str,
    label: &str,
    row_indices: &[usize],
    values: &[String],
) -> StatResult<String> {
    let n_total = dataset.row_count();
    let mut full: Vec<Option<String>> = vec![None; n_total];
    let mut max_len = 8usize;
    for (&r, v) in row_indices.iter().zip(values) {
        if r < n_total {
            max_len = max_len.max(v.len());
            full[r] = Some(v.clone());
        }
    }
    let name = unique_save_var_name(dataset, prefix);
    let mut meta = VariableMetadata::new_string(&name, max_len.clamp(8, 255))?;
    meta.label = Some(label.to_string());
    let series = Series::new(name.clone().into(), &full);
    dataset.add_variable(series, meta)?;
    Ok(name)
}

/// Extracts listwise-complete rows across numeric columns, returning `(row_indices, matrix, weights)`.
pub fn extract_listwise_indexed(
    cols: &[Vec<Option<f64>>],
    weights: &[f64],
    rows: &[usize],
) -> (Vec<usize>, Vec<Vec<f64>>, Vec<f64>) {
    let mut kept_rows = Vec::new();
    let mut mat = Vec::new();
    let mut ws = Vec::new();
    let k = cols.len();
    for &r in rows {
        let w = weights.get(r).copied().unwrap_or(0.0);
        if w <= 0.0 || !w.is_finite() {
            continue;
        }
        let mut row_vals = Vec::with_capacity(k);
        let mut ok = true;
        for col in cols {
            match col.get(r).and_then(|x| *x) {
                Some(v) if v.is_finite() => row_vals.push(v),
                _ => {
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            kept_rows.push(r);
            mat.push(row_vals);
            ws.push(w);
        }
    }
    (kept_rows, mat, ws)
}

/// Computes weighted means, sample standard deviations, covariance matrix, and correlation matrix.
#[allow(clippy::type_complexity)]
pub fn weighted_cov_corr(
    data: &[Vec<f64>],
    weights: &[f64],
) -> StatResult<(Vec<f64>, Vec<f64>, DMatrix<f64>, DMatrix<f64>)> {
    let n = data.len();
    if n < 2 {
        return Err(StatError::ComputationError(format!(
            "Insufficient data: required at least 2 valid cases, found {n}"
        )));
    }
    let p = data[0].len();
    if p == 0 {
        return Err(StatError::EmptyDataset);
    }
    let w_sum: f64 = weights.iter().copied().sum();
    if w_sum <= 1.0 {
        return Err(StatError::ComputationError(format!(
            "Insufficient weighted cases: total weight {w_sum} <= 1.0"
        )));
    }

    let mut means = vec![0.0_f64; p];
    for (row, &w) in data.iter().zip(weights) {
        for (j, &x) in row.iter().enumerate() {
            means[j] += w * x;
        }
    }
    for m in &mut means {
        *m /= w_sum;
    }

    let mut cov = DMatrix::<f64>::zeros(p, p);
    for (row, &w) in data.iter().zip(weights) {
        for i in 0..p {
            let di = row[i] - means[i];
            for j in i..p {
                let dj = row[j] - means[j];
                cov[(i, j)] += w * di * dj;
            }
        }
    }
    let denom = w_sum - 1.0;
    for i in 0..p {
        for j in i..p {
            cov[(i, j)] /= denom;
            cov[(j, i)] = cov[(i, j)];
        }
    }

    let mut sds = vec![0.0_f64; p];
    for i in 0..p {
        sds[i] = cov[(i, i)].max(0.0).sqrt();
    }

    let mut corr = DMatrix::<f64>::identity(p, p);
    for i in 0..p {
        for j in (i + 1)..p {
            let r = if sds[i] > 1e-15 && sds[j] > 1e-15 {
                (cov[(i, j)] / (sds[i] * sds[j])).clamp(-1.0, 1.0)
            } else {
                0.0
            };
            corr[(i, j)] = r;
            corr[(j, i)] = r;
        }
    }

    Ok((means, sds, cov, corr))
}

/// Computes symmetric eigendecomposition sorted in descending order of eigenvalues.
/// Also standardizes sign of each eigenvector so its largest-magnitude element is positive.
pub fn symmetric_eigen_sorted(m: &DMatrix<f64>) -> (Vec<f64>, DMatrix<f64>) {
    let p = m.nrows();
    if p == 0 {
        return (Vec::new(), DMatrix::zeros(0, 0));
    }
    let sym = (m + m.transpose()) * 0.5;
    let eig = sym.symmetric_eigen();
    let mut order: Vec<usize> = (0..p).collect();
    order.sort_by(|&a, &b| eig.eigenvalues[b].total_cmp(&eig.eigenvalues[a]));

    let mut vals = Vec::with_capacity(p);
    let mut vecs = DMatrix::<f64>::zeros(p, p);
    for (col, &idx) in order.iter().enumerate() {
        vals.push(eig.eigenvalues[idx]);
        let mut max_abs = 0.0_f64;
        let mut sign = 1.0_f64;
        for row in 0..p {
            let v = eig.eigenvectors[(row, idx)];
            if v.abs() > max_abs {
                max_abs = v.abs();
                sign = if v < 0.0 { -1.0 } else { 1.0 };
            }
        }
        for row in 0..p {
            vecs[(row, col)] = sign * eig.eigenvectors[(row, idx)];
        }
    }
    (vals, vecs)
}

/// Moore-Penrose pseudoinverse of a square matrix via SVD.
pub fn pseudo_inverse(m: &DMatrix<f64>, tol_factor: f64) -> Option<DMatrix<f64>> {
    let n = m.nrows();
    let p = m.ncols();
    if n == 0 || p == 0 {
        return None;
    }
    let svd = m.clone().svd(true, true);
    let u = svd.u?;
    let v_t = svd.v_t?;
    let s_max = svd.singular_values.iter().copied().fold(0.0_f64, f64::max);
    let tol = (n.max(p) as f64) * tol_factor * s_max.max(1e-12);
    let mut inv = DMatrix::<f64>::zeros(p, n);
    for (k, &s) in svd.singular_values.iter().enumerate() {
        if s > tol {
            let si = 1.0 / s;
            for i in 0..p {
                for j in 0..n {
                    inv[(i, j)] += v_t[(k, i)] * si * u[(j, k)];
                }
            }
        }
    }
    Some(inv)
}

/// Safe inverse for SPD / near-singular symmetric matrices (Cholesky with ridge fallback).
pub fn safe_inv_spd(m: &DMatrix<f64>) -> Option<DMatrix<f64>> {
    let p = m.nrows();
    if p == 0 || m.ncols() != p {
        return None;
    }
    if let Some(ch) = m.clone().cholesky() {
        return Some(ch.inverse());
    }
    let reg = m + DMatrix::<f64>::identity(p, p) * 1e-6;
    if let Some(ch) = reg.cholesky() {
        return Some(ch.inverse());
    }
    pseudo_inverse(m, 1e-10)
}

/// Safe log-determinant for SPD / near-singular symmetric matrices.
pub fn safe_log_det(m: &DMatrix<f64>) -> Option<f64> {
    let p = m.nrows();
    if p == 0 || m.ncols() != p {
        return None;
    }
    if let Some(ch) = m.clone().cholesky() {
        let l = ch.l();
        let mut ld = 0.0;
        for i in 0..p {
            let d = l[(i, i)];
            if d <= 0.0 {
                return None;
            }
            ld += 2.0 * d.ln();
        }
        return Some(ld);
    }
    let (vals, _) = symmetric_eigen_sorted(m);
    let mut ld = 0.0;
    for v in vals {
        if v <= 1e-14 {
            return None;
        }
        ld += v.ln();
    }
    Some(ld)
}

/// Solves ridge-regularized least squares `(X^T X + lambda I) beta = X^T y`.
pub fn solve_ridge(x: &DMatrix<f64>, y: &DVector<f64>, lambda: f64) -> Option<DVector<f64>> {
    let p = x.ncols();
    let xtx = x.transpose() * x + DMatrix::<f64>::identity(p, p) * lambda.max(0.0);
    let xty = x.transpose() * y;
    if let Some(ch) = xtx.clone().cholesky() {
        return Some(ch.solve(&xty));
    }
    let inv = pseudo_inverse(&xtx, 1e-10)?;
    Some(inv * xty)
}

/// Weighted Pool Adjacent Violators Algorithm (PAVA) for non-decreasing monotonic regression.
/// Given `(values, weights)` sorted in category order, returns optimal monotonic fitted values.
pub fn pava_non_decreasing(values: &[f64], weights: &[f64]) -> Vec<f64> {
    let n = values.len();
    if n == 0 {
        return Vec::new();
    }
    // Each block stores (sum_wy, sum_w, start_idx, end_idx)
    let mut blocks: Vec<(f64, f64, usize, usize)> = Vec::with_capacity(n);
    for (i, &val) in values.iter().enumerate() {
        let w = weights.get(i).copied().unwrap_or(1.0).max(1e-12);
        blocks.push((w * val, w, i, i));
        while blocks.len() >= 2 {
            let last = blocks.len() - 1;
            let prev = last - 1;
            let mean_prev = blocks[prev].0 / blocks[prev].1;
            let mean_last = blocks[last].0 / blocks[last].1;
            if mean_prev > mean_last {
                let merged = (
                    blocks[prev].0 + blocks[last].0,
                    blocks[prev].1 + blocks[last].1,
                    blocks[prev].2,
                    blocks[last].3,
                );
                blocks.pop();
                blocks[prev] = merged;
            } else {
                break;
            }
        }
    }
    let mut out = vec![0.0_f64; n];
    for (swy, sw, start, end) in blocks {
        let m = swy / sw;
        for slot in out.iter_mut().take(end + 1).skip(start) {
            *slot = m;
        }
    }
    out
}

/// Standardizes a vector to weighted mean 0 and weighted variance 1 (using `sum_w`).
pub fn standardize_weighted_vec(vals: &mut [f64], weights: &[f64]) {
    let w_sum: f64 = weights.iter().copied().sum();
    if w_sum <= 0.0 || vals.is_empty() {
        return;
    }
    let mean: f64 = vals.iter().zip(weights).map(|(&v, &w)| v * w).sum::<f64>() / w_sum;
    let var: f64 = vals
        .iter()
        .zip(weights)
        .map(|(&v, &w)| w * (v - mean) * (v - mean))
        .sum::<f64>()
        / w_sum;
    let sd = var.sqrt();
    if sd > 1e-12 {
        for v in vals.iter_mut() {
            *v = (*v - mean) / sd;
        }
    } else {
        for v in vals.iter_mut() {
            *v = 0.0;
        }
    }
}
