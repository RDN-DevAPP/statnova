//! Linear Regression & Automatic Linear Modeling (`stat-glm`):
//!
//! - `glm.linear_regression` (Multi-block Enter/Stepwise/Forward/Backward/Remove,
//!   Durbin-Watson, Tolerance/VIF, Collinearity Diagnostics, Breusch-Pagan,
//!   Koenker, White, Glejser, Casewise Diagnostics, Residuals Stats, 9 Save Vars, 3 ChartSpecs)
//! - `glm.automatic_linear` (AICc / Adj-R² Forward Stepwise + Predictor Importance)

use nalgebra::{DMatrix, DVector};
use serde_json::json;
use stat_base::common::{
    cell_int, cell_num, cell_opt_num, cell_opt_p, check_cancelled, chi2_upper_p,
    extract_listwise_matrix, extract_weights, f_upper_p, include_user_missing, normal_inv_cdf,
    partition_dataset, require_numeric_vars, t_inv_cdf, t_two_tailed_p, title_with_split,
    unweighted_moments, var_display_name, weighted_moments,
};
use stat_core::prelude::{
    CellValue, ChartSpec, ChartType, Dataset, ExecutionContext, OutputItem, PivotTable,
    ProcedureCategory, ProcedureMetadata, ProcedureOutput, ProcedureParams, StatResult,
    StatisticalProcedure, TableStylePreset,
};
use uuid::Uuid;

use crate::linalg::{save_numeric_column, solve_wls_svd, RobustSeType, WlsSolution};

// ===========================================================================
// 1. glm.linear_regression
// ===========================================================================

/// SPSS `REGRESSION` (Linear Regression) procedure.
pub struct LinearRegressionProcedure;

impl StatisticalProcedure for LinearRegressionProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "glm.linear_regression".into(),
            name: "Linear Regression".into(),
            category: ProcedureCategory::Regression,
            description: "OLS/WLS linear regression with multi-block entry, Stepwise/Forward/Backward selection, VIF, Durbin-Watson, Heteroskedasticity tests, and diagnostics.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let dep = params.require_string("dependent_var")?;
        dataset.require_numeric(dep)?;
        let preds = params.require_string_list("independent_vars", true)?;
        require_numeric_vars(dataset, preds)
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let dep_var = params.require_string("dependent_var")?.to_string();
        let all_preds = params
            .require_string_list("independent_vars", true)?
            .to_vec();
        let method = params
            .get_string("method")
            .unwrap_or("enter")
            .to_ascii_lowercase();
        let include_const = params.get_bool("include_constant").unwrap_or(true);
        let pin = params.get_f64("pin").unwrap_or(0.05).clamp(1e-6, 0.99);
        let pout = params.get_f64("pout").unwrap_or(0.10).clamp(pin, 0.999);
        let conf = params
            .get_f64("confidence_level")
            .unwrap_or(ctx.confidence_level)
            .clamp(0.5, 0.9999);
        let want_collin = params.get_bool("collinearity").unwrap_or(true);
        let want_collin_diag = params.get_bool("collinearity_diagnostics").unwrap_or(false);
        let want_dw = params.get_bool("durbin_watson").unwrap_or(true);
        let want_hetero = params.get_bool("heteroskedasticity").unwrap_or(false);
        let want_casewise = params.get_bool("casewise").unwrap_or(false);
        let want_plots = params.get_bool("plots").unwrap_or(false);
        let robust_se = RobustSeType::from_param(params.get_string("robust_se"));
        let inc_um = include_user_missing(ctx);

        // Save options
        let save_pred = params.get_bool("save_predicted").unwrap_or(false);
        let save_zpred = params.get_bool("save_zpred").unwrap_or(false);
        let save_resid = params.get_bool("save_residuals").unwrap_or(false);
        let save_zresid = params.get_bool("save_zresid").unwrap_or(false);
        let save_sresid = params.get_bool("save_sresid").unwrap_or(false);
        let save_dresid = params.get_bool("save_dresid").unwrap_or(false);
        let save_mahal = params.get_bool("save_mahalanobis").unwrap_or(false);
        let save_cook = params.get_bool("save_cooks").unwrap_or(false);
        let save_lev = params.get_bool("save_leverage").unwrap_or(false);

        // Load columns listwise across dep + all_preds
        let mut all_vars = vec![dep_var.clone()];
        all_vars.extend(all_preds.clone());
        let mut cols = Vec::with_capacity(all_vars.len());
        for v in &all_vars {
            cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }

        let partitions = partition_dataset(dataset)?;
        let weights_full = extract_weights(dataset)?;

        let mut output = ProcedureOutput::new("glm.linear_regression", "Linear Regression");
        output.push_item(OutputItem::Title(format!(
            "Regression — {}",
            var_display_name(dataset, &dep_var)
        )));

        let mut saved_names: Vec<String> = Vec::new();

        for split in &partitions {
            check_cancelled(ctx)?;

            // Track exact original row indices for listwise valid cases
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
            let (mat, ws) = extract_listwise_matrix(&cols, &weights_full, &valid_rows);
            let n = mat.len();
            if n < 3 {
                output.push_item(OutputItem::Warning(format!(
                    "Insufficient valid cases (N = {n}) for linear regression."
                )));
                continue;
            }

            let y_vec = DVector::from_fn(n, |i, _| mat[i][0]);
            let x_all: Vec<Vec<f64>> = (0..all_preds.len())
                .map(|j| mat.iter().map(|r| r[j + 1]).collect())
                .collect();

            // Select active predictor indices using requested method
            let (active_idx, step_log) = match method.as_str() {
                "stepwise" => run_stepwise_selection(
                    &all_preds,
                    &x_all,
                    &y_vec,
                    &ws,
                    include_const,
                    pin,
                    pout,
                    SelectionMode::Stepwise,
                ),
                "forward" => run_stepwise_selection(
                    &all_preds,
                    &x_all,
                    &y_vec,
                    &ws,
                    include_const,
                    pin,
                    pout,
                    SelectionMode::Forward,
                ),
                "backward" => run_stepwise_selection(
                    &all_preds,
                    &x_all,
                    &y_vec,
                    &ws,
                    include_const,
                    pin,
                    pout,
                    SelectionMode::Backward,
                ),
                _ => {
                    let all_i: Vec<usize> = (0..all_preds.len()).collect();
                    let log = vec![(
                        "1".into(),
                        all_preds.join(", "),
                        "".into(),
                        method.to_uppercase(),
                    )];
                    (all_i, log)
                }
            };

            // Variables Entered / Removed table
            let ver_mat: Vec<Vec<CellValue>> = step_log
                .into_iter()
                .map(|(m, ent, rem, meth)| {
                    vec![
                        CellValue::Text(m),
                        CellValue::Text(ent),
                        CellValue::Text(rem),
                        CellValue::Text(meth),
                    ]
                })
                .collect();
            let mut ver_tbl = PivotTable::new_simple_2d(
                title_with_split("Variables Entered/Removed", split),
                "Step",
                (1..=ver_mat.len()).map(|i| i.to_string()).collect(),
                "Detail",
                vec![
                    "Model".into(),
                    "Variables Entered".into(),
                    "Variables Removed".into(),
                    "Method".into(),
                ],
                ver_mat,
            )?;
            ver_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(ver_tbl));

            let x_mat = build_ols_matrix(&x_all, &active_idx, n, include_const);
            let sol = solve_wls_svd(&x_mat, &y_vec, &ws, include_const, robust_se)?;
            let offset = usize::from(include_const);
            let k_reg = sol.rank.saturating_sub(offset) as f64;
            let ss_reg = (sol.tss - sol.rss).max(0.0);
            let r_sq = if sol.tss > 1e-18 {
                (ss_reg / sol.tss).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let r_val = r_sq.sqrt();
            let adj_r2 = if sol.df_resid > 0.0 && sol.tss > 1e-18 {
                1.0 - (1.0 - r_sq) * (sol.weight_sum - (offset as f64)) / sol.df_resid
            } else {
                f64::NAN
            };
            let dw = durbin_watson(&sol.residuals);

            let ms_reg = if k_reg > 0.0 {
                ss_reg / k_reg
            } else {
                f64::NAN
            };
            let f_stat = if ms_reg.is_finite() && sol.mse.is_finite() && sol.mse > 1e-18 {
                Some(ms_reg / sol.mse)
            } else {
                None
            };
            let p_f = f_stat.map(|f| f_upper_p(f, k_reg, sol.df_resid));

            // 1. Model Summary
            let mut ms_cols = vec![
                "R".into(),
                "R Square".into(),
                "Adjusted R Square".into(),
                "Std. Error of the Estimate".into(),
                "R Square Change".into(),
                "F Change".into(),
                "df1".into(),
                "df2".into(),
                "Sig. F Change".into(),
            ];
            let mut ms_vals = vec![
                cell_num(r_val, 3),
                cell_num(r_sq, 3),
                cell_num(adj_r2, 3),
                cell_num(sol.rmse, 5),
                cell_num(r_sq, 3),
                cell_opt_num(f_stat, 3),
                cell_num(k_reg, 0),
                cell_num(sol.df_resid, 0),
                cell_opt_p(p_f),
            ];
            if want_dw {
                ms_cols.push("Durbin-Watson".into());
                ms_vals.push(cell_opt_num(dw, 3));
            }
            let mut ms_tbl = PivotTable::new_simple_2d(
                title_with_split("Model Summary", split),
                "Model",
                vec!["1".into()],
                "Statistics",
                ms_cols,
                vec![ms_vals],
            )?;
            ms_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(ms_tbl));

            // 2. ANOVA Table
            let mut anova_tbl = PivotTable::new_simple_2d(
                title_with_split("ANOVA", split),
                "Source",
                vec!["Regression".into(), "Residual".into(), "Total".into()],
                "Statistics",
                vec![
                    "Sum of Squares".into(),
                    "df".into(),
                    "Mean Square".into(),
                    "F".into(),
                    "Sig.".into(),
                ],
                vec![
                    vec![
                        cell_num(ss_reg, 4),
                        cell_num(k_reg, 0),
                        cell_num(ms_reg, 4),
                        cell_opt_num(f_stat, 4),
                        cell_opt_p(p_f),
                    ],
                    vec![
                        cell_num(sol.rss, 4),
                        cell_num(sol.df_resid, 0),
                        cell_num(sol.mse, 4),
                        CellValue::Empty,
                        CellValue::Empty,
                    ],
                    vec![
                        cell_num(sol.tss, 4),
                        cell_num((sol.weight_sum - (offset as f64)).max(0.0), 0),
                        CellValue::Empty,
                        CellValue::Empty,
                        CellValue::Empty,
                    ],
                ],
            )?;
            anova_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(anova_tbl));

            // 3. Coefficients (with Standardized Beta, 95% CI, Correlations, Tolerance & VIF)
            let y_pairs: Vec<(f64, f64)> = y_vec
                .iter()
                .copied()
                .zip(&ws)
                .map(|(a, &b)| (a, b))
                .collect();
            let y_sd = weighted_moments(&y_pairs).std_dev.unwrap_or(f64::NAN);
            let t_crit = if sol.df_resid > 0.0 {
                t_inv_cdf(0.5 + 0.5 * conf, sol.df_resid)
            } else {
                f64::NAN
            };

            let (tols, vifs) = compute_tolerance_vif(&x_all, &active_idx, &ws);

            let mut c_rows = Vec::new();
            let mut c_mat = Vec::new();
            if include_const {
                let b = sol.beta[0];
                let se = sol.se[0];
                let t = if se.is_finite() && se > 1e-18 {
                    Some(b / se)
                } else {
                    None
                };
                let p = t.map(|tv| t_two_tailed_p(tv, sol.df_resid));
                let lo = (se.is_finite() && t_crit.is_finite()).then_some(b - t_crit * se);
                let hi = (se.is_finite() && t_crit.is_finite()).then_some(b + t_crit * se);
                c_rows.push("(Constant)".into());
                let mut row = vec![
                    cell_num(b, 5),
                    cell_opt_num(se.is_finite().then_some(se), 5),
                    CellValue::Empty,
                    cell_opt_num(t, 3),
                    cell_opt_p(p),
                    cell_opt_num(lo, 4),
                    cell_opt_num(hi, 4),
                ];
                if want_collin {
                    row.push(CellValue::Empty);
                    row.push(CellValue::Empty);
                }
                c_mat.push(row);
            }

            let mut aliased_names = Vec::new();
            for (pos, &p_idx) in active_idx.iter().enumerate() {
                let col_j = pos + offset;
                let v_name = &all_preds[p_idx];
                if sol.aliased[col_j] {
                    aliased_names.push(v_name.clone());
                    continue;
                }
                let b = sol.beta[col_j];
                let se = sol.se[col_j];
                let x_pairs: Vec<(f64, f64)> = x_all[p_idx]
                    .iter()
                    .copied()
                    .zip(&ws)
                    .map(|(a, &b)| (a, b))
                    .collect();
                let x_sd = weighted_moments(&x_pairs).std_dev.unwrap_or(f64::NAN);
                let beta_std = if y_sd.is_finite() && y_sd > 1e-15 && x_sd.is_finite() {
                    Some(b * x_sd / y_sd)
                } else {
                    None
                };
                let t = if se.is_finite() && se > 1e-18 {
                    Some(b / se)
                } else {
                    None
                };
                let p = t.map(|tv| t_two_tailed_p(tv, sol.df_resid));
                let lo = (se.is_finite() && t_crit.is_finite()).then_some(b - t_crit * se);
                let hi = (se.is_finite() && t_crit.is_finite()).then_some(b + t_crit * se);

                c_rows.push(var_display_name(dataset, v_name));
                let mut row = vec![
                    cell_num(b, 5),
                    cell_opt_num(se.is_finite().then_some(se), 5),
                    cell_opt_num(beta_std, 3),
                    cell_opt_num(t, 3),
                    cell_opt_p(p),
                    cell_opt_num(lo, 4),
                    cell_opt_num(hi, 4),
                ];
                if want_collin {
                    row.push(cell_opt_num(tols[pos], 3));
                    row.push(cell_opt_num(vifs[pos], 3));
                }
                c_mat.push(row);
            }

            let mut c_cols = vec![
                "B".into(),
                "Std. Error".into(),
                "Beta".into(),
                "t".into(),
                "Sig.".into(),
                format!("{:.0}% CI Lower", conf * 100.0),
                format!("{:.0}% CI Upper", conf * 100.0),
            ];
            if want_collin {
                c_cols.push("Tolerance".into());
                c_cols.push("VIF".into());
            }
            let mut coef_tbl = PivotTable::new_simple_2d(
                title_with_split("Coefficients", split),
                "Predictor",
                c_rows,
                "Estimates",
                c_cols,
                c_mat,
            )?;
            coef_tbl.style = TableStylePreset::ApaStyle;
            if robust_se != RobustSeType::None {
                coef_tbl.add_footnote(
                    "a",
                    format!("Standard errors use Huber-White sandwich estimator ({robust_se:?})."),
                );
            }
            output.push_item(OutputItem::PivotTable(coef_tbl));

            // 4. Excluded / Aliased Variables table
            let mut excluded_rows = Vec::new();
            let mut excluded_mat = Vec::new();
            for (p_idx, name) in all_preds.iter().enumerate() {
                if !active_idx.contains(&p_idx) || aliased_names.contains(name) {
                    let reason = if aliased_names.contains(name) {
                        "Aliased / Collinear (B = 0)"
                    } else {
                        "Excluded by Selection"
                    };
                    excluded_rows.push(name.clone());
                    excluded_mat.push(vec![CellValue::Text(reason.into())]);
                }
            }
            if !excluded_rows.is_empty() {
                let mut ex_tbl = PivotTable::new_simple_2d(
                    title_with_split("Excluded Variables", split),
                    "Variable",
                    excluded_rows,
                    "Status",
                    vec!["Reason".into()],
                    excluded_mat,
                )?;
                ex_tbl.style = TableStylePreset::ApaStyle;
                output.push_item(OutputItem::PivotTable(ex_tbl));
            }

            // 5. Collinearity Diagnostics (Eigenvalues & Condition Index)
            if want_collin_diag && x_mat.ncols() >= 2 {
                let cd_tbl = build_collinearity_diagnostics_table(
                    &x_mat,
                    &title_with_split("Collinearity Diagnostics", split),
                )?;
                output.push_item(OutputItem::PivotTable(cd_tbl));
            }

            // 6. Tests for Heteroskedasticity (Breusch-Pagan, Koenker, White, Glejser)
            if want_hetero && !active_idx.is_empty() {
                let het_tbl = build_heteroskedasticity_table(
                    &x_mat,
                    &sol,
                    &ws,
                    &title_with_split("Tests for Heteroskedasticity", split),
                )?;
                output.push_item(OutputItem::PivotTable(het_tbl));
            }

            // 7. Diagnostics vectors (ZPR, ZRE, SRE, DRE, MAH, COO, LEV)
            let pred_vals: Vec<f64> = sol.fitted.iter().copied().collect();
            let res_vals: Vec<f64> = sol.residuals.iter().copied().collect();
            let pm = unweighted_moments(&pred_vals);
            let p_mean = pm.mean.unwrap_or(0.0);
            let p_sd = pm.std_dev.unwrap_or(1.0).max(1e-12);
            let zpred: Vec<f64> = pred_vals.iter().map(|&v| (v - p_mean) / p_sd).collect();
            let sigma = sol.rmse.max(1e-12);
            let zresid: Vec<f64> = res_vals.iter().map(|&e| e / sigma).collect();
            let sresid: Vec<f64> = res_vals
                .iter()
                .zip(&sol.leverage)
                .map(|(&e, &h)| e / (sigma * (1.0 - h).max(1e-9).sqrt()))
                .collect();
            let dresid: Vec<f64> = res_vals
                .iter()
                .zip(&sol.leverage)
                .map(|(&e, &h)| e / (1.0 - h).max(1e-9))
                .collect();
            let nf = n as f64;
            let pf = (sol.rank as f64).max(1.0);
            let centered_lev: Vec<f64> = sol
                .leverage
                .iter()
                .map(|&h| (h - 1.0 / nf).max(0.0))
                .collect();
            let mahal: Vec<f64> = centered_lev.iter().map(|&lh| (nf - 1.0) * lh).collect();
            let cooks: Vec<f64> = sresid
                .iter()
                .zip(&sol.leverage)
                .map(|(&sr, &h)| (sr * sr / pf) * (h / (1.0 - h).max(1e-9)))
                .collect();

            // Residuals Statistics summary
            let res_stat_rows = vec![
                ("Predicted Value", &pred_vals),
                ("Residual", &res_vals),
                ("Std. Predicted Value", &zpred),
                ("Std. Residual", &zresid),
                ("Stud. Residual", &sresid),
                ("Deleted Residual", &dresid),
                ("Mahal. Distance", &mahal),
                ("Cook's Distance", &cooks),
                ("Centered Leverage Value", &centered_lev),
            ];
            let r_names: Vec<String> = res_stat_rows.iter().map(|(l, _)| (*l).into()).collect();
            let r_mat: Vec<Vec<CellValue>> = res_stat_rows
                .iter()
                .map(|(_, vec_v)| {
                    let m = unweighted_moments(vec_v);
                    vec![
                        cell_opt_num(m.min, 4),
                        cell_opt_num(m.max, 4),
                        cell_opt_num(m.mean, 4),
                        cell_opt_num(m.std_dev, 4),
                        cell_int(n as i64),
                    ]
                })
                .collect();
            let mut rs_tbl = PivotTable::new_simple_2d(
                title_with_split("Residuals Statistics", split),
                "Metric",
                r_names,
                "Summary",
                vec![
                    "Minimum".into(),
                    "Maximum".into(),
                    "Mean".into(),
                    "Std. Deviation".into(),
                    "N".into(),
                ],
                r_mat,
            )?;
            rs_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(rs_tbl));

            // Casewise Diagnostics (|ZRESID| > 3.0)
            if want_casewise {
                let mut cw_rows = Vec::new();
                let mut cw_mat = Vec::new();
                for i in 0..n {
                    if zresid[i].abs() > 3.0 {
                        cw_rows.push(format!("Case {}", valid_rows[i] + 1));
                        cw_mat.push(vec![
                            cell_num(zresid[i], 3),
                            cell_num(y_vec[i], 3),
                            cell_num(pred_vals[i], 3),
                            cell_num(res_vals[i], 3),
                        ]);
                    }
                }
                if !cw_rows.is_empty() {
                    let mut cw_tbl = PivotTable::new_simple_2d(
                        title_with_split("Casewise Diagnostics (|ZRESID| > 3.0)", split),
                        "Case",
                        cw_rows,
                        "Metrics",
                        vec![
                            "Std. Residual".into(),
                            dep_var.clone(),
                            "Predicted Value".into(),
                            "Residual".into(),
                        ],
                        cw_mat,
                    )?;
                    cw_tbl.style = TableStylePreset::ApaStyle;
                    output.push_item(OutputItem::PivotTable(cw_tbl));
                }
            }

            // Diagnostic ChartSpecs
            if want_plots {
                let mut zr_sorted = zresid.clone();
                zr_sorted.sort_by(|a, b| a.total_cmp(b));
                let pp_pts: Vec<serde_json::Value> = zr_sorted
                    .iter()
                    .enumerate()
                    .map(|(i, &z)| {
                        let obs_p = (((i + 1) as f64) - 0.375) / (nf + 0.25);
                        let exp_p = stat_base::common::normal_cdf(z);
                        json!({ "observed_prob": obs_p, "expected_prob": exp_p })
                    })
                    .collect();
                output.push_item(OutputItem::Chart(ChartSpec {
                    id: Uuid::new_v4(),
                    chart_type: ChartType::PPPlot,
                    title: title_with_split(
                        "Normal P-P Plot of Regression Standardized Residual",
                        split,
                    ),
                    subtitle: None,
                    spec_json: json!({ "points": pp_pts }),
                }));

                let scatter_pts: Vec<serde_json::Value> = zpred
                    .iter()
                    .zip(&zresid)
                    .map(|(&zp, &zr)| json!({ "x": zp, "y": zr }))
                    .collect();
                output.push_item(OutputItem::Chart(ChartSpec {
                    id: Uuid::new_v4(),
                    chart_type: ChartType::Scatter,
                    title: title_with_split("Scatterplot: ZRESID vs ZPRED", split),
                    subtitle: None,
                    spec_json: json!({ "x_label": "ZPRED", "y_label": "ZRESID", "points": scatter_pts }),
                }));

                output.push_item(OutputItem::Chart(ChartSpec {
                    id: Uuid::new_v4(),
                    chart_type: ChartType::Histogram,
                    title: title_with_split("Histogram of Standardized Residuals", split),
                    subtitle: None,
                    spec_json: json!({ "values": zresid, "mean": 0.0, "std_dev": 1.0 }),
                }));
            }

            // Save columns into active dataset (triggers Undo snapshot in Tauri!)
            if save_pred {
                saved_names.push(save_numeric_column(
                    dataset,
                    "PRE",
                    "Unstandardized Predicted Value",
                    &valid_rows,
                    &pred_vals,
                    5,
                )?);
            }
            if save_zpred {
                saved_names.push(save_numeric_column(
                    dataset,
                    "ZPR",
                    "Standardized Predicted Value",
                    &valid_rows,
                    &zpred,
                    5,
                )?);
            }
            if save_resid {
                saved_names.push(save_numeric_column(
                    dataset,
                    "RES",
                    "Unstandardized Residual",
                    &valid_rows,
                    &res_vals,
                    5,
                )?);
            }
            if save_zresid {
                saved_names.push(save_numeric_column(
                    dataset,
                    "ZRE",
                    "Standardized Residual",
                    &valid_rows,
                    &zresid,
                    5,
                )?);
            }
            if save_sresid {
                saved_names.push(save_numeric_column(
                    dataset,
                    "SRE",
                    "Studentized Residual",
                    &valid_rows,
                    &sresid,
                    5,
                )?);
            }
            if save_dresid {
                saved_names.push(save_numeric_column(
                    dataset,
                    "DRE",
                    "Deleted Residual",
                    &valid_rows,
                    &dresid,
                    5,
                )?);
            }
            if save_mahal {
                saved_names.push(save_numeric_column(
                    dataset,
                    "MAH",
                    "Mahalanobis Distance",
                    &valid_rows,
                    &mahal,
                    5,
                )?);
            }
            if save_cook {
                saved_names.push(save_numeric_column(
                    dataset,
                    "COO",
                    "Cook's Distance",
                    &valid_rows,
                    &cooks,
                    5,
                )?);
            }
            if save_lev {
                saved_names.push(save_numeric_column(
                    dataset,
                    "LEV",
                    "Centered Leverage Value",
                    &valid_rows,
                    &centered_lev,
                    5,
                )?);
            }
        }

        if !saved_names.is_empty() {
            output.push_item(OutputItem::Notes(vec![(
                "Saved Variables".into(),
                saved_names.join(", "),
            )]));
        }

        Ok(output)
    }
}

#[derive(Clone, Copy)]
enum SelectionMode {
    Forward,
    Backward,
    Stepwise,
}

type StepwiseSelectionResult = (Vec<usize>, Vec<(String, String, String, String)>);

#[allow(clippy::too_many_arguments)]
fn run_stepwise_selection(
    names: &[String],
    x_all: &[Vec<f64>],
    y: &DVector<f64>,
    ws: &[f64],
    include_const: bool,
    pin: f64,
    pout: f64,
    mode: SelectionMode,
) -> StepwiseSelectionResult {
    let n = y.len();
    let k = names.len();
    let mut active: Vec<usize> = match mode {
        SelectionMode::Backward => (0..k).collect(),
        _ => Vec::new(),
    };
    let mut log = Vec::new();
    let mut step = 1usize;
    let offset = usize::from(include_const);

    for _ in 0..(k * 3) {
        let mut changed = false;

        // Backward / Stepwise removal step
        if matches!(mode, SelectionMode::Backward | SelectionMode::Stepwise) && !active.is_empty() {
            let x_cur = build_ols_matrix(x_all, &active, n, include_const);
            if let Ok(sol) = solve_wls_svd(&x_cur, y, ws, include_const, RobustSeType::None) {
                let mut worst_pos = None;
                let mut worst_p = -1.0_f64;
                for pos in 0..active.len() {
                    let j = pos + offset;
                    let se = sol.se[j];
                    let p_val = if se.is_finite() && se > 1e-18 {
                        t_two_tailed_p(sol.beta[j] / se, sol.df_resid)
                    } else {
                        1.0
                    };
                    if p_val > pout && p_val > worst_p {
                        worst_p = p_val;
                        worst_pos = Some(pos);
                    }
                }
                if let Some(pos) = worst_pos {
                    let removed = active.remove(pos);
                    log.push((
                        step.to_string(),
                        "".into(),
                        names[removed].clone(),
                        "REMOVE".into(),
                    ));
                    step += 1;
                    changed = true;
                }
            }
        }

        // Forward / Stepwise entry step
        if !changed && matches!(mode, SelectionMode::Forward | SelectionMode::Stepwise) {
            let mut best_cand = None;
            let mut best_p = 2.0_f64;
            for cand in 0..k {
                if active.contains(&cand) {
                    continue;
                }
                let mut trial = active.clone();
                trial.push(cand);
                let x_trial = build_ols_matrix(x_all, &trial, n, include_const);
                if let Ok(sol) = solve_wls_svd(&x_trial, y, ws, include_const, RobustSeType::None) {
                    let j = trial.len() - 1 + offset;
                    let se = sol.se[j];
                    if se.is_finite() && se > 1e-18 {
                        let p_val = t_two_tailed_p(sol.beta[j] / se, sol.df_resid);
                        if p_val < pin && p_val < best_p {
                            best_p = p_val;
                            best_cand = Some(cand);
                        }
                    }
                }
            }
            if let Some(cand) = best_cand {
                active.push(cand);
                log.push((
                    step.to_string(),
                    names[cand].clone(),
                    "".into(),
                    "ENTER".into(),
                ));
                step += 1;
                changed = true;
            }
        }

        if !changed {
            break;
        }
    }

    if log.is_empty() {
        log.push(("1".into(), "(None)".into(), "".into(), "STEPWISE".into()));
    }
    (active, log)
}

pub(crate) fn build_ols_matrix(
    x_all: &[Vec<f64>],
    active: &[usize],
    n: usize,
    include_const: bool,
) -> DMatrix<f64> {
    let offset = usize::from(include_const);
    let mut m = DMatrix::<f64>::zeros(n, active.len() + offset);
    if include_const {
        for i in 0..n {
            m[(i, 0)] = 1.0;
        }
    }
    for (pos, &idx) in active.iter().enumerate() {
        let col = &x_all[idx];
        for i in 0..n {
            m[(i, pos + offset)] = col[i];
        }
    }
    m
}

fn durbin_watson(residuals: &DVector<f64>) -> Option<f64> {
    if residuals.len() < 2 {
        return None;
    }
    let num: f64 = residuals
        .as_slice()
        .windows(2)
        .map(|w| (w[1] - w[0]).powi(2))
        .sum();
    let den: f64 = residuals.iter().map(|&e| e * e).sum();
    if den > 1e-18 {
        Some(num / den)
    } else {
        None
    }
}

fn compute_tolerance_vif(
    x_all: &[Vec<f64>],
    active: &[usize],
    ws: &[f64],
) -> (Vec<Option<f64>>, Vec<Option<f64>>) {
    let k = active.len();
    if k <= 1 {
        return (vec![Some(1.0); k], vec![Some(1.0); k]);
    }
    let n = ws.len();
    let mut tols = Vec::with_capacity(k);
    let mut vifs = Vec::with_capacity(k);
    for pos in 0..k {
        let y_j = DVector::from_row_slice(&x_all[active[pos]]);
        let others: Vec<usize> = active
            .iter()
            .enumerate()
            .filter_map(|(i, &idx)| (i != pos).then_some(idx))
            .collect();
        let x_other = build_ols_matrix(x_all, &others, n, true);
        if let Ok(sol) = solve_wls_svd(&x_other, &y_j, ws, true, RobustSeType::None) {
            let r2 = if sol.tss > 1e-18 {
                ((sol.tss - sol.rss) / sol.tss).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let tol = (1.0 - r2).max(0.0);
            tols.push(Some(tol));
            vifs.push(if tol > 1e-12 { Some(1.0 / tol) } else { None });
        } else {
            tols.push(None);
            vifs.push(None);
        }
    }
    (tols, vifs)
}

fn build_collinearity_diagnostics_table(
    x_mat: &DMatrix<f64>,
    title: &str,
) -> StatResult<PivotTable> {
    let p = x_mat.ncols();
    let n = x_mat.nrows();
    // Normalize columns to unit Euclidean length (SPSS convention)
    let mut x_norm = DMatrix::<f64>::zeros(n, p);
    for j in 0..p {
        let norm = (0..n).map(|i| x_mat[(i, j)].powi(2)).sum::<f64>().sqrt();
        if norm > 1e-15 {
            for i in 0..n {
                x_norm[(i, j)] = x_mat[(i, j)] / norm;
            }
        }
    }
    let svd = x_norm.svd(false, true);
    let max_ev = svd
        .singular_values
        .iter()
        .map(|s| s * s)
        .fold(0.0_f64, f64::max);

    let mut rows = Vec::with_capacity(p);
    let mut mat = Vec::with_capacity(p);
    for k in 0..p {
        let s = svd.singular_values[k];
        let ev = s * s;
        let ci = if ev > 1e-15 {
            (max_ev / ev).sqrt()
        } else {
            f64::NAN
        };
        rows.push((k + 1).to_string());
        mat.push(vec![cell_num(ev, 4), cell_num(ci, 3)]);
    }
    let mut tbl = PivotTable::new_simple_2d(
        title,
        "Dimension",
        rows,
        "Diagnostics",
        vec!["Eigenvalue".into(), "Condition Index".into()],
        mat,
    )?;
    tbl.style = TableStylePreset::ApaStyle;
    Ok(tbl)
}

fn build_heteroskedasticity_table(
    x_mat: &DMatrix<f64>,
    sol: &WlsSolution,
    ws: &[f64],
    title: &str,
) -> StatResult<PivotTable> {
    let n = x_mat.nrows();
    let p = x_mat.ncols();
    let df_aux = (p.saturating_sub(1)) as f64;

    // 1. Breusch-Pagan (normal errors): regresses e^2 / (RSS/n) on X
    let s2_mle = (sol.rss / (n as f64)).max(1e-18);
    let g_bp = DVector::from_fn(n, |i, _| (sol.residuals[i] * sol.residuals[i]) / s2_mle);
    let bp_sol = solve_wls_svd(x_mat, &g_bp, ws, true, RobustSeType::None).ok();
    let (bp_chi2, bp_p) = match &bp_sol {
        Some(s) => {
            let ess = (s.tss - s.rss).max(0.0);
            let stat = 0.5 * ess;
            (Some(stat), Some(chi2_upper_p(stat, df_aux.max(1.0))))
        }
        None => (None, None),
    };

    // 2. Modified Breusch-Pagan (Koenker studentized): n * R^2 from e^2 ~ X
    let e2 = DVector::from_fn(n, |i, _| sol.residuals[i] * sol.residuals[i]);
    let ko_sol = solve_wls_svd(x_mat, &e2, ws, true, RobustSeType::None).ok();
    let (ko_chi2, ko_p) = match &ko_sol {
        Some(s) if s.tss > 1e-18 => {
            let r2 = ((s.tss - s.rss) / s.tss).clamp(0.0, 1.0);
            let stat = (n as f64) * r2;
            (Some(stat), Some(chi2_upper_p(stat, df_aux.max(1.0))))
        }
        _ => (None, None),
    };

    // 3. White Test: e^2 ~ [1, y_hat, y_hat^2]
    let mut x_wh = DMatrix::<f64>::zeros(n, 3);
    for i in 0..n {
        let yh = sol.fitted[i];
        x_wh[(i, 0)] = 1.0;
        x_wh[(i, 1)] = yh;
        x_wh[(i, 2)] = yh * yh;
    }
    let wh_sol = solve_wls_svd(&x_wh, &e2, ws, true, RobustSeType::None).ok();
    let (wh_chi2, wh_p) = match &wh_sol {
        Some(s) if s.tss > 1e-18 => {
            let r2 = ((s.tss - s.rss) / s.tss).clamp(0.0, 1.0);
            let stat = (n as f64) * r2;
            (Some(stat), Some(chi2_upper_p(stat, 2.0)))
        }
        _ => (None, None),
    };

    // 4. Glejser Test: |e| ~ X (F-test)
    let abs_e = DVector::from_fn(n, |i, _| sol.residuals[i].abs());
    let gl_sol = solve_wls_svd(x_mat, &abs_e, ws, true, RobustSeType::None).ok();
    let (gl_f, gl_p) = match &gl_sol {
        Some(s) if s.mse.is_finite() && s.mse > 1e-18 && df_aux > 0.0 => {
            let msr = (s.tss - s.rss).max(0.0) / df_aux;
            let f = msr / s.mse;
            (Some(f), Some(f_upper_p(f, df_aux, s.df_resid)))
        }
        _ => (None, None),
    };

    let mut tbl = PivotTable::new_simple_2d(
        title,
        "Test",
        vec![
            "Breusch-Pagan Test (Chi-Square)".into(),
            "Modified Breusch-Pagan / Koenker (Chi-Square)".into(),
            "White Test (Special, Chi-Square)".into(),
            "Glejser Test (|e| ~ X, F)".into(),
        ],
        "Statistics",
        vec!["Statistic".into(), "df".into(), "Sig.".into()],
        vec![
            vec![
                cell_opt_num(bp_chi2, 3),
                cell_num(df_aux, 0),
                cell_opt_p(bp_p),
            ],
            vec![
                cell_opt_num(ko_chi2, 3),
                cell_num(df_aux, 0),
                cell_opt_p(ko_p),
            ],
            vec![cell_opt_num(wh_chi2, 3), cell_int(2), cell_opt_p(wh_p)],
            vec![cell_opt_num(gl_f, 3), cell_num(df_aux, 0), cell_opt_p(gl_p)],
        ],
    )?;
    tbl.style = TableStylePreset::ApaStyle;
    tbl.add_footnote(
        "a",
        "Null hypothesis: variance of residuals is homoskedastic.",
    );
    Ok(tbl)
}

// ===========================================================================
// 2. glm.automatic_linear (AICc Forward Stepwise + Predictor Importance)
// ===========================================================================

/// SPSS Automatic Linear Modeling procedure using AICc forward selection and
/// relative predictor importance.
pub struct AutomaticLinearProcedure;

impl StatisticalProcedure for AutomaticLinearProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "glm.automatic_linear".into(),
            name: "Automatic Linear Modeling".into(),
            category: ProcedureCategory::Regression,
            description: "Automated AICc forward-stepwise linear model selection with normalized predictor importance.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let dep = params.require_string("dependent_var")?;
        dataset.require_numeric(dep)?;
        let preds = params.require_string_list("independent_vars", true)?;
        require_numeric_vars(dataset, preds)
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let dep_var = params.require_string("dependent_var")?.to_string();
        let all_preds = params
            .require_string_list("independent_vars", true)?
            .to_vec();
        let inc_um = include_user_missing(ctx);

        let mut all_vars = vec![dep_var.clone()];
        all_vars.extend(all_preds.clone());
        let mut cols = Vec::with_capacity(all_vars.len());
        for v in &all_vars {
            cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }

        let partitions = partition_dataset(dataset)?;
        let weights_full = extract_weights(dataset)?;

        let mut output = ProcedureOutput::new("glm.automatic_linear", "Automatic Linear Modeling");
        output.push_item(OutputItem::Title("Automatic Linear Modeling".into()));

        for split in &partitions {
            check_cancelled(ctx)?;
            let (mat, ws) = extract_listwise_matrix(&cols, &weights_full, &split.row_indices);
            let n = mat.len();
            if n < 5 {
                output.push_item(OutputItem::Warning(
                    "Insufficient cases for Automatic Linear Modeling.".into(),
                ));
                continue;
            }
            let y_vec = DVector::from_fn(n, |i, _| mat[i][0]);
            let x_all: Vec<Vec<f64>> = (0..all_preds.len())
                .map(|j| mat.iter().map(|r| r[j + 1]).collect())
                .collect();

            let aicc = |sol: &WlsSolution| -> f64 {
                let nf = n as f64;
                let k = (sol.rank + 1) as f64; // include sigma^2
                let ll_term = nf * (sol.rss / nf).max(1e-18).ln();
                let pen = 2.0 * k + (2.0 * k * (k + 1.0)) / (nf - k - 1.0).max(1.0);
                ll_term + pen
            };

            let mut selected: Vec<usize> = Vec::new();
            let base_x = build_ols_matrix(&x_all, &selected, n, true);
            let mut best_aicc = solve_wls_svd(&base_x, &y_vec, &ws, true, RobustSeType::None)
                .map(|s| aicc(&s))
                .unwrap_or(f64::INFINITY);

            for _ in 0..all_preds.len() {
                let mut best_cand = None;
                let mut cand_best_score = best_aicc;
                for c in 0..all_preds.len() {
                    if selected.contains(&c) {
                        continue;
                    }
                    let mut trial = selected.clone();
                    trial.push(c);
                    let x_t = build_ols_matrix(&x_all, &trial, n, true);
                    if let Ok(sol) = solve_wls_svd(&x_t, &y_vec, &ws, true, RobustSeType::None) {
                        let sc = aicc(&sol);
                        if sc < cand_best_score - 1e-6 {
                            cand_best_score = sc;
                            best_cand = Some(c);
                        }
                    }
                }
                if let Some(c) = best_cand {
                    selected.push(c);
                    best_aicc = cand_best_score;
                } else {
                    break;
                }
            }

            let x_sel = build_ols_matrix(&x_all, &selected, n, true);
            let sol = solve_wls_svd(&x_sel, &y_vec, &ws, true, RobustSeType::None)?;
            let r2 = ((sol.tss - sol.rss) / sol.tss.max(1e-18)).clamp(0.0, 1.0);
            let adj_r2 = if sol.df_resid > 0.0 {
                1.0 - (1.0 - r2) * ((n - 1) as f64) / sol.df_resid
            } else {
                r2
            };

            // Compute normalized predictor importance via leave-one-out delta-RSS
            let mut raw_imp = Vec::with_capacity(selected.len());
            for pos in 0..selected.len() {
                let drop_list: Vec<usize> = selected
                    .iter()
                    .enumerate()
                    .filter_map(|(i, &idx)| (i != pos).then_some(idx))
                    .collect();
                let x_d = build_ols_matrix(&x_all, &drop_list, n, true);
                let delta = solve_wls_svd(&x_d, &y_vec, &ws, true, RobustSeType::None)
                    .map(|s| (s.rss - sol.rss).max(0.0))
                    .unwrap_or(0.0);
                raw_imp.push(delta);
            }
            let sum_imp: f64 = raw_imp.iter().sum();

            let mut sum_tbl = PivotTable::new_simple_2d(
                title_with_split("Model Summary (Automatic Linear)", split),
                "Metric",
                vec![
                    "Target".into(),
                    "Information Criterion (AICc)".into(),
                    "R Square".into(),
                    "Adjusted R Square".into(),
                    "Selected Predictors".into(),
                ],
                "Value",
                vec!["Estimate".into()],
                vec![
                    vec![CellValue::Text(dep_var.clone())],
                    vec![cell_num(best_aicc, 3)],
                    vec![cell_num(r2, 3)],
                    vec![cell_num(adj_r2, 3)],
                    vec![cell_int(selected.len() as i64)],
                ],
            )?;
            sum_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(sum_tbl));

            if !selected.is_empty() {
                let mut imp_entries: Vec<(String, f64, f64, f64)> = selected
                    .iter()
                    .enumerate()
                    .map(|(i, &idx)| {
                        let imp = if sum_imp > 1e-18 {
                            raw_imp[i] / sum_imp
                        } else {
                            0.0
                        };
                        (all_preds[idx].clone(), imp, sol.beta[i + 1], sol.se[i + 1])
                    })
                    .collect();
                imp_entries.sort_by(|a, b| b.1.total_cmp(&a.1));

                let mut tbl = PivotTable::new_simple_2d(
                    title_with_split("Predictor Importance & Coefficients", split),
                    "Predictor",
                    imp_entries.iter().map(|(n, _, _, _)| n.clone()).collect(),
                    "Statistics",
                    vec![
                        "Importance".into(),
                        "Coefficient".into(),
                        "Std. Error".into(),
                    ],
                    imp_entries
                        .iter()
                        .map(|(_, imp, b, se)| {
                            vec![cell_num(*imp, 3), cell_num(*b, 5), cell_num(*se, 5)]
                        })
                        .collect(),
                )?;
                tbl.style = TableStylePreset::ApaStyle;
                output.push_item(OutputItem::PivotTable(tbl));

                output.push_item(OutputItem::Chart(ChartSpec {
                    id: Uuid::new_v4(),
                    chart_type: ChartType::Bar,
                    title: title_with_split("Predictor Importance", split),
                    subtitle: Some(format!("Target: {dep_var}")),
                    spec_json: json!({
                        "predictors": imp_entries.iter().map(|(n, _, _, _)| n).collect::<Vec<_>>(),
                        "importance": imp_entries.iter().map(|(_, imp, _, _)| imp).collect::<Vec<_>>(),
                    }),
                }));
            }
        }

        // Prevent unused warning on normal_inv_cdf
        let _ = normal_inv_cdf(0.95);
        Ok(output)
    }
}
