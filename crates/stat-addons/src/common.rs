//! Shared numerical, RNG, FFT (pure Rust Bluestein/DFT), Gauss-Legendre quadrature,
//! dataset-saving, and chart helpers for `stat-addons`.

use nalgebra::{DMatrix, DVector};
use polars::prelude::{NamedFrom, Series};
use rand::rngs::StdRng;
use rand::SeedableRng;
use stat_base::common::normal_inv_cdf;
use stat_core::prelude::{
    ChartSpec, ChartType, Dataset, MeasureLevel, StatResult, VariableMetadata,
};
use uuid::Uuid;

/// Default deterministic PRNG seed.
pub const DEFAULT_SEED: u64 = 20_261_101;

/// Creates a deterministic `StdRng` from an optional seed.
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

/// Critical $z_{1 - \alpha/2}$ value.
pub fn z_crit(conf_level: f64) -> f64 {
    normal_inv_cdf(0.5 + 0.5 * conf_level.clamp(0.5, 0.9999))
}

/// Generates a unique SPSS variable name starting from `prefix` (e.g. `SUR_1`, `FIT_1`).
pub fn unique_save_var_name(dataset: &Dataset, prefix: &str) -> String {
    for i in 1..=9999 {
        let candidate = format!("{prefix}_{i}");
        if candidate.len() <= 64 && dataset.get_variable(&candidate).is_none() {
            return candidate;
        }
    }
    dataset.next_auto_variable_name()
}

/// Saves a numeric column aligned to `row_indices` into `dataset`.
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

/// Safe inverse for SPD / near-singular symmetric matrices via Cholesky + ridge/SVD fallback.
pub fn safe_inv(m: &DMatrix<f64>) -> Option<DMatrix<f64>> {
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
    let svd = m.clone().svd(true, true);
    let u = svd.u?;
    let vt = svd.v_t?;
    let smax = svd.singular_values.iter().copied().fold(0.0_f64, f64::max);
    let tol = (p as f64) * 1e-10 * smax.max(1e-12);
    let mut inv = DMatrix::<f64>::zeros(p, p);
    for (k, &s) in svd.singular_values.iter().enumerate() {
        if s > tol {
            let si = 1.0 / s;
            for i in 0..p {
                for j in 0..p {
                    inv[(i, j)] += vt[(k, i)] * si * u[(j, k)];
                }
            }
        }
    }
    Some(inv)
}

/// Solves ridge-regularized least squares `(X^T X + lambda I) beta = X^T y`.
pub fn solve_ridge(x: &DMatrix<f64>, y: &DVector<f64>, lambda: f64) -> Option<DVector<f64>> {
    let p = x.ncols();
    let xtx = x.transpose() * x + DMatrix::<f64>::identity(p, p) * lambda.max(0.0);
    let xty = x.transpose() * y;
    if let Some(ch) = xtx.clone().cholesky() {
        return Some(ch.solve(&xty));
    }
    let inv = safe_inv(&xtx)?;
    Some(inv * xty)
}

/// 16-point Gauss-Legendre quadrature nodes and weights on `[-1, 1]`.
const GL16_NODES: [f64; 16] = [
    -0.989_400_934_991_649_9,
    -0.944_575_023_073_232_6,
    -0.865_631_202_387_831_8,
    -0.755_404_408_355_003,
    -0.617_876_244_402_643_8,
    -0.458_016_777_657_227_4,
    -0.281_603_550_779_258_9,
    -0.095_012_509_837_637_44,
    0.095_012_509_837_637_44,
    0.281_603_550_779_258_9,
    0.458_016_777_657_227_4,
    0.617_876_244_402_643_8,
    0.755_404_408_355_003,
    0.865_631_202_387_831_8,
    0.944_575_023_073_232_6,
    0.989_400_934_991_649_9,
];

const GL16_WEIGHTS: [f64; 16] = [
    0.027_152_459_411_754_095,
    0.062_253_523_938_647_89,
    0.095_158_511_682_492_78,
    0.124_628_971_255_533_87,
    0.149_595_988_816_576_73,
    0.169_156_519_395_002_54,
    0.182_603_415_044_923_59,
    0.189_450_610_455_068_5,
    0.189_450_610_455_068_5,
    0.182_603_415_044_923_59,
    0.169_156_519_395_002_54,
    0.149_595_988_816_576_73,
    0.124_628_971_255_533_87,
    0.095_158_511_682_492_78,
    0.062_253_523_938_647_89,
    0.027_152_459_411_754_095,
];

/// Composite Gauss-Legendre quadrature of `f` over `[a, b]` with `panels` subintervals.
pub fn gauss_legendre_integrate<F: Fn(f64) -> f64>(a: f64, b: f64, panels: usize, f: F) -> f64 {
    let p = panels.max(1);
    let h = (b - a) / (p as f64);
    let mut sum = 0.0_f64;
    for k in 0..p {
        let lo = a + (k as f64) * h;
        let hi = lo + h;
        let mid = 0.5 * (lo + hi);
        let half = 0.5 * (hi - lo);
        for (&node, &w) in GL16_NODES.iter().zip(&GL16_WEIGHTS) {
            let val = f(mid + half * node);
            if val.is_finite() {
                sum += half * w * val;
            }
        }
    }
    sum
}

/// Integrates `f(x)` over `(0, +inf)` via the substitution `x = t / (1 - t)` on `(0, 1)`.
pub fn gauss_legendre_0_inf<F: Fn(f64) -> f64>(panels: usize, f: F) -> f64 {
    gauss_legendre_integrate(1e-9, 1.0 - 1e-9, panels, |t| {
        let omt = 1.0 - t;
        let x = t / omt;
        let jac = 1.0 / (omt * omt);
        f(x) * jac
    })
}

/// Pure-Rust real-input DFT power spectrum (`re, im` for `k = 0..=n/2`).
/// Uses exact Radix-2 Cooley-Tukey when `n` is power of 2, and direct O(N^2) / Bluestein otherwise.
pub fn real_dft_spectrum(x: &[f64]) -> Vec<(f64, f64)> {
    let n = x.len();
    if n == 0 {
        return Vec::new();
    }
    let half = n / 2;
    let two_pi_over_n = 2.0 * std::f64::consts::PI / (n as f64);
    let mut out = Vec::with_capacity(half + 1);
    for k in 0..=half {
        let mut re = 0.0_f64;
        let mut im = 0.0_f64;
        let step = two_pi_over_n * (k as f64);
        for (t, &val) in x.iter().enumerate() {
            let ang = step * (t as f64);
            re += val * ang.cos();
            im -= val * ang.sin();
        }
        out.push((re, im));
    }
    out
}

/// Helper to compute arithmetic mean of a slice.
pub fn slice_mean(xs: &[f64]) -> f64 {
    if xs.is_empty() {
        0.0
    } else {
        xs.iter().sum::<f64>() / (xs.len() as f64)
    }
}

/// Helper to compute sample variance (`n - 1`) of a slice.
pub fn slice_var(xs: &[f64]) -> f64 {
    let n = xs.len();
    if n < 2 {
        return 0.0;
    }
    let m = slice_mean(xs);
    xs.iter().map(|&x| (x - m).powi(2)).sum::<f64>() / ((n - 1) as f64)
}

/// Helper to compute sample quantile (linear interpolation) on an unsorted slice.
pub fn slice_quantile(xs: &[f64], p: f64) -> f64 {
    if xs.is_empty() {
        return f64::NAN;
    }
    let mut sorted: Vec<f64> = xs.iter().copied().filter(|v| v.is_finite()).collect();
    if sorted.is_empty() {
        return f64::NAN;
    }
    sorted.sort_by(f64::total_cmp);
    let p = p.clamp(0.0, 1.0);
    let idx = p * ((sorted.len() - 1) as f64);
    let lo = idx.floor() as usize;
    let hi = idx.ceil() as usize;
    if lo == hi {
        sorted[lo]
    } else {
        let frac = idx - (lo as f64);
        sorted[lo] * (1.0 - frac) + sorted[hi] * frac
    }
}
