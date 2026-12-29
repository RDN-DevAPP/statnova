//! Dimension Reduction procedures:
//! - `ml.factor_analysis` (PCA, PAF, ULS, GLS, ML; Varimax/Quartimax/Equamax/Direct Oblimin/Promax)
//! - `ml.correspondence` (Simple Correspondence Analysis & Multiple Correspondence Analysis / HOMALS)
//! - `ml.catpca` (Categorical Principal Components Analysis via Optimal Scaling ALS)
//! - `ml.catreg` (Categorical Regression via Optimal Scaling ALS + Pratt's Importance)

use indexmap::IndexMap;
use nalgebra::{DMatrix, DVector};
use serde_json::json;
use stat_base::common::{
    cell_int, cell_num, cell_p, cell_pct, check_cancelled, chi2_upper_p, extract_category_column,
    extract_weights, f_upper_p, include_user_missing, partition_dataset, require_any_vars,
    require_numeric_vars, title_with_split, CategorySortKey,
};
use stat_core::prelude::{
    CellValue, ChartType, Dataset, ExecutionContext, MeasureLevel, OutputItem, PivotTable,
    ProcedureCategory, ProcedureMetadata, ProcedureOutput, ProcedureParams, StatError, StatResult,
    StatisticalProcedure,
};

use crate::common::{
    extract_listwise_indexed, make_chart, pava_non_decreasing, pseudo_inverse, safe_inv_spd,
    safe_log_det, save_numeric_column, solve_ridge, standardize_weighted_vec,
    symmetric_eigen_sorted, weighted_cov_corr,
};

// ===========================================================================
// 1. FACTOR ANALYSIS (`ml.factor_analysis`)
// ===========================================================================

/// Factor extraction algorithm.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExtractionMethod {
    Pca,
    Paf,
    Uls,
    Gls,
    Ml,
}

impl ExtractionMethod {
    fn from_param(s: Option<&str>) -> Self {
        match s.map(|v| v.to_ascii_lowercase()).as_deref() {
            Some("paf") | Some("principal_axis") => Self::Paf,
            Some("uls") => Self::Uls,
            Some("gls") => Self::Gls,
            Some("ml") | Some("maximum_likelihood") => Self::Ml,
            _ => Self::Pca,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Pca => "Principal Component Analysis",
            Self::Paf => "Principal Axis Factoring",
            Self::Uls => "Unweighted Least Squares",
            Self::Gls => "Generalized Least Squares",
            Self::Ml => "Maximum Likelihood",
        }
    }
}

/// Factor rotation method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RotationMethod {
    None,
    Varimax,
    Quartimax,
    Equamax,
    DirectOblimin,
    Promax,
}

impl RotationMethod {
    fn from_param(s: Option<&str>) -> Self {
        match s.map(|v| v.to_ascii_lowercase()).as_deref() {
            Some("varimax") => Self::Varimax,
            Some("quartimax") => Self::Quartimax,
            Some("equamax") => Self::Equamax,
            Some("direct_oblimin") | Some("oblimin") => Self::DirectOblimin,
            Some("promax") => Self::Promax,
            _ => Self::None,
        }
    }

    fn is_oblique(self) -> bool {
        matches!(self, Self::DirectOblimin | Self::Promax)
    }

    fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Varimax => "Varimax with Kaiser Normalization",
            Self::Quartimax => "Quartimax with Kaiser Normalization",
            Self::Equamax => "Equamax with Kaiser Normalization",
            Self::DirectOblimin => "Oblimin with Kaiser Normalization",
            Self::Promax => "Promax with Kaiser Normalization",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScoreMethod {
    Regression,
    Bartlett,
    AndersonRubin,
}

impl ScoreMethod {
    fn from_param(s: Option<&str>) -> Self {
        match s.map(|v| v.to_ascii_lowercase()).as_deref() {
            Some("bartlett") => Self::Bartlett,
            Some("anderson_rubin") | Some("ar") => Self::AndersonRubin,
            _ => Self::Regression,
        }
    }
}

/// Factor Analysis / Principal Component Analysis (`ml.factor_analysis`).
pub struct FactorAnalysisProcedure;

impl StatisticalProcedure for FactorAnalysisProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "ml.factor_analysis".into(),
            name: "Factor Analysis".into(),
            category: ProcedureCategory::DimensionReduction,
            description: "PCA, PAF, ULS, GLS, and ML factor extraction with orthogonal/oblique rotations, KMO/Bartlett, and factor scores.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let vars = params.require_string_list("variables", true)?;
        if vars.len() < 2 {
            return Err(StatError::InvalidParameter {
                name: "variables".into(),
                reason: "Factor analysis requires at least 2 numeric variables".into(),
            });
        }
        require_numeric_vars(dataset, vars)?;
        if let Some(k) = params.get_i64("n_factors") {
            if k < 1 || (k as usize) > vars.len() {
                return Err(StatError::InvalidParameter {
                    name: "n_factors".into(),
                    reason: format!("n_factors must be between 1 and {}", vars.len()),
                });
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
        let vars = params.require_string_list("variables", true)?.to_vec();
        let p = vars.len();
        let extraction = ExtractionMethod::from_param(params.get_string("extraction"));
        let rotation = RotationMethod::from_param(params.get_string("rotation"));
        let score_method = ScoreMethod::from_param(params.get_string("score_method"));
        let eigen_cutoff = params.get_f64("eigenvalue_cutoff").unwrap_or(1.0).max(0.0);
        let fixed_n_factors = params
            .get_i64("n_factors")
            .filter(|&k| k >= 1)
            .map(|k| (k as usize).min(p));
        let use_fixed = params
            .get_string("extraction_criterion")
            .map(|s| s.eq_ignore_ascii_case("fixed"))
            .unwrap_or(fixed_n_factors.is_some());
        let suppress_small = params.get_f64("suppress_small").unwrap_or(0.0).abs();
        let sort_by_size = params.get_bool("sort_by_size").unwrap_or(false);
        let save_scores = params.get_bool("save_scores").unwrap_or(false);
        let oblimin_delta = params.get_f64("delta").unwrap_or(0.0);
        let promax_kappa = params.get_f64("kappa").unwrap_or(4.0).clamp(1.0, 10.0);
        let max_iter = params.get_i64("max_iter").unwrap_or(50).clamp(10, 500) as usize;

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;

        let mut raw_cols = Vec::with_capacity(p);
        for v in &vars {
            raw_cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }

        let mut output = ProcedureOutput::new("ml.factor_analysis", "Factor Analysis");
        let mut score_saves: Vec<(Vec<usize>, Vec<Vec<f64>>)> = Vec::new();
        let mut max_saved_factors = 0usize;

        for split in &partitions {
            check_cancelled(ctx)?;
            let (kept_rows, data, ws) =
                extract_listwise_indexed(&raw_cols, &weights_full, &split.row_indices);
            let n = data.len();
            if n < p + 1 {
                output.warnings.push(format!(
                    "{}: insufficient valid cases ({n}) for {p} variables; skipped.",
                    split.label
                ));
                continue;
            }
            let w_sum: f64 = ws.iter().copied().sum();
            let (means, sds, _cov, corr) = weighted_cov_corr(&data, &ws)?;

            // 1. Descriptive Statistics table
            let mut desc_rows = Vec::with_capacity(p);
            for j in 0..p {
                desc_rows.push(vec![
                    cell_num(means[j], 4),
                    cell_num(sds[j], 4),
                    cell_int(w_sum.round() as i64),
                ]);
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Descriptive Statistics", split),
                "Variable",
                vars.clone(),
                "Statistics",
                vec!["Mean".into(), "Std. Deviation".into(), "Analysis N".into()],
                desc_rows,
            )?));

            // 2. Correlation Matrix (+ determinant)
            let det_r = safe_log_det(&corr).map(f64::exp).unwrap_or(0.0);
            let mut corr_rows = Vec::with_capacity(p);
            for i in 0..p {
                let mut row = Vec::with_capacity(p);
                for j in 0..p {
                    row.push(cell_num(corr[(i, j)], 3));
                }
                corr_rows.push(row);
            }
            let mut corr_tbl = PivotTable::new_simple_2d(
                title_with_split("Correlation Matrix", split),
                "Variable",
                vars.clone(),
                "Variable",
                vars.clone(),
                corr_rows,
            )?;
            corr_tbl.add_footnote("a", format!("Determinant = {det_r:.6}"));
            output.push_item(OutputItem::PivotTable(corr_tbl));

            // 3. KMO & Bartlett's Test + Anti-Image MSA
            let r_inv = safe_inv_spd(&corr).unwrap_or_else(|| DMatrix::identity(p, p));
            let mut anti_corr = DMatrix::<f64>::zeros(p, p);
            let mut sum_r2 = 0.0_f64;
            let mut sum_q2 = 0.0_f64;
            let mut msa = vec![0.0_f64; p];
            for i in 0..p {
                let mut si_r2 = 0.0_f64;
                let mut si_q2 = 0.0_f64;
                for j in 0..p {
                    if i == j {
                        continue;
                    }
                    let rij = corr[(i, j)];
                    let denom = (r_inv[(i, i)].abs() * r_inv[(j, j)].abs()).sqrt();
                    let qij = if denom > 1e-15 {
                        -r_inv[(i, j)] / denom
                    } else {
                        0.0
                    };
                    anti_corr[(i, j)] = -qij;
                    si_r2 += rij * rij;
                    si_q2 += qij * qij;
                    sum_r2 += rij * rij;
                    sum_q2 += qij * qij;
                }
                msa[i] = if si_r2 + si_q2 > 1e-15 {
                    si_r2 / (si_r2 + si_q2)
                } else {
                    0.0
                };
                anti_corr[(i, i)] = msa[i];
            }
            let kmo = if sum_r2 + sum_q2 > 1e-15 {
                sum_r2 / (sum_r2 + sum_q2)
            } else {
                0.0
            };
            let bartlett_df = (p * (p - 1)) as f64 / 2.0;
            let bartlett_chi2 = if det_r > 1e-300 {
                -((w_sum - 1.0) - (2.0 * (p as f64) + 5.0) / 6.0) * det_r.ln()
            } else {
                f64::NAN
            };
            let bartlett_p = if bartlett_chi2.is_finite() && bartlett_chi2 >= 0.0 {
                chi2_upper_p(bartlett_chi2, bartlett_df)
            } else {
                f64::NAN
            };

            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("KMO and Bartlett's Test", split),
                "Measure",
                vec![
                    "Kaiser-Meyer-Olkin Measure of Sampling Adequacy".into(),
                    "Bartlett's Test of Sphericity: Approx. Chi-Square".into(),
                    "Bartlett's Test of Sphericity: df".into(),
                    "Bartlett's Test of Sphericity: Sig.".into(),
                ],
                "Value",
                vec!["Statistic".into()],
                vec![
                    vec![cell_num(kmo, 3)],
                    vec![cell_num(bartlett_chi2, 3)],
                    vec![cell_int(bartlett_df as i64)],
                    vec![cell_p(bartlett_p)],
                ],
            )?));

            let mut anti_rows = Vec::with_capacity(p);
            for i in 0..p {
                let mut row = Vec::with_capacity(p);
                for j in 0..p {
                    row.push(cell_num(anti_corr[(i, j)], 3));
                }
                anti_rows.push(row);
            }
            let mut anti_tbl = PivotTable::new_simple_2d(
                title_with_split("Anti-image Correlation Matrix", split),
                "Variable",
                vars.clone(),
                "Variable",
                vars.clone(),
                anti_rows,
            )?;
            anti_tbl.add_footnote(
                "a",
                "Diagonal elements are Measures of Sampling Adequacy (MSA).",
            );
            output.push_item(OutputItem::PivotTable(anti_tbl));

            // 4. Initial eigenvalues of R
            let (init_eigs, init_vecs) = symmetric_eigen_sorted(&corr);
            let m = if use_fixed {
                fixed_n_factors.unwrap_or(1).clamp(1, p)
            } else {
                init_eigs
                    .iter()
                    .filter(|&&ev| ev >= eigen_cutoff)
                    .count()
                    .clamp(1, p)
            };

            // Initial communalities: 1.0 for PCA, SMC = 1 - 1/r_inv_ii for others
            let smc: Vec<f64> = (0..p)
                .map(|i| {
                    let diag = r_inv[(i, i)];
                    if diag > 1.0 {
                        (1.0 - 1.0 / diag).clamp(0.05, 0.999)
                    } else {
                        0.5
                    }
                })
                .collect();
            let init_comm = match extraction {
                ExtractionMethod::Pca => vec![1.0; p],
                _ => smc.clone(),
            };

            // 5. Factor Extraction
            let (loadings, extr_comm, ml_gof) = extract_factors(
                &corr, &init_eigs, &init_vecs, &init_comm, m, extraction, max_iter, w_sum,
            );

            // Communalities Table
            let comm_rows: Vec<Vec<CellValue>> = (0..p)
                .map(|i| vec![cell_num(init_comm[i], 3), cell_num(extr_comm[i], 3)])
                .collect();
            let mut comm_tbl = PivotTable::new_simple_2d(
                title_with_split("Communalities", split),
                "Variable",
                vars.clone(),
                "Communalities",
                vec!["Initial".into(), "Extraction".into()],
                comm_rows,
            )?;
            comm_tbl.add_footnote("a", format!("Extraction Method: {}.", extraction.label()));
            output.push_item(OutputItem::PivotTable(comm_tbl));

            // ML Goodness-of-fit test if ML extraction
            if let Some((chi2, df, pval)) = ml_gof {
                output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                    title_with_split("Goodness-of-fit Test", split),
                    "Test",
                    vec!["Maximum Likelihood".into()],
                    "Statistics",
                    vec!["Chi-Square".into(), "df".into(), "Sig.".into()],
                    vec![vec![cell_num(chi2, 3), cell_int(df), cell_p(pval)]],
                )?));
            }

            // 6. Rotation
            let rot_res =
                rotate_loadings(&loadings, rotation, oblimin_delta, promax_kappa, max_iter);

            // 7. Total Variance Explained
            let extr_ss: Vec<f64> = (0..m)
                .map(|k| (0..p).map(|i| loadings[(i, k)].powi(2)).sum::<f64>())
                .collect();
            let rot_ss: Option<Vec<f64>> = if rotation == RotationMethod::None || m < 2 {
                None
            } else if rotation.is_oblique() {
                // For oblique rotation, SSL is diagonal of (Pattern * Phi * Pattern^T) or Structure^T * Pattern
                let sp = rot_res.structure.transpose() * &rot_res.pattern;
                Some((0..m).map(|k| sp[(k, k)].max(0.0)).collect())
            } else {
                Some(
                    (0..m)
                        .map(|k| (0..p).map(|i| rot_res.pattern[(i, k)].powi(2)).sum::<f64>())
                        .collect(),
                )
            };

            let mut tve_cols = vec![
                "Initial Total".into(),
                "Initial % of Variance".into(),
                "Initial Cumulative %".into(),
                "Extraction Total".into(),
                "Extraction % of Variance".into(),
                "Extraction Cumulative %".into(),
            ];
            if rot_ss.is_some() {
                tve_cols.push("Rotation Total".into());
                if !rotation.is_oblique() {
                    tve_cols.push("Rotation % of Variance".into());
                    tve_cols.push("Rotation Cumulative %".into());
                }
            }
            let mut tve_rows = Vec::with_capacity(p);
            let mut cum_init = 0.0;
            let mut cum_extr = 0.0;
            let mut cum_rot = 0.0;
            let pf = p as f64;
            for i in 0..p {
                let ev = init_eigs[i].max(0.0);
                let pct_i = 100.0 * ev / pf;
                cum_init += pct_i;
                let mut row = vec![cell_num(ev, 3), cell_pct(pct_i, 3), cell_pct(cum_init, 3)];
                if i < m {
                    let e_val = extr_ss[i];
                    let pct_e = 100.0 * e_val / pf;
                    cum_extr += pct_e;
                    row.push(cell_num(e_val, 3));
                    row.push(cell_pct(pct_e, 3));
                    row.push(cell_pct(cum_extr, 3));
                } else {
                    row.push(CellValue::Empty);
                    row.push(CellValue::Empty);
                    row.push(CellValue::Empty);
                }
                if let Some(rss) = &rot_ss {
                    if i < m {
                        let r_val = rss[i];
                        row.push(cell_num(r_val, 3));
                        if !rotation.is_oblique() {
                            let pct_r = 100.0 * r_val / pf;
                            cum_rot += pct_r;
                            row.push(cell_pct(pct_r, 3));
                            row.push(cell_pct(cum_rot, 3));
                        }
                    } else {
                        row.push(CellValue::Empty);
                        if !rotation.is_oblique() {
                            row.push(CellValue::Empty);
                            row.push(CellValue::Empty);
                        }
                    }
                }
                tve_rows.push(row);
            }
            let comp_labels: Vec<String> = (1..=p).map(|i| i.to_string()).collect();
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Total Variance Explained", split),
                if extraction == ExtractionMethod::Pca {
                    "Component"
                } else {
                    "Factor"
                },
                comp_labels,
                "Variance",
                tve_cols,
                tve_rows,
            )?));

            // 8. Scree Plot
            let scree_pts: Vec<serde_json::Value> = init_eigs
                .iter()
                .enumerate()
                .map(|(i, &ev)| json!({"component": i + 1, "eigenvalue": ev}))
                .collect();
            output.push_item(OutputItem::Chart(make_chart(
                ChartType::ScreePlot,
                title_with_split("Scree Plot", split),
                Some(format!("Extraction: {}", extraction.label())),
                json!({
                    "x_label": "Component / Factor Number",
                    "y_label": "Eigenvalue",
                    "cutoff": eigen_cutoff,
                    "points": scree_pts,
                }),
            )));

            // 9. Component / Factor Matrix (unrotated)
            let factor_col_labels: Vec<String> = (1..=m).map(|i| format!("{i}")).collect();
            let comp_tbl_title = if extraction == ExtractionMethod::Pca {
                "Component Matrix"
            } else {
                "Factor Matrix"
            };
            output.push_item(OutputItem::PivotTable(format_loading_table(
                &title_with_split(comp_tbl_title, split),
                &vars,
                &loadings,
                &factor_col_labels,
                suppress_small,
                sort_by_size,
                &format!(
                    "Extraction Method: {}. {} factors extracted.",
                    extraction.label(),
                    m
                ),
            )?));

            // 10. Rotated / Pattern / Structure / Transformation / Factor Correlation Matrices
            if rotation != RotationMethod::None && m >= 2 {
                if rotation.is_oblique() {
                    output.push_item(OutputItem::PivotTable(format_loading_table(
                        &title_with_split("Pattern Matrix", split),
                        &vars,
                        &rot_res.pattern,
                        &factor_col_labels,
                        suppress_small,
                        sort_by_size,
                        &format!("Rotation Method: {}.", rotation.label()),
                    )?));
                    output.push_item(OutputItem::PivotTable(format_loading_table(
                        &title_with_split("Structure Matrix", split),
                        &vars,
                        &rot_res.structure,
                        &factor_col_labels,
                        suppress_small,
                        sort_by_size,
                        &format!("Rotation Method: {}.", rotation.label()),
                    )?));
                    let mut phi_rows = Vec::with_capacity(m);
                    for i in 0..m {
                        phi_rows.push(
                            (0..m)
                                .map(|j| cell_num(rot_res.factor_corr[(i, j)], 3))
                                .collect(),
                        );
                    }
                    output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                        title_with_split("Factor Correlation Matrix", split),
                        "Factor",
                        factor_col_labels.clone(),
                        "Factor",
                        factor_col_labels.clone(),
                        phi_rows,
                    )?));
                } else {
                    let rot_title = if extraction == ExtractionMethod::Pca {
                        "Rotated Component Matrix"
                    } else {
                        "Rotated Factor Matrix"
                    };
                    output.push_item(OutputItem::PivotTable(format_loading_table(
                        &title_with_split(rot_title, split),
                        &vars,
                        &rot_res.pattern,
                        &factor_col_labels,
                        suppress_small,
                        sort_by_size,
                        &format!("Rotation Method: {}.", rotation.label()),
                    )?));
                    let mut trans_rows = Vec::with_capacity(m);
                    for i in 0..m {
                        trans_rows.push(
                            (0..m)
                                .map(|j| cell_num(rot_res.transform[(i, j)], 3))
                                .collect(),
                        );
                    }
                    output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                        title_with_split("Component Transformation Matrix", split),
                        "Component",
                        factor_col_labels.clone(),
                        "Component",
                        factor_col_labels.clone(),
                        trans_rows,
                    )?));
                }

                // Loading Scatter Plot (first 2 factors)
                let scatter_pts: Vec<serde_json::Value> = vars
                    .iter()
                    .enumerate()
                    .map(|(i, v)| {
                        json!({
                            "label": v,
                            "x": rot_res.pattern[(i, 0)],
                            "y": rot_res.pattern[(i, 1)],
                        })
                    })
                    .collect();
                output.push_item(OutputItem::Chart(make_chart(
                    ChartType::Scatter,
                    title_with_split("Component Plot in Rotated Space", split),
                    Some(rotation.label().to_string()),
                    json!({
                        "x_label": "Factor 1",
                        "y_label": "Factor 2",
                        "points": scatter_pts,
                    }),
                )));
            }

            // 11. Factor Score Coefficient Matrix & Optional Save
            let final_struct = if rotation != RotationMethod::None && m >= 2 {
                &rot_res.structure
            } else {
                &loadings
            };
            let final_pat = if rotation != RotationMethod::None && m >= 2 {
                &rot_res.pattern
            } else {
                &loadings
            };
            let score_weights = compute_score_coefficients(
                &corr,
                &r_inv,
                final_pat,
                final_struct,
                &extr_comm,
                score_method,
            );

            let mut sc_rows = Vec::with_capacity(p);
            for i in 0..p {
                sc_rows.push((0..m).map(|j| cell_num(score_weights[(i, j)], 3)).collect());
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Component Score Coefficient Matrix", split),
                "Variable",
                vars.clone(),
                "Factor",
                factor_col_labels.clone(),
                sc_rows,
            )?));

            if save_scores {
                // Compute standardized Z matrix and F = Z * W
                let mut scores_per_factor = vec![vec![0.0_f64; n]; m];
                for (row_i, row) in data.iter().enumerate() {
                    let mut z = vec![0.0_f64; p];
                    for j in 0..p {
                        z[j] = if sds[j] > 1e-15 {
                            (row[j] - means[j]) / sds[j]
                        } else {
                            0.0
                        };
                    }
                    for k in 0..m {
                        let mut s = 0.0;
                        for j in 0..p {
                            s += z[j] * score_weights[(j, k)];
                        }
                        scores_per_factor[k][row_i] = s;
                    }
                }
                max_saved_factors = max_saved_factors.max(m);
                score_saves.push((kept_rows, scores_per_factor));
            }
        }

        if save_scores && max_saved_factors > 0 {
            let mut saved_names = Vec::new();
            for k in 0..max_saved_factors {
                let mut all_rows = Vec::new();
                let mut all_vals = Vec::new();
                for (rows, per_fac) in &score_saves {
                    if let Some(vals) = per_fac.get(k) {
                        all_rows.extend_from_slice(rows);
                        all_vals.extend_from_slice(vals);
                    }
                }
                let prefix = format!("FAC{}", k + 1);
                let name = save_numeric_column(
                    dataset,
                    &prefix,
                    &format!("Factor score {} ({})", k + 1, extraction.label()),
                    &all_rows,
                    &all_vals,
                    5,
                    MeasureLevel::Scale,
                )?;
                saved_names.push(name);
            }
            output.push_item(OutputItem::Notes(vec![(
                "Saved Variables".into(),
                saved_names.join(", "),
            )]));
        }

        Ok(output)
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn extract_factors(
    corr: &DMatrix<f64>,
    init_eigs: &[f64],
    init_vecs: &DMatrix<f64>,
    init_comm: &[f64],
    m: usize,
    method: ExtractionMethod,
    max_iter: usize,
    w_sum: f64,
) -> (DMatrix<f64>, Vec<f64>, Option<(f64, i64, f64)>) {
    let p = corr.nrows();
    match method {
        ExtractionMethod::Pca => {
            let mut l = DMatrix::<f64>::zeros(p, m);
            for k in 0..m {
                let s = init_eigs[k].max(0.0).sqrt();
                for i in 0..p {
                    l[(i, k)] = init_vecs[(i, k)] * s;
                }
            }
            let comm: Vec<f64> = (0..p)
                .map(|i| (0..m).map(|k| l[(i, k)].powi(2)).sum::<f64>().min(1.0))
                .collect();
            (l, comm, None)
        }
        ExtractionMethod::Paf | ExtractionMethod::Uls => {
            let mut h2 = init_comm.to_vec();
            let mut l = DMatrix::<f64>::zeros(p, m);
            for _ in 0..max_iter {
                let mut r_red = corr.clone();
                for i in 0..p {
                    r_red[(i, i)] = h2[i].clamp(0.005, 0.999);
                }
                let (eigs, vecs) = symmetric_eigen_sorted(&r_red);
                for k in 0..m {
                    let s = eigs[k].max(0.0).sqrt();
                    for i in 0..p {
                        l[(i, k)] = vecs[(i, k)] * s;
                    }
                }
                let mut max_diff = 0.0_f64;
                for i in 0..p {
                    let new_h = (0..m)
                        .map(|k| l[(i, k)].powi(2))
                        .sum::<f64>()
                        .clamp(0.005, 0.999);
                    max_diff = max_diff.max((new_h - h2[i]).abs());
                    h2[i] = new_h;
                }
                if max_diff < 1e-4 {
                    break;
                }
            }
            (l, h2, None)
        }
        ExtractionMethod::Gls | ExtractionMethod::Ml => {
            // Iterative Joreskog / Lawley-Maxwell update on uniqueness Psi = diag(1 - h2)
            let mut psi: Vec<f64> = init_comm
                .iter()
                .map(|&h| (1.0 - h).clamp(0.005, 0.995))
                .collect();
            let mut l = DMatrix::<f64>::zeros(p, m);
            for _ in 0..max_iter {
                // M = Psi^{-1/2} R Psi^{-1/2}
                let mut scaled = DMatrix::<f64>::zeros(p, p);
                for i in 0..p {
                    let si = 1.0 / psi[i].sqrt();
                    for j in 0..p {
                        let sj = 1.0 / psi[j].sqrt();
                        scaled[(i, j)] = si * corr[(i, j)] * sj;
                    }
                }
                let (eigs, vecs) = symmetric_eigen_sorted(&scaled);
                for k in 0..m {
                    let theta = (eigs[k] - 1.0).max(0.0).sqrt();
                    for i in 0..p {
                        l[(i, k)] = psi[i].sqrt() * vecs[(i, k)] * theta;
                    }
                }
                let mut max_diff = 0.0_f64;
                for i in 0..p {
                    let h = (0..m).map(|k| l[(i, k)].powi(2)).sum::<f64>();
                    let new_psi = (1.0 - h).clamp(0.005, 0.995);
                    max_diff = max_diff.max((new_psi - psi[i]).abs());
                    psi[i] = new_psi;
                }
                if max_diff < 1e-4 {
                    break;
                }
            }
            let h2: Vec<f64> = psi.iter().map(|&u| (1.0 - u).clamp(0.0, 1.0)).collect();
            let gof = if method == ExtractionMethod::Ml {
                // Sigma_hat = L L^T + Psi
                let mut sigma = &l * l.transpose();
                for i in 0..p {
                    sigma[(i, i)] += psi[i];
                }
                let df = (((p as i64 - m as i64).pow(2)) - (p as i64 + m as i64)) / 2;
                if df > 0 {
                    if let (Some(ld_s), Some(ld_r), Some(s_inv)) = (
                        safe_log_det(&sigma),
                        safe_log_det(corr),
                        safe_inv_spd(&sigma),
                    ) {
                        let tr = (&s_inv * corr).trace();
                        let f_ml = (ld_s - ld_r + tr - (p as f64)).max(0.0);
                        let bartlett_mult = (w_sum - 1.0)
                            - (2.0 * (p as f64) + 5.0) / 6.0
                            - (2.0 * (m as f64)) / 3.0;
                        let chi2 = (bartlett_mult.max(1.0) * f_ml).max(0.0);
                        let pval = chi2_upper_p(chi2, df as f64);
                        Some((chi2, df, pval))
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            };
            (l, h2, gof)
        }
    }
}

struct RotationOutput {
    pattern: DMatrix<f64>,
    structure: DMatrix<f64>,
    transform: DMatrix<f64>,
    factor_corr: DMatrix<f64>,
}

fn rotate_loadings(
    loadings: &DMatrix<f64>,
    method: RotationMethod,
    delta: f64,
    kappa: f64,
    max_iter: usize,
) -> RotationOutput {
    let p = loadings.nrows();
    let m = loadings.ncols();
    if method == RotationMethod::None || m < 2 {
        return RotationOutput {
            pattern: loadings.clone(),
            structure: loadings.clone(),
            transform: DMatrix::identity(m, m),
            factor_corr: DMatrix::identity(m, m),
        };
    }

    match method {
        RotationMethod::Varimax | RotationMethod::Quartimax | RotationMethod::Equamax => {
            let gamma = match method {
                RotationMethod::Varimax => 1.0,
                RotationMethod::Quartimax => 0.0,
                RotationMethod::Equamax => (m as f64) / 2.0,
                _ => 1.0,
            };
            let (rot, t_mat) = orthomax_kaiser(loadings, gamma, max_iter);
            RotationOutput {
                pattern: rot.clone(),
                structure: rot,
                transform: t_mat,
                factor_corr: DMatrix::identity(m, m),
            }
        }
        RotationMethod::Promax => {
            // 1. Varimax orthogonal rotation
            let (v_mat, _) = orthomax_kaiser(loadings, 1.0, max_iter);
            // 2. Target matrix H_ij = |V_ij|^(kappa - 1) * V_ij (row-normalized)
            let mut target = DMatrix::<f64>::zeros(p, m);
            for i in 0..p {
                let row_norm = (0..m)
                    .map(|j| v_mat[(i, j)].powi(2))
                    .sum::<f64>()
                    .sqrt()
                    .max(1e-12);
                for j in 0..m {
                    let u = v_mat[(i, j)] / row_norm;
                    target[(i, j)] = u.signum() * u.abs().powf(kappa);
                }
            }
            // 3. Procrustes Q = (V^T V)^-1 V^T H, normalize columns of Q^-1 -> Phi
            let vtv = v_mat.transpose() * &v_mat;
            let q = safe_inv_spd(&vtv)
                .map(|inv| inv * v_mat.transpose() * &target)
                .unwrap_or_else(|| DMatrix::identity(m, m));
            // Normalize columns of Q so that diag(Q^{-1} Q^{-T}) = 1
            let mut q_norm = q.clone();
            for j in 0..m {
                let cn = (0..m)
                    .map(|i| q[(i, j)].powi(2))
                    .sum::<f64>()
                    .sqrt()
                    .max(1e-12);
                for i in 0..m {
                    q_norm[(i, j)] /= cn;
                }
            }
            let q_inv = pseudo_inverse(&q_norm, 1e-10).unwrap_or_else(|| DMatrix::identity(m, m));
            let c_mat = &q_inv * q_inv.transpose();
            let mut d_diag = DMatrix::<f64>::zeros(m, m);
            for j in 0..m {
                d_diag[(j, j)] = c_mat[(j, j)].max(1e-12).sqrt();
            }
            let mut d_inv = DMatrix::<f64>::zeros(m, m);
            for j in 0..m {
                d_inv[(j, j)] = 1.0 / d_diag[(j, j)];
            }
            let phi = &d_inv * &c_mat * &d_inv;
            let pattern = &v_mat * &q_norm * &d_diag;
            let structure = &pattern * &phi;
            RotationOutput {
                pattern,
                structure,
                transform: q_norm,
                factor_corr: phi,
            }
        }
        RotationMethod::DirectOblimin => {
            // Direct Quartimin / Oblimin via Jennrich-Sampson gradient projection
            // Kaiser normalize rows
            let mut h = vec![1.0_f64; p];
            let mut a = loadings.clone();
            for i in 0..p {
                let norm = (0..m).map(|j| loadings[(i, j)].powi(2)).sum::<f64>().sqrt();
                if norm > 1e-12 {
                    h[i] = norm;
                    for j in 0..m {
                        a[(i, j)] /= norm;
                    }
                }
            }
            let (_, mut t_mat) = orthomax_kaiser(&a, 1.0, 30);
            let mut alpha = 1.0_f64;
            let pf = p as f64;
            let n_mat = DMatrix::<f64>::from_element(m, m, 1.0) - DMatrix::<f64>::identity(m, m);
            let c_mat = DMatrix::<f64>::from_element(p, p, 1.0 / pf);

            let oblimin_obj = |l: &DMatrix<f64>| -> f64 {
                let l2 = l.map(|x| x * x);
                let inner = &l2 - &c_mat * &l2 * delta;
                let prod = l2.transpose() * inner * &n_mat;
                0.25 * prod.trace()
            };

            let mut t_inv =
                pseudo_inverse(&t_mat, 1e-10).unwrap_or_else(|| DMatrix::identity(m, m));
            let mut l_cur = &a * t_inv.transpose();
            let mut f_cur = oblimin_obj(&l_cur);

            for _ in 0..max_iter {
                let l2 = l_cur.map(|x| x * x);
                let term = (&l2 - &c_mat * &l2 * delta) * &n_mat;
                let g_l = l_cur.component_mul(&term);
                let g_t = -(l_cur.transpose() * g_l * &t_inv).transpose();

                // Project gradient onto oblique manifold (unit-norm columns of T)
                let mut g_proj = g_t.clone();
                for j in 0..m {
                    let dot: f64 = (0..m).map(|i| t_mat[(i, j)] * g_t[(i, j)]).sum();
                    for i in 0..m {
                        g_proj[(i, j)] -= dot * t_mat[(i, j)];
                    }
                }
                let grad_norm = g_proj.norm();
                if grad_norm < 1e-6 {
                    break;
                }

                let mut accepted = false;
                let mut step = alpha;
                for _ in 0..15 {
                    let mut t_cand = &t_mat - &g_proj * step;
                    for j in 0..m {
                        let cn = (0..m)
                            .map(|i| t_cand[(i, j)].powi(2))
                            .sum::<f64>()
                            .sqrt()
                            .max(1e-12);
                        for i in 0..m {
                            t_cand[(i, j)] /= cn;
                        }
                    }
                    if let Some(ti_cand) = pseudo_inverse(&t_cand, 1e-10) {
                        let l_cand = &a * ti_cand.transpose();
                        let f_cand = oblimin_obj(&l_cand);
                        if f_cand.is_finite() && f_cand < f_cur {
                            t_mat = t_cand;
                            t_inv = ti_cand;
                            l_cur = l_cand;
                            f_cur = f_cand;
                            alpha = (step * 1.5).min(2.0);
                            accepted = true;
                            break;
                        }
                    }
                    step *= 0.5;
                }
                if !accepted {
                    break;
                }
            }

            // Un-normalize rows
            let mut pattern = l_cur;
            for i in 0..p {
                for j in 0..m {
                    pattern[(i, j)] *= h[i];
                }
            }
            let phi = t_mat.transpose() * &t_mat;
            let structure = &pattern * &phi;
            RotationOutput {
                pattern,
                structure,
                transform: t_mat,
                factor_corr: phi,
            }
        }
        RotationMethod::None => RotationOutput {
            pattern: loadings.clone(),
            structure: loadings.clone(),
            transform: DMatrix::identity(m, m),
            factor_corr: DMatrix::identity(m, m),
        },
    }
}

/// Kaiser-normalized Orthomax rotation via exact planar Jacobi sweeps (SPSS algorithm).
/// (Varimax: gamma=1, Quartimax: gamma=0, Equamax: gamma=m/2).
fn orthomax_kaiser(
    loadings: &DMatrix<f64>,
    gamma: f64,
    max_iter: usize,
) -> (DMatrix<f64>, DMatrix<f64>) {
    let p = loadings.nrows();
    let m = loadings.ncols();
    let mut h = vec![1.0_f64; p];
    let mut lam = loadings.clone();
    for i in 0..p {
        let norm = (0..m).map(|j| loadings[(i, j)].powi(2)).sum::<f64>().sqrt();
        if norm > 1e-12 {
            h[i] = norm;
            for j in 0..m {
                lam[(i, j)] /= norm;
            }
        }
    }

    let mut r = DMatrix::<f64>::identity(m, m);
    let pf = p as f64;
    for _ in 0..max_iter {
        let mut max_phi = 0.0_f64;
        for j in 0..m {
            for k in (j + 1)..m {
                let mut a_sum = 0.0_f64;
                let mut b_sum = 0.0_f64;
                let mut c_sum = 0.0_f64;
                let mut d_sum = 0.0_f64;
                for i in 0..p {
                    let x = lam[(i, j)];
                    let y = lam[(i, k)];
                    let u = x * x - y * y;
                    let v = 2.0 * x * y;
                    a_sum += u;
                    b_sum += v;
                    c_sum += u * u - v * v;
                    d_sum += 2.0 * u * v;
                }
                let num = d_sum - (2.0 * gamma / pf) * a_sum * b_sum;
                let den = c_sum - (gamma / pf) * (a_sum * a_sum - b_sum * b_sum);
                let phi = if num.abs() < 1e-12 && den < -1e-12 {
                    std::f64::consts::FRAC_PI_4
                } else {
                    0.25 * num.atan2(den)
                };
                if phi.abs() > 1e-8 {
                    max_phi = max_phi.max(phi.abs());
                    let cos_p = phi.cos();
                    let sin_p = phi.sin();
                    for i in 0..p {
                        let x = lam[(i, j)];
                        let y = lam[(i, k)];
                        lam[(i, j)] = x * cos_p + y * sin_p;
                        lam[(i, k)] = -x * sin_p + y * cos_p;
                    }
                    for i in 0..m {
                        let x = r[(i, j)];
                        let y = r[(i, k)];
                        r[(i, j)] = x * cos_p + y * sin_p;
                        r[(i, k)] = -x * sin_p + y * cos_p;
                    }
                }
            }
        }
        if max_phi < 1e-7 {
            break;
        }
    }

    let mut rot = lam;
    for i in 0..p {
        for j in 0..m {
            rot[(i, j)] *= h[i];
        }
    }
    // Ensure positive dominant sign per factor
    for j in 0..m {
        let sum_signed: f64 = (0..p).map(|i| rot[(i, j)]).sum();
        if sum_signed < 0.0 {
            for i in 0..p {
                rot[(i, j)] = -rot[(i, j)];
            }
            for i in 0..m {
                r[(i, j)] = -r[(i, j)];
            }
        }
    }
    (rot, r)
}

fn compute_score_coefficients(
    corr: &DMatrix<f64>,
    r_inv: &DMatrix<f64>,
    pattern: &DMatrix<f64>,
    structure: &DMatrix<f64>,
    comm: &[f64],
    method: ScoreMethod,
) -> DMatrix<f64> {
    let p = corr.nrows();
    let m = pattern.ncols();
    match method {
        ScoreMethod::Regression => r_inv * structure,
        ScoreMethod::Bartlett => {
            let mut u_inv = DMatrix::<f64>::zeros(p, p);
            for i in 0..p {
                u_inv[(i, i)] = 1.0 / (1.0 - comm[i]).clamp(0.01, 1.0);
            }
            let mid = pattern.transpose() * &u_inv * pattern;
            let mid_inv = safe_inv_spd(&mid).unwrap_or_else(|| DMatrix::identity(m, m));
            u_inv * pattern * mid_inv
        }
        ScoreMethod::AndersonRubin => {
            let mut u_inv = DMatrix::<f64>::zeros(p, p);
            for i in 0..p {
                u_inv[(i, i)] = 1.0 / (1.0 - comm[i]).clamp(0.01, 1.0);
            }
            let m_mat = pattern.transpose() * &u_inv * corr * &u_inv * pattern;
            let (eigs, vecs) = symmetric_eigen_sorted(&m_mat);
            let mut inv_sqrt = DMatrix::<f64>::zeros(m, m);
            for k in 0..m {
                let s = if eigs[k] > 1e-10 {
                    1.0 / eigs[k].sqrt()
                } else {
                    0.0
                };
                for i in 0..m {
                    for j in 0..m {
                        inv_sqrt[(i, j)] += vecs[(i, k)] * s * vecs[(j, k)];
                    }
                }
            }
            u_inv * pattern * inv_sqrt
        }
    }
}

fn format_loading_table(
    title: &str,
    vars: &[String],
    mat: &DMatrix<f64>,
    col_labels: &[String],
    suppress_small: f64,
    sort_by_size: bool,
    footnote: &str,
) -> StatResult<PivotTable> {
    let p = vars.len();
    let m = mat.ncols();
    let mut order: Vec<usize> = (0..p).collect();
    if sort_by_size {
        order.sort_by(|&a, &b| {
            let (fa, va) = dominant_factor(mat, a, m);
            let (fb, vb) = dominant_factor(mat, b, m);
            fa.cmp(&fb).then_with(|| vb.total_cmp(&va))
        });
    }
    let row_labels: Vec<String> = order.iter().map(|&i| vars[i].clone()).collect();
    let mut rows = Vec::with_capacity(p);
    for &i in &order {
        let mut row = Vec::with_capacity(m);
        for j in 0..m {
            let v = mat[(i, j)];
            if suppress_small > 0.0 && v.abs() < suppress_small {
                row.push(CellValue::Empty);
            } else {
                row.push(cell_num(v, 3));
            }
        }
        rows.push(row);
    }
    let mut tbl = PivotTable::new_simple_2d(
        title,
        "Variable",
        row_labels,
        "Factor",
        col_labels.to_vec(),
        rows,
    )?;
    tbl.add_footnote("a", footnote);
    Ok(tbl)
}

fn dominant_factor(mat: &DMatrix<f64>, row: usize, m: usize) -> (usize, f64) {
    let mut best_f = 0usize;
    let mut best_v = -1.0_f64;
    for j in 0..m {
        let v = mat[(row, j)].abs();
        if v > best_v {
            best_v = v;
            best_f = j;
        }
    }
    (best_f, best_v)
}

// ===========================================================================
// 2. CORRESPONDENCE ANALYSIS (`ml.correspondence`)
// ===========================================================================

/// Simple Correspondence Analysis (2 vars) & Multiple Correspondence Analysis / HOMALS (3+ vars).
pub struct CorrespondenceProcedure;

impl StatisticalProcedure for CorrespondenceProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "ml.correspondence".into(),
            name: "Correspondence Analysis".into(),
            category: ProcedureCategory::DimensionReduction,
            description: "Simple Correspondence Analysis (2 categorical variables) and Multiple Correspondence Analysis / HOMALS (3+ variables).".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let vars = resolve_correspondence_vars(params)?;
        if vars.len() < 2 {
            return Err(StatError::InvalidParameter {
                name: "variables".into(),
                reason: "Correspondence analysis requires at least 2 categorical variables".into(),
            });
        }
        require_any_vars(dataset, &vars)?;
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let vars = resolve_correspondence_vars(params)?;
        let n_dims_req = params.get_i64("n_dimensions").unwrap_or(2).clamp(1, 10) as usize;
        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;

        let mut cat_cols = Vec::with_capacity(vars.len());
        for v in &vars {
            cat_cols.push(extract_category_column(dataset, v, inc_um)?);
        }

        let mut output = ProcedureOutput::new(
            "ml.correspondence",
            if vars.len() == 2 {
                "Correspondence Analysis"
            } else {
                "Multiple Correspondence Analysis (HOMALS)"
            },
        );

        for split in &partitions {
            check_cancelled(ctx)?;
            if vars.len() == 2 {
                run_simple_ca(
                    &vars[0],
                    &vars[1],
                    &cat_cols[0],
                    &cat_cols[1],
                    &weights_full,
                    &split.row_indices,
                    n_dims_req,
                    split,
                    &mut output,
                )?;
            } else {
                run_mca(
                    &vars,
                    &cat_cols,
                    &weights_full,
                    &split.row_indices,
                    n_dims_req,
                    split,
                    &mut output,
                )?;
            }
        }
        Ok(output)
    }
}

fn resolve_correspondence_vars(params: &ProcedureParams) -> StatResult<Vec<String>> {
    if let (Some(r), Some(c)) = (params.get_string("row_var"), params.get_string("col_var")) {
        return Ok(vec![r.to_string(), c.to_string()]);
    }
    let vars = params.require_string_list("variables", true)?;
    Ok(vars.to_vec())
}

#[allow(clippy::too_many_arguments)]
fn run_simple_ca(
    row_var: &str,
    col_var: &str,
    row_col: &[Option<(CategorySortKey, String)>],
    col_col: &[Option<(CategorySortKey, String)>],
    weights: &[f64],
    rows: &[usize],
    n_dims_req: usize,
    split: &stat_base::common::SplitPartition,
    output: &mut ProcedureOutput,
) -> StatResult<()> {
    let mut row_map: IndexMap<CategorySortKey, String> = IndexMap::new();
    let mut col_map: IndexMap<CategorySortKey, String> = IndexMap::new();
    let mut pairs = Vec::new();

    for &r in rows {
        let w = weights.get(r).copied().unwrap_or(0.0);
        if w <= 0.0 {
            continue;
        }
        if let (Some(Some((rk, rl))), Some(Some((ck, cl)))) = (row_col.get(r), col_col.get(r)) {
            row_map.entry(rk.clone()).or_insert_with(|| rl.clone());
            col_map.entry(ck.clone()).or_insert_with(|| cl.clone());
            pairs.push((rk.clone(), ck.clone(), w));
        }
    }

    let mut r_keys: Vec<(CategorySortKey, String)> = row_map.into_iter().collect();
    let mut c_keys: Vec<(CategorySortKey, String)> = col_map.into_iter().collect();
    r_keys.sort_by(|a, b| a.0.cmp(&b.0));
    c_keys.sort_by(|a, b| a.0.cmp(&b.0));

    let nr = r_keys.len();
    let nc = c_keys.len();
    if nr < 2 || nc < 2 {
        output.warnings.push(format!(
            "{}: need at least 2 row and 2 column categories for Simple CA.",
            split.label
        ));
        return Ok(());
    }

    let mut n_mat = DMatrix::<f64>::zeros(nr, nc);
    let mut n_total = 0.0_f64;
    for (rk, ck, w) in pairs {
        if let (Some(ri), Some(ci)) = (
            r_keys.iter().position(|(k, _)| k == &rk),
            c_keys.iter().position(|(k, _)| k == &ck),
        ) {
            n_mat[(ri, ci)] += w;
            n_total += w;
        }
    }
    if n_total <= 0.0 {
        return Err(StatError::EmptyDataset);
    }

    // Correspondence Table (with Active Margin)
    let mut r_sums = vec![0.0_f64; nr];
    let mut c_sums = vec![0.0_f64; nc];
    for i in 0..nr {
        for j in 0..nc {
            r_sums[i] += n_mat[(i, j)];
            c_sums[j] += n_mat[(i, j)];
        }
    }
    let mut ct_rows = Vec::with_capacity(nr + 1);
    for i in 0..nr {
        let mut row: Vec<CellValue> = (0..nc).map(|j| cell_num(n_mat[(i, j)], 0)).collect();
        row.push(cell_num(r_sums[i], 0));
        ct_rows.push(row);
    }
    let mut tot_row: Vec<CellValue> = c_sums.iter().map(|&v| cell_num(v, 0)).collect();
    tot_row.push(cell_num(n_total, 0));
    ct_rows.push(tot_row);

    let mut r_labels: Vec<String> = r_keys.iter().map(|(_, l)| l.clone()).collect();
    let mut c_labels: Vec<String> = c_keys.iter().map(|(_, l)| l.clone()).collect();
    let mut r_labels_tot = r_labels.clone();
    r_labels_tot.push("Active Margin".into());
    let mut c_labels_tot = c_labels.clone();
    c_labels_tot.push("Active Margin".into());

    output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
        title_with_split("Correspondence Table", split),
        row_var,
        r_labels_tot,
        col_var,
        c_labels_tot,
        ct_rows,
    )?));

    // Standardized residuals S = D_r^{-1/2} (P - r c^T) D_c^{-1/2}
    let p_mat = &n_mat / n_total;
    let r_mass: Vec<f64> = r_sums.iter().map(|&s| (s / n_total).max(1e-15)).collect();
    let c_mass: Vec<f64> = c_sums.iter().map(|&s| (s / n_total).max(1e-15)).collect();

    let mut s_mat = DMatrix::<f64>::zeros(nr, nc);
    for i in 0..nr {
        for j in 0..nc {
            let exp = r_mass[i] * c_mass[j];
            s_mat[(i, j)] = (p_mat[(i, j)] - exp) / exp.sqrt();
        }
    }

    let svd = s_mat.clone().svd(true, true);
    let (Some(u), Some(vt)) = (svd.u.as_ref(), svd.v_t.as_ref()) else {
        return Err(StatError::ComputationError("SVD failed in CA".into()));
    };

    let max_d = (nr.min(nc) - 1).max(1);
    let d_keep = n_dims_req.min(max_d);
    let svals: Vec<f64> = (0..max_d)
        .map(|k| svd.singular_values.get(k).copied().unwrap_or(0.0).max(0.0))
        .collect();
    let inertias: Vec<f64> = svals.iter().map(|&s| s * s).collect();
    let total_inertia: f64 = inertias.iter().sum();
    let total_chi2 = n_total * total_inertia;
    let total_df = ((nr - 1) * (nc - 1)) as f64;
    let total_p = chi2_upper_p(total_chi2, total_df);

    // Summary Table
    let mut sum_rows = Vec::with_capacity(max_d + 1);
    let mut cum_prop = 0.0_f64;
    for k in 0..max_d {
        let prop = if total_inertia > 1e-15 {
            inertias[k] / total_inertia
        } else {
            0.0
        };
        cum_prop += prop;
        sum_rows.push(vec![
            cell_num(svals[k], 3),
            cell_num(inertias[k], 4),
            cell_num(n_total * inertias[k], 3),
            CellValue::Empty,
            cell_num(prop, 3),
            cell_num(cum_prop, 3),
        ]);
    }
    sum_rows.push(vec![
        CellValue::Empty,
        cell_num(total_inertia, 4),
        cell_num(total_chi2, 3),
        cell_p(total_p),
        cell_num(1.0, 3),
        cell_num(1.0, 3),
    ]);
    let mut dim_labels: Vec<String> = (1..=max_d).map(|k| k.to_string()).collect();
    dim_labels.push("Total".into());

    output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
        title_with_split("Summary", split),
        "Dimension",
        dim_labels,
        "Statistics",
        vec![
            "Singular Value".into(),
            "Inertia".into(),
            "Chi Square".into(),
            "Sig.".into(),
            "Proportion of Inertia".into(),
            "Cumulative Proportion".into(),
        ],
        sum_rows,
    )?));

    // Principal coordinates: F_ik = u_ik * s_k / sqrt(r_i), G_jk = v_jk * s_k / sqrt(c_j)
    let mut f_coord = DMatrix::<f64>::zeros(nr, d_keep);
    for i in 0..nr {
        for k in 0..d_keep {
            f_coord[(i, k)] = u[(i, k)] * svals[k] / r_mass[i].sqrt();
        }
    }
    let mut g_coord = DMatrix::<f64>::zeros(nc, d_keep);
    for j in 0..nc {
        for k in 0..d_keep {
            g_coord[(j, k)] = vt[(k, j)] * svals[k] / c_mass[j].sqrt();
        }
    }

    // Row Points Table
    output.push_item(OutputItem::PivotTable(build_ca_points_table(
        &title_with_split("Overview Row Points", split),
        row_var,
        &r_labels,
        &r_mass,
        &f_coord,
        &s_mat,
        true,
        &inertias[..d_keep],
    )?));

    // Column Points Table
    output.push_item(OutputItem::PivotTable(build_ca_points_table(
        &title_with_split("Overview Column Points", split),
        col_var,
        &c_labels,
        &c_mass,
        &g_coord,
        &s_mat,
        false,
        &inertias[..d_keep],
    )?));

    // Biplot Chart
    let mut row_pts = Vec::with_capacity(nr);
    for (i, lbl) in r_labels.drain(..).enumerate() {
        row_pts.push(json!({
            "label": lbl,
            "series": row_var,
            "x": f_coord[(i, 0)],
            "y": if d_keep > 1 { f_coord[(i, 1)] } else { 0.0 },
        }));
    }
    let mut col_pts = Vec::with_capacity(nc);
    for (j, lbl) in c_labels.drain(..).enumerate() {
        col_pts.push(json!({
            "label": lbl,
            "series": col_var,
            "x": g_coord[(j, 0)],
            "y": if d_keep > 1 { g_coord[(j, 1)] } else { 0.0 },
        }));
    }
    output.push_item(OutputItem::Chart(make_chart(
        ChartType::Scatter,
        title_with_split("Row and Column Points (Biplot)", split),
        Some("Symmetrical Normalization".into()),
        json!({
            "x_label": "Dimension 1",
            "y_label": if d_keep > 1 { "Dimension 2" } else { "" },
            "row_points": row_pts,
            "col_points": col_pts,
        }),
    )));

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn build_ca_points_table(
    title: &str,
    dim_name: &str,
    labels: &[String],
    mass: &[f64],
    coords: &DMatrix<f64>,
    s_mat: &DMatrix<f64>,
    is_row: bool,
    dim_inertias: &[f64],
) -> StatResult<PivotTable> {
    let n = labels.len();
    let d = coords.ncols();
    let mut cols = vec!["Mass".into()];
    for k in 1..=d {
        cols.push(format!("Score Dim {k}"));
    }
    cols.push("Inertia".into());
    for k in 1..=d {
        cols.push(format!("Contrib. Point->Dim {k}"));
    }
    for k in 1..=d {
        cols.push(format!("Contrib. Dim {k}->Point"));
    }

    let mut rows = Vec::with_capacity(n);
    for i in 0..n {
        let pt_inertia: f64 = if is_row {
            (0..s_mat.ncols()).map(|j| s_mat[(i, j)].powi(2)).sum()
        } else {
            (0..s_mat.nrows()).map(|r| s_mat[(r, i)].powi(2)).sum()
        };
        let mut row = vec![cell_num(mass[i], 3)];
        for k in 0..d {
            row.push(cell_num(coords[(i, k)], 3));
        }
        row.push(cell_num(pt_inertia, 4));
        for k in 0..d {
            let c_p2d = if dim_inertias[k] > 1e-15 {
                mass[i] * coords[(i, k)].powi(2) / dim_inertias[k]
            } else {
                0.0
            };
            row.push(cell_num(c_p2d, 3));
        }
        for k in 0..d {
            let c_d2p = if pt_inertia > 1e-15 {
                mass[i] * coords[(i, k)].powi(2) / pt_inertia
            } else {
                0.0
            };
            row.push(cell_num(c_d2p, 3));
        }
        rows.push(row);
    }
    PivotTable::new_simple_2d(title, dim_name, labels.to_vec(), "Statistics", cols, rows)
}

#[allow(clippy::too_many_arguments)]
fn run_mca(
    vars: &[String],
    cat_cols: &[Vec<Option<(CategorySortKey, String)>>],
    weights: &[f64],
    rows: &[usize],
    n_dims_req: usize,
    split: &stat_base::common::SplitPartition,
    output: &mut ProcedureOutput,
) -> StatResult<()> {
    let q = vars.len();
    // Collect listwise valid rows
    let mut kept_rows = Vec::new();
    let mut ws = Vec::new();
    for &r in rows {
        let w = weights.get(r).copied().unwrap_or(0.0);
        if w <= 0.0 {
            continue;
        }
        let ok = cat_cols
            .iter()
            .all(|col| col.get(r).and_then(|x| x.as_ref()).is_some());
        if ok {
            kept_rows.push(r);
            ws.push(w);
        }
    }
    let n = kept_rows.len();
    if n < 3 {
        return Err(StatError::ComputationError(format!(
            "Insufficient cases for MCA: required at least 3, found {n}"
        )));
    }
    let w_sum: f64 = ws.iter().sum();

    // Build indicator matrix Z (n x J)
    let mut var_cats: Vec<Vec<(CategorySortKey, String)>> = Vec::with_capacity(q);
    let mut cat_offsets: Vec<usize> = Vec::with_capacity(q);
    let mut total_j = 0usize;
    for col in cat_cols {
        let mut distinct: IndexMap<CategorySortKey, String> = IndexMap::new();
        for &r in &kept_rows {
            if let Some(Some((k, l))) = col.get(r) {
                distinct.entry(k.clone()).or_insert_with(|| l.clone());
            }
        }
        let mut sorted: Vec<(CategorySortKey, String)> = distinct.into_iter().collect();
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        cat_offsets.push(total_j);
        total_j += sorted.len();
        var_cats.push(sorted);
    }

    let mut z = DMatrix::<f64>::zeros(n, total_j);
    let mut col_sums = vec![0.0_f64; total_j];
    for (row_i, &r) in kept_rows.iter().enumerate() {
        let wi = ws[row_i];
        for v_idx in 0..q {
            if let Some(Some((k, _))) = cat_cols[v_idx].get(r) {
                if let Some(pos) = var_cats[v_idx].iter().position(|(sk, _)| sk == k) {
                    let j = cat_offsets[v_idx] + pos;
                    z[(row_i, j)] = 1.0;
                    col_sums[j] += wi;
                }
            }
        }
    }

    // Standardized indicator matrix for MCA: S_ij = sqrt(w_i / (w_sum * q)) * (Z_ij - c_j/w_sum) / sqrt(c_j / (w_sum * q))
    let qf = q as f64;
    let mut s_mat = DMatrix::<f64>::zeros(n, total_j);
    for i in 0..n {
        let rw = (ws[i] / (w_sum * qf)).sqrt();
        for j in 0..total_j {
            let p_j = (col_sums[j] / w_sum).max(1e-12);
            s_mat[(i, j)] = rw * (z[(i, j)] - p_j) / (p_j / qf).sqrt();
        }
    }
    let svd = s_mat.svd(false, true);
    let Some(vt) = svd.v_t.as_ref() else {
        return Err(StatError::ComputationError("SVD failed in MCA".into()));
    };

    let max_d = (total_j.saturating_sub(q)).min(n_dims_req).max(1);
    let mut sum_rows = Vec::with_capacity(max_d);
    let mut dim_labels = Vec::with_capacity(max_d);
    let mut total_vaf = 0.0_f64;
    for k in 0..max_d {
        let sv = svd.singular_values.get(k).copied().unwrap_or(0.0).max(0.0);
        let inertia = sv * sv;
        let eig = inertia * qf;
        let alpha = if eig > 1e-12 && q > 1 {
            (qf / (qf - 1.0)) * (1.0 - 1.0 / eig)
        } else {
            0.0
        };
        total_vaf += inertia;
        dim_labels.push(format!("{}", k + 1));
        sum_rows.push(vec![
            cell_num(alpha, 3),
            cell_num(eig, 3),
            cell_num(inertia, 4),
            cell_pct(100.0 * inertia, 2),
        ]);
    }
    output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
        title_with_split("Model Summary (MCA)", split),
        "Dimension",
        dim_labels,
        "Statistics",
        vec![
            "Cronbach's Alpha".into(),
            "Total (Eigenvalue)".into(),
            "Inertia".into(),
            "% of Variance".into(),
        ],
        sum_rows,
    )?));

    // Category points
    let mut cat_labels = Vec::with_capacity(total_j);
    let mut cat_rows = Vec::with_capacity(total_j);
    let mut biplot_pts = Vec::with_capacity(total_j);
    for v_idx in 0..q {
        for (c_idx, (_, lbl)) in var_cats[v_idx].iter().enumerate() {
            let j = cat_offsets[v_idx] + c_idx;
            let mass = col_sums[j] / (w_sum * qf);
            let mut row = vec![cell_num(mass, 3)];
            let mut coords = Vec::with_capacity(max_d);
            for k in 0..max_d {
                let sv = svd.singular_values.get(k).copied().unwrap_or(0.0);
                let c = vt[(k, j)] * sv / mass.max(1e-12).sqrt();
                coords.push(c);
                row.push(cell_num(c, 3));
            }
            cat_labels.push(format!("{}: {lbl}", vars[v_idx]));
            cat_rows.push(row);
            biplot_pts.push(json!({
                "label": format!("{}: {lbl}", vars[v_idx]),
                "series": vars[v_idx],
                "x": coords[0],
                "y": if max_d > 1 { coords[1] } else { 0.0 },
            }));
        }
    }
    let mut pt_cols = vec!["Mass".into()];
    for k in 1..=max_d {
        pt_cols.push(format!("Score Dim {k}"));
    }
    output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
        title_with_split("Category Quantifications", split),
        "Category",
        cat_labels,
        "Statistics",
        pt_cols,
        cat_rows,
    )?));

    output.push_item(OutputItem::Chart(make_chart(
        ChartType::Scatter,
        title_with_split("Joint Plot of Category Points (MCA)", split),
        Some(format!("Total Inertia = {total_vaf:.4}")),
        json!({
            "x_label": "Dimension 1",
            "y_label": if max_d > 1 { "Dimension 2" } else { "" },
            "points": biplot_pts,
        }),
    )));

    Ok(())
}

// ===========================================================================
// 3. CATPCA (`ml.catpca`) — Optimal Scaling ALS
// ===========================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScalingLevel {
    Nominal,
    Ordinal,
    Numeric,
}

impl ScalingLevel {
    fn from_str(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "nominal" => Self::Nominal,
            "numeric" | "scale" => Self::Numeric,
            _ => Self::Ordinal,
        }
    }
}

/// Categorical Principal Components Analysis (`ml.catpca`).
pub struct CatpcaProcedure;

impl StatisticalProcedure for CatpcaProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "ml.catpca".into(),
            name: "Categorical Principal Components (CATPCA)".into(),
            category: ProcedureCategory::DimensionReduction,
            description: "Nonlinear PCA via Alternating Least Squares optimal scaling (Nominal, Ordinal via PAVA, Numeric).".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let vars = params.require_string_list("variables", true)?;
        if vars.len() < 2 {
            return Err(StatError::InvalidParameter {
                name: "variables".into(),
                reason: "CATPCA requires at least 2 variables".into(),
            });
        }
        require_any_vars(dataset, vars)?;
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let vars = params.require_string_list("variables", true)?.to_vec();
        let m = vars.len();
        let p_dims = params
            .get_i64("n_dimensions")
            .unwrap_or(2)
            .clamp(1, m as i64) as usize;
        let max_iter = params.get_i64("max_iter").unwrap_or(100).clamp(5, 500) as usize;
        let save_scores = params.get_bool("save_object_scores").unwrap_or(false);
        let default_level = params
            .get_string("default_scaling")
            .map(ScalingLevel::from_str)
            .unwrap_or(ScalingLevel::Ordinal);

        let levels: Vec<ScalingLevel> = vars
            .iter()
            .map(|v| {
                params
                    .get_map("scaling_levels")
                    .and_then(|mp| mp.get(v))
                    .and_then(|pv| match pv {
                        stat_core::prelude::ParamValue::String(s) => {
                            Some(ScalingLevel::from_str(s))
                        }
                        _ => None,
                    })
                    .unwrap_or(default_level)
            })
            .collect();

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;

        let mut cat_cols = Vec::with_capacity(m);
        for v in &vars {
            cat_cols.push(extract_category_column(dataset, v, inc_um)?);
        }

        let mut output = ProcedureOutput::new("ml.catpca", "CATPCA (Optimal Scaling)");
        let mut saved_blocks: Vec<(Vec<usize>, DMatrix<f64>)> = Vec::new();

        for split in &partitions {
            check_cancelled(ctx)?;
            // Extract listwise valid rows
            let mut kept_rows = Vec::new();
            let mut ws = Vec::new();
            for &r in &split.row_indices {
                let w = weights_full.get(r).copied().unwrap_or(0.0);
                if w <= 0.0 {
                    continue;
                }
                if cat_cols
                    .iter()
                    .all(|c| c.get(r).and_then(|x| x.as_ref()).is_some())
                {
                    kept_rows.push(r);
                    ws.push(w);
                }
            }
            let n = kept_rows.len();
            if n < p_dims + 2 {
                output.warnings.push(format!(
                    "{}: insufficient cases ({n}) for CATPCA.",
                    split.label
                ));
                continue;
            }
            let w_sum: f64 = ws.iter().sum();

            // Encode each variable into sorted categories & initial standardized numeric quantification
            let mut cat_indices: Vec<Vec<usize>> = Vec::with_capacity(m);
            let mut num_cats: Vec<usize> = Vec::with_capacity(m);
            let mut raw_numeric: Vec<Vec<f64>> = Vec::with_capacity(m);
            let mut q_mat = DMatrix::<f64>::zeros(n, m);

            for j in 0..m {
                let mut distinct: IndexMap<CategorySortKey, String> = IndexMap::new();
                for &r in &kept_rows {
                    if let Some(Some((k, l))) = cat_cols[j].get(r) {
                        distinct.entry(k.clone()).or_insert_with(|| l.clone());
                    }
                }
                let mut sorted: Vec<(CategorySortKey, String)> = distinct.into_iter().collect();
                sorted.sort_by(|a, b| a.0.cmp(&b.0));
                let k_j = sorted.len();
                num_cats.push(k_j);

                let mut idx_col = Vec::with_capacity(n);
                let mut raw_col = Vec::with_capacity(n);
                for &r in &kept_rows {
                    if let Some(Some((k, _))) = cat_cols[j].get(r) {
                        let pos = sorted.iter().position(|(sk, _)| sk == k).unwrap_or(0);
                        idx_col.push(pos);
                        let num_v = match k {
                            CategorySortKey::Num(of) => of.0,
                            CategorySortKey::Str(_) => (pos + 1) as f64,
                        };
                        raw_col.push(num_v);
                    }
                }
                let mut init_q = raw_col.clone();
                standardize_weighted_vec(&mut init_q, &ws);
                for i in 0..n {
                    q_mat[(i, j)] = init_q[i];
                }
                cat_indices.push(idx_col);
                raw_numeric.push(raw_col);
            }

            // Initialize object scores X (n x p_dims) from SVD of W^{1/2} Q
            let mut x_scores = compute_object_scores_svd(&q_mat, &ws, p_dims);
            let mut loadings = DMatrix::<f64>::zeros(m, p_dims);
            let mut prev_loss = f64::INFINITY;

            for _ in 0..max_iter {
                check_cancelled(ctx)?;
                // 1. Update component loadings A_j = (1/W) sum_i w_i q_ij x_i
                for j in 0..m {
                    for d in 0..p_dims {
                        let mut s = 0.0;
                        for i in 0..n {
                            s += ws[i] * q_mat[(i, j)] * x_scores[(i, d)];
                        }
                        loadings[(j, d)] = s / w_sum;
                    }
                }

                // 2. Optimal scaling update for each variable j given target y_j = X * a_j
                for j in 0..m {
                    let mut target = vec![0.0_f64; n];
                    for i in 0..n {
                        let mut s = 0.0;
                        for d in 0..p_dims {
                            s += x_scores[(i, d)] * loadings[(j, d)];
                        }
                        target[i] = s;
                    }
                    let mut new_q = optimal_scale_vector(
                        &target,
                        &cat_indices[j],
                        num_cats[j],
                        &raw_numeric[j],
                        &ws,
                        levels[j],
                    );
                    standardize_weighted_vec(&mut new_q, &ws);
                    for i in 0..n {
                        q_mat[(i, j)] = new_q[i];
                    }
                }

                // 3. Update object scores X via SVD of W^{1/2} Q (exact orthonormalization)
                x_scores = compute_object_scores_svd(&q_mat, &ws, p_dims);

                // 4. Compute loss = sum_j sum_i w_i (q_ij - (X a_j)_i)^2 / (W * m)
                let mut loss = 0.0_f64;
                for j in 0..m {
                    for d in 0..p_dims {
                        let mut s = 0.0;
                        for i in 0..n {
                            s += ws[i] * q_mat[(i, j)] * x_scores[(i, d)];
                        }
                        loadings[(j, d)] = s / w_sum;
                    }
                    for i in 0..n {
                        let mut pred = 0.0;
                        for d in 0..p_dims {
                            pred += x_scores[(i, d)] * loadings[(j, d)];
                        }
                        let diff = q_mat[(i, j)] - pred;
                        loss += ws[i] * diff * diff;
                    }
                }
                loss /= w_sum * (m as f64);
                if (prev_loss - loss).abs() < 1e-6 {
                    break;
                }
                prev_loss = loss;
            }

            // Model Summary Table
            let mf = m as f64;
            let mut eigs = vec![0.0_f64; p_dims];
            for d in 0..p_dims {
                eigs[d] = (0..m).map(|j| loadings[(j, d)].powi(2)).sum::<f64>();
            }
            let total_eig: f64 = eigs.iter().sum();
            let total_alpha = if total_eig > 1e-12 && m > 1 {
                (mf / (mf - 1.0)) * (1.0 - 1.0 / total_eig)
            } else {
                0.0
            };

            let mut sum_rows = Vec::with_capacity(p_dims + 1);
            let mut dim_labels = Vec::with_capacity(p_dims + 1);
            for (d, &eig_d) in eigs.iter().enumerate() {
                let alpha = if eig_d > 1e-12 && m > 1 {
                    (mf / (mf - 1.0)) * (1.0 - 1.0 / eig_d)
                } else {
                    0.0
                };
                dim_labels.push(format!("{}", d + 1));
                sum_rows.push(vec![
                    cell_num(alpha, 3),
                    cell_num(eig_d, 3),
                    cell_pct(100.0 * eig_d / mf, 2),
                ]);
            }
            dim_labels.push("Total".into());
            sum_rows.push(vec![
                cell_num(total_alpha, 3),
                cell_num(total_eig, 3),
                cell_pct(100.0 * total_eig / mf, 2),
            ]);

            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Model Summary", split),
                "Dimension",
                dim_labels,
                "Statistics",
                vec![
                    "Cronbach's Alpha".into(),
                    "Total (Eigenvalue)".into(),
                    "% of Variance".into(),
                ],
                sum_rows,
            )?));

            // Component Loadings & VAF tables
            let d_cols: Vec<String> = (1..=p_dims).map(|d| format!("Dim {d}")).collect();
            let mut load_rows = Vec::with_capacity(m);
            let mut vaf_rows = Vec::with_capacity(m);
            for j in 0..m {
                let mut lr = Vec::with_capacity(p_dims);
                let mut vr = Vec::with_capacity(p_dims + 1);
                let mut v_tot = 0.0;
                for d in 0..p_dims {
                    let lv = loadings[(j, d)];
                    lr.push(cell_num(lv, 3));
                    vr.push(cell_num(lv * lv, 3));
                    v_tot += lv * lv;
                }
                vr.push(cell_num(v_tot, 3));
                load_rows.push(lr);
                vaf_rows.push(vr);
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Component Loadings", split),
                "Variable",
                vars.clone(),
                "Dimension",
                d_cols.clone(),
                load_rows,
            )?));

            let mut vaf_cols = d_cols;
            vaf_cols.push("Total".into());
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Variance Accounted For", split),
                "Variable",
                vars.clone(),
                "VAF",
                vaf_cols,
                vaf_rows,
            )?));

            if save_scores {
                saved_blocks.push((kept_rows, x_scores));
            }
        }

        if save_scores && !saved_blocks.is_empty() {
            let mut saved = Vec::new();
            for d in 0..p_dims {
                let mut r_all = Vec::new();
                let mut v_all = Vec::new();
                for (rows, mat) in &saved_blocks {
                    if d < mat.ncols() {
                        r_all.extend_from_slice(rows);
                        for i in 0..mat.nrows() {
                            v_all.push(mat[(i, d)]);
                        }
                    }
                }
                let name = save_numeric_column(
                    dataset,
                    &format!("CATPCA_D{}", d + 1),
                    &format!("CATPCA Object Score Dim {}", d + 1),
                    &r_all,
                    &v_all,
                    5,
                    MeasureLevel::Scale,
                )?;
                saved.push(name);
            }
            output.push_item(OutputItem::Notes(vec![(
                "Saved Variables".into(),
                saved.join(", "),
            )]));
        }

        Ok(output)
    }
}

fn compute_object_scores_svd(q_mat: &DMatrix<f64>, weights: &[f64], p_dims: usize) -> DMatrix<f64> {
    let n = q_mat.nrows();
    let m = q_mat.ncols();
    let w_sum: f64 = weights.iter().sum();
    let mut qw = DMatrix::<f64>::zeros(n, m);
    for i in 0..n {
        let sw = (weights[i] / w_sum.max(1e-12)).sqrt();
        for j in 0..m {
            qw[(i, j)] = sw * q_mat[(i, j)];
        }
    }
    let svd = qw.svd(true, false);
    let mut x = DMatrix::<f64>::zeros(n, p_dims);
    if let Some(u) = svd.u.as_ref() {
        let avail = u.ncols().min(p_dims);
        for d in 0..avail {
            for i in 0..n {
                let sw = (weights[i] / w_sum.max(1e-12)).sqrt();
                x[(i, d)] = if sw > 1e-12 { u[(i, d)] / sw } else { 0.0 };
            }
        }
    }
    x
}

fn optimal_scale_vector(
    target: &[f64],
    cat_idx: &[usize],
    n_cats: usize,
    raw_num: &[f64],
    weights: &[f64],
    level: ScalingLevel,
) -> Vec<f64> {
    let n = target.len();
    match level {
        ScalingLevel::Numeric => {
            // Preserve linear relation with raw_num; flip sign if negatively correlated with target
            let mut dot = 0.0;
            for i in 0..n {
                dot += weights[i] * raw_num[i] * target[i];
            }
            let sign = if dot < 0.0 { -1.0 } else { 1.0 };
            raw_num.iter().map(|&v| sign * v).collect()
        }
        ScalingLevel::Nominal | ScalingLevel::Ordinal => {
            let mut cat_sum = vec![0.0_f64; n_cats];
            let mut cat_w = vec![0.0_f64; n_cats];
            for i in 0..n {
                let c = cat_idx[i];
                cat_sum[c] += weights[i] * target[i];
                cat_w[c] += weights[i];
            }
            let mut cat_means: Vec<f64> = (0..n_cats)
                .map(|c| {
                    if cat_w[c] > 1e-12 {
                        cat_sum[c] / cat_w[c]
                    } else {
                        0.0
                    }
                })
                .collect();
            if level == ScalingLevel::Ordinal {
                // Choose non-decreasing or non-increasing PAVA whichever yields lower weighted SS
                let inc = pava_non_decreasing(&cat_means, &cat_w);
                let neg_means: Vec<f64> = cat_means.iter().map(|&v| -v).collect();
                let dec: Vec<f64> = pava_non_decreasing(&neg_means, &cat_w)
                    .into_iter()
                    .map(|v| -v)
                    .collect();
                let ss_inc: f64 = (0..n_cats)
                    .map(|c| cat_w[c] * (cat_means[c] - inc[c]).powi(2))
                    .sum();
                let ss_dec: f64 = (0..n_cats)
                    .map(|c| cat_w[c] * (cat_means[c] - dec[c]).powi(2))
                    .sum();
                cat_means = if ss_inc <= ss_dec { inc } else { dec };
            }
            cat_idx.iter().map(|&c| cat_means[c]).collect()
        }
    }
}

// ===========================================================================
// 4. CATREG (`ml.catreg`) — Optimal Scaling Regression via ALS
// ===========================================================================

/// Categorical Regression (`ml.catreg`).
pub struct CatregProcedure;

impl StatisticalProcedure for CatregProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "ml.catreg".into(),
            name: "Categorical Regression (CATREG)".into(),
            category: ProcedureCategory::DimensionReduction,
            description: "Optimal Scaling Regression via Alternating Least Squares with Pratt's Relative Importance and Quantifications.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let dep = params.require_string("dependent_var")?;
        let indeps = params.require_string_list("independent_vars", true)?;
        dataset.require_variable(dep)?;
        require_any_vars(dataset, indeps)?;
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let dep = params.require_string("dependent_var")?.to_string();
        let indeps = params
            .require_string_list("independent_vars", true)?
            .to_vec();
        let p = indeps.len();
        let max_iter = params.get_i64("max_iter").unwrap_or(100).clamp(5, 500) as usize;
        let default_level = params
            .get_string("default_scaling")
            .map(ScalingLevel::from_str)
            .unwrap_or(ScalingLevel::Ordinal);

        let get_level = |v: &str| -> ScalingLevel {
            params
                .get_map("scaling_levels")
                .and_then(|mp| mp.get(v))
                .and_then(|pv| match pv {
                    stat_core::prelude::ParamValue::String(s) => Some(ScalingLevel::from_str(s)),
                    _ => None,
                })
                .unwrap_or(default_level)
        };
        let dep_level = get_level(&dep);
        let indep_levels: Vec<ScalingLevel> = indeps.iter().map(|v| get_level(v)).collect();

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;

        let dep_col = extract_category_column(dataset, &dep, inc_um)?;
        let mut ind_cols = Vec::with_capacity(p);
        for v in &indeps {
            ind_cols.push(extract_category_column(dataset, v, inc_um)?);
        }

        let mut output = ProcedureOutput::new("ml.catreg", "CATREG (Optimal Scaling Regression)");

        for split in &partitions {
            check_cancelled(ctx)?;
            let mut kept_rows = Vec::new();
            let mut ws = Vec::new();
            for &r in &split.row_indices {
                let w = weights_full.get(r).copied().unwrap_or(0.0);
                if w <= 0.0 {
                    continue;
                }
                if dep_col.get(r).and_then(|x| x.as_ref()).is_none() {
                    continue;
                }
                if ind_cols
                    .iter()
                    .all(|c| c.get(r).and_then(|x| x.as_ref()).is_some())
                {
                    kept_rows.push(r);
                    ws.push(w);
                }
            }
            let n = kept_rows.len();
            if n <= p + 2 {
                output.warnings.push(format!(
                    "{}: insufficient cases ({n}) for CATREG with {p} predictors.",
                    split.label
                ));
                continue;
            }
            let w_sum: f64 = ws.iter().sum();

            let encode_var = |col: &[Option<(CategorySortKey, String)>]| {
                let mut distinct: IndexMap<CategorySortKey, String> = IndexMap::new();
                for &r in &kept_rows {
                    if let Some(Some((k, l))) = col.get(r) {
                        distinct.entry(k.clone()).or_insert_with(|| l.clone());
                    }
                }
                let mut sorted: Vec<(CategorySortKey, String)> = distinct.into_iter().collect();
                sorted.sort_by(|a, b| a.0.cmp(&b.0));
                let labels: Vec<String> = sorted.iter().map(|(_, l)| l.clone()).collect();
                let mut idx = Vec::with_capacity(n);
                let mut raw = Vec::with_capacity(n);
                for &r in &kept_rows {
                    if let Some(Some((k, _))) = col.get(r) {
                        let pos = sorted.iter().position(|(sk, _)| sk == k).unwrap_or(0);
                        idx.push(pos);
                        let nv = match k {
                            CategorySortKey::Num(of) => of.0,
                            CategorySortKey::Str(_) => (pos + 1) as f64,
                        };
                        raw.push(nv);
                    }
                }
                let mut q = raw.clone();
                standardize_weighted_vec(&mut q, &ws);
                (labels, idx, raw, q)
            };

            let (dep_labels, dep_idx, dep_raw, mut y_q) = encode_var(&dep_col);
            let mut ind_labels = Vec::with_capacity(p);
            let mut ind_idx = Vec::with_capacity(p);
            let mut ind_raw = Vec::with_capacity(p);
            let mut x_q = vec![vec![0.0_f64; n]; p];
            for j in 0..p {
                let (lbl, idx, raw, q) = encode_var(&ind_cols[j]);
                ind_labels.push(lbl);
                ind_idx.push(idx);
                ind_raw.push(raw);
                x_q[j] = q;
            }

            let mut prev_r2 = -1.0_f64;

            for _ in 0..max_iter {
                check_cancelled(ctx)?;
                // 1. Solve standardized WLS: min sum w_i (y_q_i - sum_j beta_j x_q_ij)^2
                let mut xw = DMatrix::<f64>::zeros(n, p);
                let mut yw = DVector::<f64>::zeros(n);
                for i in 0..n {
                    let sw = ws[i].sqrt();
                    yw[i] = sw * y_q[i];
                    for j in 0..p {
                        xw[(i, j)] = sw * x_q[j][i];
                    }
                }
                let beta = solve_ridge(&xw, &yw, 1e-8).unwrap_or_else(|| DVector::zeros(p));

                // 2. Update dependent quantification y_q given y_hat = X beta
                let mut y_hat = vec![0.0_f64; n];
                for i in 0..n {
                    let mut s = 0.0;
                    for j in 0..p {
                        s += x_q[j][i] * beta[j];
                    }
                    y_hat[i] = s;
                }
                y_q = optimal_scale_vector(
                    &y_hat,
                    &dep_idx,
                    dep_labels.len(),
                    &dep_raw,
                    &ws,
                    dep_level,
                );
                standardize_weighted_vec(&mut y_q, &ws);

                // 3. Update each predictor quantification x_q[j] via partial residual
                for j in 0..p {
                    if beta[j].abs() < 1e-8 {
                        continue;
                    }
                    let mut target = vec![0.0_f64; n];
                    for i in 0..n {
                        let mut other = 0.0;
                        for k in 0..p {
                            if k != j {
                                other += x_q[k][i] * beta[k];
                            }
                        }
                        target[i] = (y_q[i] - other) / beta[j];
                    }
                    let mut new_xj = optimal_scale_vector(
                        &target,
                        &ind_idx[j],
                        ind_labels[j].len(),
                        &ind_raw[j],
                        &ws,
                        indep_levels[j],
                    );
                    standardize_weighted_vec(&mut new_xj, &ws);
                    x_q[j] = new_xj;
                }

                // Compute R^2
                let mut rss = 0.0_f64;
                for i in 0..n {
                    let mut pred = 0.0;
                    for j in 0..p {
                        pred += x_q[j][i] * beta[j];
                    }
                    rss += ws[i] * (y_q[i] - pred).powi(2);
                }
                let r2 = (1.0 - rss / w_sum).clamp(0.0, 1.0);
                if (r2 - prev_r2).abs() < 1e-6 {
                    break;
                }
                prev_r2 = r2;
            }

            // Final standardized OLS fit
            let mut xw = DMatrix::<f64>::zeros(n, p);
            let mut yw = DVector::<f64>::zeros(n);
            for i in 0..n {
                let sw = ws[i].sqrt();
                yw[i] = sw * y_q[i];
                for j in 0..p {
                    xw[(i, j)] = sw * x_q[j][i];
                }
            }
            let beta = solve_ridge(&xw, &yw, 1e-10).unwrap_or_else(|| DVector::zeros(p));
            let fitted = &xw * &beta;
            let rss: f64 = (0..n).map(|i| (yw[i] - fitted[i]).powi(2)).sum();
            let tss = w_sum; // y_q is standardized to weighted var = 1
            let ss_reg = (tss - rss).max(0.0);
            let r2 = (ss_reg / tss.max(1e-12)).clamp(0.0, 1.0);
            let mult_r = r2.sqrt();
            let df_reg = p as f64;
            let df_res = (w_sum - df_reg - 1.0).max(1.0);
            let adj_r2 = 1.0 - (1.0 - r2) * ((w_sum - 1.0) / df_res);
            let ms_reg = ss_reg / df_reg.max(1.0);
            let ms_res = rss / df_res;
            let f_stat = if ms_res > 1e-15 {
                ms_reg / ms_res
            } else {
                f64::NAN
            };
            let f_p = f_upper_p(f_stat, df_reg, df_res);

            // Model Summary Table
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Model Summary", split),
                "Model",
                vec!["1".into()],
                "Statistics",
                vec![
                    "Multiple R".into(),
                    "R Square".into(),
                    "Adjusted R Square".into(),
                ],
                vec![vec![
                    cell_num(mult_r, 3),
                    cell_num(r2, 3),
                    cell_num(adj_r2, 3),
                ]],
            )?));

            // ANOVA Table
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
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
                        cell_num(ss_reg, 3),
                        cell_int(df_reg as i64),
                        cell_num(ms_reg, 3),
                        cell_num(f_stat, 3),
                        cell_p(f_p),
                    ],
                    vec![
                        cell_num(rss, 3),
                        cell_int(df_res.round() as i64),
                        cell_num(ms_res, 3),
                        CellValue::Empty,
                        CellValue::Empty,
                    ],
                    vec![
                        cell_num(tss, 3),
                        cell_int((w_sum - 1.0).round() as i64),
                        CellValue::Empty,
                        CellValue::Empty,
                        CellValue::Empty,
                    ],
                ],
            )?));

            // Coefficients Table (Beta, SE, F, Sig., Zero-Order, Pratt's Importance, Tolerance)
            let xtx = xw.transpose() * &xw;
            let xtx_inv = safe_inv_spd(&xtx).unwrap_or_else(|| DMatrix::identity(p, p));
            let r_xx = &xtx / w_sum;
            let r_xx_inv = safe_inv_spd(&r_xx).unwrap_or_else(|| DMatrix::identity(p, p));
            let mut coef_rows = Vec::with_capacity(p);
            for j in 0..p {
                let se_j = (ms_res * xtx_inv[(j, j)].max(0.0)).sqrt();
                let f_j = if se_j > 1e-15 {
                    (beta[j] / se_j).powi(2)
                } else {
                    f64::NAN
                };
                let p_j = f_upper_p(f_j, 1.0, df_res);
                let r_0: f64 = (0..n).map(|i| ws[i] * x_q[j][i] * y_q[i]).sum::<f64>() / w_sum;
                let pratt = if r2 > 1e-12 {
                    (beta[j] * r_0) / r2
                } else {
                    0.0
                };
                let tol = if r_xx_inv[(j, j)] > 1e-12 {
                    (1.0 / r_xx_inv[(j, j)]).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                coef_rows.push(vec![
                    cell_num(beta[j], 3),
                    cell_num(se_j, 3),
                    cell_num(f_j, 3),
                    cell_p(p_j),
                    cell_num(r_0, 3),
                    cell_num(pratt, 3),
                    cell_num(tol, 3),
                ]);
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Coefficients", split),
                "Predictor",
                indeps.clone(),
                "Statistics",
                vec![
                    "Beta".into(),
                    "Std. Error".into(),
                    "F".into(),
                    "Sig.".into(),
                    "Zero-Order".into(),
                    "Importance (Pratt)".into(),
                    "Tolerance".into(),
                ],
                coef_rows,
            )?));

            // Quantifications Table (all variables combined)
            let mut q_row_labels = Vec::new();
            let mut q_rows = Vec::new();
            let mut push_quant = |var_name: &str, labels: &[String], idx: &[usize], qv: &[f64]| {
                for (c, lbl) in labels.iter().enumerate() {
                    let mut freq = 0.0;
                    let mut val = 0.0;
                    for i in 0..n {
                        if idx[i] == c {
                            freq += ws[i];
                            val = qv[i];
                        }
                    }
                    q_row_labels.push(format!("{var_name}: {lbl}"));
                    q_rows.push(vec![cell_num(freq, 0), cell_num(val, 3)]);
                }
            };
            push_quant(&dep, &dep_labels, &dep_idx, &y_q);
            for j in 0..p {
                push_quant(&indeps[j], &ind_labels[j], &ind_idx[j], &x_q[j]);
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Quantifications", split),
                "Variable : Category",
                q_row_labels,
                "Statistics",
                vec!["Frequency".into(), "Quantification".into()],
                q_rows,
            )?));
        }

        Ok(output)
    }
}
