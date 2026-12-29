//! Curve Estimation (11 SPSS models) and Partial Least Squares Regression (`stat-glm`):
//!
//! - `glm.curve_estimation`
//! - `glm.pls` (SIMPLS / NIPALS algorithm with VIP & variance explained)

use nalgebra::{DMatrix, DVector};
use serde_json::json;
use stat_base::common::{
    cell_int, cell_num, cell_opt_num, cell_opt_p, check_cancelled, extract_listwise_matrix,
    extract_weights, f_upper_p, include_user_missing, partition_dataset, require_numeric_vars,
    title_with_split,
};
use stat_core::prelude::{
    CellValue, ChartSpec, ChartType, Dataset, ExecutionContext, OutputItem, PivotTable,
    ProcedureCategory, ProcedureMetadata, ProcedureOutput, ProcedureParams, StatError, StatResult,
    StatisticalProcedure, TableStylePreset,
};
use uuid::Uuid;

use crate::linalg::{save_numeric_column, solve_wls_svd, RobustSeType};

/// All 11 curve estimation models supported by SPSS `CURVEFIT`.
pub const CURVE_MODELS: [&str; 11] = [
    "linear",
    "logarithmic",
    "inverse",
    "quadratic",
    "cubic",
    "compound",
    "power",
    "s",
    "growth",
    "exponential",
    "logistic",
];

// ===========================================================================
// 1. glm.curve_estimation
// ===========================================================================

/// SPSS `CURVEFIT` procedure supporting all 11 classic curve families.
pub struct CurveEstimationProcedure;

impl StatisticalProcedure for CurveEstimationProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "glm.curve_estimation".into(),
            name: "Curve Estimation".into(),
            category: ProcedureCategory::Regression,
            description: "Fits up to 11 parametric curve models (Linear, Log, Inverse, Quadratic, Cubic, Compound, Power, S, Growth, Exponential, Logistic).".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let dep = params.require_string("dependent_var")?;
        let indep = params.require_string("independent_var")?;
        dataset.require_numeric(dep)?;
        dataset.require_numeric(indep)?;
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let dep_var = params.require_string("dependent_var")?.to_string();
        let indep_var = params.require_string("independent_var")?.to_string();
        let models: Vec<String> = params
            .get_string_list("models")
            .filter(|l| !l.is_empty())
            .map(|l| l.iter().map(|s| s.to_ascii_lowercase()).collect())
            .unwrap_or_else(|| vec!["linear".into(), "quadratic".into(), "exponential".into()]);
        let upper_bound = params.get_f64("upper_bound");
        let save_pred = params.get_bool("save_predicted").unwrap_or(false);
        let inc_um = include_user_missing(ctx);

        let y_col = dataset.extract_valid_f64(&dep_var, inc_um, false)?;
        let x_col = dataset.extract_valid_f64(&indep_var, inc_um, false)?;
        let partitions = partition_dataset(dataset)?;
        let weights_full = extract_weights(dataset)?;

        let mut output = ProcedureOutput::new("glm.curve_estimation", "Curve Estimation");
        output.push_item(OutputItem::Title(format!(
            "Curve Estimation: {dep_var} vs {indep_var}"
        )));

        for split in &partitions {
            check_cancelled(ctx)?;
            let mut valid_rows = Vec::new();
            let mut xs = Vec::new();
            let mut ys = Vec::new();
            let mut ws = Vec::new();
            for &r in &split.row_indices {
                let w = weights_full.get(r).copied().unwrap_or(0.0);
                if w <= 0.0 {
                    continue;
                }
                if let (Some(Some(x)), Some(Some(y))) = (x_col.get(r), y_col.get(r)) {
                    if x.is_finite() && y.is_finite() {
                        valid_rows.push(r);
                        xs.push(*x);
                        ys.push(*y);
                        ws.push(w);
                    }
                }
            }
            if xs.len() < 4 {
                output.push_item(OutputItem::Warning(
                    "Insufficient valid cases for Curve Estimation.".into(),
                ));
                continue;
            }

            let mut row_labels = Vec::new();
            let mut mat = Vec::new();
            let mut chart_curves = Vec::new();
            let max_y = ys.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let logistic_u = upper_bound.unwrap_or_else(|| (max_y.abs() * 1.25).max(1.0));

            for m_name in &models {
                match fit_single_curve(m_name, &xs, &ys, &ws, logistic_u) {
                    Ok(fit) => {
                        row_labels.push(m_name.to_uppercase());
                        mat.push(vec![
                            cell_num(fit.r2, 4),
                            cell_opt_num(fit.f_stat, 3),
                            cell_num(fit.df1, 0),
                            cell_num(fit.df2, 0),
                            cell_opt_p(fit.p_val),
                            cell_num(fit.constant, 5),
                            cell_opt_num(fit.b1, 5),
                            cell_opt_num(fit.b2, 5),
                            cell_opt_num(fit.b3, 5),
                        ]);
                        chart_curves.push(json!({
                            "model": m_name,
                            "r2": fit.r2,
                            "predicted": fit.predicted,
                        }));
                        if save_pred && row_labels.len() == 1 {
                            let _ = save_numeric_column(
                                dataset,
                                "FIT",
                                &format!("Curve Fit ({m_name})"),
                                &valid_rows,
                                &fit.predicted,
                                5,
                            )?;
                        }
                    }
                    Err(msg) => {
                        output.push_item(OutputItem::Warning(format!(
                            "Curve model '{m_name}' skipped: {msg}"
                        )));
                    }
                }
            }

            if !row_labels.is_empty() {
                let mut tbl = PivotTable::new_simple_2d(
                    title_with_split("Model Summary and Parameter Estimates", split),
                    "Equation",
                    row_labels,
                    "Statistics",
                    vec![
                        "R Square".into(),
                        "F".into(),
                        "df1".into(),
                        "df2".into(),
                        "Sig.".into(),
                        "Constant".into(),
                        "b1".into(),
                        "b2".into(),
                        "b3".into(),
                    ],
                    mat,
                )?;
                tbl.style = TableStylePreset::ApaStyle;
                output.push_item(OutputItem::PivotTable(tbl));

                output.push_item(OutputItem::Chart(ChartSpec {
                    id: Uuid::new_v4(),
                    chart_type: ChartType::Line,
                    title: title_with_split(&format!("Curve Fit: {dep_var} vs {indep_var}"), split),
                    subtitle: None,
                    spec_json: json!({
                        "x": xs,
                        "y_observed": ys,
                        "curves": chart_curves,
                    }),
                }));
            }
        }

        Ok(output)
    }
}

struct CurveFitResult {
    r2: f64,
    f_stat: Option<f64>,
    df1: f64,
    df2: f64,
    p_val: Option<f64>,
    constant: f64,
    b1: Option<f64>,
    b2: Option<f64>,
    b3: Option<f64>,
    predicted: Vec<f64>,
}

fn fit_single_curve(
    model: &str,
    xs: &[f64],
    ys: &[f64],
    ws: &[f64],
    logistic_u: f64,
) -> Result<CurveFitResult, String> {
    let n = xs.len();
    let needs_pos_x = matches!(model, "logarithmic" | "power");
    let needs_nz_x = matches!(model, "inverse" | "s");
    let needs_pos_y = matches!(
        model,
        "compound" | "power" | "s" | "growth" | "exponential" | "logistic"
    );

    if needs_pos_x && xs.iter().any(|&x| x <= 0.0) {
        return Err("requires strictly positive X values".into());
    }
    if needs_nz_x && xs.iter().any(|&x| x.abs() <= 1e-15) {
        return Err("requires non-zero X values".into());
    }
    if needs_pos_y && ys.iter().any(|&y| y <= 0.0) {
        return Err("requires strictly positive Y values".into());
    }
    if model == "logistic" && ys.iter().any(|&y| y >= logistic_u) {
        return Err("all Y values must be strictly less than upper_bound".into());
    }

    let y_t = DVector::from_fn(n, |i, _| match model {
        "compound" | "power" | "s" | "growth" | "exponential" => ys[i].ln(),
        "logistic" => (1.0 / ys[i] - 1.0 / logistic_u).max(1e-15).ln(),
        _ => ys[i],
    });

    let p_cols = match model {
        "quadratic" => 3,
        "cubic" => 4,
        _ => 2,
    };
    let mut x_t = DMatrix::<f64>::zeros(n, p_cols);
    for i in 0..n {
        let x = xs[i];
        x_t[(i, 0)] = 1.0;
        match model {
            "logarithmic" | "power" => x_t[(i, 1)] = x.ln(),
            "inverse" | "s" => x_t[(i, 1)] = 1.0 / x,
            "quadratic" => {
                x_t[(i, 1)] = x;
                x_t[(i, 2)] = x * x;
            }
            "cubic" => {
                x_t[(i, 1)] = x;
                x_t[(i, 2)] = x * x;
                x_t[(i, 3)] = x * x * x;
            }
            _ => x_t[(i, 1)] = x,
        }
    }

    let sol = solve_wls_svd(&x_t, &y_t, ws, true, RobustSeType::None).map_err(|e| e.to_string())?;
    let df1 = (sol.rank.saturating_sub(1)) as f64;
    let df2 = sol.df_resid;
    let r2 = ((sol.tss - sol.rss) / sol.tss.max(1e-18)).clamp(0.0, 1.0);
    let f_stat = if df1 > 0.0 && sol.mse.is_finite() && sol.mse > 1e-18 {
        Some(((sol.tss - sol.rss).max(0.0) / df1) / sol.mse)
    } else {
        None
    };
    let p_val = f_stat.map(|f| f_upper_p(f, df1, df2));

    let (constant, b1, b2, b3) = match model {
        "compound" | "exponential" | "power" => (sol.beta[0].exp(), Some(sol.beta[1]), None, None),
        "logistic" => (sol.beta[0].exp(), Some((-sol.beta[1]).exp()), None, None),
        "quadratic" => (sol.beta[0], Some(sol.beta[1]), Some(sol.beta[2]), None),
        "cubic" => (
            sol.beta[0],
            Some(sol.beta[1]),
            Some(sol.beta[2]),
            Some(sol.beta[3]),
        ),
        _ => (sol.beta[0], Some(sol.beta[1]), None, None),
    };

    let predicted: Vec<f64> = sol
        .fitted
        .iter()
        .map(|&yh| match model {
            "compound" | "power" | "s" | "growth" | "exponential" => yh.exp(),
            "logistic" => 1.0 / (1.0 / logistic_u + yh.exp()),
            _ => yh,
        })
        .collect();

    Ok(CurveFitResult {
        r2,
        f_stat,
        df1,
        df2,
        p_val,
        constant,
        b1,
        b2,
        b3,
        predicted,
    })
}

// ===========================================================================
// 2. glm.pls (Partial Least Squares Regression — NIPALS)
// ===========================================================================

/// SPSS Partial Least Squares Regression (`PLS`) using the NIPALS algorithm.
pub struct PlsProcedure;

impl StatisticalProcedure for PlsProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "glm.pls".into(),
            name: "Partial Least Squares Regression".into(),
            category: ProcedureCategory::Regression,
            description: "PLS regression via NIPALS handling collinear predictors with Variance Explained, VIP, loadings, and latent score saving.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let ys = params.require_string_list("dependent_vars", true)?;
        let xs = params.require_string_list("independent_vars", true)?;
        require_numeric_vars(dataset, ys)?;
        require_numeric_vars(dataset, xs)
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let y_vars = params.require_string_list("dependent_vars", true)?.to_vec();
        let x_vars = params
            .require_string_list("independent_vars", true)?
            .to_vec();
        let max_factors = params.get_i64("max_factors").unwrap_or(2).max(1) as usize;
        let save_scores = params.get_bool("save_scores").unwrap_or(false);
        let inc_um = include_user_missing(ctx);

        let mut all_vars = x_vars.clone();
        all_vars.extend(y_vars.clone());
        let mut cols = Vec::with_capacity(all_vars.len());
        for v in &all_vars {
            cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }

        let partitions = partition_dataset(dataset)?;
        let weights_full = extract_weights(dataset)?;

        let mut output = ProcedureOutput::new("glm.pls", "Partial Least Squares Regression");
        output.push_item(OutputItem::Title("Partial Least Squares (PLS)".into()));

        for split in &partitions {
            check_cancelled(ctx)?;
            let mut valid_rows = Vec::new();
            for &r in &split.row_indices {
                if weights_full.get(r).copied().unwrap_or(0.0) <= 0.0 {
                    continue;
                }
                if cols
                    .iter()
                    .all(|c| c.get(r).and_then(|x| *x).is_some_and(f64::is_finite))
                {
                    valid_rows.push(r);
                }
            }
            let (mat, _) = extract_listwise_matrix(&cols, &weights_full, &valid_rows);
            let n = mat.len();
            let px = x_vars.len();
            let qy = y_vars.len();
            if n < 3 {
                output.push_item(OutputItem::Warning(
                    "Insufficient valid cases for PLS.".into(),
                ));
                continue;
            }
            let n_fac = max_factors.min(px).min(n - 1);

            // Standardize X and Y
            let (mut x_res, x_mean, x_sd) = standardize_matrix(&mat, 0, px);
            let (mut y_res, y_mean, y_sd) = standardize_matrix(&mat, px, qy);

            let x_ss_tot: f64 = x_res.iter().map(|v| v * v).sum();
            let y_ss_tot: f64 = y_res.iter().map(|v| v * v).sum();

            let mut t_mat = DMatrix::<f64>::zeros(n, n_fac);
            let mut p_mat = DMatrix::<f64>::zeros(px, n_fac);
            let mut q_mat = DMatrix::<f64>::zeros(qy, n_fac);
            let mut w_mat = DMatrix::<f64>::zeros(px, n_fac);
            let mut x_var_exp = Vec::with_capacity(n_fac);
            let mut y_var_exp = Vec::with_capacity(n_fac);
            let mut cum_x = 0.0;
            let mut cum_y = 0.0;
            let mut r2_y_each = Vec::with_capacity(n_fac);

            for f in 0..n_fac {
                // Initialize u = first column of y_res
                let mut u = y_res.column(0).into_owned();
                let mut w = DVector::<f64>::zeros(px);
                let mut t = DVector::<f64>::zeros(n);
                let mut c = DVector::<f64>::zeros(qy);

                for _ in 0..200 {
                    let u_norm2 = u.norm_squared();
                    if u_norm2 <= 1e-18 {
                        break;
                    }
                    w = (x_res.transpose() * &u) / u_norm2;
                    let w_norm = w.norm();
                    if w_norm <= 1e-18 {
                        break;
                    }
                    w /= w_norm;
                    t = &x_res * &w;
                    let t_norm2 = t.norm_squared();
                    if t_norm2 <= 1e-18 {
                        break;
                    }
                    c = (y_res.transpose() * &t) / t_norm2;
                    if qy == 1 {
                        break;
                    }
                    let c_norm2 = c.norm_squared();
                    if c_norm2 <= 1e-18 {
                        break;
                    }
                    let u_new = (&y_res * &c) / c_norm2;
                    if (&u_new - &u).norm() < 1e-10 {
                        u = u_new;
                        break;
                    }
                    u = u_new;
                }

                let t_norm2 = t.norm_squared().max(1e-18);
                let p_vec = (x_res.transpose() * &t) / t_norm2;

                // Deflate X and Y
                let x_def = &t * p_vec.transpose();
                let y_def = &t * c.transpose();
                let dx_ss: f64 = x_def.iter().map(|v| v * v).sum();
                let dy_ss: f64 = y_def.iter().map(|v| v * v).sum();
                x_res -= x_def;
                y_res -= y_def;

                let fx = if x_ss_tot > 1e-18 {
                    dx_ss / x_ss_tot
                } else {
                    0.0
                };
                let fy = if y_ss_tot > 1e-18 {
                    dy_ss / y_ss_tot
                } else {
                    0.0
                };
                cum_x += fx;
                cum_y += fy;
                x_var_exp.push((fx, cum_x));
                y_var_exp.push((fy, cum_y));
                r2_y_each.push(fy);

                t_mat.set_column(f, &t);
                p_mat.set_column(f, &p_vec);
                q_mat.set_column(f, &c);
                w_mat.set_column(f, &w);
            }

            // PLS standardized coefficients: B* = W (P^T W)^{-1} Q^T
            let ptw = p_mat.transpose() * &w_mat;
            let ptw_inv = ptw.try_inverse().ok_or_else(|| {
                StatError::ComputationError("singular PLS projection matrix".into())
            })?;
            let w_star = &w_mat * ptw_inv;
            let b_std = &w_star * q_mat.transpose();

            // Variable Importance in Projection (VIP)
            let sum_r2y: f64 = r2_y_each.iter().sum();
            let mut vip_vals = vec![0.0_f64; px];
            if sum_r2y > 1e-18 {
                for j in 0..px {
                    let mut s = 0.0;
                    for (f, &ry) in r2_y_each.iter().enumerate() {
                        let wj = w_mat[(j, f)];
                        s += ry * wj * wj;
                    }
                    vip_vals[j] = ((px as f64) * s / sum_r2y).sqrt();
                }
            }

            // 1. Proportion of Variance Explained
            let pv_rows: Vec<String> = (1..=n_fac).map(|f| f.to_string()).collect();
            let pv_mat: Vec<Vec<CellValue>> = (0..n_fac)
                .map(|f| {
                    vec![
                        cell_num(x_var_exp[f].0, 4),
                        cell_num(x_var_exp[f].1, 4),
                        cell_num(y_var_exp[f].0, 4),
                        cell_num(y_var_exp[f].1, 4),
                    ]
                })
                .collect();
            let mut pv_tbl = PivotTable::new_simple_2d(
                title_with_split("Proportion of Variance Explained", split),
                "Latent Factor",
                pv_rows,
                "Statistics",
                vec![
                    "X Variance".into(),
                    "Cumulative X Variance".into(),
                    "Y Variance".into(),
                    "Cumulative Y Variance (R²)".into(),
                ],
                pv_mat,
            )?;
            pv_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(pv_tbl));

            // 2. Regression Parameters (original scale) & VIP
            let mut p_rows = vec!["(Constant)".to_string()];
            let mut p_mat_cells = Vec::new();
            let mut const_row = Vec::new();
            for q in 0..qy {
                let mut intercept = y_mean[q];
                for j in 0..px {
                    let bj = b_std[(j, q)] * y_sd[q] / x_sd[j].max(1e-12);
                    intercept -= bj * x_mean[j];
                }
                const_row.push(cell_num(intercept, 5));
            }
            const_row.push(CellValue::Empty);
            p_mat_cells.push(const_row);

            for j in 0..px {
                p_rows.push(x_vars[j].clone());
                let mut row = Vec::new();
                for q in 0..qy {
                    let bj = b_std[(j, q)] * y_sd[q] / x_sd[j].max(1e-12);
                    row.push(cell_num(bj, 5));
                }
                row.push(cell_num(vip_vals[j], 3));
                p_mat_cells.push(row);
            }
            let mut col_hdrs: Vec<String> = y_vars.clone();
            col_hdrs.push("VIP".into());
            let mut par_tbl = PivotTable::new_simple_2d(
                title_with_split(
                    "Parameters & Variable Importance in Projection (VIP)",
                    split,
                ),
                "Independent Variable",
                p_rows,
                "Dependent / VIP",
                col_hdrs,
                p_mat_cells,
            )?;
            par_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(par_tbl));

            if save_scores {
                for f in 0..n_fac {
                    let scores: Vec<f64> = t_mat.column(f).iter().copied().collect();
                    let _ = save_numeric_column(
                        dataset,
                        &format!("PLS_T{}", f + 1),
                        &format!("PLS Latent Factor {}", f + 1),
                        &valid_rows,
                        &scores,
                        5,
                    )?;
                }
            }
            let _ = cell_int(0);
        }

        Ok(output)
    }
}

fn standardize_matrix(
    mat: &[Vec<f64>],
    start_col: usize,
    ncols: usize,
) -> (DMatrix<f64>, Vec<f64>, Vec<f64>) {
    let n = mat.len();
    let nf = n as f64;
    let mut means = vec![0.0_f64; ncols];
    let mut sds = vec![1.0_f64; ncols];
    let mut out = DMatrix::<f64>::zeros(n, ncols);
    for j in 0..ncols {
        let mu: f64 = mat.iter().map(|r| r[start_col + j]).sum::<f64>() / nf;
        let var: f64 = mat
            .iter()
            .map(|r| (r[start_col + j] - mu).powi(2))
            .sum::<f64>()
            / (nf - 1.0).max(1.0);
        let sd = var.sqrt().max(1e-12);
        means[j] = mu;
        sds[j] = sd;
        for i in 0..n {
            out[(i, j)] = (mat[i][start_col + j] - mu) / sd;
        }
    }
    (out, means, sds)
}
