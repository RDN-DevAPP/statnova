//! Stage 10 (`stat-ml`) statistical accuracy and end-to-end integration tests.
//!
//! Uses fixed deterministic seeds to verify all 13 `stat-ml` procedures and SPSS
//! syntax script execution.

use indexmap::IndexMap;
use polars::prelude::{Column, DataFrame, NamedFrom, PlSmallStr, Series};
use rand::rngs::StdRng;
use rand::SeedableRng;
use rand_distr::{Distribution, Normal};
use stat_core::prelude::{
    CellValue, ChartType, Dataset, DatasetParts, ExecutionContext, MeasureLevel, OutputItem,
    ParamValue, PivotTable, ProcedureOutput, ProcedureParams, ProcedureRegistry, SplitFileConfig,
    VariableMetadata,
};
use stat_syntax::{execute_script, SyntaxSession};

fn make_numeric_dataset(name: &str, cols: Vec<(&str, Vec<f64>)>) -> Dataset {
    let nrows = cols.first().map(|(_, v)| v.len()).unwrap_or(0);
    let mut columns = Vec::with_capacity(cols.len());
    let mut variables = IndexMap::new();
    for (cname, vals) in cols {
        let opt_vals: Vec<Option<f64>> = vals.into_iter().map(Some).collect();
        columns.push(Column::from(Series::new(PlSmallStr::from(cname), opt_vals)));
        let mut meta = VariableMetadata::new_numeric(cname).unwrap();
        meta.measure = MeasureLevel::Scale;
        variables.insert(cname.to_string(), meta);
    }
    let df = DataFrame::new(nrows, columns).unwrap();
    Dataset::from_parts(DatasetParts {
        name: name.to_string(),
        file_path: None,
        df,
        variables,
        multiple_response_sets: IndexMap::new(),
        weight_variable: None,
        filter_variable: None,
        split_file: SplitFileConfig::Off,
        custom_attributes: IndexMap::new(),
    })
    .unwrap()
}

fn make_mixed_dataset(
    name: &str,
    num_cols: Vec<(&str, Vec<f64>, MeasureLevel)>,
    str_cols: Vec<(&str, Vec<String>)>,
) -> Dataset {
    let nrows = num_cols
        .first()
        .map(|(_, v, _)| v.len())
        .or_else(|| str_cols.first().map(|(_, v)| v.len()))
        .unwrap_or(0);
    let mut columns = Vec::new();
    let mut variables = IndexMap::new();
    for (cname, vals, meas) in num_cols {
        let opt_vals: Vec<Option<f64>> = vals.into_iter().map(Some).collect();
        columns.push(Column::from(Series::new(PlSmallStr::from(cname), opt_vals)));
        let mut meta = VariableMetadata::new_numeric(cname).unwrap();
        meta.measure = meas;
        variables.insert(cname.to_string(), meta);
    }
    for (cname, vals) in str_cols {
        let opt_vals: Vec<Option<String>> = vals.into_iter().map(Some).collect();
        columns.push(Column::from(Series::new(PlSmallStr::from(cname), opt_vals)));
        let meta = VariableMetadata::new_string(cname, 32).unwrap();
        variables.insert(cname.to_string(), meta);
    }
    let df = DataFrame::new(nrows, columns).unwrap();
    Dataset::from_parts(DatasetParts {
        name: name.to_string(),
        file_path: None,
        df,
        variables,
        multiple_response_sets: IndexMap::new(),
        weight_variable: None,
        filter_variable: None,
        split_file: SplitFileConfig::Off,
        custom_attributes: IndexMap::new(),
    })
    .unwrap()
}

fn find_table<'a>(out: &'a ProcedureOutput, title_contains: &str) -> &'a PivotTable {
    out.pivot_tables()
        .find(|t| t.title.contains(title_contains))
        .unwrap_or_else(|| panic!("expected table containing '{title_contains}'"))
}

fn cell_f64(tbl: &PivotTable, r: usize, c: usize) -> f64 {
    match tbl.get_cell(&[r, c]).map(|cell| &cell.value) {
        Some(CellValue::Number { value, .. }) => *value,
        Some(CellValue::Percent { value, .. }) => *value,
        Some(CellValue::PValue(p)) => *p,
        Some(CellValue::Integer(i)) => *i as f64,
        other => panic!(
            "expected numeric cell at ({r},{c}) in '{}', got {other:?}",
            tbl.title
        ),
    }
}

fn build_registry() -> ProcedureRegistry {
    let mut reg = ProcedureRegistry::new();
    stat_ml::register_all(&mut reg).unwrap();
    reg
}

fn seeded_ctx() -> ExecutionContext {
    ExecutionContext {
        random_seed: Some(42),
        ..ExecutionContext::default()
    }
}

/// Computes maximum clustering purity/accuracy over all label permutations (up to k=4).
fn best_cluster_accuracy(true_labels: &[usize], pred_labels: &[usize], k: usize) -> f64 {
    let mut perm: Vec<usize> = (0..k).collect();
    let mut best = 0usize;
    fn heap_perm(k_len: usize, arr: &mut [usize], t: &[usize], p: &[usize], best: &mut usize) {
        if k_len == 1 {
            let ok = t.iter().zip(p).filter(|&(&ti, &pi)| arr[pi] == ti).count();
            if ok > *best {
                *best = ok;
            }
            return;
        }
        for i in 0..k_len {
            heap_perm(k_len - 1, arr, t, p, best);
            if k_len.is_multiple_of(2) {
                arr.swap(i, k_len - 1);
            } else {
                arr.swap(0, k_len - 1);
            }
        }
    }
    heap_perm(k, &mut perm, true_labels, pred_labels, &mut best);
    (best as f64) / (true_labels.len() as f64)
}

// ===========================================================================
// 1. Factor Analysis: 6 items, 2 factors -> KMO > 0.70, Bartlett p < 0.001,
//    PCA + Varimax loadings > 0.75 (cross < 0.25), score mean ~ 0 SD ~ 1,
//    plus PAF + Direct Oblimin.
// ===========================================================================

#[test]
fn factor_analysis_pca_varimax_and_paf_oblimin() {
    let mut rng = StdRng::seed_from_u64(1001);
    let std_norm = Normal::new(0.0, 1.0).unwrap();
    let eps = Normal::new(0.0, 0.30).unwrap();
    let n = 250;

    let mut x1 = Vec::with_capacity(n);
    let mut x2 = Vec::with_capacity(n);
    let mut x3 = Vec::with_capacity(n);
    let mut x4 = Vec::with_capacity(n);
    let mut x5 = Vec::with_capacity(n);
    let mut x6 = Vec::with_capacity(n);
    for _ in 0..n {
        let f1 = std_norm.sample(&mut rng);
        let f2 = std_norm.sample(&mut rng);
        x1.push(0.9 * f1 + eps.sample(&mut rng));
        x2.push(0.88 * f1 + eps.sample(&mut rng));
        x3.push(0.85 * f1 + eps.sample(&mut rng));
        x4.push(0.9 * f2 + eps.sample(&mut rng));
        x5.push(0.87 * f2 + eps.sample(&mut rng));
        x6.push(0.86 * f2 + eps.sample(&mut rng));
    }

    let mut ds = make_numeric_dataset(
        "factor_test",
        vec![
            ("x1", x1),
            ("x2", x2),
            ("x3", x3),
            ("x4", x4),
            ("x5", x5),
            ("x6", x6),
        ],
    );
    let reg = build_registry();
    let vars: Vec<String> = (1..=6).map(|i| format!("x{i}")).collect();

    // PCA + Varimax + Save Scores
    let out = reg
        .run(
            "ml.factor_analysis",
            &mut ds,
            &ProcedureParams::new()
                .with_param("variables", ParamValue::StringList(vars.clone()))
                .with_param("extraction", ParamValue::String("pca".into()))
                .with_param("rotation", ParamValue::String("varimax".into()))
                .with_param("save_scores", ParamValue::Bool(true)),
            &seeded_ctx(),
        )
        .unwrap();

    let kmo_tbl = find_table(&out, "KMO and Bartlett");
    let kmo = cell_f64(kmo_tbl, 0, 0);
    let bartlett_p = cell_f64(kmo_tbl, 3, 0);
    assert!(kmo > 0.70, "expected KMO > 0.70, got {kmo}");
    assert!(
        bartlett_p < 0.001,
        "expected Bartlett p < 0.001, got {bartlett_p}"
    );

    let rot_tbl = find_table(&out, "Rotated Component Matrix");
    assert_eq!(
        rot_tbl.col_dimensions[0].leaf_count(),
        2,
        "expected 2 factors"
    );
    // Each of the 6 items should load > 0.75 on one factor and < 0.25 on the other
    for r in 0..6 {
        let a = cell_f64(rot_tbl, r, 0).abs();
        let b = cell_f64(rot_tbl, r, 1).abs();
        let hi = a.max(b);
        let lo = a.min(b);
        assert!(hi > 0.75, "row {r} primary loading {hi} <= 0.75");
        assert!(lo < 0.25, "row {r} cross loading {lo} >= 0.25");
    }

    // Verify saved factor scores FAC1_1 & FAC2_1 have mean ~ 0 and SD ~ 1
    for fname in ["FAC1_1", "FAC2_1"] {
        let vals: Vec<f64> = ds
            .extract_valid_f64(fname, false, false)
            .unwrap()
            .into_iter()
            .flatten()
            .collect();
        assert_eq!(vals.len(), n);
        let mean = vals.iter().sum::<f64>() / (n as f64);
        let var = vals.iter().map(|&v| (v - mean).powi(2)).sum::<f64>() / ((n - 1) as f64);
        assert!(mean.abs() < 1e-6, "{fname} mean {mean} not ~0");
        assert!(
            (var.sqrt() - 1.0).abs() < 0.05,
            "{fname} sd {} not ~1",
            var.sqrt()
        );
    }

    // Also test PAF + Direct Oblimin
    let out_obl = reg
        .run(
            "ml.factor_analysis",
            &mut ds,
            &ProcedureParams::new()
                .with_param("variables", ParamValue::StringList(vars))
                .with_param("extraction", ParamValue::String("paf".into()))
                .with_param("rotation", ParamValue::String("direct_oblimin".into()))
                .with_param("extraction_criterion", ParamValue::String("fixed".into()))
                .with_param("n_factors", ParamValue::Int(2)),
            &seeded_ctx(),
        )
        .unwrap();
    let _pat = find_table(&out_obl, "Pattern Matrix");
    let _str = find_table(&out_obl, "Structure Matrix");
    let _phi = find_table(&out_obl, "Factor Correlation Matrix");
}

// ===========================================================================
// 2. Correspondence Analysis (Total Inertia = Chi2 / N) + CATPCA & CATREG
// ===========================================================================

#[test]
fn correspondence_inertia_and_catpca_catreg() {
    // Build a 3x3 contingency dataset
    let counts = [[40, 10, 5], [12, 38, 10], [5, 11, 44]];
    let mut rows_v = Vec::new();
    let mut cols_v = Vec::new();
    let mut third_v = Vec::new();
    let mut y_ord = Vec::new();
    let r_names = ["R1", "R2", "R3"];
    let c_names = ["C1", "C2", "C3"];
    let mut total_n = 0usize;
    for (ri, row) in counts.iter().enumerate() {
        for (ci, &cnt) in row.iter().enumerate() {
            for k in 0..cnt {
                rows_v.push(r_names[ri].to_string());
                cols_v.push(c_names[ci].to_string());
                third_v.push(if (ri + ci + k) % 2 == 0 { "T1" } else { "T2" }.to_string());
                y_ord.push((ri + ci + 1) as f64);
                total_n += 1;
            }
        }
    }

    let mut ds = make_mixed_dataset(
        "ca_test",
        vec![("y_ord", y_ord, MeasureLevel::Ordinal)],
        vec![("r", rows_v), ("c", cols_v), ("t", third_v)],
    );
    let reg = build_registry();

    // Simple CA: verify Total Inertia == Chi-Square / N within 1e-6
    let out = reg
        .run(
            "ml.correspondence",
            &mut ds,
            &ProcedureParams::new()
                .with_param("row_var", ParamValue::String("r".into()))
                .with_param("col_var", ParamValue::String("c".into())),
            &seeded_ctx(),
        )
        .unwrap();
    let sum_tbl = find_table(&out, "Summary");
    let last_r = sum_tbl.row_dimensions[0].leaf_count() - 1;
    let total_inertia = cell_f64(sum_tbl, last_r, 1);
    let total_chi2 = cell_f64(sum_tbl, last_r, 2);
    assert!(
        (total_inertia - total_chi2 / (total_n as f64)).abs() <= 1e-6,
        "inertia {total_inertia} != chi2/N {}",
        total_chi2 / (total_n as f64)
    );

    // CATPCA smoke & convergence
    let out_catpca = reg
        .run(
            "ml.catpca",
            &mut ds,
            &ProcedureParams::new()
                .with_param(
                    "variables",
                    ParamValue::StringList(vec!["r".into(), "c".into(), "y_ord".into()]),
                )
                .with_param("n_dimensions", ParamValue::Int(2)),
            &seeded_ctx(),
        )
        .unwrap();
    let ms = find_table(&out_catpca, "Model Summary");
    assert!(
        cell_f64(ms, 0, 1) > 1.0,
        "CATPCA Dim 1 eigenvalue should exceed 1.0"
    );

    // CATREG smoke & convergence
    let out_catreg = reg
        .run(
            "ml.catreg",
            &mut ds,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("y_ord".into()))
                .with_param(
                    "independent_vars",
                    ParamValue::StringList(vec!["r".into(), "c".into()]),
                ),
            &seeded_ctx(),
        )
        .unwrap();
    let ms_r = find_table(&out_catreg, "Model Summary");
    let r2 = cell_f64(ms_r, 0, 1);
    assert!(r2 > 0.90, "CATREG R^2 expected > 0.90, got {r2}");
}

// ===========================================================================
// 3. Clustering: K-Means, Hierarchical (Ward & BetweenGroups, N-1 stages),
//    TwoStep (Mixed + Auto-k=3, Silhouette > 0.6) -> accuracy > 95%
// ===========================================================================

#[test]
fn clustering_kmeans_hierarchical_and_twostep_accuracy() {
    let mut rng = StdRng::seed_from_u64(2026);
    let noise = Normal::new(0.0, 0.35).unwrap();
    let centers = [(0.0, 0.0, "A"), (6.0, 0.0, "B"), (3.0, 6.0, "C")];
    let per_c = 20;
    let mut x1 = Vec::new();
    let mut x2 = Vec::new();
    let mut cat = Vec::new();
    let mut truth = Vec::new();

    for (cid, &(cx, cy, clbl)) in centers.iter().enumerate() {
        for _ in 0..per_c {
            x1.push(cx + noise.sample(&mut rng));
            x2.push(cy + noise.sample(&mut rng));
            cat.push(clbl.to_string());
            truth.push(cid);
        }
    }
    let n = truth.len();
    let reg = build_registry();

    // K-Means
    let mut ds_km = make_numeric_dataset("km", vec![("x1", x1.clone()), ("x2", x2.clone())]);
    reg.run(
        "ml.kmeans",
        &mut ds_km,
        &ProcedureParams::new()
            .with_param(
                "variables",
                ParamValue::StringList(vec!["x1".into(), "x2".into()]),
            )
            .with_param("n_clusters", ParamValue::Int(3))
            .with_param("save_cluster_membership", ParamValue::Bool(true))
            .with_param("save_distance", ParamValue::Bool(true)),
        &seeded_ctx(),
    )
    .unwrap();
    let pred_km: Vec<usize> = ds_km
        .extract_valid_f64("QCL_1", false, false)
        .unwrap()
        .into_iter()
        .map(|v| (v.unwrap().round() as usize) - 1)
        .collect();
    let acc_km = best_cluster_accuracy(&truth, &pred_km, 3);
    assert!(acc_km > 0.95, "K-Means accuracy {acc_km} <= 0.95");

    // Hierarchical (Ward & BetweenGroups)
    for link in ["ward", "between_groups"] {
        let mut ds_h = make_numeric_dataset("hier", vec![("x1", x1.clone()), ("x2", x2.clone())]);
        let out_h = reg
            .run(
                "ml.hierarchical_cluster",
                &mut ds_h,
                &ProcedureParams::new()
                    .with_param(
                        "variables",
                        ParamValue::StringList(vec!["x1".into(), "x2".into()]),
                    )
                    .with_param("linkage", ParamValue::String(link.into()))
                    .with_param("save_n_clusters", ParamValue::Int(3)),
                &seeded_ctx(),
            )
            .unwrap();
        let agg = find_table(&out_h, "Agglomeration Schedule");
        assert_eq!(
            agg.row_dimensions[0].leaf_count(),
            n - 1,
            "expected N-1 agglomeration stages"
        );
        assert!(out_h
            .items
            .iter()
            .any(|it| matches!(it, OutputItem::Chart(c) if c.chart_type == ChartType::Dendrogram)));
        let pred_h: Vec<usize> = ds_h
            .extract_valid_f64("CLU3_1", false, false)
            .unwrap()
            .into_iter()
            .map(|v| (v.unwrap().round() as usize) - 1)
            .collect();
        let acc_h = best_cluster_accuracy(&truth, &pred_h, 3);
        assert!(
            acc_h > 0.95,
            "Hierarchical ({link}) accuracy {acc_h} <= 0.95"
        );
    }

    // TwoStep (Mixed continuous + categorical + auto-k=3, Silhouette > 0.6)
    let mut ds_ts = make_mixed_dataset(
        "ts",
        vec![
            ("x1", x1, MeasureLevel::Scale),
            ("x2", x2, MeasureLevel::Scale),
        ],
        vec![("cat", cat)],
    );
    let out_ts = reg
        .run(
            "ml.twostep_cluster",
            &mut ds_ts,
            &ProcedureParams::new()
                .with_param(
                    "continuous_vars",
                    ParamValue::StringList(vec!["x1".into(), "x2".into()]),
                )
                .with_param(
                    "categorical_vars",
                    ParamValue::StringList(vec!["cat".into()]),
                )
                .with_param("save_cluster_membership", ParamValue::Bool(true)),
            &seeded_ctx(),
        )
        .unwrap();
    let ms = find_table(&out_ts, "Model Summary");
    let auto_k = cell_f64(ms, 2, 0).round() as usize;
    let sil = cell_f64(ms, 3, 0);
    assert_eq!(auto_k, 3, "TwoStep auto-k expected 3, got {auto_k}");
    assert!(sil > 0.60, "TwoStep Silhouette expected > 0.60, got {sil}");
    let pred_ts: Vec<usize> = ds_ts
        .extract_valid_f64("TSC_1", false, false)
        .unwrap()
        .into_iter()
        .map(|v| (v.unwrap().round() as usize) - 1)
        .collect();
    let acc_ts = best_cluster_accuracy(&truth, &pred_ts, 3);
    assert!(acc_ts > 0.95, "TwoStep accuracy {acc_ts} <= 0.95");
}

// ===========================================================================
// 4. Discriminant (LDA & LOO-CV > 95%, sum probs = 1.0) & KNN (auto-k CV > 90%)
// ===========================================================================

#[test]
fn discriminant_and_knn_accuracy() {
    let mut rng = StdRng::seed_from_u64(3030);
    let noise = Normal::new(0.0, 0.5).unwrap();
    let centers = [(0.0, 0.0, "G1"), (5.0, 0.0, "G2"), (2.5, 5.0, "G3")];
    let mut x1 = Vec::new();
    let mut x2 = Vec::new();
    let mut y_reg = Vec::new();
    let mut grp = Vec::new();
    for &(cx, cy, gl) in &centers {
        for _ in 0..40 {
            let a = cx + noise.sample(&mut rng);
            let b = cy + noise.sample(&mut rng);
            x1.push(a);
            x2.push(b);
            y_reg.push(2.0 * a - 1.5 * b + 0.1 * noise.sample(&mut rng));
            grp.push(gl.to_string());
        }
    }

    let mut ds = make_mixed_dataset(
        "disc_knn",
        vec![
            ("x1", x1, MeasureLevel::Scale),
            ("x2", x2, MeasureLevel::Scale),
            ("y_reg", y_reg, MeasureLevel::Scale),
        ],
        vec![("grp", grp)],
    );
    let reg = build_registry();

    // Discriminant (LDA + LOO-CV + Save Probs)
    let out_d = reg
        .run(
            "ml.discriminant",
            &mut ds,
            &ProcedureParams::new()
                .with_param("grouping_var", ParamValue::String("grp".into()))
                .with_param(
                    "independent_vars",
                    ParamValue::StringList(vec!["x1".into(), "x2".into()]),
                )
                .with_param("leave_one_out", ParamValue::Bool(true))
                .with_param("save_probabilities", ParamValue::Bool(true)),
            &seeded_ctx(),
        )
        .unwrap();
    let cls_tbl = find_table(&out_d, "Classification Results");
    // Check original & LOO-CV accuracy > 95%
    for row in 0..6 {
        let pct = cell_f64(cls_tbl, row, 4);
        assert!(pct > 95.0, "Discriminant row {row} accuracy {pct}% <= 95%");
    }
    // Check posterior probabilities sum to 1.0
    let p1 = ds.extract_valid_f64("Dis1_P_1", false, false).unwrap();
    let p2 = ds.extract_valid_f64("Dis2_P_1", false, false).unwrap();
    let p3 = ds.extract_valid_f64("Dis3_P_1", false, false).unwrap();
    for i in 0..p1.len() {
        let s = p1[i].unwrap() + p2[i].unwrap() + p3[i].unwrap();
        assert!((s - 1.0).abs() < 1e-6, "posterior probs sum {s} != 1.0");
    }

    // KNN Classification (auto-k CV > 90%)
    let out_knn_c = reg
        .run(
            "ml.knn",
            &mut ds,
            &ProcedureParams::new()
                .with_param("target_var", ParamValue::String("grp".into()))
                .with_param(
                    "feature_vars",
                    ParamValue::StringList(vec!["x1".into(), "x2".into()]),
                )
                .with_param("auto_k", ParamValue::Bool(true)),
            &seeded_ctx(),
        )
        .unwrap();
    let ms_c = find_table(&out_knn_c, "Model Summary");
    let holdout_acc = cell_f64(ms_c, 4, 0);
    assert!(
        holdout_acc > 90.0,
        "KNN holdout accuracy {holdout_acc}% <= 90%"
    );

    // KNN Regression (low RMSE)
    let out_knn_r = reg
        .run(
            "ml.knn",
            &mut ds,
            &ProcedureParams::new()
                .with_param("target_var", ParamValue::String("y_reg".into()))
                .with_param(
                    "feature_vars",
                    ParamValue::StringList(vec!["x1".into(), "x2".into()]),
                )
                .with_param("task", ParamValue::String("regression".into()))
                .with_param("auto_k", ParamValue::Bool(true)),
            &seeded_ctx(),
        )
        .unwrap();
    let err_tbl = find_table(&out_knn_r, "Error Summary");
    let holdout_r2 = cell_f64(err_tbl, 1, 4);
    assert!(
        holdout_r2 > 0.90,
        "KNN regression holdout R^2 {holdout_r2} <= 0.90"
    );
}

// ===========================================================================
// 5. ROC Curve: AUC = 1.0, 0.0, 0.5 (ties), Pairwise DeLong p < 0.05, Youden's J
// ===========================================================================

#[test]
fn roc_curve_exact_auc_delong_and_youden() {
    let n = 40;
    let mut state = Vec::with_capacity(n);
    let mut perfect = Vec::with_capacity(n);
    let mut inverse = Vec::with_capacity(n);
    let mut ties = Vec::with_capacity(n);
    for i in 0..n {
        let is_pos = i >= n / 2;
        state.push(if is_pos { 1.0 } else { 0.0 });
        perfect.push(if is_pos { 10.0 + i as f64 } else { i as f64 });
        inverse.push(if is_pos {
            -(10.0 + i as f64)
        } else {
            -(i as f64)
        });
        ties.push(5.0);
    }

    let mut ds = make_numeric_dataset(
        "roc_test",
        vec![
            ("state", state),
            ("perfect", perfect),
            ("inverse", inverse),
            ("ties", ties),
        ],
    );
    let reg = build_registry();
    let out = reg
        .run(
            "ml.roc_curve",
            &mut ds,
            &ProcedureParams::new()
                .with_param(
                    "test_vars",
                    ParamValue::StringList(vec!["perfect".into(), "inverse".into(), "ties".into()]),
                )
                .with_param("state_var", ParamValue::String("state".into()))
                .with_param("state_value", ParamValue::String("1".into())),
            &seeded_ctx(),
        )
        .unwrap();

    let auc_tbl = find_table(&out, "Area Under the Curve");
    assert!(
        (cell_f64(auc_tbl, 0, 0) - 1.0).abs() < 1e-9,
        "perfect AUC != 1.0"
    );
    assert!(
        (cell_f64(auc_tbl, 1, 0) - 0.0).abs() < 1e-9,
        "inverse AUC != 0.0"
    );
    assert!(
        (cell_f64(auc_tbl, 2, 0) - 0.5).abs() < 1e-9,
        "ties AUC != 0.5"
    );

    let youden_tbl = find_table(&out, "Optimal Cutoff");
    assert!(
        (cell_f64(youden_tbl, 0, 3) - 1.0).abs() < 1e-9,
        "perfect Youden's J != 1.0"
    );

    // Pairwise DeLong test on realistic noisy predictors (good vs weak)
    let mut rng = StdRng::seed_from_u64(5050);
    let norm = Normal::new(0.0, 1.0).unwrap();
    let mut st2 = Vec::with_capacity(120);
    let mut good = Vec::with_capacity(120);
    let mut weak = Vec::with_capacity(120);
    for i in 0..120 {
        let pos = i >= 60;
        st2.push(if pos { 1.0 } else { 0.0 });
        good.push((if pos { 2.0 } else { 0.0 }) + norm.sample(&mut rng));
        weak.push((if pos { 0.2 } else { 0.0 }) + norm.sample(&mut rng));
    }
    let mut ds2 = make_numeric_dataset(
        "roc_delong",
        vec![("st", st2), ("good", good), ("weak", weak)],
    );
    let out2 = reg
        .run(
            "ml.roc_curve",
            &mut ds2,
            &ProcedureParams::new()
                .with_param(
                    "test_vars",
                    ParamValue::StringList(vec!["good".into(), "weak".into()]),
                )
                .with_param("state_var", ParamValue::String("st".into()))
                .with_param("state_value", ParamValue::String("1".into())),
            &seeded_ctx(),
        )
        .unwrap();
    let delong_tbl = find_table(&out2, "DeLong");
    let delong_p = cell_f64(delong_tbl, 0, 3);
    assert!(
        delong_p < 0.05,
        "Pairwise DeLong p expected < 0.05, got {delong_p}"
    );
}

// ===========================================================================
// 6. Decision Trees: CHAID, ExhaustiveCHAID, CRT, QUEST > 90% + CRT Regression
// ===========================================================================

#[test]
fn decision_trees_all_four_methods_and_regression() {
    let mut rng = StdRng::seed_from_u64(6060);
    let norm = Normal::new(0.0, 1.0).unwrap();
    let n = 120;
    let mut x1 = Vec::with_capacity(n);
    let mut x2 = Vec::with_capacity(n);
    let mut y_cls = Vec::with_capacity(n);
    let mut y_reg = Vec::with_capacity(n);
    for i in 0..n {
        let v1 = if i < n / 2 { -2.0 } else { 2.0 } + 0.4 * norm.sample(&mut rng);
        let v2 = norm.sample(&mut rng);
        x1.push(v1);
        x2.push(v2);
        y_cls.push(if v1 > 0.0 { "Yes" } else { "No" }.to_string());
        y_reg.push(if v1 > 0.0 { 10.0 } else { 0.0 } + 0.2 * norm.sample(&mut rng));
    }

    let reg = build_registry();
    for method in ["chaid", "exhaustive_chaid", "crt", "quest"] {
        let mut ds = make_mixed_dataset(
            "tree_cls",
            vec![
                ("x1", x1.clone(), MeasureLevel::Scale),
                ("x2", x2.clone(), MeasureLevel::Scale),
            ],
            vec![("y", y_cls.clone())],
        );
        let out = reg
            .run(
                "ml.decision_tree",
                &mut ds,
                &ProcedureParams::new()
                    .with_param("dependent_var", ParamValue::String("y".into()))
                    .with_param(
                        "independent_vars",
                        ParamValue::StringList(vec!["x1".into(), "x2".into()]),
                    )
                    .with_param("method", ParamValue::String(method.into()))
                    .with_param("save_node_id", ParamValue::Bool(true))
                    .with_param("save_predicted_value", ParamValue::Bool(true)),
                &seeded_ctx(),
            )
            .unwrap();
        let risk = find_table(&out, "Risk");
        let err = cell_f64(risk, 0, 0);
        assert!(err < 0.10, "Decision Tree ({method}) error {err} >= 0.10");
    }

    // CRT Regression
    let mut ds_r = make_numeric_dataset("tree_reg", vec![("x1", x1), ("x2", x2), ("y", y_reg)]);
    let out_r = reg
        .run(
            "ml.decision_tree",
            &mut ds_r,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("y".into()))
                .with_param(
                    "independent_vars",
                    ParamValue::StringList(vec!["x1".into(), "x2".into()]),
                )
                .with_param("method", ParamValue::String("crt".into()))
                .with_param("task", ParamValue::String("regression".into())),
            &seeded_ctx(),
        )
        .unwrap();
    let risk_r = find_table(&out_r, "Risk");
    let mse = cell_f64(risk_r, 0, 0);
    assert!(mse < 1.0, "CRT regression MSE {mse} >= 1.0");
}

// ===========================================================================
// 7. Neural Networks: MLP (non-linear XOR/circle > 85%) & RBF (> 85% + Importance)
// ===========================================================================

#[test]
fn neural_networks_mlp_nonlinear_and_rbf_importance() {
    let mut rng = StdRng::seed_from_u64(7070);
    let norm = Normal::new(0.0, 0.35).unwrap();
    let mut x1 = Vec::new();
    let mut x2 = Vec::new();
    let mut noise_feat = Vec::new();
    let mut y_xor = Vec::new();

    // 4-quadrant XOR pattern (200 cases)
    let quads = [
        (-2.0, -2.0, "0"),
        (2.0, 2.0, "0"),
        (-2.0, 2.0, "1"),
        (2.0, -2.0, "1"),
    ];
    for &(qx, qy, lbl) in &quads {
        for _ in 0..50 {
            x1.push(qx + norm.sample(&mut rng));
            x2.push(qy + norm.sample(&mut rng));
            noise_feat.push(norm.sample(&mut rng) * 3.0);
            y_xor.push(lbl.to_string());
        }
    }

    let reg = build_registry();

    // MLP on non-linear XOR
    let mut ds_mlp = make_mixed_dataset(
        "mlp_xor",
        vec![
            ("x1", x1.clone(), MeasureLevel::Scale),
            ("x2", x2.clone(), MeasureLevel::Scale),
        ],
        vec![("y", y_xor.clone())],
    );
    let out_mlp = reg
        .run(
            "ml.mlp",
            &mut ds_mlp,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("y".into()))
                .with_param(
                    "covariates",
                    ParamValue::StringList(vec!["x1".into(), "x2".into()]),
                )
                .with_param("hidden_units_1", ParamValue::Int(8))
                .with_param("hidden_activation", ParamValue::String("tanh".into()))
                .with_param("optimizer", ParamValue::String("adam".into()))
                .with_param("max_epochs", ParamValue::Int(300))
                .with_param("save_predicted", ParamValue::Bool(true)),
            &seeded_ctx(),
        )
        .unwrap();
    let ms_mlp = find_table(&out_mlp, "Model Summary");
    let test_acc_mlp = cell_f64(ms_mlp, 1, 2);
    assert!(
        test_acc_mlp > 85.0,
        "MLP XOR test accuracy {test_acc_mlp}% <= 85%"
    );

    // RBF on non-linear XOR + irrelevant noise feature -> > 85% & relevant features top importance
    let mut ds_rbf = make_mixed_dataset(
        "rbf_xor",
        vec![
            ("x1", x1, MeasureLevel::Scale),
            ("x2", x2, MeasureLevel::Scale),
            ("noise", noise_feat, MeasureLevel::Scale),
        ],
        vec![("y", y_xor)],
    );
    let out_rbf = reg
        .run(
            "ml.rbf",
            &mut ds_rbf,
            &ProcedureParams::new()
                .with_param("dependent_var", ParamValue::String("y".into()))
                .with_param(
                    "covariates",
                    ParamValue::StringList(vec!["x1".into(), "x2".into(), "noise".into()]),
                )
                .with_param("hidden_units", ParamValue::Int(8))
                .with_param("save_predicted", ParamValue::Bool(true)),
            &seeded_ctx(),
        )
        .unwrap();
    let ms_rbf = find_table(&out_rbf, "Model Summary");
    let test_acc_rbf = cell_f64(ms_rbf, 1, 2);
    assert!(
        test_acc_rbf > 85.0,
        "RBF XOR test accuracy {test_acc_rbf}% <= 85%"
    );

    let imp_rbf = find_table(&out_rbf, "Independent Variable Importance");
    let top_var = &imp_rbf.row_dimensions[0].categories[0].label;
    assert!(
        top_var == "x1" || top_var == "x2",
        "expected relevant feature (x1 or x2) at top of RBF importance, got {top_var}"
    );
}

// ===========================================================================
// 8. End-to-End SPSS Syntax Script Integration (`stat-syntax` + `stat-ml`)
// ===========================================================================

#[test]
fn spss_syntax_script_runs_all_ml_commands() {
    let mut session = SyntaxSession::new();
    stat_ml::register_all(&mut session.registry).unwrap();
    session.random_seed = Some(99);

    let script = r#"
DATA LIST FREE / x1 x2 x3 x4 grp (A4) status.
BEGIN DATA
1.0 1.1 5.0 5.1 A 0
1.2 0.9 5.2 4.9 A 0
0.8 1.3 4.8 5.3 A 0
1.1 1.0 5.1 5.0 A 0
0.9 1.2 4.9 5.2 A 0
1.3 0.8 5.3 4.8 A 0
1.0 1.0 5.0 5.0 A 0
1.2 1.1 5.1 5.2 A 0
0.9 0.8 4.9 4.7 A 0
1.1 1.2 5.2 5.1 A 0
5.0 5.1 1.0 1.1 B 1
5.2 4.9 1.2 0.9 B 1
4.8 5.3 0.8 1.3 B 1
5.1 5.0 1.1 1.0 B 1
4.9 5.2 0.9 1.2 B 1
5.3 4.8 1.3 0.8 B 1
5.0 5.0 1.0 1.0 B 1
5.1 5.2 1.2 1.1 B 1
4.9 4.7 0.9 0.8 B 1
5.2 5.1 1.1 1.2 B 1
END DATA.

FACTOR /VARIABLES=x1 x2 x3 x4 /EXTRACTION=PCA /ROTATION=VARIMAX.
QUICK CLUSTER x1 x2 /CRITERIA=CLUSTER(2) /SAVE=CLUSTER.
TWOSTEP CLUSTER /CONTINUOUS=x1 x2 /CATEGORICAL=grp /CRITERIA=BIC.
DISCRIMINANT /GROUPS=grp /VARIABLES=x1 x2 /CLASSIFY=LOO.
ROC x1 x3 BY status (1) /PLOT=CURVE.
TREE grp BY x1 x2 /METHOD=CRT.
MLP grp WITH x1 x2 /ARCHITECTURE=4.
"#;

    let res = execute_script(&mut session, script).unwrap();
    assert_eq!(res.failed, 0);
    assert_eq!(
        res.outputs.len(),
        7,
        "expected 7 procedure outputs from .sps script"
    );
    let ids: Vec<&str> = res
        .outputs
        .iter()
        .map(|o| o.procedure_id.as_str())
        .collect();
    assert_eq!(
        ids,
        vec![
            "ml.factor_analysis",
            "ml.kmeans",
            "ml.twostep_cluster",
            "ml.discriminant",
            "ml.roc_curve",
            "ml.decision_tree",
            "ml.mlp",
        ]
    );
}
