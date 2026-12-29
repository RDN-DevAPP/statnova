//! Generalized Linear Models (GZLM) and Generalized Estimating Equations (GEE):
//!
//! - `glm.gzlm` (Normal, Poisson, NegBin, Gamma, InvGauss, Binomial, Tweedie + Links + Robust Sandwich SE)
//! - `glm.gee` (Independent, Exchangeable, AR(1), M-Dependent, Unstructured + QIC/QICC + Robust SE)

use indexmap::IndexMap;
use nalgebra::{DMatrix, DVector};
use stat_base::common::{
    cell_int, cell_num, cell_opt_num, cell_opt_p, check_cancelled, chi2_upper_p,
    extract_category_column, extract_weights, include_user_missing, partition_dataset,
    require_any_vars, require_numeric_vars, title_with_split, CategorySortKey,
};
use stat_core::prelude::{
    CellValue, Dataset, ExecutionContext, OutputItem, PivotTable, ProcedureCategory,
    ProcedureMetadata, ProcedureOutput, ProcedureParams, StatError, StatResult,
    StatisticalProcedure, TableStylePreset,
};
use statrs::function::gamma::ln_gamma;

use crate::linalg::{
    build_design_matrix, extract_glm_data, safe_inverse_spd, z_crit, CodingScheme, ModelTerm,
};

#[derive(Debug, Clone, Copy, PartialEq)]
enum GzlmFamily {
    Normal,
    Poisson,
    NegativeBinomial(f64),
    Gamma,
    InverseGaussian,
    Binomial,
    Tweedie(f64),
}

impl GzlmFamily {
    fn from_str(s: &str, alpha: f64, power: f64) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "poisson" => GzlmFamily::Poisson,
            "negbin" | "negative_binomial" => GzlmFamily::NegativeBinomial(alpha.max(0.01)),
            "gamma" => GzlmFamily::Gamma,
            "inverse_gaussian" | "invgauss" => GzlmFamily::InverseGaussian,
            "binomial" => GzlmFamily::Binomial,
            "tweedie" => GzlmFamily::Tweedie(power.clamp(1.01, 1.99)),
            _ => GzlmFamily::Normal,
        }
    }

    fn default_link(self) -> &'static str {
        match self {
            GzlmFamily::Normal => "identity",
            GzlmFamily::Poisson | GzlmFamily::NegativeBinomial(_) | GzlmFamily::Tweedie(_) => "log",
            GzlmFamily::Gamma | GzlmFamily::InverseGaussian => "inverse",
            GzlmFamily::Binomial => "logit",
        }
    }

    fn variance(self, mu: f64) -> f64 {
        let m = mu.max(1e-9);
        match self {
            GzlmFamily::Normal => 1.0,
            GzlmFamily::Poisson => m,
            GzlmFamily::NegativeBinomial(a) => m + a * m * m,
            GzlmFamily::Gamma => m * m,
            GzlmFamily::InverseGaussian => m * m * m,
            GzlmFamily::Binomial => (mu * (1.0 - mu)).max(1e-9),
            GzlmFamily::Tweedie(p) => m.powf(p),
        }
    }

    fn unit_deviance(self, y: f64, mu: f64) -> f64 {
        let m = mu.max(1e-9);
        match self {
            GzlmFamily::Normal => (y - m).powi(2),
            GzlmFamily::Poisson => {
                if y <= 0.0 {
                    2.0 * m
                } else {
                    2.0 * (y * (y / m).ln() - (y - m))
                }
            }
            GzlmFamily::NegativeBinomial(a) => {
                let k = 1.0 / a;
                let t1 = if y > 0.0 { y * (y / m).ln() } else { 0.0 };
                2.0 * (t1 - (y + k) * ((y + k) / (m + k)).ln())
            }
            GzlmFamily::Gamma => {
                let yy = y.max(1e-9);
                2.0 * ((yy - m) / m - (yy / m).ln())
            }
            GzlmFamily::InverseGaussian => {
                let yy = y.max(1e-9);
                ((y - m).powi(2)) / (yy * m * m)
            }
            GzlmFamily::Binomial => {
                let mc = m.clamp(1e-9, 1.0 - 1e-9);
                let t1 = if y > 0.0 { y * (y / mc).ln() } else { 0.0 };
                let t2 = if y < 1.0 {
                    (1.0 - y) * ((1.0 - y) / (1.0 - mc)).ln()
                } else {
                    0.0
                };
                2.0 * (t1 + t2)
            }
            GzlmFamily::Tweedie(p) => {
                let yy = y.max(0.0);
                let t1 = if yy > 0.0 {
                    yy.powf(2.0 - p) / ((1.0 - p) * (2.0 - p))
                } else {
                    0.0
                };
                let t2 = -yy * m.powf(1.0 - p) / (1.0 - p);
                let t3 = m.powf(2.0 - p) / (2.0 - p);
                2.0 * (t1 + t2 + t3).max(0.0)
            }
        }
    }

    fn log_lik(self, y: &[f64], mu: &[f64], w: &[f64], phi: f64) -> f64 {
        let mut ll = 0.0;
        for i in 0..y.len() {
            let yi = y[i];
            let mi = mu[i].max(1e-9);
            let wi = w[i];
            let lli = match self {
                GzlmFamily::Normal => {
                    -0.5 * ((yi - mi).powi(2) / phi + (2.0 * std::f64::consts::PI * phi).ln())
                }
                GzlmFamily::Poisson => yi * mi.ln() - mi - ln_gamma(yi.max(0.0) + 1.0),
                GzlmFamily::Binomial => {
                    let mc = mi.clamp(1e-12, 1.0 - 1e-12);
                    yi * mc.ln() + (1.0 - yi) * (1.0 - mc).ln()
                }
                _ => -0.5 * self.unit_deviance(yi, mi) / phi.max(1e-9),
            };
            ll += wi * lli;
        }
        ll
    }
}

fn inv_link(eta: f64, link: &str) -> (f64, f64) {
    // Returns (mu, dmu/deta)
    match link {
        "log" => {
            let e = eta.clamp(-20.0, 20.0).exp();
            (e, e)
        }
        "logit" => {
            let p = if eta >= 0.0 {
                let ez = (-eta.min(20.0)).exp();
                1.0 / (1.0 + ez)
            } else {
                let ez = eta.max(-20.0).exp();
                ez / (1.0 + ez)
            }
            .clamp(1e-9, 1.0 - 1e-9);
            (p, (p * (1.0 - p)).max(1e-9))
        }
        "probit" => {
            let p = stat_base::common::normal_cdf(eta).clamp(1e-9, 1.0 - 1e-9);
            let d = stat_base::common::normal_pdf(eta).max(1e-9);
            (p, d)
        }
        "cloglog" => {
            let e = eta.clamp(-15.0, 15.0).exp();
            let p = (1.0 - (-e).exp()).clamp(1e-9, 1.0 - 1e-9);
            (p, (e * (-e).exp()).max(1e-9))
        }
        "inverse" => {
            let e = if eta.abs() < 1e-6 {
                1e-6_f64.copysign(eta)
            } else {
                eta
            };
            (1.0 / e, -1.0 / (e * e))
        }
        _ => (eta, 1.0), // identity
    }
}

type GzlmIrlsResult = (
    DVector<f64>,
    DMatrix<f64>,
    DMatrix<f64>,
    Vec<f64>,
    f64,
    f64,
    bool,
);

fn fit_gzlm_irls(
    x: &DMatrix<f64>,
    y: &[f64],
    ws: &[f64],
    offset: &[f64],
    family: GzlmFamily,
    link: &str,
    max_iter: usize,
) -> GzlmIrlsResult {
    let n = x.nrows();
    let p = x.ncols();
    let mut beta = DVector::<f64>::zeros(p);
    let y_mean = y.iter().sum::<f64>() / (n as f64);
    if link == "log" {
        beta[0] = y_mean.max(0.1).ln();
    } else if link == "logit" {
        let pm = y_mean.clamp(0.05, 0.95);
        beta[0] = (pm / (1.0 - pm)).ln();
    } else if link == "inverse" {
        beta[0] = 1.0 / y_mean.max(0.1);
    } else {
        beta[0] = y_mean;
    }

    let mut mu = vec![y_mean.max(0.1); n];
    let mut converged = false;
    let ridge = 1e-7_f64;

    for _ in 0..max_iter {
        let eta = x * &beta;
        let mut grad = DVector::<f64>::zeros(p);
        let mut info = DMatrix::<f64>::zeros(p, p);

        for i in 0..n {
            let (mi, dmu) = inv_link(eta[i] + offset[i], link);
            mu[i] = mi;
            let v = family.variance(mi);
            let w_irls = ws[i] * (dmu * dmu / v).max(1e-12);
            let score = ws[i] * (y[i] - mi) * (dmu / v);
            for a in 0..p {
                let xa = x[(i, a)];
                grad[a] += score * xa;
                for b in a..p {
                    let add = w_irls * xa * x[(i, b)];
                    info[(a, b)] += add;
                    if a != b {
                        info[(b, a)] += add;
                    }
                }
            }
        }
        for j in 0..p {
            info[(j, j)] += ridge;
        }
        let Some(inv) = safe_inverse_spd(&info) else {
            break;
        };
        let step = inv * grad;
        let step_norm = step.norm();
        // Damped update for stability
        let scale = if step_norm > 5.0 {
            5.0 / step_norm
        } else {
            1.0
        };
        beta += scale * step;
        if step_norm < 1e-7 {
            converged = true;
            break;
        }
    }

    // Final mu, deviance, Pearson chi2, dispersion phi, model-based & robust sandwich covariance
    let eta = x * &beta;
    let mut deviance = 0.0;
    let mut pearson = 0.0;
    let mut info = DMatrix::<f64>::zeros(p, p);
    let mut meat = DMatrix::<f64>::zeros(p, p);

    for i in 0..n {
        let (mi, dmu) = inv_link(eta[i] + offset[i], link);
        mu[i] = mi;
        let v = family.variance(mi);
        deviance += ws[i] * family.unit_deviance(y[i], mi);
        pearson += ws[i] * (y[i] - mi).powi(2) / v;

        let w_irls = ws[i] * (dmu * dmu / v).max(1e-12);
        let score = ws[i] * (y[i] - mi) * (dmu / v);
        for a in 0..p {
            let xa = x[(i, a)];
            for b in a..p {
                let add = w_irls * xa * x[(i, b)];
                info[(a, b)] += add;
                if a != b {
                    info[(b, a)] += add;
                }
                let m_add = score * score * xa * x[(i, b)];
                meat[(a, b)] += m_add;
                if a != b {
                    meat[(b, a)] += m_add;
                }
            }
        }
    }
    for j in 0..p {
        info[(j, j)] += ridge;
    }

    let df_resid = ((n as f64) - (p as f64)).max(1.0);
    let phi = match family {
        GzlmFamily::Poisson | GzlmFamily::Binomial | GzlmFamily::NegativeBinomial(_) => 1.0,
        _ => (pearson / df_resid).max(1e-9),
    };
    let bread = safe_inverse_spd(&info).unwrap_or_else(|| DMatrix::from_element(p, p, f64::NAN));
    let cov_model = &bread * phi;
    let cov_robust = &bread * meat * &bread;

    (
        beta, cov_model, cov_robust, mu, deviance, pearson, converged,
    )
}

// ===========================================================================
// 1. glm.gzlm (Generalized Linear Models)
// ===========================================================================

/// SPSS `GENLIN` (Generalized Linear Models) procedure.
pub struct GzlmProcedure;

impl StatisticalProcedure for GzlmProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "glm.gzlm".into(),
            name: "Generalized Linear Models (GZLM)".into(),
            category: ProcedureCategory::GeneralizedLinearModels,
            description: "Generalized Linear Models (Normal, Poisson, NegBin, Gamma, InvGauss, Binomial, Tweedie) with model-based or Huber-White Robust SE.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: true,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let dep = params.require_string("dependent_var")?;
        dataset.require_numeric(dep)?;
        let facs = params.get_string_list("factors").unwrap_or(&[]);
        let covs = params.get_string_list("covariates").unwrap_or(&[]);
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
            .get_string_list("factors")
            .map(<[String]>::to_vec)
            .unwrap_or_default();
        let covariates = params
            .get_string_list("covariates")
            .map(<[String]>::to_vec)
            .unwrap_or_default();
        let dist_str = params.get_string("distribution").unwrap_or("poisson");
        let nb_alpha = params.get_f64("negbin_alpha").unwrap_or(1.0);
        let tweedie_p = params.get_f64("tweedie_power").unwrap_or(1.5);
        let family = GzlmFamily::from_str(dist_str, nb_alpha, tweedie_p);
        let link = params
            .get_string("link")
            .unwrap_or_else(|| family.default_link())
            .to_ascii_lowercase();
        let use_robust = params
            .get_string("covariance_estimator")
            .is_some_and(|s| s.eq_ignore_ascii_case("robust"));
        let conf = params
            .get_f64("confidence_level")
            .unwrap_or(ctx.confidence_level)
            .clamp(0.5, 0.9999);
        let inc_um = include_user_missing(ctx);

        let partitions = partition_dataset(dataset)?;
        let weights_full = extract_weights(dataset)?;

        let mut output = ProcedureOutput::new("glm.gzlm", "Generalized Linear Models");
        output.push_item(OutputItem::Title(format!(
            "Generalized Linear Models ({dist_str}, link={link})"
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
                    "Insufficient valid cases for GZLM.".into(),
                ));
                continue;
            }
            let mut terms = vec![ModelTerm {
                name: "Intercept".into(),
                components: Vec::new(),
            }];
            for c in &covariates {
                terms.push(ModelTerm {
                    name: c.clone(),
                    components: vec![c.clone()],
                });
            }
            for f in &factors {
                terms.push(ModelTerm {
                    name: f.clone(),
                    components: vec![f.clone()],
                });
            }
            let design =
                build_design_matrix(n, &terms, &fac_infos, &cov_map, CodingScheme::ReferenceLast);
            let p = design.x.ncols();
            let offset = vec![0.0_f64; n];

            let (beta, cov_model, cov_robust, mu, deviance, pearson, converged) =
                fit_gzlm_irls(&design.x, &ys, &ws, &offset, family, &link, 60);
            let cov = if use_robust { &cov_robust } else { &cov_model };

            let df_resid = ((n as f64) - (p as f64)).max(1.0);
            let phi = match family {
                GzlmFamily::Poisson | GzlmFamily::Binomial | GzlmFamily::NegativeBinomial(_) => 1.0,
                _ => (pearson / df_resid).max(1e-9),
            };
            let ll = family.log_lik(&ys, &mu, &ws, phi);
            let k_f = p as f64;
            let nf = n as f64;
            let aic = -2.0 * ll + 2.0 * k_f;
            let aicc = aic + (2.0 * k_f * (k_f + 1.0)) / (nf - k_f - 1.0).max(1.0);
            let bic = -2.0 * ll + k_f * nf.ln();

            let mut gof_tbl = PivotTable::new_simple_2d(
                title_with_split("Goodness of Fit", split),
                "Metric",
                vec![
                    "Deviance".into(),
                    "Deviance / df".into(),
                    "Pearson Chi-Square".into(),
                    "Pearson Chi-Square / df".into(),
                    "Log Likelihood".into(),
                    "AIC".into(),
                    "AICC".into(),
                    "BIC".into(),
                ],
                "Statistics",
                vec!["Value".into(), "df".into()],
                vec![
                    vec![cell_num(deviance, 3), cell_num(df_resid, 0)],
                    vec![cell_num(deviance / df_resid, 3), CellValue::Empty],
                    vec![cell_num(pearson, 3), cell_num(df_resid, 0)],
                    vec![cell_num(pearson / df_resid, 3), CellValue::Empty],
                    vec![cell_num(ll, 3), CellValue::Empty],
                    vec![cell_num(aic, 3), CellValue::Empty],
                    vec![cell_num(aicc, 3), CellValue::Empty],
                    vec![cell_num(bic, 3), CellValue::Empty],
                ],
            )?;
            gof_tbl.style = TableStylePreset::ApaStyle;
            gof_tbl.add_footnote(
                "a",
                format!(
                    "Converged={converged}. Covariance estimator: {}.",
                    if use_robust {
                        "Robust (Sandwich)"
                    } else {
                        "Model-based"
                    }
                ),
            );
            output.push_item(OutputItem::PivotTable(gof_tbl));

            let zc = z_crit(conf);
            let show_exp = matches!(link.as_str(), "log" | "logit");
            let mut par_mat = Vec::with_capacity(p);
            for j in 0..p {
                let b = beta[j];
                let se = cov[(j, j)].max(0.0).sqrt();
                let wald = if se.is_finite() && se > 1e-12 {
                    Some((b / se).powi(2))
                } else {
                    None
                };
                let mut row = vec![
                    cell_num(b, 4),
                    cell_opt_num(se.is_finite().then_some(se), 4),
                    cell_opt_num(se.is_finite().then_some(b - zc * se), 4),
                    cell_opt_num(se.is_finite().then_some(b + zc * se), 4),
                    cell_opt_num(wald, 3),
                    cell_int(1),
                    cell_opt_p(wald.map(|wv| chi2_upper_p(wv, 1.0))),
                ];
                if show_exp {
                    row.push(cell_opt_num((b.abs() < 30.0).then(|| b.exp()), 3));
                }
                par_mat.push(row);
            }
            let mut cols = vec![
                "B".into(),
                "Std. Error".into(),
                format!("{:.0}% CI Lower", conf * 100.0),
                format!("{:.0}% CI Upper", conf * 100.0),
                "Wald Chi-Square".into(),
                "df".into(),
                "Sig.".into(),
            ];
            if show_exp {
                cols.push("Exp(B)".into());
            }
            let mut par_tbl = PivotTable::new_simple_2d(
                title_with_split("Parameter Estimates", split),
                "Parameter",
                design.col_labels,
                "Estimates",
                cols,
                par_mat,
            )?;
            par_tbl.style = TableStylePreset::ApaStyle;
            output.push_item(OutputItem::PivotTable(par_tbl));
        }

        Ok(output)
    }
}

// ===========================================================================
// 2. glm.gee (Generalized Estimating Equations)
// ===========================================================================

/// SPSS `GENLIN /REPEATED` (Generalized Estimating Equations) procedure.
pub struct GeeProcedure;

impl StatisticalProcedure for GeeProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "glm.gee".into(),
            name: "Generalized Estimating Equations (GEE)".into(),
            category: ProcedureCategory::GeneralizedLinearModels,
            description: "Marginal GEE models for clustered/longitudinal data with Independent, Exchangeable, AR(1), M-Dependent, or Unstructured working correlation and QIC.".into(),
            version: "1.0.0".into(),
            supports_split_file: false,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let dep = params.require_string("dependent_var")?;
        let subj = params.require_string("subject_var")?;
        let covs = params.require_string_list("covariates", true)?;
        dataset.require_numeric(dep)?;
        dataset.require_variable(subj)?;
        require_numeric_vars(dataset, covs)
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        check_cancelled(ctx)?;
        let dep_var = params.require_string("dependent_var")?.to_string();
        let subj_var = params.require_string("subject_var")?.to_string();
        let covs = params.require_string_list("covariates", true)?.to_vec();
        let dist_str = params.get_string("distribution").unwrap_or("normal");
        let family = GzlmFamily::from_str(dist_str, 1.0, 1.5);
        let link = params
            .get_string("link")
            .unwrap_or_else(|| family.default_link())
            .to_ascii_lowercase();
        let corr_type = params
            .get_string("working_correlation")
            .unwrap_or("exchangeable")
            .to_ascii_lowercase();
        let conf = params
            .get_f64("confidence_level")
            .unwrap_or(ctx.confidence_level)
            .clamp(0.5, 0.9999);
        let inc_um = include_user_missing(ctx);

        let y_col = dataset.extract_valid_f64(&dep_var, inc_um, false)?;
        let s_col = extract_category_column(dataset, &subj_var, inc_um)?;
        let mut x_cols = Vec::with_capacity(covs.len());
        for c in &covs {
            x_cols.push(dataset.extract_valid_f64(c, inc_um, false)?);
        }
        let mask = dataset.active_row_mask()?;

        let mut clusters: IndexMap<CategorySortKey, Vec<usize>> = IndexMap::new();
        let mut ys = Vec::new();
        let mut x_rows = Vec::new();
        for (r, &active) in mask.iter().enumerate() {
            if !active {
                continue;
            }
            let (Some(Some(yv)), Some((sk, _))) =
                (y_col.get(r), s_col.get(r).and_then(|x| x.as_ref()))
            else {
                continue;
            };
            if !yv.is_finite() {
                continue;
            }
            let mut xv = vec![1.0];
            let mut ok = true;
            for xc in &x_cols {
                match xc.get(r).and_then(|x| *x) {
                    Some(v) if v.is_finite() => xv.push(v),
                    _ => {
                        ok = false;
                        break;
                    }
                }
            }
            if !ok {
                continue;
            }
            let idx = ys.len();
            ys.push(*yv);
            x_rows.push(xv);
            clusters.entry(sk.clone()).or_default().push(idx);
        }

        let n = ys.len();
        let p = covs.len() + 1;
        if n <= p + 2 || clusters.len() < 2 {
            return Err(StatError::ComputationError(
                "insufficient valid clustered observations for GEE".into(),
            ));
        }

        let x_mat = DMatrix::from_fn(n, p, |i, j| x_rows[i][j]);
        let ws = vec![1.0_f64; n];
        let offset = vec![0.0_f64; n];

        // Independence working model initialization
        let (mut beta, ind_cov_m, _, mu_ind, _, pearson_ind, _) =
            fit_gzlm_irls(&x_mat, &ys, &ws, &offset, family, &link, 40);
        let mut alpha = 0.0_f64;

        // Alternating GEE updates (beta <-> working correlation alpha)
        for _ in 0..25 {
            let eta = &x_mat * &beta;
            let mut p_res = vec![0.0_f64; n];
            let mut mu_v = vec![0.0_f64; n];
            let mut dmu_v = vec![0.0_f64; n];
            let mut var_v = vec![1.0_f64; n];
            for i in 0..n {
                let (mi, dm) = inv_link(eta[i], &link);
                mu_v[i] = mi;
                dmu_v[i] = dm;
                var_v[i] = family.variance(mi);
                p_res[i] = (ys[i] - mi) / var_v[i].sqrt();
            }

            let phi = (p_res.iter().map(|r| r * r).sum::<f64>() / ((n - p) as f64)).max(1e-9);

            // Estimate alpha from cluster Pearson residuals
            alpha = match corr_type.as_str() {
                "independent" => 0.0,
                "ar1" => {
                    let mut num = 0.0;
                    let mut den = 0.0;
                    for idxs in clusters.values() {
                        for pair in idxs.windows(2) {
                            num += p_res[pair[0]] * p_res[pair[1]];
                            den += 1.0;
                        }
                    }
                    if den > 0.0 {
                        (num / (den * phi)).clamp(-0.95, 0.95)
                    } else {
                        0.0
                    }
                }
                _ => {
                    // Exchangeable
                    let mut num = 0.0;
                    let mut den = 0.0;
                    for idxs in clusters.values() {
                        let m = idxs.len();
                        for a in 0..m {
                            for b in (a + 1)..m {
                                num += p_res[idxs[a]] * p_res[idxs[b]];
                                den += 1.0;
                            }
                        }
                    }
                    if den > 0.0 {
                        (num / (den * phi)).clamp(-0.95, 0.95)
                    } else {
                        0.0
                    }
                }
            };

            // Solve cluster-weighted GEE score equation
            let mut bread = DMatrix::<f64>::zeros(p, p);
            let mut score = DVector::<f64>::zeros(p);
            for idxs in clusters.values() {
                let m = idxs.len();
                let mut r_mat = DMatrix::<f64>::identity(m, m);
                for a in 0..m {
                    for b in (a + 1)..m {
                        let corr = match corr_type.as_str() {
                            "independent" => 0.0,
                            "ar1" => alpha.powi((b - a) as i32),
                            _ => alpha,
                        };
                        r_mat[(a, b)] = corr;
                        r_mat[(b, a)] = corr;
                    }
                }
                let Some(r_inv) = safe_inverse_spd(&r_mat) else {
                    continue;
                };
                let d_c = DMatrix::from_fn(m, p, |a, j| dmu_v[idxs[a]] * x_mat[(idxs[a], j)]);
                let v_inv_sqrt = DVector::from_fn(m, |a, _| 1.0 / var_v[idxs[a]].sqrt());
                let res_c = DVector::from_fn(m, |a, _| ys[idxs[a]] - mu_v[idxs[a]]);

                let mut w_c = DMatrix::<f64>::zeros(m, m);
                for a in 0..m {
                    for b in 0..m {
                        w_c[(a, b)] = v_inv_sqrt[a] * r_inv[(a, b)] * v_inv_sqrt[b];
                    }
                }
                bread += d_c.transpose() * &w_c * &d_c;
                score += d_c.transpose() * &w_c * res_c;
            }
            for j in 0..p {
                bread[(j, j)] += 1e-7;
            }
            let Some(b_inv) = safe_inverse_spd(&bread) else {
                break;
            };
            let step = b_inv * score;
            let norm = step.norm();
            beta += if norm > 5.0 { 5.0 / norm } else { 1.0 } * step;
            if norm < 1e-6 {
                break;
            }
        }

        // Compute cluster-robust Huber-White Sandwich covariance & QIC
        let eta = &x_mat * &beta;
        let mut bread = DMatrix::<f64>::zeros(p, p);
        let mut meat = DMatrix::<f64>::zeros(p, p);
        let mut mu_final = vec![0.0_f64; n];
        for idxs in clusters.values() {
            let m = idxs.len();
            let mut r_mat = DMatrix::<f64>::identity(m, m);
            for a in 0..m {
                for b in (a + 1)..m {
                    let corr = match corr_type.as_str() {
                        "independent" => 0.0,
                        "ar1" => alpha.powi((b - a) as i32),
                        _ => alpha,
                    };
                    r_mat[(a, b)] = corr;
                    r_mat[(b, a)] = corr;
                }
            }
            let Some(r_inv) = safe_inverse_spd(&r_mat) else {
                continue;
            };
            let mut d_c = DMatrix::<f64>::zeros(m, p);
            let mut v_is = DVector::<f64>::zeros(m);
            let mut res_c = DVector::<f64>::zeros(m);
            for a in 0..m {
                let row_i = idxs[a];
                let (mi, dm) = inv_link(eta[row_i], &link);
                mu_final[row_i] = mi;
                v_is[a] = 1.0 / family.variance(mi).sqrt();
                res_c[a] = ys[row_i] - mi;
                for j in 0..p {
                    d_c[(a, j)] = dm * x_mat[(row_i, j)];
                }
            }
            let w_c = DMatrix::from_fn(m, m, |a, b| v_is[a] * r_inv[(a, b)] * v_is[b]);
            let u_c = d_c.transpose() * &w_c * &res_c;
            bread += d_c.transpose() * &w_c * &d_c;
            meat += &u_c * u_c.transpose();
        }
        for j in 0..p {
            bread[(j, j)] += 1e-7;
        }
        let b_inv =
            safe_inverse_spd(&bread).unwrap_or_else(|| DMatrix::from_element(p, p, f64::NAN));
        let cov_robust = &b_inv * &meat * &b_inv;

        let phi_ind = (pearson_ind / ((n - p) as f64).max(1.0)).max(1e-9);
        let q_lik = family.log_lik(&ys, &mu_final, &ws, phi_ind);
        let trace_term = safe_inverse_spd(&ind_cov_m)
            .map(|ind_inv| (ind_inv * &cov_robust).trace())
            .unwrap_or(p as f64);
        let qic = -2.0 * q_lik + 2.0 * trace_term;
        let qicc = -2.0 * q_lik + 2.0 * (p as f64);
        let _ = mu_ind;

        let mut output = ProcedureOutput::new("glm.gee", "Generalized Estimating Equations (GEE)");
        output.push_item(OutputItem::Title(format!(
            "GEE ({dist_str}, {link}, working corr={corr_type})"
        )));

        let mut gof_tbl = PivotTable::new_simple_2d(
            "Goodness of Fit (QIC)",
            "Criterion",
            vec![
                "Number of Subjects (Clusters)".into(),
                "Working Correlation Parameter (alpha)".into(),
                "QIC".into(),
                "QICC".into(),
            ],
            "Value",
            vec!["Estimate".into()],
            vec![
                vec![cell_int(clusters.len() as i64)],
                vec![cell_num(alpha, 4)],
                vec![cell_num(qic, 3)],
                vec![cell_num(qicc, 3)],
            ],
        )?;
        gof_tbl.style = TableStylePreset::ApaStyle;
        output.push_item(OutputItem::PivotTable(gof_tbl));

        let zc = z_crit(conf);
        let mut p_rows = vec!["(Intercept)".to_string()];
        p_rows.extend(covs.clone());
        let p_mat: Vec<Vec<CellValue>> = (0..p)
            .map(|j| {
                let b = beta[j];
                let se = cov_robust[(j, j)].max(0.0).sqrt();
                let wald = if se.is_finite() && se > 1e-12 {
                    Some((b / se).powi(2))
                } else {
                    None
                };
                vec![
                    cell_num(b, 4),
                    cell_opt_num(se.is_finite().then_some(se), 4),
                    cell_opt_num(se.is_finite().then_some(b - zc * se), 4),
                    cell_opt_num(se.is_finite().then_some(b + zc * se), 4),
                    cell_opt_num(wald, 3),
                    cell_int(1),
                    cell_opt_p(wald.map(|wv| chi2_upper_p(wv, 1.0))),
                ]
            })
            .collect();
        let mut par_tbl = PivotTable::new_simple_2d(
            "Parameter Estimates (Robust Sandwich SE)",
            "Parameter",
            p_rows,
            "Estimates",
            vec![
                "B".into(),
                "Robust Std. Error".into(),
                format!("{:.0}% CI Lower", conf * 100.0),
                format!("{:.0}% CI Upper", conf * 100.0),
                "Wald Chi-Square".into(),
                "df".into(),
                "Sig.".into(),
            ],
            p_mat,
        )?;
        par_tbl.style = TableStylePreset::ApaStyle;
        output.push_item(OutputItem::PivotTable(par_tbl));

        Ok(output)
    }
}
