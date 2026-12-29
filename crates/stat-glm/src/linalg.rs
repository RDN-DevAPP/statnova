//! Pure-Rust numerical linear algebra, Design Matrix builder (Type I–IV SS),
//! robust sandwich covariance estimators (HC0–HC3), and nonlinear optimizers
//! (Levenberg-Marquardt & Nelder-Mead) for `stat-glm`.

use indexmap::IndexMap;
use nalgebra::{DMatrix, DVector};
use polars::prelude::{NamedFrom, Series};
use stat_base::common::{
    extract_category_column, f_inv_cdf, f_upper_p, normal_inv_cdf, CategorySortKey,
};
use stat_core::prelude::{Dataset, MeasureLevel, StatError, StatResult, VariableMetadata};

// ---------------------------------------------------------------------------
// Robust covariance option
// ---------------------------------------------------------------------------

/// Heteroskedasticity-consistent (Huber-White) sandwich estimator variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RobustSeType {
    /// Classical homoskedastic OLS/WLS covariance $\hat{\sigma}^2 (X^T W X)^+$.
    None,
    /// Huber-White HC0.
    Hc0,
    /// MacKinnon-White HC1 ($\frac{n}{n-p}$ correction).
    Hc1,
    /// HC2 ($1/(1-h_i)$ leverage correction).
    Hc2,
    /// Davidson-MacKinnon HC3 ($1/(1-h_i)^2$ leverage correction).
    Hc3,
}

impl RobustSeType {
    /// Parses a string parameter into [`RobustSeType`].
    pub fn from_param(s: Option<&str>) -> Self {
        match s.map(|v| v.to_ascii_lowercase()).as_deref() {
            Some("hc0") | Some("robust") => RobustSeType::Hc0,
            Some("hc1") => RobustSeType::Hc1,
            Some("hc2") => RobustSeType::Hc2,
            Some("hc3") => RobustSeType::Hc3,
            _ => RobustSeType::None,
        }
    }
}

// ---------------------------------------------------------------------------
// SVD-based WLS / OLS Solver
// ---------------------------------------------------------------------------

/// Solution returned by [`solve_wls_svd`].
#[derive(Debug, Clone)]
pub struct WlsSolution {
    /// Estimated parameter vector $\hat{\beta}$ (length `p`, aliased entries = `0.0`).
    pub beta: DVector<f64>,
    /// Unscaled generalized inverse $(X^T W X)^+$ (`p x p`).
    pub xtx_inv: DMatrix<f64>,
    /// Scaled covariance matrix $\text{Cov}(\hat{\beta})$ (`p x p`).
    pub cov_beta: DMatrix<f64>,
    /// Standard errors $\sqrt{\text{diag}(\text{Cov}(\hat{\beta}))}$.
    pub se: DVector<f64>,
    /// Predicted values $\hat{y} = X \hat{\beta}$.
    pub fitted: DVector<f64>,
    /// Raw residuals $e = y - \hat{y}$.
    pub residuals: DVector<f64>,
    /// Hat matrix diagonal (leverage) $h_{ii}$ under weights $W$.
    pub leverage: Vec<f64>,
    /// Weighted residual sum of squares $RSS = \sum w_i e_i^2$.
    pub rss: f64,
    /// Weighted total sum of squares (corrected if `has_intercept`, else uncorrected).
    pub tss: f64,
    /// Total sum of weights $W = \sum w_i$.
    pub weight_sum: f64,
    /// Effective numerical rank of $W^{1/2} X$.
    pub rank: usize,
    /// Residual degrees of freedom (`weight_sum - rank`).
    pub df_resid: f64,
    /// Residual mean square $\hat{\sigma}^2 = RSS / df_{\text{resid}}$.
    pub mse: f64,
    /// Residual standard error $\hat{\sigma} = \sqrt{MSE}$.
    pub rmse: f64,
    /// Flags indicating which columns of $X$ are numerically aliased/redundant.
    pub aliased: Vec<bool>,
    /// Effective singular values of $W^{1/2} X$.
    pub singular_values: Vec<f64>,
}

/// Solves weighted least squares $\min_\beta (y - X\beta)^T W (y - X\beta)$ via SVD
/// with automatic rank-deficiency detection and optional HC0–HC3 sandwich SE.
pub fn solve_wls_svd(
    x: &DMatrix<f64>,
    y: &DVector<f64>,
    weights: &[f64],
    has_intercept: bool,
    robust_se: RobustSeType,
) -> StatResult<WlsSolution> {
    let n = x.nrows();
    let p = x.ncols();
    if n == 0 || p == 0 {
        return Err(StatError::EmptyDataset);
    }
    if y.len() != n || weights.len() != n {
        return Err(StatError::ComputationError(
            "dimension mismatch between X, y, and weights".into(),
        ));
    }

    let mut xw = DMatrix::<f64>::zeros(n, p);
    let mut yw = DVector::<f64>::zeros(n);
    let mut w_sum = 0.0_f64;
    let mut y_wsum = 0.0_f64;

    for i in 0..n {
        let wi = weights[i].max(0.0);
        let sw = wi.sqrt();
        w_sum += wi;
        y_wsum += wi * y[i];
        yw[i] = sw * y[i];
        for j in 0..p {
            xw[(i, j)] = sw * x[(i, j)];
        }
    }

    if w_sum <= 0.0 {
        return Err(StatError::EmptyDataset);
    }

    // Column equilibration: scale non-zero columns to unit L2 norm before SVD
    // so mixed-scale predictors (e.g. NIST Pontius x^2 ~ 1e12, Longley) preserve full f64 precision.
    let mut col_norms = vec![1.0_f64; p];
    let mut xw_scaled = xw.clone();
    for (j, norm_slot) in col_norms.iter_mut().enumerate() {
        let mut s2 = 0.0_f64;
        for i in 0..n {
            let v = xw[(i, j)];
            s2 += v * v;
        }
        let cn = s2.sqrt();
        if cn > 1e-15 {
            *norm_slot = cn;
            for i in 0..n {
                xw_scaled[(i, j)] = xw[(i, j)] / cn;
            }
        }
    }

    let svd = xw_scaled.svd(true, true);
    let svals = &svd.singular_values;
    let s_max = svals.iter().copied().fold(0.0_f64, f64::max);
    let tol = (n.max(p) as f64) * 1e-12 * s_max.max(1.0);

    let (Some(u), Some(v_t)) = (svd.u.as_ref(), svd.v_t.as_ref()) else {
        return Err(StatError::ComputationError(
            "SVD decomposition failed to compute singular vectors".into(),
        ));
    };

    let mut rank = 0usize;
    let r = svals.len();
    let mut s_inv = DVector::<f64>::zeros(r);
    for i in 0..r {
        if svals[i] > tol {
            s_inv[i] = 1.0 / svals[i];
            rank += 1;
        }
    }

    // beta = D^{-1} * V * S^+ * U^T * yw
    let ut_y = u.transpose() * &yw;
    let mut scaled = DVector::<f64>::zeros(r);
    for i in 0..r {
        scaled[i] = s_inv[i] * ut_y[i];
    }
    let mut beta = v_t.transpose() * &scaled;
    for j in 0..p {
        beta[j] /= col_norms[j];
    }

    // (X^T W X)^+ = D^{-1} * V * diag(s_inv^2) * V^T * D^{-1}
    let mut xtx_inv = DMatrix::<f64>::zeros(p, p);
    for k in 0..r {
        if s_inv[k] == 0.0 {
            continue;
        }
        let s2 = s_inv[k] * s_inv[k];
        for i in 0..p {
            let v_ik = v_t[(k, i)] / col_norms[i];
            for j in i..p {
                let add = s2 * v_ik * (v_t[(k, j)] / col_norms[j]);
                xtx_inv[(i, j)] += add;
                if i != j {
                    xtx_inv[(j, i)] += add;
                }
            }
        }
    }

    // Detect aliased columns: zero norm in active right singular vectors V_r
    let mut aliased = vec![false; p];
    if rank < p {
        for (j, slot) in aliased.iter_mut().enumerate().take(p) {
            let mut active_norm2 = 0.0;
            for k in 0..r {
                if s_inv[k] > 0.0 {
                    active_norm2 += v_t[(k, j)] * v_t[(k, j)];
                }
            }
            if active_norm2 < 1e-10 {
                *slot = true;
            }
        }
    }

    // Hat diagonal h_ii = sum_{k: active} u_{ik}^2
    let mut leverage = vec![0.0_f64; n];
    for (i, slot) in leverage.iter_mut().enumerate().take(n) {
        let mut h = 0.0;
        for k in 0..r {
            if s_inv[k] > 0.0 {
                h += u[(i, k)] * u[(i, k)];
            }
        }
        *slot = h.clamp(0.0, 1.0);
    }

    let fitted = x * &beta;
    let residuals = y - &fitted;
    let mut rss = 0.0_f64;
    let mut tss = 0.0_f64;
    let y_bar = y_wsum / w_sum;
    for i in 0..n {
        let wi = weights[i].max(0.0);
        rss += wi * residuals[i] * residuals[i];
        if has_intercept {
            let dy = y[i] - y_bar;
            tss += wi * dy * dy;
        } else {
            tss += wi * y[i] * y[i];
        }
    }

    let df_resid = (w_sum - (rank as f64)).max(0.0);
    let mse = if df_resid > 0.0 {
        rss / df_resid
    } else {
        f64::NAN
    };
    let rmse = if mse.is_finite() && mse >= 0.0 {
        mse.sqrt()
    } else {
        f64::NAN
    };

    let cov_beta = match robust_se {
        RobustSeType::None => {
            if mse.is_finite() {
                &xtx_inv * mse
            } else {
                DMatrix::<f64>::from_element(p, p, f64::NAN)
            }
        }
        _ => {
            let mut meat = DMatrix::<f64>::zeros(p, p);
            for i in 0..n {
                let wi = weights[i].max(0.0);
                if wi <= 0.0 {
                    continue;
                }
                let hi = leverage[i].min(1.0 - 1e-10);
                let factor = match robust_se {
                    RobustSeType::Hc0 => 1.0,
                    RobustSeType::Hc1 => {
                        if w_sum > (rank as f64) {
                            w_sum / (w_sum - (rank as f64))
                        } else {
                            1.0
                        }
                    }
                    RobustSeType::Hc2 => 1.0 / (1.0 - hi),
                    RobustSeType::Hc3 => 1.0 / ((1.0 - hi) * (1.0 - hi)),
                    RobustSeType::None => 1.0,
                };
                let e2 = wi * wi * residuals[i] * residuals[i] * factor;
                for a in 0..p {
                    let xa = x[(i, a)];
                    for b in a..p {
                        let add = e2 * xa * x[(i, b)];
                        meat[(a, b)] += add;
                        if a != b {
                            meat[(b, a)] += add;
                        }
                    }
                }
            }
            &xtx_inv * meat * &xtx_inv
        }
    };

    let se = DVector::<f64>::from_fn(p, |i, _| {
        let v = cov_beta[(i, i)];
        if v.is_finite() && v >= 0.0 && !aliased[i] {
            v.sqrt()
        } else {
            f64::NAN
        }
    });

    Ok(WlsSolution {
        beta,
        xtx_inv,
        cov_beta,
        se,
        fitted,
        residuals,
        leverage,
        rss,
        tss,
        weight_sum: w_sum,
        rank,
        df_resid,
        mse,
        rmse,
        aliased,
        singular_values: svals.iter().copied().collect(),
    })
}

/// Computes Moore-Penrose pseudoinverse of a symmetric matrix via SVD.
pub fn symmetric_pinv(m: &DMatrix<f64>, tol_factor: f64) -> Option<DMatrix<f64>> {
    let n = m.nrows();
    if n == 0 || m.ncols() != n {
        return None;
    }
    let svd = m.clone().svd(true, true);
    let u = svd.u?;
    let v_t = svd.v_t?;
    let s_max = svd.singular_values.iter().copied().fold(0.0_f64, f64::max);
    let tol = (n as f64) * tol_factor * s_max.max(1e-12);
    let mut inv = DMatrix::<f64>::zeros(n, n);
    for (k, &s) in svd.singular_values.iter().enumerate() {
        if s > tol {
            let s_inv = 1.0 / s;
            for i in 0..n {
                for j in 0..n {
                    inv[(i, j)] += v_t[(k, i)] * s_inv * u[(j, k)];
                }
            }
        }
    }
    Some(inv)
}

/// Computes effective numerical rank of matrix `m`.
pub fn matrix_rank(m: &DMatrix<f64>) -> usize {
    if m.nrows() == 0 || m.ncols() == 0 {
        return 0;
    }
    let svd = m.clone().svd(false, false);
    let s_max = svd.singular_values.iter().copied().fold(0.0_f64, f64::max);
    let tol = (m.nrows().max(m.ncols()) as f64) * 1e-11 * s_max.max(1.0);
    svd.singular_values.iter().filter(|&&s| s > tol).count()
}

/// Safe inverse returning Cholesky inverse when SPD or SVD pseudoinverse otherwise.
pub fn safe_inverse_spd(m: &DMatrix<f64>) -> Option<DMatrix<f64>> {
    if let Some(chol) = m.clone().cholesky() {
        return Some(chol.inverse());
    }
    symmetric_pinv(m, 1e-10)
}

/// Computes matrix log-determinant $\ln|M|$ via Cholesky or eigenvalue sum.
pub fn safe_log_det_spd(m: &DMatrix<f64>) -> Option<f64> {
    if let Some(chol) = m.clone().cholesky() {
        let l = chol.l();
        let mut ld = 0.0;
        for i in 0..l.nrows() {
            let d = l[(i, i)];
            if d <= 0.0 {
                return None;
            }
            ld += 2.0 * d.ln();
        }
        return Some(ld);
    }
    let eig = m.clone().symmetric_eigen();
    let mut ld = 0.0;
    for &ev in eig.eigenvalues.iter() {
        if ev <= 1e-14 {
            return None;
        }
        ld += ev.ln();
    }
    Some(ld)
}

// ---------------------------------------------------------------------------
// Sum of Squares Type & Observed Power (Non-Central F approximation)
// ---------------------------------------------------------------------------

/// Sum-of-squares decomposition type matching IBM SPSS GLM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SsType {
    /// Type I (sequential).
    TypeI,
    /// Type II (hierarchical).
    TypeII,
    /// Type III (partial / unweighted marginal — SPSS default).
    TypeIII,
    /// Type IV (balanced available-cell marginal).
    TypeIV,
}

impl SsType {
    /// Parses a string or integer parameter into [`SsType`].
    pub fn from_param(s: Option<&str>, i: Option<i64>) -> Self {
        if let Some(v) = i {
            return match v {
                1 => SsType::TypeI,
                2 => SsType::TypeII,
                4 => SsType::TypeIV,
                _ => SsType::TypeIII,
            };
        }
        match s.map(|v| v.to_ascii_lowercase()).as_deref() {
            Some("type1") | Some("type_i") | Some("i") | Some("1") => SsType::TypeI,
            Some("type2") | Some("type_ii") | Some("ii") | Some("2") => SsType::TypeII,
            Some("type4") | Some("type_iv") | Some("iv") | Some("4") => SsType::TypeIV,
            _ => SsType::TypeIII,
        }
    }
}

/// Approximates observed power $P(F'_{df_1, df_2, \lambda} > F_{1-\alpha; df_1, df_2})$
/// via Patnaik's two-moment scaled central $F$ approximation (pure Rust).
pub fn observed_power_f(f_obs: f64, df1: f64, df2: f64, alpha: f64) -> f64 {
    if !f_obs.is_finite() || df1 <= 0.0 || df2 <= 0.0 || alpha <= 0.0 || alpha >= 1.0 {
        return f64::NAN;
    }
    let lambda = (f_obs.max(0.0)) * df1;
    let f_crit = f_inv_cdf(1.0 - alpha, df1, df2);
    if !f_crit.is_finite() {
        return f64::NAN;
    }
    if lambda <= 1e-12 {
        return alpha;
    }
    // Patnaik's scaled central F: F' ~ c * F(df1_eff, df2)
    let c = (df1 + 2.0 * lambda) / (df1 + lambda);
    let df1_eff = ((df1 + lambda) * (df1 + lambda)) / (df1 + 2.0 * lambda);
    f_upper_p(f_crit / c, df1_eff, df2).clamp(0.0, 1.0)
}

/// Computes the exact quadratic hypothesis sum of squares:
/// $SS_H = (L \hat{\beta})^T [L (X^T W X)^+ L^T]^+ (L \hat{\beta})$
/// along with hypothesis degrees of freedom (rank of $L (X^T W X)^+ L^T$).
pub fn hypothesis_ss(
    beta: &DVector<f64>,
    xtx_inv: &DMatrix<f64>,
    l_mat: &DMatrix<f64>,
) -> (f64, usize) {
    let lb = l_mat * beta;
    let mid = l_mat * xtx_inv * l_mat.transpose();
    let df_h = matrix_rank(&mid);
    if df_h == 0 {
        return (0.0, 0);
    }
    let Some(mid_inv) = symmetric_pinv(&mid, 1e-10) else {
        return (0.0, 0);
    };
    let q = (lb.transpose() * mid_inv * lb)[(0, 0)];
    (q.max(0.0), df_h)
}

// ---------------------------------------------------------------------------
// Design Matrix Builder (Factors + Covariates + Interactions)
// ---------------------------------------------------------------------------

/// Encoding scheme for categorical factors in a design matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodingScheme {
    /// Reference / indicator coding (last level = 0, matches SPSS Parameter Estimates).
    ReferenceLast,
    /// Sum-to-zero / deviation coding (last level = -1, matches SPSS Type III SS).
    EffectsSumZero,
}

/// A parsed factor column with sorted distinct levels.
#[derive(Debug, Clone)]
pub struct FactorLevelInfo {
    /// Factor variable name.
    pub name: String,
    /// Sorted display labels for each distinct level (`0..num_levels`).
    pub levels: Vec<String>,
    /// Row index -> level index (`0..levels.len()`) for the subset rows.
    pub row_codes: Vec<usize>,
}

/// A model term (e.g. `Intercept`, `A`, `B`, `A*B`, `cov`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelTerm {
    /// Display name (e.g. `"(Intercept)"`, `"A"`, `"A * B"`).
    pub name: String,
    /// Variable names making up this term (empty for intercept).
    pub components: Vec<String>,
}

impl ModelTerm {
    /// `true` if `self` is strictly contained within `other` (for Type II hierarchy).
    pub fn is_contained_in(&self, other: &ModelTerm) -> bool {
        if self.components.is_empty() || other.components.len() <= self.components.len() {
            return false;
        }
        self.components.iter().all(|c| other.components.contains(c))
    }
}

/// Constructed design matrix along with term-to-column mapping.
#[derive(Debug, Clone)]
pub struct BuiltDesignMatrix {
    /// Numeric matrix (`n_rows x n_cols`).
    pub x: DMatrix<f64>,
    /// Human-readable column labels (matching SPSS parameter labels).
    pub col_labels: Vec<String>,
    /// Ordered model terms.
    pub terms: Vec<ModelTerm>,
    /// Column indices belonging to each term (parallel to `terms`).
    pub term_col_indices: Vec<Vec<usize>>,
}

/// Extracts listwise valid rows for GLM modeling: returns
/// `(row_indices, y_vals, weights, factors, covariates)`.
#[allow(clippy::type_complexity)]
pub fn extract_glm_data(
    dataset: &Dataset,
    dep_var: &str,
    factors: &[String],
    covariates: &[String],
    weights_full: &[f64],
    split_rows: &[usize],
    inc_um: bool,
) -> StatResult<(
    Vec<usize>,
    Vec<f64>,
    Vec<f64>,
    Vec<FactorLevelInfo>,
    IndexMap<String, Vec<f64>>,
)> {
    let y_col = dataset.extract_valid_f64(dep_var, inc_um, false)?;
    let mut fac_cols = Vec::with_capacity(factors.len());
    for f in factors {
        fac_cols.push(extract_category_column(dataset, f, inc_um)?);
    }
    let mut cov_cols = Vec::with_capacity(covariates.len());
    for c in covariates {
        cov_cols.push(dataset.extract_valid_f64(c, inc_um, false)?);
    }

    let mut kept_rows = Vec::new();
    let mut y_vals = Vec::new();
    let mut ws = Vec::new();
    let mut raw_fac_keys: Vec<Vec<(CategorySortKey, String)>> = vec![Vec::new(); factors.len()];
    let mut cov_map: IndexMap<String, Vec<f64>> =
        covariates.iter().map(|c| (c.clone(), Vec::new())).collect();

    for &r in split_rows {
        let w = weights_full.get(r).copied().unwrap_or(0.0);
        if w <= 0.0 {
            continue;
        }
        let Some(Some(yv)) = y_col.get(r) else {
            continue;
        };
        if !yv.is_finite() {
            continue;
        }
        let mut ok = true;
        for fc in &fac_cols {
            if fc.get(r).and_then(|x| x.as_ref()).is_none() {
                ok = false;
                break;
            }
        }
        if !ok {
            continue;
        }
        for cc in &cov_cols {
            match cc.get(r).and_then(|x| *x) {
                Some(v) if v.is_finite() => {}
                _ => {
                    ok = false;
                    break;
                }
            }
        }
        if !ok {
            continue;
        }
        kept_rows.push(r);
        y_vals.push(*yv);
        ws.push(w);
        for (fi, fc) in fac_cols.iter().enumerate() {
            if let Some(Some(pair)) = fc.get(r) {
                raw_fac_keys[fi].push(pair.clone());
            }
        }
        for (ci, c_name) in covariates.iter().enumerate() {
            if let Some(Some(v)) = cov_cols[ci].get(r) {
                if let Some(slot) = cov_map.get_mut(c_name) {
                    slot.push(*v);
                }
            }
        }
    }

    let mut factor_infos = Vec::with_capacity(factors.len());
    for (fi, f_name) in factors.iter().enumerate() {
        let mut distinct: IndexMap<CategorySortKey, String> = IndexMap::new();
        for (k, lbl) in &raw_fac_keys[fi] {
            distinct.entry(k.clone()).or_insert_with(|| lbl.clone());
        }
        let mut sorted: Vec<(CategorySortKey, String)> = distinct.into_iter().collect();
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        let levels: Vec<String> = sorted.iter().map(|(_, l)| l.clone()).collect();
        let row_codes: Vec<usize> = raw_fac_keys[fi]
            .iter()
            .map(|(k, _)| sorted.iter().position(|(sk, _)| sk == k).unwrap_or(0))
            .collect();
        factor_infos.push(FactorLevelInfo {
            name: f_name.clone(),
            levels,
            row_codes,
        });
    }

    Ok((kept_rows, y_vals, ws, factor_infos, cov_map))
}

/// Generates full-factorial model terms (main effects + all factor interactions + covariate main effects).
pub fn build_full_factorial_terms(
    factors: &[String],
    covariates: &[String],
    include_intercept: bool,
) -> Vec<ModelTerm> {
    let mut terms = Vec::new();
    if include_intercept {
        terms.push(ModelTerm {
            name: "Intercept".into(),
            components: Vec::new(),
        });
    }
    // Covariate main effects
    for c in covariates {
        terms.push(ModelTerm {
            name: c.clone(),
            components: vec![c.clone()],
        });
    }
    // All non-empty subsets of factors ordered by interaction degree
    let k = factors.len().min(5);
    for deg in 1..=k {
        let mut idx = Vec::new();
        combine_indices(k, deg, 0, &mut idx, &mut |chosen| {
            let comps: Vec<String> = chosen.iter().map(|&i| factors[i].clone()).collect();
            let name = comps.join(" * ");
            terms.push(ModelTerm {
                name,
                components: comps,
            });
        });
    }
    terms
}

fn combine_indices<F: FnMut(&[usize])>(
    n: usize,
    k: usize,
    start: usize,
    cur: &mut Vec<usize>,
    cb: &mut F,
) {
    if cur.len() == k {
        cb(cur);
        return;
    }
    for i in start..n {
        cur.push(i);
        combine_indices(n, k, i + 1, cur, cb);
        cur.pop();
    }
}

/// Parses custom terms like `["A", "B", "A*B"]` into [`ModelTerm`]s.
pub fn parse_custom_terms(raw_terms: &[String], include_intercept: bool) -> Vec<ModelTerm> {
    let mut terms = Vec::new();
    if include_intercept {
        terms.push(ModelTerm {
            name: "Intercept".into(),
            components: Vec::new(),
        });
    }
    for raw in raw_terms {
        let comps: Vec<String> = raw
            .split('*')
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("INTERCEPT"))
            .map(str::to_string)
            .collect();
        if !comps.is_empty() {
            terms.push(ModelTerm {
                name: comps.join(" * "),
                components: comps,
            });
        }
    }
    terms
}

/// Encodes one factor level under the selected [`CodingScheme`].
fn factor_contrast_columns(
    info: &FactorLevelInfo,
    coding: CodingScheme,
) -> Vec<(String, Vec<f64>)> {
    let l = info.levels.len();
    if l < 2 {
        return Vec::new();
    }
    let n = info.row_codes.len();
    let mut cols = Vec::with_capacity(l - 1);
    for lev in 0..(l - 1) {
        let lbl = format!("[{}={}]", info.name, info.levels[lev]);
        let mut vals = vec![0.0_f64; n];
        for (i, &code) in info.row_codes.iter().enumerate() {
            vals[i] = match coding {
                CodingScheme::ReferenceLast => {
                    if code == lev {
                        1.0
                    } else {
                        0.0
                    }
                }
                CodingScheme::EffectsSumZero => {
                    if code == lev {
                        1.0
                    } else if code == l - 1 {
                        -1.0
                    } else {
                        0.0
                    }
                }
            };
        }
        cols.push((lbl, vals));
    }
    cols
}

/// Builds a full design matrix for `terms` using `coding`.
pub fn build_design_matrix(
    n_rows: usize,
    terms: &[ModelTerm],
    factors: &[FactorLevelInfo],
    covariates: &IndexMap<String, Vec<f64>>,
    coding: CodingScheme,
) -> BuiltDesignMatrix {
    let mut columns: Vec<Vec<f64>> = Vec::new();
    let mut col_labels: Vec<String> = Vec::new();
    let mut term_col_indices: Vec<Vec<usize>> = Vec::with_capacity(terms.len());

    let fac_map: IndexMap<&str, &FactorLevelInfo> =
        factors.iter().map(|f| (f.name.as_str(), f)).collect();

    for term in terms {
        let mut indices = Vec::new();
        if term.components.is_empty() {
            indices.push(columns.len());
            columns.push(vec![1.0; n_rows]);
            col_labels.push("(Intercept)".into());
            term_col_indices.push(indices);
            continue;
        }

        // Build product basis across all components of this term
        let mut current: Vec<(String, Vec<f64>)> = vec![(String::new(), vec![1.0; n_rows])];
        for comp in &term.components {
            let basis = if let Some(fi) = fac_map.get(comp.as_str()) {
                factor_contrast_columns(fi, coding)
            } else if let Some(cov_vals) = covariates.get(comp) {
                vec![(comp.clone(), cov_vals.clone())]
            } else {
                Vec::new()
            };
            if basis.is_empty() {
                current.clear();
                break;
            }
            let mut next = Vec::with_capacity(current.len() * basis.len());
            for (l_prev, v_prev) in &current {
                for (l_new, v_new) in &basis {
                    let lbl = if l_prev.is_empty() {
                        l_new.clone()
                    } else {
                        format!("{l_prev} * {l_new}")
                    };
                    let prod: Vec<f64> = v_prev.iter().zip(v_new).map(|(&a, &b)| a * b).collect();
                    next.push((lbl, prod));
                }
            }
            current = next;
        }

        for (lbl, vals) in current {
            indices.push(columns.len());
            columns.push(vals);
            col_labels.push(lbl);
        }
        term_col_indices.push(indices);
    }

    let n_cols = columns.len();
    let mut x = DMatrix::<f64>::zeros(n_rows, n_cols);
    for (j, col) in columns.iter().enumerate() {
        for (i, &val) in col.iter().enumerate() {
            x[(i, j)] = val;
        }
    }

    BuiltDesignMatrix {
        x,
        col_labels,
        terms: terms.to_vec(),
        term_col_indices,
    }
}

/// Computes `(SS, df)` for every term in `design` according to `ss_type`.
/// For `TypeIII`/`TypeIV` SPSS parity, `design` should be built with [`CodingScheme::EffectsSumZero`].
pub fn compute_term_sums_of_squares(
    design: &BuiltDesignMatrix,
    y: &DVector<f64>,
    weights: &[f64],
    full_sol: &WlsSolution,
    ss_type: SsType,
) -> Vec<(String, f64, usize)> {
    let n = design.x.nrows();
    let p_full = design.x.ncols();
    let has_intercept = design.terms.iter().any(|t| t.components.is_empty());
    let mut out = Vec::with_capacity(design.terms.len());

    let sub_rss = |keep_cols: &[usize]| -> (f64, usize) {
        if keep_cols.is_empty() {
            let rss0: f64 = y
                .iter()
                .zip(weights)
                .map(|(&yi, &wi)| wi.max(0.0) * yi * yi)
                .sum();
            return (rss0, 0);
        }
        let mut x_sub = DMatrix::<f64>::zeros(n, keep_cols.len());
        for (new_j, &old_j) in keep_cols.iter().enumerate() {
            for i in 0..n {
                x_sub[(i, new_j)] = design.x[(i, old_j)];
            }
        }
        match solve_wls_svd(&x_sub, y, weights, has_intercept, RobustSeType::None) {
            Ok(sol) => (sol.rss, sol.rank),
            Err(_) => (f64::NAN, 0),
        }
    };

    for (ti, term) in design.terms.iter().enumerate() {
        let cols = &design.term_col_indices[ti];
        if cols.is_empty() {
            out.push((term.name.clone(), 0.0, 0));
            continue;
        }
        match ss_type {
            SsType::TypeI => {
                let mut prev_cols = Vec::new();
                for prev in design.term_col_indices.iter().take(ti) {
                    prev_cols.extend_from_slice(prev);
                }
                let mut with_cols = prev_cols.clone();
                with_cols.extend_from_slice(cols);
                let (rss_prev, r_prev) = sub_rss(&prev_cols);
                let (rss_with, r_with) = sub_rss(&with_cols);
                let ss = (rss_prev - rss_with).max(0.0);
                let df = r_with.saturating_sub(r_prev);
                out.push((term.name.clone(), ss, df));
            }
            SsType::TypeII => {
                // Exclude term and all higher-order terms strictly containing it
                let mut base_cols = Vec::new();
                for (tj, other) in design.terms.iter().enumerate() {
                    if tj == ti || term.is_contained_in(other) {
                        continue;
                    }
                    base_cols.extend_from_slice(&design.term_col_indices[tj]);
                }
                let mut with_cols = base_cols.clone();
                with_cols.extend_from_slice(cols);
                let (rss_base, r_base) = sub_rss(&base_cols);
                let (rss_with, r_with) = sub_rss(&with_cols);
                let ss = (rss_base - rss_with).max(0.0);
                let df = r_with.saturating_sub(r_base);
                out.push((term.name.clone(), ss, df));
            }
            SsType::TypeIII | SsType::TypeIV => {
                // Exact estimable hypothesis contrast: L selects this term's columns in EffectsSumZero
                let mut l_mat = DMatrix::<f64>::zeros(cols.len(), p_full);
                for (ri, &ci) in cols.iter().enumerate() {
                    l_mat[(ri, ci)] = 1.0;
                }
                let (ss, df) = hypothesis_ss(&full_sol.beta, &full_sol.xtx_inv, &l_mat);
                out.push((term.name.clone(), ss, df));
            }
        }
    }

    out
}

// ---------------------------------------------------------------------------
// Optimizers: Nelder-Mead Simplex & Levenberg-Marquardt
// ---------------------------------------------------------------------------

/// Nelder-Mead derivative-free minimization (for profiled REML/ML likelihoods).
pub fn nelder_mead<F: FnMut(&[f64]) -> f64>(
    mut f: F,
    x0: &[f64],
    max_iter: usize,
    tol: f64,
) -> (Vec<f64>, f64, usize) {
    let n = x0.len();
    if n == 0 {
        let v = f(&[]);
        return (Vec::new(), v, 0);
    }

    let mut simplex: Vec<(Vec<f64>, f64)> = Vec::with_capacity(n + 1);
    simplex.push((x0.to_vec(), f(x0)));
    for i in 0..n {
        let mut pt = x0.to_vec();
        let step = if pt[i].abs() > 1e-4 {
            0.25 * pt[i].abs()
        } else {
            0.5
        };
        pt[i] += step;
        let val = f(&pt);
        simplex.push((pt, val));
    }

    let mut iters = 0usize;
    for iter in 0..max_iter {
        iters = iter + 1;
        simplex.sort_by(|a, b| a.1.total_cmp(&b.1));
        let f_best = simplex[0].1;
        let f_worst = simplex[n].1;
        let f_second = simplex[n - 1].1;
        if (f_worst - f_best).abs() <= tol * (1.0 + f_best.abs()) {
            break;
        }

        // Centroid of best n points
        let mut centroid = vec![0.0_f64; n];
        for (pt, _) in simplex.iter().take(n) {
            for j in 0..n {
                centroid[j] += pt[j];
            }
        }
        for c in &mut centroid {
            *c /= n as f64;
        }

        let worst = &simplex[n].0;
        // Reflection (alpha = 1.0)
        let xr: Vec<f64> = (0..n)
            .map(|j| centroid[j] + (centroid[j] - worst[j]))
            .collect();
        let fr = f(&xr);

        if fr >= f_best && fr < f_second {
            simplex[n] = (xr, fr);
        } else if fr < f_best {
            // Expansion (gamma = 2.0)
            let xe: Vec<f64> = (0..n)
                .map(|j| centroid[j] + 2.0 * (xr[j] - centroid[j]))
                .collect();
            let fe = f(&xe);
            if fe < fr {
                simplex[n] = (xe, fe);
            } else {
                simplex[n] = (xr, fr);
            }
        } else {
            // Contraction (rho = 0.5)
            let xc: Vec<f64> = if fr < f_worst {
                (0..n)
                    .map(|j| centroid[j] + 0.5 * (xr[j] - centroid[j]))
                    .collect()
            } else {
                (0..n)
                    .map(|j| centroid[j] + 0.5 * (worst[j] - centroid[j]))
                    .collect()
            };
            let fc = f(&xc);
            if fc < fr.min(f_worst) {
                simplex[n] = (xc, fc);
            } else {
                // Shrink toward best
                let best_pt = simplex[0].0.clone();
                for slot in simplex.iter_mut().skip(1) {
                    for j in 0..n {
                        slot.0[j] = best_pt[j] + 0.5 * (slot.0[j] - best_pt[j]);
                    }
                    slot.1 = f(&slot.0);
                }
            }
        }
    }

    simplex.sort_by(|a, b| a.1.total_cmp(&b.1));
    (simplex[0].0.clone(), simplex[0].1, iters)
}

/// Output of [`levenberg_marquardt`].
#[derive(Debug, Clone)]
pub struct LmResult {
    /// Converged parameter vector.
    pub params: Vec<f64>,
    /// Final residual vector `y - f(params)`.
    pub residuals: Vec<f64>,
    /// Final residual sum of squares.
    pub rss: f64,
    /// Jacobian evaluated at final `params`.
    pub jacobian: DMatrix<f64>,
    /// Iterations executed.
    pub iterations: usize,
    /// Whether convergence criteria were satisfied.
    pub converged: bool,
    /// RSS trace per iteration.
    pub rss_history: Vec<f64>,
}

/// Pure-Rust Levenberg-Marquardt nonlinear least-squares solver with central
/// finite-difference Jacobian and optional box-constraint projection.
pub fn levenberg_marquardt<F>(
    eval_fn: F,
    y: &[f64],
    initial: &[f64],
    lower: &[Option<f64>],
    upper: &[Option<f64>],
    max_iter: usize,
    tol: f64,
) -> LmResult
where
    F: Fn(&[f64]) -> Option<Vec<f64>>,
{
    let n = y.len();
    let p = initial.len();
    let project = |theta: &mut [f64]| {
        for (j, val) in theta.iter_mut().enumerate().take(p) {
            if let Some(lo) = lower.get(j).and_then(|x| *x) {
                if *val < lo {
                    *val = lo;
                }
            }
            if let Some(hi) = upper.get(j).and_then(|x| *x) {
                if *val > hi {
                    *val = hi;
                }
            }
        }
    };

    let mut params = initial.to_vec();
    project(&mut params);
    let mut f_cur = eval_fn(&params).unwrap_or_else(|| vec![0.0; n]);
    let mut res: Vec<f64> = y.iter().zip(&f_cur).map(|(&yi, &fi)| yi - fi).collect();
    let mut rss: f64 = res.iter().map(|r| r * r).sum();
    let mut lambda = 1e-3_f64;
    let mut converged = false;
    let mut rss_history = vec![rss];
    let mut jac = DMatrix::<f64>::zeros(n, p);
    let mut iters = 0usize;

    for iter in 0..max_iter {
        iters = iter + 1;
        // Central finite-difference Jacobian J_{ij} = df_i / dtheta_j
        for j in 0..p {
            let h = 1e-6 * params[j].abs().max(1.0);
            let mut p_plus = params.clone();
            let mut p_minus = params.clone();
            p_plus[j] += h;
            p_minus[j] -= h;
            project(&mut p_plus);
            project(&mut p_minus);
            let denom = (p_plus[j] - p_minus[j]).max(1e-12);
            let fp = eval_fn(&p_plus).unwrap_or_else(|| f_cur.clone());
            let fm = eval_fn(&p_minus).unwrap_or_else(|| f_cur.clone());
            for i in 0..n {
                jac[(i, j)] = (fp[i] - fm[i]) / denom;
            }
        }

        let r_vec = DVector::from_row_slice(&res);
        let jtj = jac.transpose() * &jac;
        let g = jac.transpose() * &r_vec;

        let mut accepted = false;
        for _ in 0..16 {
            let mut h_mat = jtj.clone();
            for j in 0..p {
                let diag = h_mat[(j, j)].abs().max(1e-6);
                h_mat[(j, j)] += lambda * diag;
            }
            let Some(inv) = safe_inverse_spd(&h_mat) else {
                lambda *= 10.0;
                continue;
            };
            let delta = inv * &g;
            let mut cand = params.clone();
            for j in 0..p {
                cand[j] += delta[j];
            }
            project(&mut cand);
            let Some(f_cand) = eval_fn(&cand) else {
                lambda *= 10.0;
                continue;
            };
            if f_cand.iter().any(|v| !v.is_finite()) {
                lambda *= 10.0;
                continue;
            }
            let res_cand: Vec<f64> = y.iter().zip(&f_cand).map(|(&yi, &fi)| yi - fi).collect();
            let rss_cand: f64 = res_cand.iter().map(|r| r * r).sum();
            if rss_cand.is_finite() && rss_cand <= rss {
                let rel_change = (rss - rss_cand) / rss.max(1e-12);
                let step_norm = delta.iter().map(|d| d * d).sum::<f64>().sqrt();
                params = cand;
                f_cur = f_cand;
                res = res_cand;
                rss = rss_cand;
                rss_history.push(rss);
                lambda = (lambda * 0.3).max(1e-12);
                accepted = true;
                if rel_change < tol
                    || step_norm < tol * (1.0 + params.iter().map(|x| x.abs()).sum::<f64>())
                {
                    converged = true;
                }
                break;
            } else {
                lambda = (lambda * 5.0).min(1e12);
            }
        }
        if converged || !accepted {
            break;
        }
    }

    LmResult {
        params,
        residuals: res,
        rss,
        jacobian: jac,
        iterations: iters,
        converged,
        rss_history,
    }
}

// ---------------------------------------------------------------------------
// Safe Dataset Column Saving Helpers
// ---------------------------------------------------------------------------

/// Generates a unique SPSS variable name starting from `prefix` (e.g. `PRE_1`, `PRE_2`).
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
    meta.measure = MeasureLevel::Scale;
    let series = Series::new(name.clone().into(), &full);
    dataset.add_variable(series, meta)?;
    Ok(name)
}

/// Critical $z_{1 - \alpha/2}$ value helper.
pub fn z_crit(conf_level: f64) -> f64 {
    normal_inv_cdf(0.5 + 0.5 * conf_level.clamp(0.5, 0.9999))
}
