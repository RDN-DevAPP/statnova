//! Decision Trees (`ml.decision_tree`):
//! - Classification & Regression
//! - 4 growing methods: `CHAID`, `ExhaustiveCHAID`, `CRT` (Gini/Twoing/LSD + pruning), `QUEST`
//! - Validation: `None`, `SplitSample`, `CrossValidation`
//! - Output tables: Model Summary, Tree Table, Risk, Classification, Gains, Importance
//! - Save variables: `NodeID`, `PredVal`, `PredProb` + Tree Hierarchy ChartSpec

use indexmap::IndexMap;
use rand::seq::SliceRandom;
use serde_json::json;
use stat_base::common::{
    cell_int, cell_num, cell_pct, check_cancelled, chi2_upper_p, extract_category_column,
    extract_weights, f_upper_p, include_user_missing, partition_dataset, require_any_vars,
    title_with_split, CategorySortKey,
};
use stat_core::prelude::{
    CellValue, ChartType, Dataset, ExecutionContext, MeasureLevel, OutputItem, PivotTable,
    ProcedureCategory, ProcedureMetadata, ProcedureOutput, ProcedureParams, StatError, StatResult,
    StatisticalProcedure,
};

use crate::common::{make_chart, make_rng, save_numeric_column, save_string_column};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TreeMethod {
    Chaid,
    ExhaustiveChaid,
    Crt,
    Quest,
}

impl TreeMethod {
    fn from_param(s: Option<&str>) -> Self {
        match s.map(|v| v.to_ascii_lowercase()).as_deref() {
            Some("exhaustive_chaid") | Some("exhaustivechaid") => Self::ExhaustiveChaid,
            Some("crt") | Some("cart") => Self::Crt,
            Some("quest") => Self::Quest,
            _ => Self::Chaid,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Chaid => "CHAID",
            Self::ExhaustiveChaid => "Exhaustive CHAID",
            Self::Crt => "CRT",
            Self::Quest => "QUEST",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CrtImpurity {
    Gini,
    Twoing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ValidationMode {
    None,
    SplitSample,
    CrossValidation,
}

#[derive(Debug, Clone)]
enum PredictorData {
    Continuous(Vec<f64>),
    Categorical {
        codes: Vec<usize>,
        labels: Vec<String>,
    },
}

#[derive(Debug, Clone)]
enum SplitRule {
    /// Continuous binary split: `x <= threshold` -> child 0, else child 1
    NumericBinary { threshold: f64 },
    /// Continuous multi-way binned split (CHAID): cutpoints `c_0 < c_1 < ...` -> bin index
    NumericMulti { cutpoints: Vec<f64> },
    /// Categorical multi-way / binary split: `group_of_cat[cat_code] -> child_idx`
    Categorical {
        group_of_cat: Vec<usize>,
        branch_labels: Vec<String>,
    },
}

impl SplitRule {
    fn route(&self, pred: &PredictorData, row: usize) -> usize {
        match (self, pred) {
            (SplitRule::NumericBinary { threshold }, PredictorData::Continuous(v)) => {
                if v[row] <= *threshold {
                    0
                } else {
                    1
                }
            }
            (SplitRule::NumericMulti { cutpoints }, PredictorData::Continuous(v)) => {
                let x = v[row];
                let mut bin = 0usize;
                for &c in cutpoints {
                    if x > c {
                        bin += 1;
                    } else {
                        break;
                    }
                }
                bin
            }
            (
                SplitRule::Categorical { group_of_cat, .. },
                PredictorData::Categorical { codes, .. },
            ) => {
                let c = codes[row];
                group_of_cat.get(c).copied().unwrap_or(0)
            }
            _ => 0,
        }
    }

    fn branch_description(&self, branch: usize) -> String {
        match self {
            SplitRule::NumericBinary { threshold } => {
                if branch == 0 {
                    format!("<= {threshold:.3}")
                } else {
                    format!("> {threshold:.3}")
                }
            }
            SplitRule::NumericMulti { cutpoints } => {
                if cutpoints.is_empty() {
                    "All".into()
                } else if branch == 0 {
                    format!("<= {:.3}", cutpoints[0])
                } else if branch >= cutpoints.len() {
                    format!("> {:.3}", cutpoints[cutpoints.len() - 1])
                } else {
                    format!("({:.3}, {:.3}]", cutpoints[branch - 1], cutpoints[branch])
                }
            }
            SplitRule::Categorical { branch_labels, .. } => branch_labels
                .get(branch)
                .cloned()
                .unwrap_or_else(|| format!("Group {}", branch + 1)),
        }
    }
}

#[derive(Debug, Clone)]
struct TreeNode {
    id: usize,
    parent_id: Option<usize>,
    depth: usize,
    branch_desc: String,
    n_weight: f64,
    /// Classification: predicted class index & class counts; Regression: mean & variance
    pred_class: usize,
    pred_prob: f64,
    #[allow(dead_code)]
    class_counts: Vec<f64>,
    pred_mean: f64,
    node_sse: f64,
    /// Split info if internal node
    split_var: Option<usize>,
    split_rule: Option<SplitRule>,
    split_stat: f64,
    split_p: f64,
    improvement: f64,
    children: Vec<usize>,
}

struct TreeConfig {
    method: TreeMethod,
    crt_impurity: CrtImpurity,
    is_regression: bool,
    n_classes: usize,
    max_depth: usize,
    min_parent_size: usize,
    min_child_size: usize,
    alpha_split: f64,
    alpha_merge: f64,
    prune: bool,
}

/// Decision Trees (`ml.decision_tree`).
pub struct DecisionTreeProcedure;

impl StatisticalProcedure for DecisionTreeProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "ml.decision_tree".into(),
            name: "Decision Trees".into(),
            category: ProcedureCategory::Classify,
            description: "Classification & Regression Trees supporting CHAID, Exhaustive CHAID, CRT (Gini/Twoing/LSD + pruning), and QUEST.".into(),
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
        let dep_var = params.require_string("dependent_var")?.to_string();
        let indep_vars = params
            .require_string_list("independent_vars", true)?
            .to_vec();
        let method = TreeMethod::from_param(params.get_string("method"));
        let crt_impurity = match params
            .get_string("impurity")
            .map(|s| s.to_ascii_lowercase())
            .as_deref()
        {
            Some("twoing") => CrtImpurity::Twoing,
            _ => CrtImpurity::Gini,
        };

        let dep_meta = dataset.require_variable(&dep_var)?;
        let is_regression = match params
            .get_string("task")
            .map(|s| s.to_ascii_lowercase())
            .as_deref()
        {
            Some("regression") => true,
            Some("classification") => false,
            _ => {
                method != TreeMethod::Quest
                    && dep_meta.var_type.is_numeric()
                    && matches!(dep_meta.measure, MeasureLevel::Scale)
            }
        };
        if is_regression && method == TreeMethod::Quest {
            return Err(StatError::InvalidParameter {
                name: "method".into(),
                reason:
                    "QUEST supports classification targets only; use CHAID or CRT for regression"
                        .into(),
            });
        }

        let default_depth = match method {
            TreeMethod::Crt => 5,
            _ => 3,
        };
        let max_depth = params
            .get_i64("max_depth")
            .unwrap_or(default_depth)
            .clamp(1, 15) as usize;
        let min_parent_size = params
            .get_i64("min_parent_size")
            .unwrap_or(10)
            .clamp(2, 10_000) as usize;
        let min_child_size = params
            .get_i64("min_child_size")
            .unwrap_or(5)
            .clamp(1, 5_000) as usize;
        let alpha_split = params
            .get_f64("alpha_split")
            .unwrap_or(0.05)
            .clamp(1e-6, 0.5);
        let alpha_merge = params
            .get_f64("alpha_merge")
            .unwrap_or(0.05)
            .clamp(1e-6, 0.5);
        let prune = params
            .get_bool("prune")
            .unwrap_or(method == TreeMethod::Crt);

        let validation = match params
            .get_string("validation")
            .map(|s| s.to_ascii_lowercase())
            .as_deref()
        {
            Some("split_sample") | Some("split") => ValidationMode::SplitSample,
            Some("cross_validation") | Some("cv") => ValidationMode::CrossValidation,
            _ => ValidationMode::None,
        };
        let train_ratio = params
            .get_f64("train_ratio")
            .unwrap_or(0.70)
            .clamp(0.4, 0.9);
        let cv_folds = params.get_i64("cv_folds").unwrap_or(5).clamp(2, 10) as usize;

        let save_node = params.get_bool("save_node_id").unwrap_or(false);
        let save_pred = params.get_bool("save_predicted_value").unwrap_or(false);
        let save_prob = params.get_bool("save_predicted_prob").unwrap_or(false);

        let inc_um = include_user_missing(ctx);
        let weights_full = extract_weights(dataset)?;
        let partitions = partition_dataset(dataset)?;

        let dep_num_col = if is_regression {
            Some(dataset.extract_valid_f64(&dep_var, inc_um, false)?)
        } else {
            None
        };
        let dep_cat_col = if !is_regression {
            Some(extract_category_column(dataset, &dep_var, inc_um)?)
        } else {
            None
        };

        // Determine predictor types
        let mut pred_is_cont = Vec::with_capacity(indep_vars.len());
        let mut pred_num_cols = Vec::with_capacity(indep_vars.len());
        let mut pred_cat_cols = Vec::with_capacity(indep_vars.len());
        for v in &indep_vars {
            let meta = dataset.require_variable(v)?;
            let is_c = meta.var_type.is_numeric() && !matches!(meta.measure, MeasureLevel::Nominal);
            pred_is_cont.push(is_c);
            if is_c {
                pred_num_cols.push(Some(dataset.extract_valid_f64(v, inc_um, false)?));
                pred_cat_cols.push(None);
            } else {
                pred_num_cols.push(None);
                pred_cat_cols.push(Some(extract_category_column(dataset, v, inc_um)?));
            }
        }

        let mut output = ProcedureOutput::new("ml.decision_tree", "Decision Trees");
        let mut save_rows_all = Vec::new();
        let mut save_node_all = Vec::new();
        let mut save_pred_num_all = Vec::new();
        let mut save_pred_str_all = Vec::new();
        let mut save_prob_all = Vec::new();

        for split in &partitions {
            check_cancelled(ctx)?;
            // Extract listwise valid cases
            let mut kept_rows = Vec::new();
            let mut ws = Vec::new();
            let mut y_num = Vec::new();
            let mut y_cat_raw = Vec::new();
            let mut p_num_buf: Vec<Vec<f64>> = vec![Vec::new(); indep_vars.len()];
            let mut p_cat_buf: Vec<Vec<(CategorySortKey, String)>> =
                vec![Vec::new(); indep_vars.len()];

            for &r in &split.row_indices {
                let w = weights_full.get(r).copied().unwrap_or(0.0);
                if w <= 0.0 {
                    continue;
                }
                if is_regression {
                    match dep_num_col.as_ref().and_then(|c| c.get(r)).and_then(|x| *x) {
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
                let mut ok = true;
                for j in 0..indep_vars.len() {
                    if pred_is_cont[j] {
                        match pred_num_cols[j]
                            .as_ref()
                            .and_then(|c| c.get(r))
                            .and_then(|x| *x)
                        {
                            Some(v) if v.is_finite() => {}
                            _ => {
                                ok = false;
                                break;
                            }
                        }
                    } else if pred_cat_cols[j]
                        .as_ref()
                        .and_then(|c| c.get(r))
                        .and_then(|x| x.as_ref())
                        .is_none()
                    {
                        ok = false;
                        break;
                    }
                }
                if !ok {
                    continue;
                }
                kept_rows.push(r);
                ws.push(w);
                if is_regression {
                    if let Some(Some(v)) = dep_num_col.as_ref().and_then(|c| c.get(r)) {
                        y_num.push(*v);
                    }
                } else if let Some(Some(pair)) = dep_cat_col.as_ref().and_then(|c| c.get(r)) {
                    y_cat_raw.push(pair.clone());
                }
                for j in 0..indep_vars.len() {
                    if pred_is_cont[j] {
                        if let Some(Some(v)) = pred_num_cols[j].as_ref().and_then(|c| c.get(r)) {
                            p_num_buf[j].push(*v);
                        }
                    } else if let Some(Some(pair)) =
                        pred_cat_cols[j].as_ref().and_then(|c| c.get(r))
                    {
                        p_cat_buf[j].push(pair.clone());
                    }
                }
            }

            let n = kept_rows.len();
            if n < 4 {
                output.warnings.push(format!(
                    "{}: insufficient cases ({n}) for Decision Tree.",
                    split.label
                ));
                continue;
            }

            // Encode target classes if classification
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
                if class_labels.len() < 2 {
                    output.warnings.push(format!(
                        "{}: target variable has fewer than 2 classes.",
                        split.label
                    ));
                    continue;
                }
            }

            // Build PredictorData
            let mut predictors = Vec::with_capacity(indep_vars.len());
            for j in 0..indep_vars.len() {
                if pred_is_cont[j] {
                    predictors.push(PredictorData::Continuous(std::mem::take(&mut p_num_buf[j])));
                } else {
                    let mut distinct: IndexMap<CategorySortKey, String> = IndexMap::new();
                    for (k, l) in &p_cat_buf[j] {
                        distinct.entry(k.clone()).or_insert_with(|| l.clone());
                    }
                    let mut sorted: Vec<(CategorySortKey, String)> = distinct.into_iter().collect();
                    sorted.sort_by(|a, b| a.0.cmp(&b.0));
                    let codes: Vec<usize> = p_cat_buf[j]
                        .iter()
                        .map(|(k, _)| sorted.iter().position(|(sk, _)| sk == k).unwrap_or(0))
                        .collect();
                    let labels: Vec<String> = sorted.into_iter().map(|(_, l)| l).collect();
                    predictors.push(PredictorData::Categorical { codes, labels });
                }
            }

            let cfg = TreeConfig {
                method,
                crt_impurity,
                is_regression,
                n_classes: class_labels.len(),
                max_depth,
                min_parent_size,
                min_child_size,
                alpha_split,
                alpha_merge,
                prune,
            };

            // Split indices if SplitSample
            let mut rng = make_rng(ctx.random_seed);
            let all_idx: Vec<usize> = (0..n).collect();
            let (train_idx, test_idx) = if validation == ValidationMode::SplitSample {
                let mut perm = all_idx.clone();
                perm.shuffle(&mut rng);
                let nt = ((n as f64) * train_ratio)
                    .round()
                    .clamp(3.0, (n - 1) as f64) as usize;
                (perm[..nt].to_vec(), perm[nt..].to_vec())
            } else {
                (all_idx.clone(), Vec::new())
            };

            // Fit main tree
            let mut tree = fit_tree(&predictors, &y_cls, &y_num, &ws, &train_idx, &cfg, ctx)?;
            if cfg.prune && cfg.method == TreeMethod::Crt && tree.len() > 1 {
                prune_crt_tree(&mut tree, &cfg);
            }

            // Active node count & depth
            let active_nodes = collect_reachable_nodes(&tree);
            let n_nodes = active_nodes.len();
            let terminal_nodes: Vec<usize> = active_nodes
                .iter()
                .copied()
                .filter(|&id| tree[id].children.is_empty())
                .collect();
            let actual_depth = active_nodes
                .iter()
                .map(|&id| tree[id].depth)
                .max()
                .unwrap_or(0);

            // Model Summary Table
            let val_lbl = match validation {
                ValidationMode::None => "None",
                ValidationMode::SplitSample => "Split-Sample",
                ValidationMode::CrossValidation => "Cross-Validation",
            };
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Model Summary", split),
                "Specification / Result",
                vec![
                    "Growing Method".into(),
                    "Dependent Variable".into(),
                    "Independent Variables".into(),
                    "Validation".into(),
                    "Maximum Tree Depth".into(),
                    "Number of Nodes".into(),
                    "Number of Terminal Nodes".into(),
                    "Depth".into(),
                ],
                "Value",
                vec!["Details".into()],
                vec![
                    vec![CellValue::Text(method.label().into())],
                    vec![CellValue::Text(dep_var.clone())],
                    vec![CellValue::Text(indep_vars.join(", "))],
                    vec![CellValue::Text(val_lbl.into())],
                    vec![cell_int(max_depth as i64)],
                    vec![cell_int(n_nodes as i64)],
                    vec![cell_int(terminal_nodes.len() as i64)],
                    vec![cell_int(actual_depth as i64)],
                ],
            )?));

            // Tree Table
            let train_w_sum: f64 = train_idx.iter().map(|&i| ws[i]).sum::<f64>().max(1e-12);
            let mut tt_labels = Vec::with_capacity(n_nodes);
            let mut tt_rows = Vec::with_capacity(n_nodes);
            for &nid in &active_nodes {
                let nd = &tree[nid];
                tt_labels.push(format!("Node {}", nd.id));
                let pred_cell = if is_regression {
                    cell_num(nd.pred_mean, 3)
                } else {
                    CellValue::Text(class_labels.get(nd.pred_class).cloned().unwrap_or_default())
                };
                let split_var_str = nd
                    .split_var
                    .and_then(|v| indep_vars.get(v))
                    .cloned()
                    .unwrap_or_default();
                tt_rows.push(vec![
                    cell_num(nd.n_weight, 0),
                    cell_pct(100.0 * nd.n_weight / train_w_sum, 1),
                    pred_cell,
                    nd.parent_id
                        .map_or(CellValue::Empty, |p| cell_int(p as i64)),
                    CellValue::Text(nd.branch_desc.clone()),
                    CellValue::Text(split_var_str),
                    if nd.split_var.is_some() {
                        cell_num(nd.improvement, 4)
                    } else {
                        CellValue::Empty
                    },
                ]);
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Tree Table", split),
                "Node",
                tt_labels,
                "Node Details",
                vec![
                    "N".into(),
                    "Percent".into(),
                    if is_regression {
                        "Predicted Mean".into()
                    } else {
                        "Predicted Category".into()
                    },
                    "Parent Node".into(),
                    "Split Values".into(),
                    "Primary Independent Variable".into(),
                    "Improvement / Stat".into(),
                ],
                tt_rows,
            )?));

            // Risk Table (Resubstitution + SplitSample or CrossValidation)
            let (resub_risk, resub_se) = evaluate_tree_risk(
                &tree,
                &predictors,
                &y_cls,
                &y_num,
                &ws,
                &train_idx,
                is_regression,
            );
            let mut risk_labels = vec!["Resubstitution".into()];
            let mut risk_rows = vec![vec![cell_num(resub_risk, 4), cell_num(resub_se, 4)]];

            if validation == ValidationMode::SplitSample && !test_idx.is_empty() {
                let (t_risk, t_se) = evaluate_tree_risk(
                    &tree,
                    &predictors,
                    &y_cls,
                    &y_num,
                    &ws,
                    &test_idx,
                    is_regression,
                );
                risk_labels.push("Test Sample".into());
                risk_rows.push(vec![cell_num(t_risk, 4), cell_num(t_se, 4)]);
            } else if validation == ValidationMode::CrossValidation {
                let v = cv_folds.min(n).max(2);
                let mut cv_errs = Vec::with_capacity(n);
                let mut cv_ws = Vec::with_capacity(n);
                for fold in 0..v {
                    let mut tr = Vec::new();
                    let mut va = Vec::new();
                    for (pos, &idx) in all_idx.iter().enumerate() {
                        if pos % v == fold {
                            va.push(idx);
                        } else {
                            tr.push(idx);
                        }
                    }
                    let fold_tree = fit_tree(&predictors, &y_cls, &y_num, &ws, &tr, &cfg, ctx)?;
                    for &q in &va {
                        let leaf = predict_node(&fold_tree, &predictors, q);
                        let err = if is_regression {
                            (y_num[q] - fold_tree[leaf].pred_mean).powi(2)
                        } else if fold_tree[leaf].pred_class != y_cls[q] {
                            1.0
                        } else {
                            0.0
                        };
                        cv_errs.push(err);
                        cv_ws.push(ws[q]);
                    }
                }
                let w_tot: f64 = cv_ws.iter().sum::<f64>().max(1e-12);
                let mean_err: f64 = cv_errs
                    .iter()
                    .zip(&cv_ws)
                    .map(|(&e, &w)| e * w)
                    .sum::<f64>()
                    / w_tot;
                let se_err = if is_regression {
                    let var: f64 = cv_errs
                        .iter()
                        .zip(&cv_ws)
                        .map(|(&e, &w)| w * (e - mean_err).powi(2))
                        .sum::<f64>()
                        / w_tot;
                    (var / w_tot).sqrt()
                } else {
                    (mean_err * (1.0 - mean_err) / w_tot).max(0.0).sqrt()
                };
                risk_labels.push("Cross-Validation".into());
                risk_rows.push(vec![cell_num(mean_err, 4), cell_num(se_err, 4)]);
            }
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Risk", split),
                "Method",
                risk_labels,
                "Statistics",
                vec!["Estimate".into(), "Std. Error".into()],
                risk_rows,
            )?));

            // Classification Table (if classification)
            if !is_regression {
                let nc = class_labels.len();
                let mut conf = vec![vec![0.0_f64; nc]; nc];
                let mut correct = 0.0_f64;
                for &i in &train_idx {
                    let leaf = predict_node(&tree, &predictors, i);
                    let pr = tree[leaf].pred_class;
                    conf[y_cls[i]][pr] += ws[i];
                    if pr == y_cls[i] {
                        correct += ws[i];
                    }
                }
                let mut c_cols: Vec<String> =
                    class_labels.iter().map(|l| format!("Pred {l}")).collect();
                c_cols.push("Percent Correct".into());
                let mut c_labels = class_labels.clone();
                c_labels.push("Overall Percentage".into());
                let mut c_rows = Vec::with_capacity(nc + 1);
                for (g, conf_g) in conf.iter().enumerate() {
                    let rtot: f64 = conf_g.iter().sum();
                    let mut row: Vec<CellValue> = conf_g.iter().map(|&v| cell_num(v, 0)).collect();
                    row.push(cell_pct(
                        if rtot > 0.0 {
                            100.0 * conf_g[g] / rtot
                        } else {
                            0.0
                        },
                        1,
                    ));
                    c_rows.push(row);
                }
                let mut ov_row = vec![CellValue::Empty; nc];
                ov_row.push(cell_pct(100.0 * correct / train_w_sum, 1));
                c_rows.push(ov_row);
                output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                    title_with_split("Classification", split),
                    "Observed",
                    c_labels,
                    "Predicted",
                    c_cols,
                    c_rows,
                )?));
            }

            // Gains for Nodes Table (Terminal Nodes)
            let mut gain_nodes = terminal_nodes.clone();
            if is_regression {
                gain_nodes.sort_by(|&a, &b| tree[b].pred_mean.total_cmp(&tree[a].pred_mean));
            } else {
                gain_nodes.sort_by(|&a, &b| tree[b].pred_prob.total_cmp(&tree[a].pred_prob));
            }
            let g_labels: Vec<String> = gain_nodes.iter().map(|&id| format!("Node {id}")).collect();
            let g_rows: Vec<Vec<CellValue>> = gain_nodes
                .iter()
                .map(|&id| {
                    let nd = &tree[id];
                    let pct_n = 100.0 * nd.n_weight / train_w_sum;
                    if is_regression {
                        vec![
                            cell_num(nd.n_weight, 0),
                            cell_pct(pct_n, 1),
                            cell_num(nd.pred_mean, 3),
                        ]
                    } else {
                        vec![
                            cell_num(nd.n_weight, 0),
                            cell_pct(pct_n, 1),
                            cell_pct(100.0 * nd.pred_prob, 1),
                        ]
                    }
                })
                .collect();
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Gains for Nodes", split),
                "Node",
                g_labels,
                "Gains",
                vec![
                    "Node N".into(),
                    "Node Percent".into(),
                    if is_regression {
                        "Mean".into()
                    } else {
                        "Response %".into()
                    },
                ],
                g_rows,
            )?));

            // Independent Variable Importance Table
            let mut raw_imp = vec![0.0_f64; indep_vars.len()];
            for &nid in &active_nodes {
                if let Some(v) = tree[nid].split_var {
                    raw_imp[v] += tree[nid].improvement.max(0.0);
                }
            }
            let max_imp = raw_imp.iter().copied().fold(0.0_f64, f64::max).max(1e-12);
            let mut imp_pairs: Vec<(String, f64)> = indep_vars
                .iter()
                .enumerate()
                .map(|(j, name)| (name.clone(), raw_imp[j]))
                .collect();
            imp_pairs.sort_by(|a, b| b.1.total_cmp(&a.1));
            let imp_labels: Vec<String> = imp_pairs.iter().map(|(v, _)| v.clone()).collect();
            let imp_rows: Vec<Vec<CellValue>> = imp_pairs
                .iter()
                .map(|(_, s)| vec![cell_num(*s, 4), cell_pct(100.0 * (*s / max_imp), 1)])
                .collect();
            output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
                title_with_split("Independent Variable Importance", split),
                "Independent Variable",
                imp_labels,
                "Importance",
                vec!["Importance".into(), "Normalized Importance".into()],
                imp_rows,
            )?));

            // Tree Hierarchy ChartSpec
            let nodes_json: Vec<serde_json::Value> = active_nodes
                .iter()
                .map(|&nid| {
                    let nd = &tree[nid];
                    json!({
                        "id": nd.id,
                        "parent_id": nd.parent_id,
                        "depth": nd.depth,
                        "branch": nd.branch_desc,
                        "n": nd.n_weight,
                        "split_var": nd.split_var.and_then(|v| indep_vars.get(v)).cloned(),
                        "predicted": if is_regression {
                            json!(nd.pred_mean)
                        } else {
                            json!(class_labels.get(nd.pred_class).cloned().unwrap_or_default())
                        },
                        "probability": nd.pred_prob,
                        "children": nd.children,
                    })
                })
                .collect();
            output.push_item(OutputItem::Chart(make_chart(
                ChartType::Custom,
                title_with_split("Tree Diagram", split),
                Some(format!("Method: {}", method.label())),
                json!({
                    "kind": "decision_tree",
                    "method": method.label(),
                    "nodes": nodes_json,
                }),
            )));

            // Collect predictions for saving
            if save_node || save_pred || save_prob {
                for (i, &r_idx) in kept_rows.iter().enumerate() {
                    let leaf = predict_node(&tree, &predictors, i);
                    save_rows_all.push(r_idx);
                    save_node_all.push(tree[leaf].id as f64);
                    if is_regression {
                        save_pred_num_all.push(tree[leaf].pred_mean);
                        save_prob_all.push(f64::NAN);
                    } else {
                        save_pred_str_all.push(
                            class_labels
                                .get(tree[leaf].pred_class)
                                .cloned()
                                .unwrap_or_default(),
                        );
                        save_prob_all.push(tree[leaf].pred_prob);
                    }
                }
            }
        }

        let mut saved_names = Vec::new();
        if save_node && !save_rows_all.is_empty() {
            let name = save_numeric_column(
                dataset,
                "NodeID",
                "Terminal Node Number",
                &save_rows_all,
                &save_node_all,
                0,
                MeasureLevel::Nominal,
            )?;
            saved_names.push(name);
        }
        if save_pred && !save_rows_all.is_empty() {
            let name = if is_regression {
                save_numeric_column(
                    dataset,
                    "PredVal",
                    "Tree Predicted Value",
                    &save_rows_all,
                    &save_pred_num_all,
                    4,
                    MeasureLevel::Scale,
                )?
            } else {
                save_string_column(
                    dataset,
                    "PredVal",
                    "Tree Predicted Category",
                    &save_rows_all,
                    &save_pred_str_all,
                )?
            };
            saved_names.push(name);
        }
        if save_prob && !is_regression && !save_rows_all.is_empty() {
            let name = save_numeric_column(
                dataset,
                "PredProb",
                "Tree Predicted Probability",
                &save_rows_all,
                &save_prob_all,
                4,
                MeasureLevel::Scale,
            )?;
            saved_names.push(name);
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
fn build_leaf_node(
    id: usize,
    parent_id: Option<usize>,
    depth: usize,
    branch_desc: String,
    indices: &[usize],
    y_cls: &[usize],
    y_num: &[f64],
    ws: &[f64],
    cfg: &TreeConfig,
) -> TreeNode {
    let w_sum: f64 = indices.iter().map(|&i| ws[i]).sum();
    if cfg.is_regression {
        let mean = if w_sum > 0.0 {
            indices.iter().map(|&i| ws[i] * y_num[i]).sum::<f64>() / w_sum
        } else {
            0.0
        };
        let sse: f64 = indices
            .iter()
            .map(|&i| ws[i] * (y_num[i] - mean).powi(2))
            .sum();
        TreeNode {
            id,
            parent_id,
            depth,
            branch_desc,
            n_weight: w_sum,
            pred_class: 0,
            pred_prob: 1.0,
            class_counts: Vec::new(),
            pred_mean: mean,
            node_sse: sse,
            split_var: None,
            split_rule: None,
            split_stat: 0.0,
            split_p: 1.0,
            improvement: 0.0,
            children: Vec::new(),
        }
    } else {
        let mut counts = vec![0.0_f64; cfg.n_classes];
        for &i in indices {
            counts[y_cls[i]] += ws[i];
        }
        let (pred_class, best_cnt) = counts
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(c, &v)| (c, v))
            .unwrap_or((0, 0.0));
        let pred_prob = if w_sum > 0.0 { best_cnt / w_sum } else { 0.0 };
        TreeNode {
            id,
            parent_id,
            depth,
            branch_desc,
            n_weight: w_sum,
            pred_class,
            pred_prob,
            class_counts: counts,
            pred_mean: 0.0,
            node_sse: 0.0,
            split_var: None,
            split_rule: None,
            split_stat: 0.0,
            split_p: 1.0,
            improvement: 0.0,
            children: Vec::new(),
        }
    }
}

fn fit_tree(
    predictors: &[PredictorData],
    y_cls: &[usize],
    y_num: &[f64],
    ws: &[f64],
    root_indices: &[usize],
    cfg: &TreeConfig,
    ctx: &ExecutionContext,
) -> StatResult<Vec<TreeNode>> {
    let mut nodes: Vec<TreeNode> = Vec::new();
    let root = build_leaf_node(
        0,
        None,
        0,
        "Root".into(),
        root_indices,
        y_cls,
        y_num,
        ws,
        cfg,
    );
    nodes.push(root);

    let mut queue: Vec<(usize, Vec<usize>)> = vec![(0, root_indices.to_vec())];
    let mut q_head = 0usize;

    while q_head < queue.len() {
        check_cancelled(ctx)?;
        let (nid, indices) = queue[q_head].clone();
        q_head += 1;

        let depth = nodes[nid].depth;
        if depth >= cfg.max_depth || indices.len() < cfg.min_parent_size {
            continue;
        }
        // Check node purity
        if !cfg.is_regression && nodes[nid].pred_prob >= 1.0 - 1e-12 {
            continue;
        }
        if cfg.is_regression && nodes[nid].node_sse <= 1e-12 {
            continue;
        }

        let best_split = match cfg.method {
            TreeMethod::Crt => find_best_crt_split(predictors, y_cls, y_num, ws, &indices, cfg),
            TreeMethod::Chaid => {
                find_best_chaid_split(predictors, y_cls, y_num, ws, &indices, cfg, false)
            }
            TreeMethod::ExhaustiveChaid => {
                find_best_chaid_split(predictors, y_cls, y_num, ws, &indices, cfg, true)
            }
            TreeMethod::Quest => find_best_quest_split(predictors, y_cls, ws, &indices, cfg),
        };

        let Some((var_idx, rule, stat, p_val, imp, partitions)) = best_split else {
            continue;
        };
        if partitions.len() < 2 {
            continue;
        }

        let mut child_ids = Vec::with_capacity(partitions.len());
        for (b_idx, part) in partitions.into_iter().enumerate() {
            let cid = nodes.len();
            let desc = rule.branch_description(b_idx);
            let child = build_leaf_node(
                cid,
                Some(nid),
                depth + 1,
                desc,
                &part,
                y_cls,
                y_num,
                ws,
                cfg,
            );
            nodes.push(child);
            child_ids.push(cid);
            queue.push((cid, part));
        }

        nodes[nid].split_var = Some(var_idx);
        nodes[nid].split_rule = Some(rule);
        nodes[nid].split_stat = stat;
        nodes[nid].split_p = p_val;
        nodes[nid].improvement = imp;
        nodes[nid].children = child_ids;
    }

    Ok(nodes)
}

type SplitCandidate = (usize, SplitRule, f64, f64, f64, Vec<Vec<usize>>);

fn gini_impurity(counts: &[f64], total: f64) -> f64 {
    if total <= 0.0 {
        return 0.0;
    }
    let sum_p2: f64 = counts.iter().map(|&c| (c / total).powi(2)).sum();
    (1.0 - sum_p2).max(0.0)
}

fn find_best_crt_split(
    predictors: &[PredictorData],
    y_cls: &[usize],
    y_num: &[f64],
    ws: &[f64],
    indices: &[usize],
    cfg: &TreeConfig,
) -> Option<SplitCandidate> {
    let w_parent: f64 = indices.iter().map(|&i| ws[i]).sum();
    if w_parent <= 0.0 {
        return None;
    }
    let parent_imp = if cfg.is_regression {
        let mean = indices.iter().map(|&i| ws[i] * y_num[i]).sum::<f64>() / w_parent;
        indices
            .iter()
            .map(|&i| ws[i] * (y_num[i] - mean).powi(2))
            .sum::<f64>()
            / w_parent
    } else {
        let mut cnt = vec![0.0_f64; cfg.n_classes];
        for &i in indices {
            cnt[y_cls[i]] += ws[i];
        }
        gini_impurity(&cnt, w_parent)
    };

    let mut best: Option<SplitCandidate> = None;
    let mut best_gain = 1e-9_f64;

    for (v_idx, pred) in predictors.iter().enumerate() {
        match pred {
            PredictorData::Continuous(vals) => {
                let mut pairs: Vec<(f64, usize)> = indices.iter().map(|&i| (vals[i], i)).collect();
                pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
                let n = pairs.len();
                if n < 2 * cfg.min_child_size {
                    continue;
                }
                // Prefix sums for O(n) scan
                if cfg.is_regression {
                    let tot_sy: f64 = pairs.iter().map(|&(_, i)| ws[i] * y_num[i]).sum();
                    let tot_sy2: f64 = pairs
                        .iter()
                        .map(|&(_, i)| ws[i] * y_num[i] * y_num[i])
                        .sum();
                    let mut l_w = 0.0;
                    let mut l_sy = 0.0;
                    let mut l_sy2 = 0.0;
                    for pos in 0..(n - 1) {
                        let i = pairs[pos].1;
                        l_w += ws[i];
                        l_sy += ws[i] * y_num[i];
                        l_sy2 += ws[i] * y_num[i] * y_num[i];
                        if pos + 1 < cfg.min_child_size || n - (pos + 1) < cfg.min_child_size {
                            continue;
                        }
                        if (pairs[pos + 1].0 - pairs[pos].0).abs() <= 1e-12 {
                            continue;
                        }
                        let r_w = w_parent - l_w;
                        let r_sy = tot_sy - l_sy;
                        let r_sy2 = tot_sy2 - l_sy2;
                        let l_sse = (l_sy2 - l_sy * l_sy / l_w.max(1e-12)).max(0.0);
                        let r_sse = (r_sy2 - r_sy * r_sy / r_w.max(1e-12)).max(0.0);
                        let gain = parent_imp - (l_sse + r_sse) / w_parent;
                        if gain > best_gain {
                            best_gain = gain;
                            let thr = 0.5 * (pairs[pos].0 + pairs[pos + 1].0);
                            let left: Vec<usize> =
                                pairs[..=pos].iter().map(|&(_, idx)| idx).collect();
                            let right: Vec<usize> =
                                pairs[(pos + 1)..].iter().map(|&(_, idx)| idx).collect();
                            best = Some((
                                v_idx,
                                SplitRule::NumericBinary { threshold: thr },
                                gain,
                                0.0,
                                gain,
                                vec![left, right],
                            ));
                        }
                    }
                } else {
                    let mut tot_c = vec![0.0_f64; cfg.n_classes];
                    for &(_, i) in &pairs {
                        tot_c[y_cls[i]] += ws[i];
                    }
                    let mut l_c = vec![0.0_f64; cfg.n_classes];
                    let mut l_w = 0.0;
                    for pos in 0..(n - 1) {
                        let i = pairs[pos].1;
                        l_w += ws[i];
                        l_c[y_cls[i]] += ws[i];
                        if pos + 1 < cfg.min_child_size || n - (pos + 1) < cfg.min_child_size {
                            continue;
                        }
                        if (pairs[pos + 1].0 - pairs[pos].0).abs() <= 1e-12 {
                            continue;
                        }
                        let r_w = w_parent - l_w;
                        let r_c: Vec<f64> = (0..cfg.n_classes).map(|c| tot_c[c] - l_c[c]).collect();
                        let gain = match cfg.crt_impurity {
                            CrtImpurity::Gini => {
                                let g_l = gini_impurity(&l_c, l_w);
                                let g_r = gini_impurity(&r_c, r_w);
                                parent_imp - (l_w / w_parent) * g_l - (r_w / w_parent) * g_r
                            }
                            CrtImpurity::Twoing => {
                                let pl = l_w / w_parent;
                                let pr = r_w / w_parent;
                                let diff_sum: f64 = (0..cfg.n_classes)
                                    .map(|c| {
                                        (l_c[c] / l_w.max(1e-12) - r_c[c] / r_w.max(1e-12)).abs()
                                    })
                                    .sum();
                                0.25 * pl * pr * diff_sum * diff_sum
                            }
                        };
                        if gain > best_gain {
                            best_gain = gain;
                            let thr = 0.5 * (pairs[pos].0 + pairs[pos + 1].0);
                            let left: Vec<usize> =
                                pairs[..=pos].iter().map(|&(_, idx)| idx).collect();
                            let right: Vec<usize> =
                                pairs[(pos + 1)..].iter().map(|&(_, idx)| idx).collect();
                            best = Some((
                                v_idx,
                                SplitRule::NumericBinary { threshold: thr },
                                gain,
                                0.0,
                                gain,
                                vec![left, right],
                            ));
                        }
                    }
                }
            }
            PredictorData::Categorical { codes, labels } => {
                let k = labels.len();
                if k < 2 {
                    continue;
                }
                // Order categories by mean target (regression) or class-0 prob (classification)
                let mut cat_order: Vec<(usize, f64, Vec<usize>)> = Vec::new();
                for c in 0..k {
                    let members: Vec<usize> =
                        indices.iter().copied().filter(|&i| codes[i] == c).collect();
                    if members.is_empty() {
                        continue;
                    }
                    let cw: f64 = members.iter().map(|&i| ws[i]).sum();
                    let score = if cfg.is_regression {
                        members.iter().map(|&i| ws[i] * y_num[i]).sum::<f64>() / cw.max(1e-12)
                    } else {
                        members
                            .iter()
                            .filter(|&&i| y_cls[i] == 0)
                            .map(|&i| ws[i])
                            .sum::<f64>()
                            / cw.max(1e-12)
                    };
                    cat_order.push((c, score, members));
                }
                if cat_order.len() < 2 {
                    continue;
                }
                cat_order.sort_by(|a, b| a.1.total_cmp(&b.1));
                for split_at in 1..cat_order.len() {
                    let mut left = Vec::new();
                    let mut right = Vec::new();
                    let mut grp_map = vec![0usize; k];
                    let mut l_lbls = Vec::new();
                    let mut r_lbls = Vec::new();
                    for (pos, (c, _, mems)) in cat_order.iter().enumerate() {
                        if pos < split_at {
                            left.extend_from_slice(mems);
                            grp_map[*c] = 0;
                            l_lbls.push(labels[*c].clone());
                        } else {
                            right.extend_from_slice(mems);
                            grp_map[*c] = 1;
                            r_lbls.push(labels[*c].clone());
                        }
                    }
                    if left.len() < cfg.min_child_size || right.len() < cfg.min_child_size {
                        continue;
                    }
                    let lw: f64 = left.iter().map(|&i| ws[i]).sum();
                    let rw: f64 = right.iter().map(|&i| ws[i]).sum();
                    let gain = if cfg.is_regression {
                        let lm =
                            left.iter().map(|&i| ws[i] * y_num[i]).sum::<f64>() / lw.max(1e-12);
                        let rm =
                            right.iter().map(|&i| ws[i] * y_num[i]).sum::<f64>() / rw.max(1e-12);
                        let lsse: f64 = left.iter().map(|&i| ws[i] * (y_num[i] - lm).powi(2)).sum();
                        let rsse: f64 =
                            right.iter().map(|&i| ws[i] * (y_num[i] - rm).powi(2)).sum();
                        parent_imp - (lsse + rsse) / w_parent
                    } else {
                        let mut lc = vec![0.0_f64; cfg.n_classes];
                        let mut rc = vec![0.0_f64; cfg.n_classes];
                        for &i in &left {
                            lc[y_cls[i]] += ws[i];
                        }
                        for &i in &right {
                            rc[y_cls[i]] += ws[i];
                        }
                        parent_imp
                            - (lw / w_parent) * gini_impurity(&lc, lw)
                            - (rw / w_parent) * gini_impurity(&rc, rw)
                    };
                    if gain > best_gain {
                        best_gain = gain;
                        best = Some((
                            v_idx,
                            SplitRule::Categorical {
                                group_of_cat: grp_map,
                                branch_labels: vec![l_lbls.join(", "), r_lbls.join(", ")],
                            },
                            gain,
                            0.0,
                            gain,
                            vec![left, right],
                        ));
                    }
                }
            }
        }
    }
    best
}

fn find_best_chaid_split(
    predictors: &[PredictorData],
    y_cls: &[usize],
    y_num: &[f64],
    ws: &[f64],
    indices: &[usize],
    cfg: &TreeConfig,
    exhaustive: bool,
) -> Option<SplitCandidate> {
    let mut best: Option<SplitCandidate> = None;
    let mut best_adj_p = cfg.alpha_split;
    let mut best_stat = -1.0_f64;

    for (v_idx, pred) in predictors.iter().enumerate() {
        // Step 1: form initial bins (up to 10 quantile bins for continuous, or distinct categories)
        let (mut groups, is_ordered, cutpoints_init, cat_labels) = match pred {
            PredictorData::Continuous(vals) => {
                let mut sorted_v: Vec<f64> = indices.iter().map(|&i| vals[i]).collect();
                sorted_v.sort_by(|a, b| a.total_cmp(b));
                let n = sorted_v.len();
                let n_bins = 10usize.min((n / cfg.min_child_size.max(1)).max(2));
                let mut cuts = Vec::new();
                for b in 1..n_bins {
                    let q_idx = (b * n) / n_bins;
                    if q_idx < n {
                        let c = sorted_v[q_idx];
                        if cuts
                            .last()
                            .is_none_or(|&prev: &f64| (c - prev).abs() > 1e-12)
                        {
                            cuts.push(c);
                        }
                    }
                }
                if cuts.is_empty() {
                    continue;
                }
                let mut bins: Vec<Vec<usize>> = vec![Vec::new(); cuts.len() + 1];
                for &i in indices {
                    let x = vals[i];
                    let mut b = 0;
                    for &c in &cuts {
                        if x > c {
                            b += 1;
                        } else {
                            break;
                        }
                    }
                    bins[b].push(i);
                }
                // Drop empty bins
                let mut kept_bins = Vec::new();
                let mut kept_cuts = Vec::new();
                for (b_i, mems) in bins.into_iter().enumerate() {
                    if !mems.is_empty() {
                        if !kept_bins.is_empty() && b_i > 0 {
                            kept_cuts.push(cuts[b_i - 1]);
                        }
                        kept_bins.push(mems);
                    }
                }
                (kept_bins, true, kept_cuts, Vec::new())
            }
            PredictorData::Categorical { codes, labels } => {
                let mut bins = Vec::new();
                let mut lbls = Vec::new();
                for (c, lbl) in labels.iter().enumerate() {
                    let mems: Vec<usize> =
                        indices.iter().copied().filter(|&i| codes[i] == c).collect();
                    if !mems.is_empty() {
                        bins.push(mems);
                        lbls.push(vec![(c, lbl.clone())]);
                    }
                }
                (bins, false, Vec::new(), lbls)
            }
        };

        if groups.len() < 2 {
            continue;
        }
        let init_k = groups.len();
        let mut cuts = cutpoints_init;
        let mut cat_grps = cat_labels;

        // Track best partition for Exhaustive CHAID
        #[allow(clippy::type_complexity)]
        let mut best_exh: Option<(
            Vec<Vec<usize>>,
            Vec<f64>,
            Vec<Vec<(usize, String)>>,
            f64,
            f64,
        )> = None;

        // Step 2: Merge most similar pair iteratively
        while groups.len() > 2 {
            let k = groups.len();
            let mut max_p = -1.0_f64;
            let mut merge_pair = (0usize, 1usize);
            for a in 0..k {
                let b_end = if is_ordered { (a + 2).min(k) } else { k };
                for b in (a + 1)..b_end {
                    let (_, p_pair) = test_partition_stat(
                        &[groups[a].as_slice(), groups[b].as_slice()],
                        y_cls,
                        y_num,
                        ws,
                        cfg,
                    );
                    if p_pair > max_p {
                        max_p = p_pair;
                        merge_pair = (a, b);
                    }
                }
            }

            // Record current state for Exhaustive CHAID
            if exhaustive {
                let refs: Vec<&[usize]> = groups.iter().map(Vec::as_slice).collect();
                let (st, pv) = test_partition_stat(&refs, y_cls, y_num, ws, cfg);
                let ok_sizes = groups.iter().all(|g| g.len() >= cfg.min_child_size);
                if ok_sizes && best_exh.as_ref().is_none_or(|b| pv < b.4) {
                    best_exh = Some((groups.clone(), cuts.clone(), cat_grps.clone(), st, pv));
                }
            } else if max_p < cfg.alpha_merge
                && groups.iter().all(|g| g.len() >= cfg.min_child_size)
            {
                break;
            }

            // Merge merge_pair.1 into merge_pair.0
            let (a, b) = merge_pair;
            let merged_mems = groups.remove(b);
            groups[a].extend_from_slice(&merged_mems);
            if is_ordered {
                if a < cuts.len() {
                    cuts.remove(a);
                }
            } else {
                let mc = cat_grps.remove(b);
                cat_grps[a].extend(mc);
            }
        }

        // Check final 2-group state
        if exhaustive {
            let refs: Vec<&[usize]> = groups.iter().map(Vec::as_slice).collect();
            let (st, pv) = test_partition_stat(&refs, y_cls, y_num, ws, cfg);
            let ok_sizes = groups.iter().all(|g| g.len() >= cfg.min_child_size);
            if ok_sizes && best_exh.as_ref().is_none_or(|b| pv < b.4) {
                best_exh = Some((groups.clone(), cuts.clone(), cat_grps.clone(), st, pv));
            }
            if let Some((bg, bc, bcat, _, _)) = best_exh {
                groups = bg;
                cuts = bc;
                cat_grps = bcat;
            }
        }

        if groups.len() < 2 || groups.iter().any(|g| g.len() < cfg.min_child_size) {
            continue;
        }
        let refs: Vec<&[usize]> = groups.iter().map(Vec::as_slice).collect();
        let (stat, raw_p) = test_partition_stat(&refs, y_cls, y_num, ws, cfg);
        // Bonferroni multiplier
        let bonf = (init_k.saturating_sub(1).max(1)) as f64;
        let adj_p = (raw_p * bonf).min(1.0);

        if adj_p <= best_adj_p && (adj_p < best_adj_p || stat > best_stat) {
            best_adj_p = adj_p;
            best_stat = stat;
            let rule = if is_ordered {
                SplitRule::NumericMulti { cutpoints: cuts }
            } else {
                let n_cats = match pred {
                    PredictorData::Categorical { labels, .. } => labels.len(),
                    _ => 0,
                };
                let mut gmap = vec![0usize; n_cats];
                let mut blbls = Vec::with_capacity(cat_grps.len());
                for (gi, items) in cat_grps.iter().enumerate() {
                    let mut names = Vec::new();
                    for &(c, ref l) in items {
                        if c < gmap.len() {
                            gmap[c] = gi;
                        }
                        names.push(l.clone());
                    }
                    blbls.push(names.join(", "));
                }
                SplitRule::Categorical {
                    group_of_cat: gmap,
                    branch_labels: blbls,
                }
            };
            best = Some((v_idx, rule, stat, adj_p, stat, groups));
        }
    }
    best
}

fn find_best_quest_split(
    predictors: &[PredictorData],
    y_cls: &[usize],
    ws: &[f64],
    indices: &[usize],
    cfg: &TreeConfig,
) -> Option<SplitCandidate> {
    // Step 1: Unbiased variable selection via ANOVA F (continuous) or Chi-Square (categorical)
    let mut best_var = None;
    let mut best_p = cfg.alpha_split;
    let mut best_stat = -1.0_f64;

    for (v_idx, pred) in predictors.iter().enumerate() {
        let (stat, p_val) = match pred {
            PredictorData::Continuous(vals) => {
                // ANOVA F of continuous predictor across target classes
                let mut c_w = vec![0.0_f64; cfg.n_classes];
                let mut c_s = vec![0.0_f64; cfg.n_classes];
                let mut tot_w = 0.0;
                let mut tot_s = 0.0;
                for &i in indices {
                    let c = y_cls[i];
                    c_w[c] += ws[i];
                    c_s[c] += ws[i] * vals[i];
                    tot_w += ws[i];
                    tot_s += ws[i] * vals[i];
                }
                let active_c = c_w.iter().filter(|&&w| w > 0.0).count();
                if active_c < 2 {
                    continue;
                }
                let gm = tot_s / tot_w.max(1e-12);
                let mut ss_b = 0.0;
                let mut means = vec![0.0; cfg.n_classes];
                for c in 0..cfg.n_classes {
                    if c_w[c] > 0.0 {
                        means[c] = c_s[c] / c_w[c];
                        ss_b += c_w[c] * (means[c] - gm).powi(2);
                    }
                }
                let ss_w: f64 = indices
                    .iter()
                    .map(|&i| ws[i] * (vals[i] - means[y_cls[i]]).powi(2))
                    .sum();
                let df1 = (active_c - 1) as f64;
                let df2 = (tot_w - (active_c as f64)).max(1.0);
                let f = if ss_w > 1e-15 {
                    (ss_b / df1) / (ss_w / df2)
                } else {
                    1e6
                };
                (f, f_upper_p(f, df1, df2))
            }
            PredictorData::Categorical { codes, labels } => {
                let mut groups: Vec<Vec<usize>> = vec![Vec::new(); labels.len()];
                for &i in indices {
                    groups[codes[i]].push(i);
                }
                let refs: Vec<&[usize]> = groups
                    .iter()
                    .filter(|g| !g.is_empty())
                    .map(Vec::as_slice)
                    .collect();
                if refs.len() < 2 {
                    continue;
                }
                test_partition_stat(&refs, y_cls, &[], ws, cfg)
            }
        };
        let adj_p = (p_val * (predictors.len() as f64)).min(1.0);
        if adj_p <= best_p && (adj_p < best_p || stat > best_stat) {
            best_p = adj_p;
            best_stat = stat;
            best_var = Some(v_idx);
        }
    }

    let v_idx = best_var?;
    // Step 2: Binary QDA split point on selected predictor
    match &predictors[v_idx] {
        PredictorData::Continuous(vals) => {
            // Group classes into 2 super-classes by class mean of x (2-means on class centroids)
            let mut c_w = vec![0.0_f64; cfg.n_classes];
            let mut c_s = vec![0.0_f64; cfg.n_classes];
            for &i in indices {
                c_w[y_cls[i]] += ws[i];
                c_s[y_cls[i]] += ws[i] * vals[i];
            }
            let mut active: Vec<(usize, f64)> = (0..cfg.n_classes)
                .filter(|&c| c_w[c] > 0.0)
                .map(|c| (c, c_s[c] / c_w[c]))
                .collect();
            if active.len() < 2 {
                return None;
            }
            active.sort_by(|a, b| a.1.total_cmp(&b.1));
            let mid_c = active.len() / 2;
            let super0: Vec<usize> = active[..mid_c].iter().map(|&(c, _)| c).collect();
            let mut s0_vals = Vec::new();
            let mut s1_vals = Vec::new();
            for &i in indices {
                if super0.contains(&y_cls[i]) {
                    s0_vals.push((vals[i], ws[i]));
                } else {
                    s1_vals.push((vals[i], ws[i]));
                }
            }
            let (m0, v0) = weighted_mean_var(&s0_vals);
            let (m1, v1) = weighted_mean_var(&s1_vals);
            // QDA intersection point between N(m0, v0) and N(m1, v1)
            let thr = qda_split_point(m0, v0, m1, v1);
            let mut left = Vec::new();
            let mut right = Vec::new();
            for &i in indices {
                if vals[i] <= thr {
                    left.push(i);
                } else {
                    right.push(i);
                }
            }
            if left.len() < cfg.min_child_size || right.len() < cfg.min_child_size {
                return None;
            }
            Some((
                v_idx,
                SplitRule::NumericBinary { threshold: thr },
                best_stat,
                best_p,
                best_stat,
                vec![left, right],
            ))
        }
        PredictorData::Categorical { .. } => {
            // Fallback to binary optimal split on this single categorical variable
            find_best_crt_split(&predictors[v_idx..=v_idx], y_cls, &[], ws, indices, cfg)
                .map(|(_, rule, st, _, imp, parts)| (v_idx, rule, st, best_p, imp, parts))
        }
    }
}

fn weighted_mean_var(samples: &[(f64, f64)]) -> (f64, f64) {
    let w_sum: f64 = samples.iter().map(|&(_, w)| w).sum::<f64>().max(1e-12);
    let mean: f64 = samples.iter().map(|&(x, w)| x * w).sum::<f64>() / w_sum;
    let var: f64 = samples
        .iter()
        .map(|&(x, w)| w * (x - mean).powi(2))
        .sum::<f64>()
        / w_sum;
    (mean, var.max(1e-9))
}

fn qda_split_point(m0: f64, v0: f64, m1: f64, v1: f64) -> f64 {
    let mid = 0.5 * (m0 + m1);
    if (v0 - v1).abs() < 1e-8 {
        return mid;
    }
    let a = v0 - v1;
    let b = 2.0 * (m0 * v1 - m1 * v0);
    let c = (m1 * m1 * v0 - m0 * m0 * v1) + v0 * v1 * (v0 / v1).ln();
    let disc = (b * b - 4.0 * a * c).max(0.0).sqrt();
    let r1 = (-b + disc) / (2.0 * a);
    let r2 = (-b - disc) / (2.0 * a);
    let lo = m0.min(m1);
    let hi = m0.max(m1);
    if r1 >= lo && r1 <= hi {
        r1
    } else if r2 >= lo && r2 <= hi {
        r2
    } else {
        mid
    }
}

fn test_partition_stat(
    groups: &[&[usize]],
    y_cls: &[usize],
    y_num: &[f64],
    ws: &[f64],
    cfg: &TreeConfig,
) -> (f64, f64) {
    let k = groups.len();
    if k < 2 {
        return (0.0, 1.0);
    }
    if cfg.is_regression {
        let mut tot_w = 0.0;
        let mut tot_s = 0.0;
        let mut g_w = vec![0.0; k];
        let mut g_s = vec![0.0; k];
        for (gi, grp) in groups.iter().enumerate() {
            for &i in *grp {
                g_w[gi] += ws[i];
                g_s[gi] += ws[i] * y_num[i];
                tot_w += ws[i];
                tot_s += ws[i] * y_num[i];
            }
        }
        let gm = tot_s / tot_w.max(1e-12);
        let mut ss_b = 0.0;
        let mut ss_w = 0.0;
        for (gi, grp) in groups.iter().enumerate() {
            if g_w[gi] > 0.0 {
                let m = g_s[gi] / g_w[gi];
                ss_b += g_w[gi] * (m - gm).powi(2);
                for &i in *grp {
                    ss_w += ws[i] * (y_num[i] - m).powi(2);
                }
            }
        }
        let df1 = (k - 1) as f64;
        let df2 = (tot_w - (k as f64)).max(1.0);
        let f = if ss_w > 1e-15 {
            (ss_b / df1) / (ss_w / df2)
        } else if ss_b > 1e-15 {
            1e6
        } else {
            0.0
        };
        (f, f_upper_p(f, df1, df2))
    } else {
        let nc = cfg.n_classes;
        let mut table = vec![vec![0.0_f64; nc]; k];
        let mut r_sum = vec![0.0_f64; k];
        let mut c_sum = vec![0.0_f64; nc];
        let mut tot = 0.0;
        for (gi, grp) in groups.iter().enumerate() {
            for &i in *grp {
                let c = y_cls[i];
                table[gi][c] += ws[i];
                r_sum[gi] += ws[i];
                c_sum[c] += ws[i];
                tot += ws[i];
            }
        }
        if tot <= 0.0 {
            return (0.0, 1.0);
        }
        let mut chi2 = 0.0;
        let active_cols = c_sum.iter().filter(|&&s| s > 0.0).count();
        if active_cols < 2 {
            return (0.0, 1.0);
        }
        for gi in 0..k {
            for c in 0..nc {
                let exp = r_sum[gi] * c_sum[c] / tot;
                if exp > 1e-12 {
                    chi2 += (table[gi][c] - exp).powi(2) / exp;
                }
            }
        }
        let df = ((k - 1) * (active_cols - 1)) as f64;
        (chi2, chi2_upper_p(chi2, df))
    }
}

/// Minimal cost-complexity pruning for CRT: prunes subtrees whose risk reduction per leaf < cp.
fn prune_crt_tree(tree: &mut [TreeNode], cfg: &TreeConfig) {
    let root_w = tree[0].n_weight.max(1e-12);
    let cp = if cfg.is_regression {
        0.005 * (tree[0].node_sse / root_w)
    } else {
        0.005
    };
    // Post-order bottom-up check
    for nid in (0..tree.len()).rev() {
        if tree[nid].children.is_empty() {
            continue;
        }
        let node_risk = if cfg.is_regression {
            tree[nid].node_sse / root_w
        } else {
            (tree[nid].n_weight * (1.0 - tree[nid].pred_prob)) / root_w
        };
        let (sub_risk, sub_leaves) = subtree_risk_and_leaves(tree, nid, root_w, cfg.is_regression);
        if sub_leaves > 1 {
            let alpha = (node_risk - sub_risk) / ((sub_leaves - 1) as f64);
            if alpha < cp {
                tree[nid].children.clear();
                tree[nid].split_var = None;
                tree[nid].split_rule = None;
                tree[nid].improvement = 0.0;
            }
        }
    }
}

fn subtree_risk_and_leaves(
    tree: &[TreeNode],
    nid: usize,
    root_w: f64,
    is_regression: bool,
) -> (f64, usize) {
    if tree[nid].children.is_empty() {
        let r = if is_regression {
            tree[nid].node_sse / root_w
        } else {
            (tree[nid].n_weight * (1.0 - tree[nid].pred_prob)) / root_w
        };
        return (r, 1);
    }
    let mut r_sum = 0.0;
    let mut l_sum = 0;
    for &c in &tree[nid].children {
        let (cr, cl) = subtree_risk_and_leaves(tree, c, root_w, is_regression);
        r_sum += cr;
        l_sum += cl;
    }
    (r_sum, l_sum)
}

fn collect_reachable_nodes(tree: &[TreeNode]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut stack = vec![0usize];
    while let Some(id) = stack.pop() {
        out.push(id);
        for &c in tree[id].children.iter().rev() {
            stack.push(c);
        }
    }
    out
}

fn predict_node(tree: &[TreeNode], predictors: &[PredictorData], row: usize) -> usize {
    let mut cur = 0usize;
    while !tree[cur].children.is_empty() {
        let (Some(v), Some(rule)) = (tree[cur].split_var, tree[cur].split_rule.as_ref()) else {
            break;
        };
        let b = rule.route(&predictors[v], row);
        if let Some(&next) = tree[cur].children.get(b) {
            cur = next;
        } else {
            break;
        }
    }
    cur
}

fn evaluate_tree_risk(
    tree: &[TreeNode],
    predictors: &[PredictorData],
    y_cls: &[usize],
    y_num: &[f64],
    ws: &[f64],
    indices: &[usize],
    is_regression: bool,
) -> (f64, f64) {
    let w_sum: f64 = indices.iter().map(|&i| ws[i]).sum::<f64>().max(1e-12);
    let mut errs = Vec::with_capacity(indices.len());
    for &i in indices {
        let leaf = predict_node(tree, predictors, i);
        let e = if is_regression {
            (y_num[i] - tree[leaf].pred_mean).powi(2)
        } else if tree[leaf].pred_class != y_cls[i] {
            1.0
        } else {
            0.0
        };
        errs.push((e, ws[i]));
    }
    let risk: f64 = errs.iter().map(|&(e, w)| e * w).sum::<f64>() / w_sum;
    let se = if is_regression {
        let var: f64 = errs
            .iter()
            .map(|&(e, w)| w * (e - risk).powi(2))
            .sum::<f64>()
            / w_sum;
        (var / w_sum).sqrt()
    } else {
        (risk * (1.0 - risk) / w_sum).max(0.0).sqrt()
    };
    (risk, se)
}
