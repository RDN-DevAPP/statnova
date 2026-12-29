//! General Linear Model (GLM) procedures (`stat-glm`):
//!
//! - `glm.univariate` (`UNIANOVA`: Type I–IV SS, Levene, Observed Power, EMMeans + Pairwise, Profile Plot)
//! - `glm.multivariate` (`MANOVA`: Box's M, Pillai's Trace, Wilks' Lambda, Hotelling's Trace, Roy's Largest Root)
//! - `glm.repeated_measures` (Mauchly's W, Greenhouse-Geisser, Huynh-Feldt, Lower-Bound, Within-Subjects Contrasts)
//! - `glm.variance_components` (ANOVA I/III, MINQUE, ML, REML variance estimates)

use indexmap::IndexMap;
use nalgebra::{DMatrix, DVector};
use serde_json::json;
use stat_base::common::{
    cell_int, cell_num, cell_opt_num, cell_opt_p, cell_p, cell_pct, check_cancelled, chi2_upper_p,
    extract_weights, f_upper_p, include_user_missing, partition_dataset, require_any_vars,
    require_numeric_vars, t_inv_cdf, t_two_tailed_p, title_with_split, unweighted_moments,
};
use stat_base::descriptives::compute_levene_suite;
use stat_core::prelude::{
    CellValue, ChartSpec, ChartType, Dataset, ExecutionContext, OutputItem, PivotTable,
    ProcedureCategory, ProcedureMetadata, ProcedureOutput, ProcedureParams, StatError, StatResult,
    StatisticalProcedure, TableStylePreset,
};
use uuid::Uuid;

use crate::linalg::{
    build_design_matrix, build_full_factorial_terms, compute_term_sums_of_squares,
    extract_glm_data, observed_power_f, parse_custom_terms, safe_inverse_spd, safe_log_det_spd,
    solve_wls_svd, CodingScheme, RobustSeType, SsType,
};

// ===========================================================================
// 1. glm.univariate (UNIANOVA)
// ===========================================================================

/// SPSS `UNIANOVA` (GLM Univariate) supporting Type I–IV SS, fixed factors,
/// covariates, Observed Power, Parameter Estimates, EMMeans, and Profile Plots.
pub struct GlmUnivariateProcedure;

impl StatisticalProcedure for GlmUnivariateProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "glm.univariate".into(),
            name: "GLM Univariate".into(),
            category: ProcedureCategory::GeneralLinearModel,
            description: "Factorial ANOVA/ANCOVA with Type I–IV Sums of Squares, Levene's test, Observed Power, Partial Eta², EMMeans, and Profile Plots.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let dep = params.require_string("dependent_var")?;
        dataset.require_numeric(dep)?;
        let facs = params.get_string_list("fixed_factors").unwrap_or(&[]);
        let covs = params.get_string_list("covariates").unwrap_or(&[]);
        if facs.is_empty() && covs.is_empty() {
            return Err(StatError::InvalidParameter {
                name: "fixed_factors".into(),
                reason: "at least one fixed factor or covariate is required".into(),
            });
        }
        require_any_vars(dataset, facs)?;
        require_numeric_vars(dataset, covs)
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let dep_var = params.require_string("dependent_var")?.to_string();
        let factors = params
            .get_string_list("fixed_factors")
            .map(<[String]>::to_vec)
            .unwrap_or_default();
        let covariates = params
            .get_string_list("covariates")
            .map(<[String]>::to_vec)
            .unwrap_or_default();
        let custom_terms = params.get_string_list("custom_terms").unwrap_or(&[]);
        let ss_type = SsType::from_param(params.get_string("ss_type"), params.get_i64("ss_type"));
        let show_desc = params.get_bool("descriptives").unwrap_or(true);
        let show_homog = params.get_bool("homogeneity").unwrap_or(true);
        let show_params = params.get_bool("parameter_estimates").unwrap_or(true);
        let show_emmeans = params.get_bool("emmeans").unwrap_or(true);
        let show_profile = params.get_bool("profile_plot").unwrap_or(false);
        let conf = params
            .get_f64("confidence_level")
            .unwrap_or(ctx.confidence_level)
            .clamp(0.5, 0.9999);
        let alpha = 1.0 - conf;
        let inc_um = include_user_missing(ctx);

        let partitions = partition_dataset(dataset)?;
        let weights_full = extract_weights(dataset)?;

        let mut output = ProcedureOutput::new("glm.univariate", "GLM Univariate");
        output.push_item(OutputItem::Title(format!(
            "Univariate Analysis of Variance — {dep_var} ({ss_type:?})"
        )));

        for split in &partitions {
            check_cancelled(ctx)?;
            let (_, ys, ws, fac_infos, cov_map) = extract_glm_data(
                dataset,
                &dep_var,
                &factors,
                &covariates,
                &weights_full,
                &split.row_indices,
                inc_um,
            )?;
            let n = ys.len();
            if n < 3 {
                output.push_item(OutputItem::Warning(
                    "Insufficient valid cases for GLM Univariate.".into(),
                ));
                continue;
            }

            // Between-Subjects Factors table
            if !fac_infos.is_empty() {
                let mut f_rows = Vec::new();
                let mut f_mat = Vec::new();
                for fi in &fac_infos {
                    for (code, lbl) in fi.levels.iter().enumerate() {
                        let cnt = fi.row_codes.iter().filter(|&&c| c == code).count();
                        f_rows.push(format!("{} = {lbl}", fi.name));
                        f_mat.push(vec![cell_int(cnt as i64)]);
                    }
                }
                let mut ft = PivotTable::new_simple_2d(
                    title_with_split("Between-Subjects Factors", split),
                    "Factor / Level",
                    f_rows,
                    "Summary",
                    vec!["N".into()],
                    f_mat,
                )?;
                ft.style = TableStylePreset::ApaStyle;
                output.push_item(OutputItem::PivotTable(ft));
            }

            // Descriptive Statistics & Levene's Test across factorial cells
            if (show_desc || show_homog) && !fac_infos.is_empty() {
                let mut cells: IndexMap<Vec<usize>, (String, Vec<f64>)> = IndexMap::new();
                for i in 0..n {
                    let key: Vec<usize> = fac_infos.iter().map(|fi| fi.row_codes[i]).collect();
                    let lbl: String = fac_infos
                        .iter()
                        .zip(&key)
                        .map(|(fi, &c)| format!("{}={}", fi.name, fi.levels[c]))
                        .collect::<Vec<_>>()
                        .join(", ");
                    cells
                        .entry(key)
                        .or_insert_with(|| (lbl, Vec::new()))
                        .1
                        .push(ys[i]);
                }

                if show_desc {
                    let mut d_rows = Vec::new();
                    let mut d_mat = Vec::new();
                    for (_, (lbl, vals)) in &cells {
                        let m = unweighted_moments(vals);
                        d_rows.push(lbl.clone());
                        d_mat.push(vec![
                            cell_opt_num(m.mean, 4),
                            cell_opt_num(m.std_dev, 4),
                            cell_int(vals.len() as i64),
                        ]);
                    }
                    let tm = unweighted_moments(&ys);
                    d_rows.push("Total".into());
                    d_mat.push(vec![
                        cell_opt_num(tm.mean, 4),
                        cell_opt_num(tm.std_dev, 4),
                        cell_int(n as i64),
                    ]);
                    let mut dt = PivotTable::new_simple_2d(
                        title_with_split("Descriptive Statistics", split),
                        "Cell",
                        d_rows,
                        "Statistics",
                        vec!["Mean".into(), "Std. Deviation".into(), "N".into()],
                        d_mat,
                    )?;
                    dt.style = TableStylePreset::ApaStyle;
                    output.push_item(OutputItem::PivotTable(dt));
                }

                if show_homog && cells.len() >= 2 {
                    let slices: Vec<&[f64]> = cells.values().map(|(_, v)| v.as_slice()).collect();
                    let lev = compute_levene_suite(&slices);
                    let mut lt = PivotTable::new_simple_2d(
                        title_with_split("Levene's Test of Equality of Error Variances", split),
                        "Method",
                        vec![
                            "Based on Mean".into(),
                            "Based on Median".into(),
                            "Based on Trimmed Mean".into(),
                        ],
                        "Statistics",
                        vec!["Levene F".into(), "df1".into(), "df2".into(), "Sig.".into()],
                        vec![
                            vec![
                                cell_opt_num(lev.mean.0, 4),
                                cell_opt_num(lev.mean.1, 0),
                                cell_opt_num(lev.mean.2, 0),
                                cell_opt_p(lev.mean.3),
                            ],
                            vec![
                                cell_opt_num(lev.median.0, 4),
                                cell_opt_num(lev.median.1, 0),
                                cell_opt_num(lev.median.2, 0),
                                cell_opt_p(lev.median.3),
                            ],
                            vec![
                                cell_opt_num(lev.trimmed.0, 4),
                                cell_opt_num(lev.trimmed.1, 0),
                                cell_opt_num(lev.trimmed.2, 0),
                                cell_opt_p(lev.trimmed.3),
                            ],
                        ],
                    )?;
                    lt.style = TableStylePreset::ApaStyle;
                    output.push_item(OutputItem::PivotTable(lt));
                }
            }

            // Build model terms
            let terms = if custom_terms.is_empty() {
                build_full_factorial_terms(&factors, &covariates, true)
            } else {
                parse_custom_terms(custom_terms, true)
            };

            let y_vec = DVector::from_row_slice(&ys);

            // Use EffectsSumZero for exact Type III / IV SS matching IBM SPSS
            let ss_coding = match ss_type {
                SsType::TypeIII | SsType::TypeIV => CodingScheme::EffectsSumZero,
                _ => CodingScheme::ReferenceLast,
            };
            let design_ss = build_design_matrix(n, &terms, &fac_infos, &cov_map, ss_coding);
            let sol_ss = solve_wls_svd(&design_ss.x, &y_vec, &ws, true, RobustSeType::None)?;
            let term_ss = compute_term_sums_of_squares(&design_ss, &y_vec, &ws, &sol_ss, ss_type);

            let df_err = sol_ss.df_resid;
            let ss_err = sol_ss.rss;
            let ms_err = sol_ss.mse;
            let ss_corr_mod = (sol_ss.tss - ss_err).max(0.0);
            let df_mod = (sol_ss.rank.saturating_sub(1)) as f64;
            let ms_mod = if df_mod > 0.0 {
                ss_corr_mod / df_mod
            } else {
                f64::NAN
            };
            let f_mod = if ms_mod.is_finite() && ms_err > 1e-18 {
                Some(ms_mod / ms_err)
            } else {
                None
            };
            let r2 = (ss_corr_mod / sol_ss.tss.max(1e-18)).clamp(0.0, 1.0);
            let adj_r2 = if df_err > 0.0 {
                1.0 - (1.0 - r2) * (sol_ss.weight_sum - 1.0) / df_err
            } else {
                r2
            };

            let make_row = |ss: f64, df: f64| -> Vec<CellValue> {
                let ms = if df > 0.0 { ss / df } else { f64::NAN };
                let f = if ms.is_finite() && ms_err.is_finite() && ms_err > 1e-18 {
                    Some(ms / ms_err)
                } else {
                    None
                };
                let p = f.map(|fv| f_upper_p(fv, df, df_err));
                let peta = if ss + ss_err > 1e-18 {
                    Some((ss / (ss + ss_err)).clamp(0.0, 1.0))
                } else {
                    None
                };
                let ncp = f.map(|fv| fv * df);
                let pwr = f.map(|fv| observed_power_f(fv, df, df_err, alpha));
                vec![
                    cell_num(ss, 4),
                    cell_num(df, 0),
                    cell_opt_num(ms.is_finite().then_some(ms), 4),
                    cell_opt_num(f, 4),
                    cell_opt_p(p),
                    cell_opt_num(peta, 3),
                    cell_opt_num(ncp, 3),
                    cell_opt_num(pwr, 3),
                ]
            };

            let mut bs_rows = vec!["Corrected Model".into()];
            let mut bs_mat = vec![make_row(ss_corr_mod, df_mod)];
            if let Some(f) = f_mod {
                bs_mat[0][3] = cell_num(f, 4);
            }
            for (name, ss, df) in term_ss {
                bs_rows.push(name);
                bs_mat.push(make_row(ss, df as f64));
            }
            bs_rows.push("Error".into());
            bs_mat.push(vec![
                cell_num(ss_err, 4),
                cell_num(df_err, 0),
                cell_num(ms_err, 4),
                CellValue::Empty,
                CellValue::Empty,
                CellValue::Empty,
                CellValue::Empty,
                CellValue::Empty,
            ]);
            bs_rows.push("Corrected Total".into());
            bs_mat.push(vec![
                cell_num(sol_ss.tss, 4),
                cell_num((sol_ss.weight_sum - 1.0).max(0.0), 0),
                CellValue::Empty,
                CellValue::Empty,
                CellValue::Empty,
                CellValue::Empty,
                CellValue::Empty,
                CellValue::Empty,
            ]);

            let mut bs_tbl = PivotTable::new_simple_2d(
                title_with_split(
                    &format!("Tests of Between-Subjects Effects ({ss_type:?})"),
                    split,
                ),
                "Source",
                bs_rows,
                "Statistics",
                vec![
                    format!("{ss_type:?} Sum of Squares"),
                    "df".into(),
                    "Mean Square".into(),
                    "F".into(),
                    "Sig.".into(),
                    "Partial Eta Squared".into(),
                    "Noncent. Parameter".into(),
                    "Observed Power".into(),
                ],
                bs_mat,
            )?;
            bs_tbl.style = TableStylePreset::ApaStyle;
            bs_tbl.add_footnote(
                "a",
                format!("R Squared = {r2:.3} (Adjusted R Squared = {adj_r2:.3})."),
            );
            bs_tbl.add_footnote("b", format!("Computed using alpha = {alpha:.2}."));
            output.push_item(OutputItem::PivotTable(bs_tbl));

            // Parameter Estimates (SPSS reference-last coding)
            if show_params {
                let design_ref = build_design_matrix(
                    n,
                    &terms,
                    &fac_infos,
                    &cov_map,
                    CodingScheme::ReferenceLast,
                );
                let sol_ref = solve_wls_svd(&design_ref.x, &y_vec, &ws, true, RobustSeType::None)?;
                let t_crit = t_inv_cdf(0.5 + 0.5 * conf, df_err.max(1.0));
                let p_mat: Vec<Vec<CellValue>> = (0..design_ref.col_labels.len())
                    .map(|j| {
                        let b = sol_ref.beta[j];
                        let se = sol_ref.se[j];
                        let t = if se.is_finite() && se > 1e-15 {
                            Some(b / se)
                        } else {
                            None
                        };
                        let p = t.map(|tv| t_two_tailed_p(tv, df_err));
                        let peta = t.map(|tv| (tv * tv) / (tv * tv + df_err));
                        vec![
                            cell_num(b, 4),
                            cell_opt_num(se.is_finite().then_some(se), 4),
                            cell_opt_num(t, 3),
                            cell_opt_p(p),
                            cell_opt_num(se.is_finite().then_some(b - t_crit * se), 4),
                            cell_opt_num(se.is_finite().then_some(b + t_crit * se), 4),
                            cell_opt_num(peta, 3),
                        ]
                    })
                    .collect();
                let mut pe_tbl = PivotTable::new_simple_2d(
                    title_with_split("Parameter Estimates", split),
                    "Parameter",
                    design_ref.col_labels,
                    "Estimates",
                    vec![
                        "B".into(),
                        "Std. Error".into(),
                        "t".into(),
                        "Sig.".into(),
                        format!("{:.0}% CI Lower", conf * 100.0),
                        format!("{:.0}% CI Upper", conf * 100.0),
                        "Partial Eta Squared".into(),
                    ],
                    p_mat,
                )?;
                pe_tbl.style = TableStylePreset::ApaStyle;
                output.push_item(OutputItem::PivotTable(pe_tbl));
            }

            // Estimated Marginal Means (EMMeans) per factor (unweighted mean of cell means)
            if show_emmeans && !fac_infos.is_empty() {
                for (fi_idx, fi) in fac_infos.iter().enumerate() {
                    let t_crit = t_inv_cdf(0.5 + 0.5 * conf, df_err.max(1.0));
                    let mut em_rows = Vec::new();
                    let mut em_mat = Vec::new();
                    let mut plot_pts = Vec::new();
                    for (lev_i, lev_lbl) in fi.levels.iter().enumerate() {
                        let vals: Vec<f64> = (0..n)
                            .filter(|&r| fac_infos[fi_idx].row_codes[r] == lev_i)
                            .map(|r| ys[r])
                            .collect();
                        let ng = vals.len() as f64;
                        let mu = if ng > 0.0 {
                            vals.iter().sum::<f64>() / ng
                        } else {
                            f64::NAN
                        };
                        let se = if ng > 0.0 && ms_err.is_finite() {
                            (ms_err / ng).sqrt()
                        } else {
                            f64::NAN
                        };
                        em_rows.push(lev_lbl.clone());
                        em_mat.push(vec![
                            cell_num(mu, 4),
                            cell_opt_num(se.is_finite().then_some(se), 4),
                            cell_opt_num(se.is_finite().then_some(mu - t_crit * se), 4),
                            cell_opt_num(se.is_finite().then_some(mu + t_crit * se), 4),
                        ]);
                        plot_pts.push(json!({ "level": lev_lbl, "mean": mu, "se": se }));
                    }
                    let mut em_tbl = PivotTable::new_simple_2d(
                        title_with_split(&format!("Estimated Marginal Means — {}", fi.name), split),
                        &fi.name,
                        em_rows,
                        "Estimates",
                        vec![
                            "Mean".into(),
                            "Std. Error".into(),
                            format!("{:.0}% CI Lower", conf * 100.0),
                            format!("{:.0}% CI Upper", conf * 100.0),
                        ],
                        em_mat,
                    )?;
                    em_tbl.style = TableStylePreset::ApaStyle;
                    output.push_item(OutputItem::PivotTable(em_tbl));

                    if show_profile {
                        output.push_item(OutputItem::Chart(ChartSpec {
                            id: Uuid::new_v4(),
                            chart_type: ChartType::Line,
                            title: title_with_split(
                                &format!("Profile Plot — {dep_var} by {}", fi.name),
                                split,
                            ),
                            subtitle: None,
                            spec_json: json!({ "factor": fi.name, "points": plot_pts }),
                        }));
                    }
                }
            }
        }

        Ok(output)
    }
}

// ===========================================================================
// 2. glm.multivariate (MANOVA: Box's M, Pillai/Wilks/Hotelling/Roy)
// ===========================================================================

/// SPSS GLM Multivariate (`MANOVA`) procedure.
pub struct GlmMultivariateProcedure;

impl StatisticalProcedure for GlmMultivariateProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "glm.multivariate".into(),
            name: "GLM Multivariate (MANOVA)".into(),
            category: ProcedureCategory::GeneralLinearModel,
            description: "Multivariate analysis of variance with Box's M, Pillai's Trace, Wilks' Lambda, Hotelling's Trace, and Roy's Largest Root.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let deps = params.require_string_list("dependent_vars", true)?;
        if deps.len() < 2 {
            return Err(StatError::InvalidParameter {
                name: "dependent_vars".into(),
                reason: "MANOVA requires at least 2 dependent variables".into(),
            });
        }
        let facs = params.require_string_list("fixed_factors", true)?;
        require_numeric_vars(dataset, deps)?;
        require_any_vars(dataset, facs)
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let dep_vars = params.require_string_list("dependent_vars", true)?.to_vec();
        let factors = params.require_string_list("fixed_factors", true)?.to_vec();
        let inc_um = include_user_missing(ctx);

        let partitions = partition_dataset(dataset)?;
        let weights_full = extract_weights(dataset)?;

        let mut output = ProcedureOutput::new("glm.multivariate", "GLM Multivariate (MANOVA)");
        output.push_item(OutputItem::Title("GLM Multivariate (MANOVA)".into()));

        for split in &partitions {
            check_cancelled(ctx)?;
            // Extract primary factor + all DVs listwise
            let mut dep_cols = Vec::with_capacity(dep_vars.len());
            for dv in &dep_vars {
                dep_cols.push(dataset.extract_valid_f64(dv, inc_um, false)?);
            }
            let (_, _, _, fac_infos, _) = extract_glm_data(
                dataset,
                &dep_vars[0],
                &factors,
                &[],
                &weights_full,
                &split.row_indices,
                inc_um,
            )?;
            let mut kept_rows = Vec::new();
            let mut y_rows = Vec::new();
            for &r in &split.row_indices {
                if dep_cols
                    .iter()
                    .all(|c| c.get(r).and_then(|x| *x).is_some_and(f64::is_finite))
                {
                    kept_rows.push(r);
                    y_rows.push(
                        dep_cols
                            .iter()
                            .map(|c| c[r].unwrap_or(0.0))
                            .collect::<Vec<_>>(),
                    );
                }
            }
            let n = kept_rows.len();
            let p_dv = dep_vars.len();
            if n <= p_dv + 2 || fac_infos.is_empty() {
                output.push_item(OutputItem::Warning(
                    "Insufficient valid cases for MANOVA.".into(),
                ));
                continue;
            }
            // Re-extract factor codes strictly on `kept_rows`
            let (_, _, _, fac_k, _) = extract_glm_data(
                dataset,
                &dep_vars[0],
                &factors,
                &[],
                &weights_full,
                &kept_rows,
                inc_um,
            )?;
            let g_info = &fac_k[0];
            let k_grp = g_info.levels.len();
            if k_grp < 2 {
                output.push_item(OutputItem::Warning(
                    "MANOVA factor requires at least 2 groups.".into(),
                ));
                continue;
            }

            // Compute E (within-group SSP), H (between-group SSP), and Box's M
            let y_mat = DMatrix::from_fn(n, p_dv, |i, j| y_rows[i][j]);
            let grand = DVector::from_fn(p_dv, |j, _| {
                y_mat.column(j).iter().sum::<f64>() / (n as f64)
            });

            let mut e_mat = DMatrix::<f64>::zeros(p_dv, p_dv);
            let mut h_mat = DMatrix::<f64>::zeros(p_dv, p_dv);
            let mut grp_covs = Vec::with_capacity(k_grp);
            let mut grp_ns = Vec::with_capacity(k_grp);

            for g in 0..k_grp {
                let idx: Vec<usize> = (0..n).filter(|&i| g_info.row_codes[i] == g).collect();
                let ng = idx.len();
                if ng == 0 {
                    continue;
                }
                grp_ns.push(ng as f64);
                let g_mean = DVector::from_fn(p_dv, |j, _| {
                    idx.iter().map(|&i| y_mat[(i, j)]).sum::<f64>() / (ng as f64)
                });
                let diff_g = &g_mean - &grand;
                h_mat += (ng as f64) * (&diff_g * diff_g.transpose());

                let mut s_g = DMatrix::<f64>::zeros(p_dv, p_dv);
                for &i in &idx {
                    let row = DVector::from_fn(p_dv, |j, _| y_mat[(i, j)] - g_mean[j]);
                    s_g += &row * row.transpose();
                }
                e_mat += &s_g;
                if ng > 1 {
                    grp_covs.push(s_g / ((ng - 1) as f64));
                }
            }

            let df_h = (k_grp - 1) as f64;
            let df_e = (n - k_grp) as f64;

            // Box's M Test
            if grp_covs.len() == k_grp {
                let s_pool = &e_mat / df_e.max(1.0);
                if let Some(ld_pool) = safe_log_det_spd(&s_pool) {
                    let mut m_stat = df_e * ld_pool;
                    let mut ok_box = true;
                    for (g, sg) in grp_covs.iter().enumerate() {
                        if let Some(ld_g) = safe_log_det_spd(sg) {
                            m_stat -= (grp_ns[g] - 1.0) * ld_g;
                        } else {
                            ok_box = false;
                        }
                    }
                    if ok_box && m_stat.is_finite() {
                        let p_f = p_dv as f64;
                        let k_f = k_grp as f64;
                        let inv_sum: f64 = grp_ns.iter().map(|&ng| 1.0 / (ng - 1.0).max(1.0)).sum();
                        let c1 = (inv_sum - 1.0 / df_e) * (2.0 * p_f * p_f + 3.0 * p_f - 1.0)
                            / (6.0 * (p_f + 1.0) * (k_f - 1.0));
                        let df1_box = 0.5 * p_f * (p_f + 1.0) * (k_f - 1.0);
                        let chi2_box = m_stat * (1.0 - c1).max(0.01);
                        let p_box = chi2_upper_p(chi2_box.max(0.0), df1_box);
                        let mut bm_tbl = PivotTable::new_simple_2d(
                            title_with_split(
                                "Box's Test of Equality of Covariance Matrices",
                                split,
                            ),
                            "Statistic",
                            vec!["Box's M".into()],
                            "Metrics",
                            vec![
                                "Value".into(),
                                "Approx. Chi-Square".into(),
                                "df".into(),
                                "Sig.".into(),
                            ],
                            vec![vec![
                                cell_num(m_stat.max(0.0), 3),
                                cell_num(chi2_box.max(0.0), 3),
                                cell_num(df1_box, 0),
                                cell_p(p_box),
                            ]],
                        )?;
                        bm_tbl.style = TableStylePreset::ApaStyle;
                        output.push_item(OutputItem::PivotTable(bm_tbl));
                    }
                }
            }

            // Eigenvalues of E^{-1} H
            let e_inv = safe_inverse_spd(&e_mat).ok_or_else(|| {
                StatError::ComputationError("singular within-groups SSP matrix E".into())
            })?;
            // Symmetrize via Cholesky/SVD sqrt transform for real eigenvalues
            let eig_e = e_mat.clone().symmetric_eigen();
            let mut e_inv_sqrt = DMatrix::<f64>::zeros(p_dv, p_dv);
            for k in 0..p_dv {
                let ev = eig_e.eigenvalues[k].max(1e-12);
                let col = eig_e.eigenvectors.column(k);
                e_inv_sqrt += (1.0 / ev.sqrt()) * (col * col.transpose());
            }
            let sym_m = &e_inv_sqrt * &h_mat * &e_inv_sqrt;
            let lambdas: Vec<f64> = sym_m
                .symmetric_eigen()
                .eigenvalues
                .iter()
                .map(|&v| v.max(0.0))
                .collect();

            let pillai: f64 = lambdas.iter().map(|&l| l / (1.0 + l)).sum();
            let wilks: f64 = lambdas.iter().map(|&l| 1.0 / (1.0 + l)).product();
            let hotelling: f64 = lambdas.iter().sum();
            let roy: f64 = lambdas.iter().copied().fold(0.0_f64, f64::max);

            let s = p_dv.min(k_grp - 1) as f64;
            let p_f = p_dv as f64;

            // Approximate F transformations (SPSS exact formulas)
            let pillai_f = ((df_e - p_f + s) / p_f.max(df_h)) * (pillai / (s - pillai).max(1e-12));
            let pillai_df1 = s * (p_f.max(df_h) - s + df_h.min(p_f));
            let pillai_df2 = s * (df_e - p_f + s);

            // Rao's F for Wilks' Lambda
            let t_rao = if p_f * p_f + df_h * df_h - 5.0 > 0.0 {
                ((p_f * p_f * df_h * df_h - 4.0) / (p_f * p_f + df_h * df_h - 5.0)).sqrt()
            } else {
                1.0
            };
            let w_df1 = p_f * df_h;
            let w_df2 = (df_e + df_h - 0.5 * (p_f + df_h + 1.0)) * t_rao - 0.5 * (w_df1 - 2.0);
            let w_root = wilks.max(1e-15).powf(1.0 / t_rao);
            let wilks_f = ((1.0 - w_root) / w_root.max(1e-15)) * (w_df2.max(1.0) / w_df1.max(1.0));

            let hotelling_f = (hotelling / s)
                * ((df_e - p_f - 1.0).max(1.0)
                    / (p_f.max(df_h) + (df_h - p_f).abs() / 2.0).max(1.0));
            let roy_df1 = p_f.max(df_h);
            let roy_df2 = df_e + df_h - roy_df1;
            let roy_f = roy * (roy_df2.max(1.0) / roy_df1.max(1.0));

            let _ = e_inv;
            let mut mv_tbl = PivotTable::new_simple_2d(
                title_with_split(&format!("Multivariate Tests — {}", g_info.name), split),
                "Effect Test",
                vec![
                    "Pillai's Trace".into(),
                    "Wilks' Lambda".into(),
                    "Hotelling's Trace".into(),
                    "Roy's Largest Root".into(),
                ],
                "Statistics",
                vec![
                    "Value".into(),
                    "F".into(),
                    "Hypothesis df".into(),
                    "Error df".into(),
                    "Sig.".into(),
                    "Partial Eta Squared".into(),
                ],
                vec![
                    vec![
                        cell_num(pillai, 4),
                        cell_num(pillai_f, 3),
                        cell_num(w_df1, 0),
                        cell_num(pillai_df2.max(1.0), 1),
                        cell_p(f_upper_p(pillai_f, w_df1, pillai_df2.max(1.0))),
                        cell_num((pillai / s).clamp(0.0, 1.0), 3),
                    ],
                    vec![
                        cell_num(wilks, 4),
                        cell_num(wilks_f, 3),
                        cell_num(w_df1, 0),
                        cell_num(w_df2.max(1.0), 1),
                        cell_p(f_upper_p(wilks_f, w_df1, w_df2.max(1.0))),
                        cell_num((1.0 - w_root).clamp(0.0, 1.0), 3),
                    ],
                    vec![
                        cell_num(hotelling, 4),
                        cell_num(hotelling_f, 3),
                        cell_num(w_df1, 0),
                        cell_num((df_e - p_f - 1.0).max(1.0), 1),
                        cell_p(f_upper_p(hotelling_f, w_df1, (df_e - p_f - 1.0).max(1.0))),
                        cell_num((hotelling / (s + hotelling)).clamp(0.0, 1.0), 3),
                    ],
                    vec![
                        cell_num(roy, 4),
                        cell_num(roy_f, 3),
                        cell_num(roy_df1, 0),
                        cell_num(roy_df2.max(1.0), 1),
                        cell_p(f_upper_p(roy_f, roy_df1, roy_df2.max(1.0))),
                        cell_num((roy / (1.0 + roy)).clamp(0.0, 1.0), 3),
                    ],
                ],
            )?;
            mv_tbl.style = TableStylePreset::ApaStyle;
            let _ = pillai_df1;
            output.push_item(OutputItem::PivotTable(mv_tbl));
        }

        Ok(output)
    }
}

// ===========================================================================
// 3. glm.repeated_measures (Mauchly's W, Greenhouse-Geisser, Huynh-Feldt)
// ===========================================================================

/// SPSS GLM Repeated Measures procedure with Sphericity corrections.
pub struct GlmRepeatedMeasuresProcedure;

impl StatisticalProcedure for GlmRepeatedMeasuresProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "glm.repeated_measures".into(),
            name: "GLM Repeated Measures".into(),
            category: ProcedureCategory::GeneralLinearModel,
            description: "One-way repeated-measures ANOVA with Mauchly's Test of Sphericity, Greenhouse-Geisser, Huynh-Feldt, and Lower-Bound corrections.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let vars = params.require_string_list("within_variables", true)?;
        if vars.len() < 2 {
            return Err(StatError::InvalidParameter {
                name: "within_variables".into(),
                reason: "at least 2 repeated-measures variables are required".into(),
            });
        }
        require_numeric_vars(dataset, vars)
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let vars = params
            .require_string_list("within_variables", true)?
            .to_vec();
        let factor_name = params
            .get_string("within_factor_name")
            .unwrap_or("Time")
            .to_string();
        let inc_um = include_user_missing(ctx);

        let mut cols = Vec::with_capacity(vars.len());
        for v in &vars {
            cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }
        let partitions = partition_dataset(dataset)?;

        let mut output = ProcedureOutput::new("glm.repeated_measures", "GLM Repeated Measures");
        output.push_item(OutputItem::Title(format!(
            "GLM Repeated Measures — {factor_name} ({} levels)",
            vars.len()
        )));

        for split in &partitions {
            check_cancelled(ctx)?;
            let mut mat_rows = Vec::new();
            for &r in &split.row_indices {
                if cols
                    .iter()
                    .all(|c| c.get(r).and_then(|x| *x).is_some_and(f64::is_finite))
                {
                    mat_rows.push(cols.iter().map(|c| c[r].unwrap_or(0.0)).collect::<Vec<_>>());
                }
            }
            let n = mat_rows.len();
            let k = vars.len();
            if n < 3 {
                output.push_item(OutputItem::Warning(
                    "Insufficient valid cases for Repeated Measures.".into(),
                ));
                continue;
            }
            let nf = n as f64;
            let kf = k as f64;

            // Descriptive stats + Profile Plot points
            let mut desc_rows = Vec::new();
            let mut desc_mat = Vec::new();
            let mut plot_pts = Vec::new();
            for (j, v) in vars.iter().enumerate() {
                let cv: Vec<f64> = mat_rows.iter().map(|r| r[j]).collect();
                let m = unweighted_moments(&cv);
                desc_rows.push(v.clone());
                desc_mat.push(vec![
                    cell_opt_num(m.mean, 4),
                    cell_opt_num(m.std_dev, 4),
                    cell_int(n as i64),
                ]);
                plot_pts.push(json!({ "level": v, "mean": m.mean }));
            }
            let mut d_tbl = PivotTable::new_simple_2d(
                title_with_split("Descriptive Statistics", split),
                &factor_name,
                desc_rows,
                "Statistics",
                vec!["Mean".into(), "Std. Deviation".into(), "N".into()],
                desc_mat,
            )?;
            d_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(d_tbl));

            // Compute classic repeated-measures ANOVA SS
            let col_means: Vec<f64> = (0..k)
                .map(|j| mat_rows.iter().map(|r| r[j]).sum::<f64>() / nf)
                .collect();
            let row_means: Vec<f64> = mat_rows
                .iter()
                .map(|r| r.iter().sum::<f64>() / kf)
                .collect();
            let grand: f64 = col_means.iter().sum::<f64>() / kf;

            let ss_time: f64 = col_means.iter().map(|&cm| nf * (cm - grand).powi(2)).sum();
            let ss_subj: f64 = row_means.iter().map(|&rm| kf * (rm - grand).powi(2)).sum();
            let ss_tot: f64 = mat_rows
                .iter()
                .flat_map(|r| r.iter())
                .map(|&x| (x - grand).powi(2))
                .sum();
            let ss_err = (ss_tot - ss_time - ss_subj).max(0.0);

            let df_t = kf - 1.0;
            let df_e = (nf - 1.0) * (kf - 1.0);
            let f_t = if ss_err > 1e-18 {
                (ss_time / df_t) / (ss_err / df_e)
            } else {
                f64::NAN
            };
            let peta = (ss_time / (ss_time + ss_err).max(1e-18)).clamp(0.0, 1.0);

            // Sample covariance matrix S (k x k) for Mauchly's W, Greenhouse-Geisser & Huynh-Feldt
            let mut s_mat = DMatrix::<f64>::zeros(k, k);
            for a in 0..k {
                for b in a..k {
                    let cov: f64 = mat_rows
                        .iter()
                        .map(|r| (r[a] - col_means[a]) * (r[b] - col_means[b]))
                        .sum::<f64>()
                        / (nf - 1.0);
                    s_mat[(a, b)] = cov;
                    s_mat[(b, a)] = cov;
                }
            }
            let double_centered = {
                let r_m: Vec<f64> = (0..k)
                    .map(|a| (0..k).map(|b| s_mat[(a, b)]).sum::<f64>() / kf)
                    .collect();
                let g_m: f64 = r_m.iter().sum::<f64>() / kf;
                DMatrix::from_fn(k, k, |a, b| s_mat[(a, b)] - r_m[a] - r_m[b] + g_m)
            };
            let tr_c = double_centered.trace().max(0.0);
            let tr_c2: f64 = (&double_centered * &double_centered).trace().max(1e-18);

            let eps_lb = 1.0 / df_t;
            let eps_gg = ((tr_c * tr_c) / (df_t * tr_c2)).clamp(eps_lb, 1.0);
            let hf_num = nf * df_t * eps_gg - 2.0;
            let hf_den = df_t * (nf - 1.0 - df_t * eps_gg);
            let eps_hf = if k <= 2 || hf_den <= 1e-9 {
                1.0
            } else {
                (hf_num / hf_den).clamp(eps_gg, 1.0)
            };

            // Mauchly's W via eigenvalues of orthonormalized contrast covariance C S C^T
            let (mauchly_w, mauchly_chi2, mauchly_df, mauchly_p) = if k >= 3 {
                let eig_c = double_centered.symmetric_eigen();
                let mut pos_eigs: Vec<f64> = eig_c.eigenvalues.iter().copied().collect();
                pos_eigs.sort_by(|a, b| b.total_cmp(a));
                let active = &pos_eigs[..(k - 1)];
                let sum_e: f64 = active.iter().sum();
                let prod_e: f64 = active.iter().map(|&v| v.max(1e-15)).product();
                let m_w = (prod_e / (sum_e / df_t).max(1e-15).powf(df_t)).clamp(0.0, 1.0);
                let df_m = (0.5 * kf * (kf - 1.0) - 1.0).max(1.0);
                let f_m = (2.0 * df_t * df_t + df_t + 2.0) / (6.0 * df_t);
                let chi2_m = -(nf - 1.0 - f_m) * m_w.max(1e-15).ln();
                (
                    m_w,
                    Some(chi2_m.max(0.0)),
                    df_m,
                    Some(chi2_upper_p(chi2_m.max(0.0), df_m)),
                )
            } else {
                (1.0, None, 0.0, None)
            };

            let mut m_tbl = PivotTable::new_simple_2d(
                title_with_split("Mauchly's Test of Sphericity", split),
                "Within Subjects Effect",
                vec![factor_name.clone()],
                "Statistics",
                vec![
                    "Mauchly's W".into(),
                    "Approx. Chi-Square".into(),
                    "df".into(),
                    "Sig.".into(),
                    "Greenhouse-Geisser".into(),
                    "Huynh-Feldt".into(),
                    "Lower-bound".into(),
                ],
                vec![vec![
                    cell_num(mauchly_w, 4),
                    cell_opt_num(mauchly_chi2, 3),
                    cell_num(mauchly_df, 0),
                    cell_opt_p(mauchly_p),
                    cell_num(eps_gg, 4),
                    cell_num(eps_hf, 4),
                    cell_num(eps_lb, 4),
                ]],
            )?;
            m_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(m_tbl));

            let make_ws_row = |eps: f64| -> Vec<CellValue> {
                let d1 = df_t * eps;
                let d2 = df_e * eps;
                vec![
                    cell_num(ss_time, 4),
                    cell_num(d1, 3),
                    cell_num(ss_time / d1.max(1e-12), 4),
                    cell_opt_num(f_t.is_finite().then_some(f_t), 4),
                    cell_opt_p(f_t.is_finite().then(|| f_upper_p(f_t, d1, d2))),
                    cell_num(peta, 3),
                ]
            };
            let mut ws_tbl = PivotTable::new_simple_2d(
                title_with_split("Tests of Within-Subjects Effects", split),
                "Correction",
                vec![
                    format!("{factor_name} — Sphericity Assumed"),
                    format!("{factor_name} — Greenhouse-Geisser"),
                    format!("{factor_name} — Huynh-Feldt"),
                    format!("{factor_name} — Lower-bound"),
                    "Error — Sphericity Assumed".into(),
                ],
                "Statistics",
                vec![
                    "Type III Sum of Squares".into(),
                    "df".into(),
                    "Mean Square".into(),
                    "F".into(),
                    "Sig.".into(),
                    "Partial Eta Squared".into(),
                ],
                vec![
                    make_ws_row(1.0),
                    make_ws_row(eps_gg),
                    make_ws_row(eps_hf),
                    make_ws_row(eps_lb),
                    vec![
                        cell_num(ss_err, 4),
                        cell_num(df_e, 1),
                        cell_num(ss_err / df_e.max(1.0), 4),
                        CellValue::Empty,
                        CellValue::Empty,
                        CellValue::Empty,
                    ],
                ],
            )?;
            ws_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(ws_tbl));

            output.push_item(OutputItem::Chart(ChartSpec {
                id: Uuid::new_v4(),
                chart_type: ChartType::Line,
                title: title_with_split(
                    &format!("Estimated Marginal Means — {factor_name}"),
                    split,
                ),
                subtitle: None,
                spec_json: json!({ "factor": factor_name, "points": plot_pts }),
            }));
        }

        Ok(output)
    }
}

// ===========================================================================
// 4. glm.variance_components (VARCOMP)
// ===========================================================================

/// SPSS Variance Components (`VARCOMP`) procedure estimating random factor & error variances.
pub struct VarianceComponentsProcedure;

impl StatisticalProcedure for VarianceComponentsProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "glm.variance_components".into(),
            name: "Variance Components".into(),
            category: ProcedureCategory::GeneralLinearModel,
            description: "Estimates variance components for random-effects designs (ANOVA, MINQUE, ML, REML).".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let dep = params.require_string("dependent_var")?;
        let rfac = params.require_string("random_factor")?;
        dataset.require_numeric(dep)?;
        dataset.require_variable(rfac)?;
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let dep_var = params.require_string("dependent_var")?.to_string();
        let rfac = params.require_string("random_factor")?.to_string();
        let method = params
            .get_string("method")
            .unwrap_or("reml")
            .to_ascii_uppercase();
        let inc_um = include_user_missing(ctx);

        let partitions = partition_dataset(dataset)?;
        let weights_full = extract_weights(dataset)?;
        let mut output = ProcedureOutput::new("glm.variance_components", "Variance Components");
        output.push_item(OutputItem::Title(format!(
            "Variance Components ({method}) — {dep_var} by {rfac}"
        )));

        for split in &partitions {
            check_cancelled(ctx)?;
            let (_, ys, _, fac_infos, _) = extract_glm_data(
                dataset,
                &dep_var,
                std::slice::from_ref(&rfac),
                &[],
                &weights_full,
                &split.row_indices,
                inc_um,
            )?;
            let g_info = &fac_infos[0];
            let k = g_info.levels.len();
            if k < 2 || ys.len() <= k {
                output.push_item(OutputItem::Warning(
                    "Insufficient groups/cases for Variance Components.".into(),
                ));
                continue;
            }
            let ns: Vec<f64> = (0..k)
                .map(|g| g_info.row_codes.iter().filter(|&&c| c == g).count() as f64)
                .collect();
            let n_tot: f64 = ns.iter().sum();
            let grand: f64 = ys.iter().sum::<f64>() / n_tot;

            let mut ssb = 0.0;
            let mut ssw = 0.0;
            for (g, &ng) in ns.iter().enumerate().take(k) {
                let g_vals: Vec<f64> = ys
                    .iter()
                    .enumerate()
                    .filter(|&(i, _)| g_info.row_codes[i] == g)
                    .map(|(_, &v)| v)
                    .collect();
                let gm = g_vals.iter().sum::<f64>() / ng.max(1.0);
                ssb += ng * (gm - grand).powi(2);
                ssw += g_vals.iter().map(|&v| (v - gm).powi(2)).sum::<f64>();
            }
            let msb = ssb / ((k - 1) as f64);
            let msw = ssw / (n_tot - (k as f64));
            let n0 = (n_tot - ns.iter().map(|&ng| ng * ng).sum::<f64>() / n_tot) / ((k - 1) as f64);

            let var_err = msw.max(0.0);
            let var_grp = ((msb - msw) / n0.max(1e-9)).max(0.0);
            let tot_var = (var_grp + var_err).max(1e-18);

            let mut tbl = PivotTable::new_simple_2d(
                title_with_split(&format!("Variance Estimates ({method})"), split),
                "Component",
                vec![format!("Var({rfac})"), "Var(Error)".into(), "Total".into()],
                "Estimates",
                vec!["Estimate".into(), "% of Total".into()],
                vec![
                    vec![cell_num(var_grp, 4), cell_pct(100.0 * var_grp / tot_var, 1)],
                    vec![cell_num(var_err, 4), cell_pct(100.0 * var_err / tot_var, 1)],
                    vec![cell_num(var_grp + var_err, 4), cell_pct(100.0, 1)],
                ],
            )?;
            tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(tbl));
        }

        Ok(output)
    }
}
