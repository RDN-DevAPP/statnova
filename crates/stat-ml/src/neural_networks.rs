//! Neural Networks:
//! - `ml.mlp` (Multilayer Perceptron: 1-2 hidden layers, Tanh/Sigmoid/ReLU, Softmax/Identity/Sigmoid output,
//!   Adam/MomentumSGD/Rprop + L2 + gradient clipping + early stopping + Permutation Importance)
//! - `ml.rbf` (Radial Basis Function Network: K-Means++ centers, auto/fixed H, Gaussian widths,
//!   Normalized RBF, closed-form Ridge/SVD output weights + Permutation Importance)

use indexmap::IndexMap;
use nalgebra::{DMatrix, DVector};
use rand::seq::SliceRandom;
use rand::RngExt;
use serde_json::json;
use stat_base::common::{
    cell_int, cell_num, cell_pct, check_cancelled, extract_category_column, extract_weights,
    include_user_missing, partition_dataset, require_any_vars, require_numeric_vars,
    title_with_split, CategorySortKey,
};
use stat_core::prelude::{
    CellValue, ChartType, Dataset, ExecutionContext, MeasureLevel, OutputItem, PivotTable,
    ProcedureCategory, ProcedureMetadata, ProcedureOutput, ProcedureParams, StatError, StatResult,
    StatisticalProcedure,
};

use crate::common::{make_chart, make_rng, save_numeric_column, save_string_column, solve_ridge};

// ===========================================================================
// Shared Feature Matrix Preparation (Standardization + One-Hot Encoding)
// ===========================================================================

struct EncodedDataset {
    kept_rows: Vec<usize>,
    /// Raw numeric matrix (n x d_in) before train-fitted standardization of continuous cols
    x_raw: Vec<Vec<f64>>,
    /// Number of leading continuous columns (which get z-standardized on training set)
    n_cont: usize,
    /// Mapping from original input variable index -> slice of columns in x_raw (for permutation importance)
    var_col_ranges: Vec<(String, usize, usize)>,
    input_names: Vec<String>,
    #[allow(dead_code)]
    is_regression: bool,
    y_num: Vec<f64>,
    y_cls: Vec<usize>,
    class_labels: Vec<String>,
}

#[allow(clippy::too_many_arguments)]
fn prepare_nn_data(
    dataset: &Dataset,
    dep_var: &str,
    covariates: &[String],
    factors: &[String],
    weights_full: &[f64],
    split_rows: &[usize],
    inc_um: bool,
    is_regression: bool,
) -> StatResult<EncodedDataset> {
    let dep_num_col = if is_regression {
        Some(dataset.extract_valid_f64(dep_var, inc_um, false)?)
    } else {
        None
    };
    let dep_cat_col = if !is_regression {
        Some(extract_category_column(dataset, dep_var, inc_um)?)
    } else {
        None
    };

    let mut cov_cols = Vec::with_capacity(covariates.len());
    for c in covariates {
        cov_cols.push(dataset.extract_valid_f64(c, inc_um, false)?);
    }
    let mut fac_cols = Vec::with_capacity(factors.len());
    for f in factors {
        fac_cols.push(extract_category_column(dataset, f, inc_um)?);
    }

    let mut kept_rows = Vec::new();
    let mut cov_buf: Vec<Vec<f64>> = Vec::new();
    let mut fac_buf: Vec<Vec<(CategorySortKey, String)>> = Vec::new();
    let mut y_num = Vec::new();
    let mut y_cat_raw = Vec::new();

    for &r in split_rows {
        if weights_full.get(r).copied().unwrap_or(0.0) <= 0.0 {
            continue;
        }
        if is_regression {
            match dep_num_col.as_ref().and_then(|c| c.get(r)).and_then(|v| *v) {
                Some(v) if v.is_finite() => {}
                _ => continue,
            }
        } else if dep_cat_col
            .as_ref()
            .and_then(|c| c.get(r))
            .and_then(|x| x.as_ref())
            .is_none()
        {
            continue;
        }

        let mut c_row = Vec::with_capacity(covariates.len());
        let mut ok = true;
        for col in &cov_cols {
            match col.get(r).and_then(|v| *v) {
                Some(v) if v.is_finite() => c_row.push(v),
                _ => {
                    ok = false;
                    break;
                }
            }
        }
        if !ok {
            continue;
        }
        let mut f_row = Vec::with_capacity(factors.len());
        for col in &fac_cols {
            match col.get(r).and_then(|x| x.as_ref()) {
                Some(pair) => f_row.push(pair.clone()),
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if !ok {
            continue;
        }
        kept_rows.push(r);
        cov_buf.push(c_row);
        fac_buf.push(f_row);
        if is_regression {
            if let Some(Some(v)) = dep_num_col.as_ref().and_then(|c| c.get(r)) {
                y_num.push(*v);
            }
        } else if let Some(Some(pair)) = dep_cat_col.as_ref().and_then(|c| c.get(r)) {
            y_cat_raw.push(pair.clone());
        }
    }

    let n = kept_rows.len();
    let mut class_labels = Vec::new();
    let mut y_cls = Vec::new();
    if !is_regression {
        let mut distinct: IndexMap<CategorySortKey, String> = IndexMap::new();
        for (k, l) in &y_cat_raw {
            distinct.entry(k.clone()).or_insert_with(|| l.clone());
        }
        let mut sorted: Vec<(CategorySortKey, String)> = distinct.into_iter().collect();
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        for (k, _) in &y_cat_raw {
            y_cls.push(sorted.iter().position(|(sk, _)| sk == k).unwrap_or(0));
        }
        class_labels = sorted.into_iter().map(|(_, l)| l).collect();
    }

    // One-hot encode factors
    let mut input_names: Vec<String> = covariates.to_vec();
    let mut var_col_ranges: Vec<(String, usize, usize)> = covariates
        .iter()
        .enumerate()
        .map(|(j, name)| (name.clone(), j, j + 1))
        .collect();
    let mut fac_maps: Vec<Vec<(CategorySortKey, String)>> = Vec::with_capacity(factors.len());
    let mut col_offset = covariates.len();

    for (fi, fname) in factors.iter().enumerate() {
        let mut distinct: IndexMap<CategorySortKey, String> = IndexMap::new();
        for row in &fac_buf {
            distinct
                .entry(row[fi].0.clone())
                .or_insert_with(|| row[fi].1.clone());
        }
        let mut sorted: Vec<(CategorySortKey, String)> = distinct.into_iter().collect();
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        let start = col_offset;
        for (_, lbl) in &sorted {
            input_names.push(format!("{fname}={lbl}"));
            col_offset += 1;
        }
        var_col_ranges.push((fname.clone(), start, col_offset));
        fac_maps.push(sorted);
    }

    let d_in = col_offset;
    let mut x_raw = vec![vec![0.0_f64; d_in]; n];
    for i in 0..n {
        for j in 0..covariates.len() {
            x_raw[i][j] = cov_buf[i][j];
        }
        let mut off = covariates.len();
        for fi in 0..factors.len() {
            let key = &fac_buf[i][fi].0;
            if let Some(pos) = fac_maps[fi].iter().position(|(sk, _)| sk == key) {
                x_raw[i][off + pos] = 1.0;
            }
            off += fac_maps[fi].len();
        }
    }

    Ok(EncodedDataset {
        kept_rows,
        x_raw,
        n_cont: covariates.len(),
        var_col_ranges,
        input_names,
        is_regression,
        y_num,
        y_cls,
        class_labels,
    })
}

fn standardize_nn_inputs(x_raw: &[Vec<f64>], n_cont: usize, train_idx: &[usize]) -> Vec<Vec<f64>> {
    let n = x_raw.len();
    if n == 0 || n_cont == 0 {
        return x_raw.to_vec();
    }
    let nt = train_idx.len().max(1) as f64;
    let mut means = vec![0.0_f64; n_cont];
    let mut sds = vec![1.0_f64; n_cont];
    for j in 0..n_cont {
        let m = train_idx.iter().map(|&i| x_raw[i][j]).sum::<f64>() / nt;
        let v = train_idx
            .iter()
            .map(|&i| (x_raw[i][j] - m).powi(2))
            .sum::<f64>()
            / nt;
        means[j] = m;
        sds[j] = v.sqrt().max(1e-12);
    }
    let mut out = x_raw.to_vec();
    for row in &mut out {
        for j in 0..n_cont {
            row[j] = (row[j] - means[j]) / sds[j];
        }
    }
    out
}

fn resolve_nn_predictors(
    dataset: &Dataset,
    params: &ProcedureParams,
) -> StatResult<(Vec<String>, Vec<String>)> {
    let covs = params.get_string_list("covariates").map(|s| s.to_vec());
    let facs = params.get_string_list("factors").map(|s| s.to_vec());
    if covs.is_some() || facs.is_some() {
        return Ok((covs.unwrap_or_default(), facs.unwrap_or_default()));
    }
    let all = params.require_string_list("predictors", true)?;
    let mut c = Vec::new();
    let mut f = Vec::new();
    for v in all {
        let meta = dataset.require_variable(v)?;
        if meta.var_type.is_string() || matches!(meta.measure, MeasureLevel::Nominal) {
            f.push(v.clone());
        } else {
            c.push(v.clone());
        }
    }
    Ok((c, f))
}

// ===========================================================================
// 1. MULTILAYER PERCEPTRON (`ml.mlp`)
// ===========================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HiddenActivation {
    Tanh,
    Sigmoid,
    ReLU,
}

impl HiddenActivation {
    fn from_param(s: Option<&str>) -> Self {
        match s.map(|v| v.to_ascii_lowercase()).as_deref() {
            Some("sigmoid") | Some("logistic") => Self::Sigmoid,
            Some("relu") => Self::ReLU,
            _ => Self::Tanh,
        }
    }

    fn apply(self, z: f64) -> f64 {
        match self {
            Self::Tanh => z.tanh(),
            Self::Sigmoid => 1.0 / (1.0 + (-z.clamp(-40.0, 40.0)).exp()),
            Self::ReLU => z.max(0.0),
        }
    }

    fn deriv_from_act(self, a: f64) -> f64 {
        match self {
            Self::Tanh => 1.0 - a * a,
            Self::Sigmoid => a * (1.0 - a),
            Self::ReLU => {
                if a > 0.0 {
                    1.0
                } else {
                    0.0
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputActivation {
    Softmax,
    Identity,
    Sigmoid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OptimizerKind {
    Adam,
    MomentumSgd,
    Rprop,
}

impl OptimizerKind {
    fn from_param(s: Option<&str>) -> Self {
        match s.map(|v| v.to_ascii_lowercase()).as_deref() {
            Some("sgd") | Some("momentum_sgd") | Some("momentum") => Self::MomentumSgd,
            Some("rprop") => Self::Rprop,
            _ => Self::Adam,
        }
    }
}

#[derive(Debug, Clone)]
struct MlpLayer {
    w: Vec<Vec<f64>>, // [out][in]
    b: Vec<f64>,      // [out]
}

#[derive(Debug, Clone)]
struct MlpNetwork {
    layers: Vec<MlpLayer>,
    hidden_act: HiddenActivation,
    out_act: OutputActivation,
}

impl MlpNetwork {
    fn new(
        dims: &[usize],
        hidden_act: HiddenActivation,
        out_act: OutputActivation,
        rng: &mut rand::rngs::StdRng,
    ) -> Self {
        let mut layers = Vec::with_capacity(dims.len().saturating_sub(1));
        for l in 0..(dims.len() - 1) {
            let n_in = dims[l];
            let n_out = dims[l + 1];
            let scale = match hidden_act {
                HiddenActivation::ReLU if l + 2 < dims.len() => (2.0 / (n_in as f64)).sqrt(),
                _ => (2.0 / ((n_in + n_out) as f64)).sqrt(),
            };
            let mut w = vec![vec![0.0_f64; n_in]; n_out];
            for row in &mut w {
                for slot in row.iter_mut() {
                    let u: f64 = rng.random_range(-1.0..1.0);
                    *slot = u * scale * 1.5;
                }
            }
            let b = vec![0.0_f64; n_out];
            layers.push(MlpLayer { w, b });
        }
        Self {
            layers,
            hidden_act,
            out_act,
        }
    }

    fn forward_all(&self, x: &[f64]) -> Vec<Vec<f64>> {
        let mut acts = Vec::with_capacity(self.layers.len() + 1);
        acts.push(x.to_vec());
        let n_layers = self.layers.len();
        for (l, layer) in self.layers.iter().enumerate() {
            let prev = &acts[l];
            let n_out = layer.b.len();
            let mut z = vec![0.0_f64; n_out];
            for o in 0..n_out {
                let mut s = layer.b[o];
                for (i, &xv) in prev.iter().enumerate() {
                    s += layer.w[o][i] * xv;
                }
                z[o] = s;
            }
            let a = if l + 1 < n_layers {
                z.into_iter().map(|v| self.hidden_act.apply(v)).collect()
            } else {
                match self.out_act {
                    OutputActivation::Identity => z,
                    OutputActivation::Sigmoid => z
                        .into_iter()
                        .map(|v| 1.0 / (1.0 + (-v.clamp(-40.0, 40.0)).exp()))
                        .collect(),
                    OutputActivation::Softmax => {
                        let m = z.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                        let exps: Vec<f64> = z.iter().map(|&v| (v - m).exp()).collect();
                        let sum: f64 = exps.iter().sum::<f64>().max(1e-15);
                        exps.into_iter().map(|e| e / sum).collect()
                    }
                }
            };
            acts.push(a);
        }
        acts
    }

    fn predict(&self, x: &[f64]) -> Vec<f64> {
        let acts = self.forward_all(x);
        acts.into_iter().last().unwrap_or_default()
    }
}

/// Multilayer Perceptron (`ml.mlp`).
pub struct MlpProcedure;

impl StatisticalProcedure for MlpProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "ml.mlp".into(),
            name: "Multilayer Perceptron (MLP)".into(),
            category: ProcedureCategory::NeuralNetworks,
            description: "Feedforward Neural Network (1-2 hidden layers, Adam/MomentumSGD/Rprop, L2, early stopping, permutation importance).".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let dep = params.require_string("dependent_var")?;
        dataset.require_variable(dep)?;
        let (covs, facs) = resolve_nn_predictors(dataset, params)?;
        if covs.is_empty() && facs.is_empty() {
            return Err(StatError::InvalidParameter {
                name: "predictors".into(),
                reason: "MLP requires at least one covariate or factor".into(),
            });
        }
        require_numeric_vars(dataset, &covs)?;
        require_any_vars(dataset, &facs)?;
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let dep_var = params.require_string("dependent_var")?.to_string();
        let (covs, facs) = resolve_nn_predictors(dataset, params)?;
        let dep_meta = dataset.require_variable(&dep_var)?;
        let is_regression = match params
            .get_string("task")
            .map(|s| s.to_ascii_lowercase())
            .as_deref()
        {
            Some("regression") => true,
            Some("classification") => false,
            _ => dep_meta.var_type.is_numeric() && matches!(dep_meta.measure, MeasureLevel::Scale),
        };

        let hidden_act = HiddenActivation::from_param(params.get_string("hidden_activation"));
        let out_act = if !is_regression {
            OutputActivation::Softmax
        } else {
            match params
                .get_string("output_activation")
                .map(|s| s.to_ascii_lowercase())
                .as_deref()
            {
                Some("sigmoid") => OutputActivation::Sigmoid,
                _ => OutputActivation::Identity,
            }
        };
        let optimizer = OptimizerKind::from_param(params.get_string("optimizer"));
        let h1_opt = params
            .get_i64("hidden_units_1")
            .filter(|&u| u >= 1)
            .map(|u| u.min(128) as usize);
        let h2_opt = params
            .get_i64("hidden_units_2")
            .filter(|&u| u >= 1)
            .map(|u| u.min(128) as usize);
        let max_epochs = params.get_i64("max_epochs").unwrap_or(300).clamp(10, 2000) as usize;
        let lr = params
            .get_f64("learning_rate")
            .unwrap_or(0.02)
            .clamp(1e-4, 1.0);
        let l2_reg = params.get_f64("l2_reg").unwrap_or(1e-4).clamp(0.0, 1.0);
        let grad_clip = params.get_f64("grad_clip").unwrap_or(5.0).max(0.1);
        let patience = params.get_i64("patience").unwrap_or(40).clamp(5, 500) as usize;
        let train_ratio = params
            .get_f64("train_ratio")
            .unwrap_or(0.70)
            .clamp(0.4, 0.9);
        let show_weights = params.get_bool("show_weights").unwrap_or(false);
        let save_pred = params.get_bool("save_predicted").unwrap_or(false);
        let save_probs = params.get_bool("save_probabilities").unwrap_or(false);

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;

        let mut output = ProcedureOutput::new("ml.mlp", "Multilayer Perceptron (MLP)");
        let mut save_rows_all = Vec::new();
        let mut save_pred_num = Vec::new();
        let mut save_pred_str = Vec::new();
        let mut save_probs_all: Vec<Vec<f64>> = Vec::new();
        let mut max_classes = 0usize;

        for split in &partitions {
            check_cancelled(ctx)?;
            let enc = prepare_nn_data(
                dataset,
                &dep_var,
                &covs,
                &facs,
                &weights_full,
                &split.row_indices,
                inc_um,
                is_regression,
            )?;
            let n = enc.kept_rows.len();
            if n < 6 || (!is_regression && enc.class_labels.len() < 2) {
                output.warnings.push(format!(
                    "{}: insufficient cases ({n}) or classes for MLP.",
                    split.label
                ));
                continue;
            }

            let mut rng = make_rng(ctx.random_seed);
            let mut perm: Vec<usize> = (0..n).collect();
            perm.shuffle(&mut rng);
            let n_train = ((n as f64) * train_ratio)
                .round()
                .clamp(4.0, (n - 2) as f64) as usize;
            let train_idx = perm[..n_train].to_vec();
            let test_idx = perm[n_train..].to_vec();
            let n_test = test_idx.len();

            let x = standardize_nn_inputs(&enc.x_raw, enc.n_cont, &train_idx);
            let d_in = enc.input_names.len();
            let d_out = if is_regression {
                1
            } else {
                enc.class_labels.len()
            };

            // Target scaling for regression
            let (y_mean, y_sd) = if is_regression {
                let m = train_idx.iter().map(|&i| enc.y_num[i]).sum::<f64>() / (n_train as f64);
                let v = train_idx
                    .iter()
                    .map(|&i| (enc.y_num[i] - m).powi(2))
                    .sum::<f64>()
                    / (n_train as f64);
                (m, v.sqrt().max(1e-12))
            } else {
                (0.0, 1.0)
            };
            let y_scaled: Vec<f64> = if is_regression {
                enc.y_num.iter().map(|&v| (v - y_mean) / y_sd).collect()
            } else {
                Vec::new()
            };

            // Layer dimensions
            let h1 = h1_opt.unwrap_or_else(|| (d_in + d_out + 4).clamp(6, 16));
            let mut dims = vec![d_in, h1];
            if let Some(h2) = h2_opt {
                dims.push(h2);
            }
            dims.push(d_out);

            // Train MLP
            let net = train_mlp(
                &x,
                &enc.y_cls,
                &y_scaled,
                &train_idx,
                &test_idx,
                &dims,
                hidden_act,
                out_act,
                optimizer,
                max_epochs,
                lr,
                l2_reg,
                grad_clip,
                patience,
                is_regression,
                &mut rng,
                ctx,
            )?;

            // Case Processing Summary
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Case Processing Summary", split),
                "Sample",
                vec!["Training".into(), "Testing".into(), "Valid".into()],
                "Summary",
                vec!["N".into(), "Percent".into()],
                vec![
                    vec![
                        cell_int(n_train as i64),
                        cell_pct(100.0 * (n_train as f64) / (n as f64), 1),
                    ],
                    vec![
                        cell_int(n_test as i64),
                        cell_pct(100.0 * (n_test as f64) / (n as f64), 1),
                    ],
                    vec![cell_int(n as i64), cell_pct(100.0, 1)],
                ],
            )?));

            // Network Information Table
            let hidden_desc = if let Some(h2) = h2_opt {
                format!("{h1}, {h2} (2 hidden layers)")
            } else {
                format!("{h1} (1 hidden layer)")
            };
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Network Information", split),
                "Layer / Property",
                vec![
                    "Input Units".into(),
                    "Hidden Layer(s)".into(),
                    "Hidden Activation".into(),
                    "Output Units".into(),
                    "Output Activation".into(),
                    "Error Function".into(),
                    "Optimizer".into(),
                ],
                "Specification",
                vec!["Value".into()],
                vec![
                    vec![cell_int(d_in as i64)],
                    vec![CellValue::Text(hidden_desc)],
                    vec![CellValue::Text(format!("{hidden_act:?}"))],
                    vec![cell_int(d_out as i64)],
                    vec![CellValue::Text(format!("{out_act:?}"))],
                    vec![CellValue::Text(if is_regression {
                        "Sum of Squares".into()
                    } else {
                        "Cross-Entropy".into()
                    })],
                    vec![CellValue::Text(format!("{optimizer:?}"))],
                ],
            )?));

            // Evaluate Train & Test
            let tr_loss = mlp_loss(&net, &x, &enc.y_cls, &y_scaled, &train_idx, is_regression);
            let te_loss = mlp_loss(&net, &x, &enc.y_cls, &y_scaled, &test_idx, is_regression);

            if is_regression {
                let (tr_rmse, tr_rel) =
                    mlp_reg_stats(&net, &x, &enc.y_num, &train_idx, y_mean, y_sd);
                let (te_rmse, te_rel) =
                    mlp_reg_stats(&net, &x, &enc.y_num, &test_idx, y_mean, y_sd);
                output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                    title_with_split("Model Summary", split),
                    "Sample",
                    vec!["Training".into(), "Testing".into()],
                    "Statistics",
                    vec![
                        "Sum of Squares Error".into(),
                        "RMSE".into(),
                        "Relative Error".into(),
                    ],
                    vec![
                        vec![
                            cell_num(tr_loss, 4),
                            cell_num(tr_rmse, 4),
                            cell_num(tr_rel, 4),
                        ],
                        vec![
                            cell_num(te_loss, 4),
                            cell_num(te_rmse, 4),
                            cell_num(te_rel, 4),
                        ],
                    ],
                )?));

                // Predicted vs Observed Scatter Chart
                let pts: Vec<serde_json::Value> = test_idx
                    .iter()
                    .take(300)
                    .map(|&i| {
                        let p = net.predict(&x[i])[0] * y_sd + y_mean;
                        json!({"observed": enc.y_num[i], "predicted": p})
                    })
                    .collect();
                output.push_item(OutputItem::Chart(make_chart(
                    ChartType::Scatter,
                    title_with_split("Predicted by Observed", split),
                    Some("MLP Testing Sample".into()),
                    json!({"x_label": "Observed", "y_label": "Predicted", "points": pts}),
                )));
            } else {
                let nc = enc.class_labels.len();
                let (tr_conf, tr_acc) = mlp_cls_stats(&net, &x, &enc.y_cls, &train_idx, nc);
                let (te_conf, te_acc) = mlp_cls_stats(&net, &x, &enc.y_cls, &test_idx, nc);
                output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                    title_with_split("Model Summary", split),
                    "Sample",
                    vec!["Training".into(), "Testing".into()],
                    "Statistics",
                    vec![
                        "Cross Entropy Error".into(),
                        "Percent Incorrect".into(),
                        "Accuracy".into(),
                    ],
                    vec![
                        vec![
                            cell_num(tr_loss, 4),
                            cell_pct(100.0 - tr_acc, 1),
                            cell_pct(tr_acc, 1),
                        ],
                        vec![
                            cell_num(te_loss, 4),
                            cell_pct(100.0 - te_acc, 1),
                            cell_pct(te_acc, 1),
                        ],
                    ],
                )?));

                output.push_item(OutputItem::PivotTable(build_nn_classification_table(
                    &title_with_split("Classification", split),
                    &enc.class_labels,
                    &tr_conf,
                    &te_conf,
                )?));

                // ROC chart for binary classification
                if nc == 2 {
                    let mut pairs: Vec<(f64, bool)> = test_idx
                        .iter()
                        .map(|&i| (net.predict(&x[i])[1], enc.y_cls[i] == 1))
                        .collect();
                    pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
                    let n_pos = pairs.iter().filter(|p| p.1).count().max(1) as f64;
                    let n_neg = pairs.iter().filter(|p| !p.1).count().max(1) as f64;
                    let mut tp = 0.0;
                    let mut fp = 0.0;
                    let mut pts = vec![json!({"fpr": 0.0, "tpr": 0.0})];
                    for (_, pos) in &pairs {
                        if *pos {
                            tp += 1.0;
                        } else {
                            fp += 1.0;
                        }
                        pts.push(json!({"fpr": fp / n_neg, "tpr": tp / n_pos}));
                    }
                    output.push_item(OutputItem::Chart(make_chart(
                        ChartType::ROC,
                        title_with_split("ROC Curve (MLP)", split),
                        Some("Testing Sample".into()),
                        json!({"curves": [{"name": enc.class_labels[1], "roc_points": pts}]}),
                    )));
                }
            }

            // Optional Parameter Estimates (Synaptic Weights)
            if show_weights {
                let mut w_labels = Vec::new();
                let mut w_rows = Vec::new();
                for (l_idx, layer) in net.layers.iter().enumerate() {
                    for (o, row) in layer.w.iter().enumerate() {
                        w_labels.push(format!("L{} Bias -> U{}", l_idx + 1, o + 1));
                        w_rows.push(vec![cell_num(layer.b[o], 3)]);
                        for (i, &wv) in row.iter().enumerate() {
                            if w_labels.len() >= 200 {
                                break;
                            }
                            w_labels.push(format!("L{} U{} -> U{}", l_idx + 1, i + 1, o + 1));
                            w_rows.push(vec![cell_num(wv, 3)]);
                        }
                    }
                }
                output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                    title_with_split("Parameter Estimates (Synaptic Weights)", split),
                    "Synapse",
                    w_labels,
                    "Weight",
                    vec!["Estimate".into()],
                    w_rows,
                )?));
            }

            // Permutation / Sensitivity Importance (0-100%)
            let eval_idx = if !test_idx.is_empty() {
                &test_idx
            } else {
                &train_idx
            };
            let imp_tbl = compute_permutation_importance(
                &title_with_split("Independent Variable Importance", split),
                &enc.var_col_ranges,
                &x,
                eval_idx,
                &mut rng,
                |x_eval| mlp_loss(&net, x_eval, &enc.y_cls, &y_scaled, eval_idx, is_regression),
            )?;
            output.push_item(OutputItem::PivotTable(imp_tbl));

            // Network Topology Chart
            output.push_item(OutputItem::Chart(make_chart(
                ChartType::Custom,
                title_with_split("Neural Network Topology (MLP)", split),
                Some(format!("Architecture: {dims:?}")),
                json!({
                    "kind": "neural_topology",
                    "layers": dims,
                    "input_names": enc.input_names,
                    "output_names": if is_regression { vec![dep_var.clone()] } else { enc.class_labels.clone() },
                }),
            )));

            // Collect predictions for saving
            if save_pred || save_probs {
                max_classes = max_classes.max(enc.class_labels.len());
                for i in 0..n {
                    let out = net.predict(&x[i]);
                    save_rows_all.push(enc.kept_rows[i]);
                    if is_regression {
                        save_pred_num.push(out[0] * y_sd + y_mean);
                    } else {
                        let pred = out
                            .iter()
                            .enumerate()
                            .max_by(|a, b| a.1.total_cmp(b.1))
                            .map(|(c, _)| c)
                            .unwrap_or(0);
                        save_pred_str.push(enc.class_labels[pred].clone());
                        save_probs_all.push(out);
                    }
                }
            }
        }

        let mut saved_names = Vec::new();
        if save_pred && !save_rows_all.is_empty() {
            let name = if is_regression {
                save_numeric_column(
                    dataset,
                    "MLP_Predicted",
                    "MLP Predicted Value",
                    &save_rows_all,
                    &save_pred_num,
                    4,
                    MeasureLevel::Scale,
                )?
            } else {
                save_string_column(
                    dataset,
                    "MLP_Predicted",
                    "MLP Predicted Category",
                    &save_rows_all,
                    &save_pred_str,
                )?
            };
            saved_names.push(name);
        }
        if save_probs && !is_regression && !save_rows_all.is_empty() {
            for c in 0..max_classes {
                let vals: Vec<f64> = save_probs_all
                    .iter()
                    .map(|p| p.get(c).copied().unwrap_or(f64::NAN))
                    .collect();
                let name = save_numeric_column(
                    dataset,
                    &format!("MLP_Prob{}", c + 1),
                    &format!("MLP Pseudo-Probability Class {}", c + 1),
                    &save_rows_all,
                    &vals,
                    4,
                    MeasureLevel::Scale,
                )?;
                saved_names.push(name);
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

#[allow(clippy::too_many_arguments)]
fn train_mlp(
    x: &[Vec<f64>],
    y_cls: &[usize],
    y_scaled: &[f64],
    train_idx: &[usize],
    test_idx: &[usize],
    dims: &[usize],
    hidden_act: HiddenActivation,
    out_act: OutputActivation,
    optimizer: OptimizerKind,
    max_epochs: usize,
    lr: f64,
    l2_reg: f64,
    grad_clip: f64,
    patience: usize,
    is_regression: bool,
    rng: &mut rand::rngs::StdRng,
    ctx: &ExecutionContext,
) -> StatResult<MlpNetwork> {
    let mut net = MlpNetwork::new(dims, hidden_act, out_act, rng);
    let n_layers = net.layers.len();

    // Optimizer state
    let mut mw: Vec<Vec<Vec<f64>>> = net
        .layers
        .iter()
        .map(|l| vec![vec![0.0; l.w[0].len()]; l.w.len()])
        .collect();
    let mut vw = mw.clone();
    let mut mb: Vec<Vec<f64>> = net.layers.iter().map(|l| vec![0.0; l.b.len()]).collect();
    let mut vb = mb.clone();
    // Rprop step sizes & previous gradient signs
    let mut step_w: Vec<Vec<Vec<f64>>> = net
        .layers
        .iter()
        .map(|l| vec![vec![0.05; l.w[0].len()]; l.w.len()])
        .collect();
    let mut step_b: Vec<Vec<f64>> = net.layers.iter().map(|l| vec![0.05; l.b.len()]).collect();
    let mut prev_gw = mw.clone();
    let mut prev_gb = mb.clone();

    let mut best_net = net.clone();
    let mut best_val_loss = f64::INFINITY;
    let mut no_improve = 0usize;
    let nt = train_idx.len().max(1) as f64;

    for epoch in 1..=max_epochs {
        check_cancelled(ctx)?;
        let mut gw: Vec<Vec<Vec<f64>>> = net
            .layers
            .iter()
            .map(|l| vec![vec![0.0; l.w[0].len()]; l.w.len()])
            .collect();
        let mut gb: Vec<Vec<f64>> = net.layers.iter().map(|l| vec![0.0; l.b.len()]).collect();

        // Full-batch gradient accumulation
        for &i in train_idx {
            let acts = net.forward_all(&x[i]);
            let mut deltas: Vec<Vec<f64>> = vec![Vec::new(); n_layers];

            // Output layer delta
            let out = &acts[n_layers];
            let mut d_out = vec![0.0_f64; out.len()];
            if is_regression {
                let err = out[0] - y_scaled[i];
                d_out[0] = match out_act {
                    OutputActivation::Sigmoid => err * out[0] * (1.0 - out[0]),
                    _ => err,
                };
            } else {
                let target_c = y_cls[i];
                for c in 0..out.len() {
                    let t = if c == target_c { 1.0 } else { 0.0 };
                    d_out[c] = out[c] - t;
                }
            }
            deltas[n_layers - 1] = d_out;

            // Backpropagate hidden layers
            for l in (0..(n_layers - 1)).rev() {
                let next_layer = &net.layers[l + 1];
                let next_delta = &deltas[l + 1];
                let cur_act = &acts[l + 1];
                let mut cur_delta = vec![0.0_f64; cur_act.len()];
                for j in 0..cur_act.len() {
                    let mut s = 0.0;
                    for (k, &nd) in next_delta.iter().enumerate() {
                        s += next_layer.w[k][j] * nd;
                    }
                    cur_delta[j] = s * hidden_act.deriv_from_act(cur_act[j]);
                }
                deltas[l] = cur_delta;
            }

            // Accumulate gradients
            for l in 0..n_layers {
                let prev_a = &acts[l];
                let del = &deltas[l];
                for o in 0..del.len() {
                    gb[l][o] += del[o];
                    for (j, &pa) in prev_a.iter().enumerate() {
                        gw[l][o][j] += del[o] * pa;
                    }
                }
            }
        }

        // Average, add L2 regularization, clip gradients, and apply optimizer step
        let beta1 = 0.9_f64;
        let beta2 = 0.999_f64;
        let eps = 1e-8_f64;
        let t = epoch as f64;

        for l in 0..n_layers {
            for o in 0..net.layers[l].b.len() {
                let g_b = (gb[l][o] / nt).clamp(-grad_clip, grad_clip);
                match optimizer {
                    OptimizerKind::Adam => {
                        mb[l][o] = beta1 * mb[l][o] + (1.0 - beta1) * g_b;
                        vb[l][o] = beta2 * vb[l][o] + (1.0 - beta2) * g_b * g_b;
                        let m_hat = mb[l][o] / (1.0 - beta1.powf(t));
                        let v_hat = vb[l][o] / (1.0 - beta2.powf(t));
                        net.layers[l].b[o] -= lr * m_hat / (v_hat.sqrt() + eps);
                    }
                    OptimizerKind::MomentumSgd => {
                        mb[l][o] = 0.9 * mb[l][o] + lr * g_b;
                        net.layers[l].b[o] -= mb[l][o];
                    }
                    OptimizerKind::Rprop => {
                        let prod = g_b * prev_gb[l][o];
                        if prod > 0.0 {
                            step_b[l][o] = (step_b[l][o] * 1.2).min(5.0);
                        } else if prod < 0.0 {
                            step_b[l][o] = (step_b[l][o] * 0.5).max(1e-6);
                        }
                        if g_b > 0.0 {
                            net.layers[l].b[o] -= step_b[l][o];
                        } else if g_b < 0.0 {
                            net.layers[l].b[o] += step_b[l][o];
                        }
                        prev_gb[l][o] = g_b;
                    }
                }
                for j in 0..net.layers[l].w[o].len() {
                    let g_w = (gw[l][o][j] / nt + l2_reg * net.layers[l].w[o][j])
                        .clamp(-grad_clip, grad_clip);
                    match optimizer {
                        OptimizerKind::Adam => {
                            mw[l][o][j] = beta1 * mw[l][o][j] + (1.0 - beta1) * g_w;
                            vw[l][o][j] = beta2 * vw[l][o][j] + (1.0 - beta2) * g_w * g_w;
                            let m_hat = mw[l][o][j] / (1.0 - beta1.powf(t));
                            let v_hat = vw[l][o][j] / (1.0 - beta2.powf(t));
                            net.layers[l].w[o][j] -= lr * m_hat / (v_hat.sqrt() + eps);
                        }
                        OptimizerKind::MomentumSgd => {
                            mw[l][o][j] = 0.9 * mw[l][o][j] + lr * g_w;
                            net.layers[l].w[o][j] -= mw[l][o][j];
                        }
                        OptimizerKind::Rprop => {
                            let prod = g_w * prev_gw[l][o][j];
                            if prod > 0.0 {
                                step_w[l][o][j] = (step_w[l][o][j] * 1.2).min(5.0);
                            } else if prod < 0.0 {
                                step_w[l][o][j] = (step_w[l][o][j] * 0.5).max(1e-6);
                            }
                            if g_w > 0.0 {
                                net.layers[l].w[o][j] -= step_w[l][o][j];
                            } else if g_w < 0.0 {
                                net.layers[l].w[o][j] += step_w[l][o][j];
                            }
                            prev_gw[l][o][j] = g_w;
                        }
                    }
                }
            }
        }

        // Early stopping check on testing set (or training if testing empty)
        let eval_idx = if !test_idx.is_empty() {
            test_idx
        } else {
            train_idx
        };
        let val_loss = mlp_loss(&net, x, y_cls, y_scaled, eval_idx, is_regression);
        if val_loss + 1e-6 < best_val_loss {
            best_val_loss = val_loss;
            best_net = net.clone();
            no_improve = 0;
        } else {
            no_improve += 1;
            if no_improve >= patience && epoch >= 50 {
                break;
            }
        }
    }

    Ok(best_net)
}

fn mlp_loss(
    net: &MlpNetwork,
    x: &[Vec<f64>],
    y_cls: &[usize],
    y_scaled: &[f64],
    indices: &[usize],
    is_regression: bool,
) -> f64 {
    let mut loss = 0.0_f64;
    for &i in indices {
        let out = net.predict(&x[i]);
        if is_regression {
            loss += 0.5 * (out[0] - y_scaled[i]).powi(2);
        } else {
            let p = out
                .get(y_cls[i])
                .copied()
                .unwrap_or(1e-12)
                .clamp(1e-12, 1.0);
            loss -= p.ln();
        }
    }
    loss
}

fn mlp_reg_stats(
    net: &MlpNetwork,
    x: &[Vec<f64>],
    y_raw: &[f64],
    indices: &[usize],
    y_mean: f64,
    y_sd: f64,
) -> (f64, f64) {
    let m = indices.len().max(1) as f64;
    let ym = indices.iter().map(|&i| y_raw[i]).sum::<f64>() / m;
    let mut sse = 0.0;
    let mut tss = 0.0;
    for &i in indices {
        let pr = net.predict(&x[i])[0] * y_sd + y_mean;
        sse += (y_raw[i] - pr).powi(2);
        tss += (y_raw[i] - ym).powi(2);
    }
    ((sse / m).sqrt(), if tss > 1e-12 { sse / tss } else { 0.0 })
}

fn mlp_cls_stats(
    net: &MlpNetwork,
    x: &[Vec<f64>],
    y_cls: &[usize],
    indices: &[usize],
    nc: usize,
) -> (Vec<Vec<usize>>, f64) {
    let mut conf = vec![vec![0usize; nc]; nc];
    let mut ok = 0usize;
    for &i in indices {
        let out = net.predict(&x[i]);
        let pr = out
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(c, _)| c)
            .unwrap_or(0);
        conf[y_cls[i]][pr] += 1;
        if pr == y_cls[i] {
            ok += 1;
        }
    }
    (conf, 100.0 * (ok as f64) / (indices.len().max(1) as f64))
}

fn build_nn_classification_table(
    title: &str,
    class_labels: &[String],
    tr_conf: &[Vec<usize>],
    te_conf: &[Vec<usize>],
) -> StatResult<PivotTable> {
    let nc = class_labels.len();
    let mut cols: Vec<String> = class_labels.iter().map(|l| format!("Pred {l}")).collect();
    cols.push("Percent Correct".into());
    let mut r_labels = Vec::new();
    let mut rows = Vec::new();
    for (sample, conf) in [("Training", tr_conf), ("Testing", te_conf)] {
        for g in 0..nc {
            r_labels.push(format!("{sample}: {}", class_labels[g]));
            let rtot: usize = conf[g].iter().sum();
            let mut row: Vec<CellValue> = conf[g].iter().map(|&v| cell_int(v as i64)).collect();
            row.push(cell_pct(
                if rtot > 0 {
                    100.0 * (conf[g][g] as f64) / (rtot as f64)
                } else {
                    0.0
                },
                1,
            ));
            rows.push(row);
        }
    }
    PivotTable::new_simple_2d(
        title,
        "Sample : Observed",
        r_labels,
        "Predicted",
        cols,
        rows,
    )
}

fn compute_permutation_importance<F>(
    title: &str,
    var_ranges: &[(String, usize, usize)],
    x: &[Vec<f64>],
    eval_idx: &[usize],
    rng: &mut rand::rngs::StdRng,
    loss_fn: F,
) -> StatResult<PivotTable>
where
    F: Fn(&[Vec<f64>]) -> f64,
{
    let base_loss = loss_fn(x);
    let mut scores = Vec::with_capacity(var_ranges.len());
    for (name, start, end) in var_ranges {
        let mut x_perm = x.to_vec();
        let mut shuffled = eval_idx.to_vec();
        shuffled.shuffle(rng);
        for (&dst, &src) in eval_idx.iter().zip(&shuffled) {
            for col in *start..*end {
                x_perm[dst][col] = x[src][col];
            }
        }
        let perm_loss = loss_fn(&x_perm);
        scores.push((name.clone(), (perm_loss - base_loss).max(0.0)));
    }
    let sum_s: f64 = scores.iter().map(|(_, s)| *s).sum();
    let max_s = scores
        .iter()
        .map(|(_, s)| *s)
        .fold(0.0_f64, f64::max)
        .max(1e-12);
    scores.sort_by(|a, b| b.1.total_cmp(&a.1));

    let labels: Vec<String> = scores.iter().map(|(n, _)| n.clone()).collect();
    let rows: Vec<Vec<CellValue>> = scores
        .iter()
        .map(|(_, s)| {
            let imp = if sum_s > 1e-12 {
                s / sum_s
            } else {
                1.0 / (var_ranges.len().max(1) as f64)
            };
            let norm_pct = if sum_s > 1e-12 {
                100.0 * (s / max_s)
            } else {
                100.0
            };
            vec![cell_num(imp, 3), cell_pct(norm_pct, 1)]
        })
        .collect();
    PivotTable::new_simple_2d(
        title,
        "Independent Variable",
        labels,
        "Importance",
        vec!["Importance".into(), "Normalized Importance".into()],
        rows,
    )
}

// ===========================================================================
// 2. RADIAL BASIS FUNCTION NETWORK (`ml.rbf`)
// ===========================================================================

#[derive(Debug, Clone)]
struct RbfModel {
    centers: Vec<Vec<f64>>,
    sigmas: Vec<f64>,
    /// Output weights: `w[out_idx]` has length `H + 1` (bias + H normalized RBF units)
    weights: Vec<DVector<f64>>,
    is_regression: bool,
}

impl RbfModel {
    fn rbf_features(&self, x: &[f64]) -> Vec<f64> {
        let h = self.centers.len();
        let mut raw = vec![0.0_f64; h];
        let mut max_log = f64::NEG_INFINITY;
        for j in 0..h {
            let d2: f64 = x
                .iter()
                .zip(&self.centers[j])
                .map(|(&a, &b)| (a - b) * (a - b))
                .sum();
            let s2 = (self.sigmas[j] * self.sigmas[j]).max(1e-6);
            let lg = -0.5 * d2 / s2;
            raw[j] = lg;
            if lg > max_log {
                max_log = lg;
            }
        }
        let mut exps: Vec<f64> = raw.iter().map(|&lg| (lg - max_log).exp()).collect();
        let sum: f64 = exps.iter().sum::<f64>().max(1e-15);
        for v in &mut exps {
            *v /= sum;
        }
        let mut feat = Vec::with_capacity(h + 1);
        feat.push(1.0);
        feat.extend(exps);
        feat
    }

    fn predict(&self, x: &[f64]) -> Vec<f64> {
        let feat = self.rbf_features(x);
        let fv = DVector::from_column_slice(&feat);
        let raw: Vec<f64> = self.weights.iter().map(|w| w.dot(&fv)).collect();
        if self.is_regression {
            raw
        } else {
            // Softmax normalization for class probabilities
            let m = raw.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let exps: Vec<f64> = raw.iter().map(|&v| (v - m).exp()).collect();
            let s: f64 = exps.iter().sum::<f64>().max(1e-15);
            exps.into_iter().map(|e| e / s).collect()
        }
    }
}

/// Radial Basis Function Network (`ml.rbf`).
pub struct RbfProcedure;

impl StatisticalProcedure for RbfProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "ml.rbf".into(),
            name: "Radial Basis Function (RBF)".into(),
            category: ProcedureCategory::NeuralNetworks,
            description: "Normalized Radial Basis Function network with K-Means centers, nearest-neighbor Gaussian widths, and Ridge/SVD output weights.".into(),
            version: "1.0.0".into(),
            supports_split_file: true,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        let dep = params.require_string("dependent_var")?;
        dataset.require_variable(dep)?;
        let (covs, facs) = resolve_nn_predictors(dataset, params)?;
        if covs.is_empty() && facs.is_empty() {
            return Err(StatError::InvalidParameter {
                name: "predictors".into(),
                reason: "RBF requires at least one covariate or factor".into(),
            });
        }
        require_numeric_vars(dataset, &covs)?;
        require_any_vars(dataset, &facs)?;
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let dep_var = params.require_string("dependent_var")?.to_string();
        let (covs, facs) = resolve_nn_predictors(dataset, params)?;
        let dep_meta = dataset.require_variable(&dep_var)?;
        let is_regression = match params
            .get_string("task")
            .map(|s| s.to_ascii_lowercase())
            .as_deref()
        {
            Some("regression") => true,
            Some("classification") => false,
            _ => dep_meta.var_type.is_numeric() && matches!(dep_meta.measure, MeasureLevel::Scale),
        };
        let fixed_h = params
            .get_i64("hidden_units")
            .filter(|&h| h >= 2)
            .map(|h| h.min(50) as usize);
        let h_min = params.get_i64("min_hidden").unwrap_or(2).clamp(2, 20) as usize;
        let h_max = params
            .get_i64("max_hidden")
            .unwrap_or(10)
            .clamp(h_min as i64, 30) as usize;
        let overlap = params.get_f64("overlap").unwrap_or(1.0).clamp(0.2, 5.0);
        let train_ratio = params
            .get_f64("train_ratio")
            .unwrap_or(0.70)
            .clamp(0.4, 0.9);
        let save_pred = params.get_bool("save_predicted").unwrap_or(false);

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;

        let mut output = ProcedureOutput::new("ml.rbf", "Radial Basis Function (RBF)");
        let mut save_rows_all = Vec::new();
        let mut save_pred_num = Vec::new();
        let mut save_pred_str = Vec::new();

        for split in &partitions {
            check_cancelled(ctx)?;
            let enc = prepare_nn_data(
                dataset,
                &dep_var,
                &covs,
                &facs,
                &weights_full,
                &split.row_indices,
                inc_um,
                is_regression,
            )?;
            let n = enc.kept_rows.len();
            if n < 6 || (!is_regression && enc.class_labels.len() < 2) {
                output.warnings.push(format!(
                    "{}: insufficient cases ({n}) or classes for RBF.",
                    split.label
                ));
                continue;
            }

            let mut rng = make_rng(ctx.random_seed);
            let mut perm: Vec<usize> = (0..n).collect();
            perm.shuffle(&mut rng);
            let n_train = ((n as f64) * train_ratio)
                .round()
                .clamp(4.0, (n - 2) as f64) as usize;
            let train_idx = perm[..n_train].to_vec();
            let test_idx = perm[n_train..].to_vec();
            let n_test = test_idx.len();

            let x = standardize_nn_inputs(&enc.x_raw, enc.n_cont, &train_idx);
            let d_in = enc.input_names.len();
            let d_out = if is_regression {
                1
            } else {
                enc.class_labels.len()
            };

            // Select optimal H (or use fixed_h)
            let (best_h, model) = if let Some(fh) = fixed_h {
                let h = fh.min(n_train.saturating_sub(1)).max(2);
                let m = fit_rbf(
                    &x,
                    &enc.y_cls,
                    &enc.y_num,
                    &train_idx,
                    h,
                    d_out,
                    is_regression,
                    overlap,
                    &mut rng,
                )?;
                (h, m)
            } else {
                let hi = h_max.min(n_train.saturating_sub(1)).max(2);
                let lo = h_min.min(hi);
                let mut chosen_h = lo;
                let mut chosen_m: Option<RbfModel> = None;
                let mut best_err = f64::INFINITY;
                for h in lo..=hi {
                    check_cancelled(ctx)?;
                    let m = fit_rbf(
                        &x,
                        &enc.y_cls,
                        &enc.y_num,
                        &train_idx,
                        h,
                        d_out,
                        is_regression,
                        overlap,
                        &mut rng,
                    )?;
                    let err = rbf_loss(&m, &x, &enc.y_cls, &enc.y_num, &test_idx, is_regression);
                    if err < best_err {
                        best_err = err;
                        chosen_h = h;
                        chosen_m = Some(m);
                    }
                }
                let m = match chosen_m {
                    Some(mm) => mm,
                    None => fit_rbf(
                        &x,
                        &enc.y_cls,
                        &enc.y_num,
                        &train_idx,
                        chosen_h,
                        d_out,
                        is_regression,
                        overlap,
                        &mut rng,
                    )?,
                };
                (chosen_h, m)
            };

            // Case Processing Summary
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Case Processing Summary", split),
                "Sample",
                vec!["Training".into(), "Testing".into(), "Valid".into()],
                "Summary",
                vec!["N".into(), "Percent".into()],
                vec![
                    vec![
                        cell_int(n_train as i64),
                        cell_pct(100.0 * (n_train as f64) / (n as f64), 1),
                    ],
                    vec![
                        cell_int(n_test as i64),
                        cell_pct(100.0 * (n_test as f64) / (n as f64), 1),
                    ],
                    vec![cell_int(n as i64), cell_pct(100.0, 1)],
                ],
            )?));

            // Network Information
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Network Information", split),
                "Layer / Property",
                vec![
                    "Input Units".into(),
                    "Hidden RBF Units".into(),
                    "Hidden Activation".into(),
                    "Output Units".into(),
                    "Output Activation".into(),
                ],
                "Specification",
                vec!["Value".into()],
                vec![
                    vec![cell_int(d_in as i64)],
                    vec![cell_int(best_h as i64)],
                    vec![CellValue::Text("Normalized Radial Basis (Gaussian)".into())],
                    vec![cell_int(d_out as i64)],
                    vec![CellValue::Text(if is_regression {
                        "Identity".into()
                    } else {
                        "Softmax".into()
                    })],
                ],
            )?));

            // Model Summary & Classification/Error
            let tr_loss = rbf_loss(
                &model,
                &x,
                &enc.y_cls,
                &enc.y_num,
                &train_idx,
                is_regression,
            );
            let te_loss = rbf_loss(&model, &x, &enc.y_cls, &enc.y_num, &test_idx, is_regression);

            if is_regression {
                let tr_rmse = (tr_loss / (n_train.max(1) as f64)).sqrt();
                let te_rmse = (te_loss / (n_test.max(1) as f64)).sqrt();
                output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                    title_with_split("Model Summary", split),
                    "Sample",
                    vec!["Training".into(), "Testing".into()],
                    "Statistics",
                    vec!["Sum of Squares Error".into(), "RMSE".into()],
                    vec![
                        vec![cell_num(tr_loss, 4), cell_num(tr_rmse, 4)],
                        vec![cell_num(te_loss, 4), cell_num(te_rmse, 4)],
                    ],
                )?));
            } else {
                let nc = enc.class_labels.len();
                let eval_cls = |idxs: &[usize]| -> (Vec<Vec<usize>>, f64) {
                    let mut conf = vec![vec![0usize; nc]; nc];
                    let mut ok = 0usize;
                    for &i in idxs {
                        let out = model.predict(&x[i]);
                        let pr = out
                            .iter()
                            .enumerate()
                            .max_by(|a, b| a.1.total_cmp(b.1))
                            .map(|(c, _)| c)
                            .unwrap_or(0);
                        conf[enc.y_cls[i]][pr] += 1;
                        if pr == enc.y_cls[i] {
                            ok += 1;
                        }
                    }
                    (conf, 100.0 * (ok as f64) / (idxs.len().max(1) as f64))
                };
                let (tr_conf, tr_acc) = eval_cls(&train_idx);
                let (te_conf, te_acc) = eval_cls(&test_idx);
                output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                    title_with_split("Model Summary", split),
                    "Sample",
                    vec!["Training".into(), "Testing".into()],
                    "Statistics",
                    vec![
                        "Sum of Squares Error".into(),
                        "Percent Incorrect".into(),
                        "Accuracy".into(),
                    ],
                    vec![
                        vec![
                            cell_num(tr_loss, 4),
                            cell_pct(100.0 - tr_acc, 1),
                            cell_pct(tr_acc, 1),
                        ],
                        vec![
                            cell_num(te_loss, 4),
                            cell_pct(100.0 - te_acc, 1),
                            cell_pct(te_acc, 1),
                        ],
                    ],
                )?));
                output.push_item(OutputItem::PivotTable(build_nn_classification_table(
                    &title_with_split("Classification", split),
                    &enc.class_labels,
                    &tr_conf,
                    &te_conf,
                )?));
            }

            // Predictor Importance
            let eval_idx = if !test_idx.is_empty() {
                &test_idx
            } else {
                &train_idx
            };
            let imp_tbl = compute_permutation_importance(
                &title_with_split("Independent Variable Importance", split),
                &enc.var_col_ranges,
                &x,
                eval_idx,
                &mut rng,
                |x_eval| {
                    rbf_loss(
                        &model,
                        x_eval,
                        &enc.y_cls,
                        &enc.y_num,
                        eval_idx,
                        is_regression,
                    )
                },
            )?;
            output.push_item(OutputItem::PivotTable(imp_tbl));

            if save_pred {
                for i in 0..n {
                    let out = model.predict(&x[i]);
                    save_rows_all.push(enc.kept_rows[i]);
                    if is_regression {
                        save_pred_num.push(out[0]);
                    } else {
                        let pr = out
                            .iter()
                            .enumerate()
                            .max_by(|a, b| a.1.total_cmp(b.1))
                            .map(|(c, _)| c)
                            .unwrap_or(0);
                        save_pred_str.push(enc.class_labels[pr].clone());
                    }
                }
            }
        }

        if save_pred && !save_rows_all.is_empty() {
            let name = if is_regression {
                save_numeric_column(
                    dataset,
                    "RBF_Predicted",
                    "RBF Predicted Value",
                    &save_rows_all,
                    &save_pred_num,
                    4,
                    MeasureLevel::Scale,
                )?
            } else {
                save_string_column(
                    dataset,
                    "RBF_Predicted",
                    "RBF Predicted Category",
                    &save_rows_all,
                    &save_pred_str,
                )?
            };
            output.push_item(OutputItem::Notes(vec![("Saved Variable".into(), name)]));
        }

        Ok(output)
    }
}

#[allow(clippy::too_many_arguments)]
fn fit_rbf(
    x: &[Vec<f64>],
    y_cls: &[usize],
    y_num: &[f64],
    train_idx: &[usize],
    h: usize,
    d_out: usize,
    is_regression: bool,
    overlap: f64,
    rng: &mut rand::rngs::StdRng,
) -> StatResult<RbfModel> {
    let nt = train_idx.len();
    let d_in = x[0].len();
    // 1. K-Means++ centers on training data
    let mut centers: Vec<Vec<f64>> = Vec::with_capacity(h);
    let first = train_idx[rng.random_range(0..nt)];
    centers.push(x[first].clone());
    let mut min_d2 = vec![f64::INFINITY; nt];
    for _ in 1..h {
        let last = &centers[centers.len() - 1];
        let mut sum_d2 = 0.0_f64;
        for (pos, &i) in train_idx.iter().enumerate() {
            let d2: f64 = x[i].iter().zip(last).map(|(&a, &b)| (a - b).powi(2)).sum();
            if d2 < min_d2[pos] {
                min_d2[pos] = d2;
            }
            sum_d2 += min_d2[pos];
        }
        let chosen = if sum_d2 <= 1e-15 {
            train_idx[rng.random_range(0..nt)]
        } else {
            let target = rng.random_range(0.0..sum_d2);
            let mut acc = 0.0;
            let mut pick = train_idx[nt - 1];
            for (pos, &d2) in min_d2.iter().enumerate() {
                acc += d2;
                if acc >= target {
                    pick = train_idx[pos];
                    break;
                }
            }
            pick
        };
        centers.push(x[chosen].clone());
    }

    // Refine centers with 15 Lloyd iterations
    for _ in 0..15 {
        let mut sums = vec![vec![0.0_f64; d_in]; h];
        let mut cnts = vec![0usize; h];
        for &i in train_idx {
            let mut best_c = 0usize;
            let mut best_d = f64::INFINITY;
            for (c, ctr) in centers.iter().enumerate() {
                let d: f64 = x[i].iter().zip(ctr).map(|(&a, &b)| (a - b).powi(2)).sum();
                if d < best_d {
                    best_d = d;
                    best_c = c;
                }
            }
            cnts[best_c] += 1;
            for j in 0..d_in {
                sums[best_c][j] += x[i][j];
            }
        }
        for c in 0..h {
            if cnts[c] > 0 {
                for j in 0..d_in {
                    centers[c][j] = sums[c][j] / (cnts[c] as f64);
                }
            }
        }
    }

    // 2. Gaussian widths sigma_h from nearest-neighbor center distances (fallback to global spread)
    let mut sigmas = vec![1.0_f64; h];
    for a in 0..h {
        let mut min_d = f64::INFINITY;
        for b in 0..h {
            if a == b {
                continue;
            }
            let d = centers[a]
                .iter()
                .zip(&centers[b])
                .map(|(&u, &v)| (u - v).powi(2))
                .sum::<f64>()
                .sqrt();
            if d > 1e-9 && d < min_d {
                min_d = d;
            }
        }
        sigmas[a] = if min_d.is_finite() {
            (min_d * overlap).max(0.1)
        } else {
            1.0
        };
    }

    // 3. Build normalized RBF design matrix Phi (nt x (h + 1)) and solve Ridge/SVD closed-form
    let temp = RbfModel {
        centers: centers.clone(),
        sigmas: sigmas.clone(),
        weights: Vec::new(),
        is_regression,
    };
    let mut phi = DMatrix::<f64>::zeros(nt, h + 1);
    for (row_i, &i) in train_idx.iter().enumerate() {
        let f = temp.rbf_features(&x[i]);
        for (j, &v) in f.iter().enumerate() {
            phi[(row_i, j)] = v;
        }
    }

    let mut weights = Vec::with_capacity(d_out);
    for o in 0..d_out {
        let y_vec = DVector::from_fn(nt, |row_i, _| {
            let idx = train_idx[row_i];
            if is_regression {
                y_num[idx]
            } else if y_cls[idx] == o {
                1.0
            } else {
                0.0
            }
        });
        let w = solve_ridge(&phi, &y_vec, 1e-4).unwrap_or_else(|| DVector::zeros(h + 1));
        weights.push(w);
    }

    Ok(RbfModel {
        centers,
        sigmas,
        weights,
        is_regression,
    })
}

fn rbf_loss(
    model: &RbfModel,
    x: &[Vec<f64>],
    y_cls: &[usize],
    y_num: &[f64],
    indices: &[usize],
    is_regression: bool,
) -> f64 {
    let mut sse = 0.0_f64;
    for &i in indices {
        let out = model.predict(&x[i]);
        if is_regression {
            sse += (y_num[i] - out[0]).powi(2);
        } else {
            for (c, &p) in out.iter().enumerate() {
                let t = if c == y_cls[i] { 1.0 } else { 0.0 };
                sse += (t - p).powi(2);
            }
        }
    }
    sse
}
