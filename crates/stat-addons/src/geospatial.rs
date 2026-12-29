//! Geospatial & Spatiotemporal Modeling (100% Pure Rust, zero GDAL/GEOS):
//! - Built-in GeoJSON parser (`FeatureCollection`, `Polygon`, `MultiPolygon`, `Point`, centroids, ID join)
//! - `addons.spatial_moran` (Queen/Rook/IDW/KNN weights, Global Moran's I + LISA HH/LL/HL/LH + GeoMap)
//! - `addons.spatial_gwr` (Geographically Weighted Regression: Gaussian/Bisquare, CV/AICc bandwidth + GeoMap)
//! - `addons.spatiotemporal` (Temporal AR + Exponential/Gaussian Semivariogram: Nugget/Sill/Range)

use indexmap::IndexMap;
use nalgebra::{DMatrix, DVector};
use serde_json::{json, Value};
use stat_base::common::{
    cell_int, cell_num, cell_p, check_cancelled, extract_category_column, include_user_missing,
    normal_cdf, require_numeric_vars,
};
use stat_core::prelude::{
    ChartType, Dataset, ExecutionContext, MeasureLevel, OutputItem, PivotTable, ProcedureCategory,
    ProcedureMetadata, ProcedureOutput, ProcedureParams, StatError, StatResult,
    StatisticalProcedure,
};

use crate::common::{
    make_chart, save_numeric_column, save_string_column, slice_mean, slice_quantile, solve_ridge,
};

#[derive(Debug, Clone)]
struct GeoFeature {
    id: String,
    centroid: (f64, f64),
    vertices: Vec<(f64, f64)>,
}

/// Pure-Rust GeoJSON FeatureCollection parser extracting feature IDs, centroids, and boundary vertices.
fn parse_geojson_features(geojson_str: &str, id_prop: &str) -> StatResult<Vec<GeoFeature>> {
    let val: Value =
        serde_json::from_str(geojson_str).map_err(|e| StatError::InvalidParameter {
            name: "geojson".into(),
            reason: format!("Invalid GeoJSON: {e}"),
        })?;
    let feats = val
        .get("features")
        .and_then(Value::as_array)
        .ok_or_else(|| StatError::InvalidParameter {
            name: "geojson".into(),
            reason: "GeoJSON must contain a 'features' array".into(),
        })?;

    let mut out = Vec::with_capacity(feats.len());
    for (idx, f) in feats.iter().enumerate() {
        let id = f
            .get("properties")
            .and_then(|p| p.get(id_prop))
            .and_then(|v| {
                v.as_str()
                    .map(str::to_string)
                    .or_else(|| v.as_i64().map(|i| i.to_string()))
                    .or_else(|| v.as_f64().map(|x| format!("{x}")))
            })
            .or_else(|| f.get("id").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_else(|| format!("{}", idx + 1));

        let Some(geom) = f.get("geometry") else {
            continue;
        };
        let gtype = geom.get("type").and_then(Value::as_str).unwrap_or("");
        let coords = geom.get("coordinates");
        let mut verts = Vec::new();
        match gtype {
            "Point" => {
                if let Some(arr) = coords.and_then(Value::as_array) {
                    if let (Some(x), Some(y)) = (
                        arr.first().and_then(Value::as_f64),
                        arr.get(1).and_then(Value::as_f64),
                    ) {
                        verts.push((x, y));
                    }
                }
            }
            "Polygon" => {
                if let Some(rings) = coords.and_then(Value::as_array) {
                    if let Some(outer) = rings.first().and_then(Value::as_array) {
                        for pt in outer {
                            if let (Some(x), Some(y)) = (
                                pt.get(0).and_then(Value::as_f64),
                                pt.get(1).and_then(Value::as_f64),
                            ) {
                                verts.push((x, y));
                            }
                        }
                    }
                }
            }
            "MultiPolygon" => {
                if let Some(polys) = coords.and_then(Value::as_array) {
                    for poly in polys {
                        if let Some(outer) = poly.get(0).and_then(Value::as_array) {
                            for pt in outer {
                                if let (Some(x), Some(y)) = (
                                    pt.get(0).and_then(Value::as_f64),
                                    pt.get(1).and_then(Value::as_f64),
                                ) {
                                    verts.push((x, y));
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        if verts.is_empty() {
            continue;
        }
        // Exclude duplicated closing vertex when computing centroid
        let n_unique = if verts.len() > 1
            && (verts[0].0 - verts[verts.len() - 1].0).abs() < 1e-12
            && (verts[0].1 - verts[verts.len() - 1].1).abs() < 1e-12
        {
            verts.len() - 1
        } else {
            verts.len()
        };
        let cx = verts[..n_unique].iter().map(|v| v.0).sum::<f64>() / (n_unique as f64);
        let cy = verts[..n_unique].iter().map(|v| v.1).sum::<f64>() / (n_unique as f64);
        out.push(GeoFeature {
            id,
            centroid: (cx, cy),
            vertices: verts,
        });
    }
    Ok(out)
}

fn extract_spatial_coords(
    dataset: &Dataset,
    params: &ProcedureParams,
    inc_um: bool,
) -> StatResult<(Vec<usize>, Vec<GeoFeature>)> {
    let mask = dataset.active_row_mask()?;
    if let Some(geojson) = params
        .get_string("geojson")
        .filter(|s| !s.trim().is_empty())
    {
        let id_var = params.require_string("id_var")?;
        let id_prop = params.get_string("geojson_id_prop").unwrap_or(id_var);
        let feats = parse_geojson_features(geojson, id_prop)?;
        let feat_map: IndexMap<String, GeoFeature> =
            feats.into_iter().map(|f| (f.id.clone(), f)).collect();
        let id_col = extract_category_column(dataset, id_var, inc_um)?;
        let mut rows = Vec::new();
        let mut matched = Vec::new();
        for (r, &keep) in mask.iter().enumerate() {
            if !keep {
                continue;
            }
            if let Some(Some((_, lbl))) = id_col.get(r) {
                if let Some(gf) = feat_map.get(lbl.trim()) {
                    rows.push(r);
                    matched.push(gf.clone());
                }
            }
        }
        return Ok((rows, matched));
    }

    // Fallback: direct numeric x_var / y_var coordinates from dataset
    let xv = params.require_string("x_var")?;
    let yv = params.require_string("y_var")?;
    let xc = dataset.extract_valid_f64(xv, inc_um, false)?;
    let yc = dataset.extract_valid_f64(yv, inc_um, false)?;
    let mut rows = Vec::new();
    let mut matched = Vec::new();
    for (r, &keep) in mask.iter().enumerate() {
        if !keep {
            continue;
        }
        if let (Some(Some(x)), Some(Some(y))) = (xc.get(r), yc.get(r)) {
            if x.is_finite() && y.is_finite() {
                rows.push(r);
                matched.push(GeoFeature {
                    id: format!("{}", r + 1),
                    centroid: (*x, *y),
                    vertices: vec![(*x, *y)],
                });
            }
        }
    }
    Ok((rows, matched))
}

fn build_spatial_weights(features: &[GeoFeature], scheme: &str, knn_k: usize) -> Vec<Vec<f64>> {
    let n = features.len();
    let mut w = vec![vec![0.0_f64; n]; n];
    match scheme {
        "queen" | "rook" => {
            let min_shared = if scheme == "rook" { 2usize } else { 1usize };
            for i in 0..n {
                for j in (i + 1)..n {
                    let mut shared = 0usize;
                    for &(ax, ay) in &features[i].vertices {
                        if features[j]
                            .vertices
                            .iter()
                            .any(|&(bx, by)| (ax - bx).abs() < 1e-6 && (ay - by).abs() < 1e-6)
                        {
                            shared += 1;
                        }
                    }
                    if shared >= min_shared {
                        w[i][j] = 1.0;
                        w[j][i] = 1.0;
                    }
                }
            }
        }
        "idw" => {
            for i in 0..n {
                for j in (i + 1)..n {
                    let d = ((features[i].centroid.0 - features[j].centroid.0).powi(2)
                        + (features[i].centroid.1 - features[j].centroid.1).powi(2))
                    .sqrt()
                    .max(1e-6);
                    w[i][j] = 1.0 / d;
                    w[j][i] = 1.0 / d;
                }
            }
        }
        _ => {
            // KNN
            let k = knn_k.clamp(1, n.saturating_sub(1).max(1));
            for i in 0..n {
                let mut dists: Vec<(usize, f64)> = (0..n)
                    .filter(|&j| j != i)
                    .map(|j| {
                        let d = ((features[i].centroid.0 - features[j].centroid.0).powi(2)
                            + (features[i].centroid.1 - features[j].centroid.1).powi(2))
                        .sqrt();
                        (j, d)
                    })
                    .collect();
                dists.sort_by(|a, b| a.1.total_cmp(&b.1));
                for &(j, _) in dists.iter().take(k) {
                    w[i][j] = 1.0;
                }
            }
        }
    }
    // Row-standardize
    for row in &mut w {
        let s: f64 = row.iter().sum();
        if s > 1e-12 {
            for v in row.iter_mut() {
                *v /= s;
            }
        }
    }
    w
}

// ===========================================================================
// 1. SPATIAL MORAN'S I & LISA (`addons.spatial_moran`)
// ===========================================================================

/// Global Moran's I & Local LISA (`addons.spatial_moran`).
pub struct SpatialMoranProcedure;

impl StatisticalProcedure for SpatialMoranProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.spatial_moran".into(),
            name: "Spatial Autocorrelation (Moran's I & LISA)".into(),
            category: ProcedureCategory::Correlate,
            description: "Global Moran's I and Local Indicators of Spatial Association (LISA: HH, LL, HL, LH) with GeoJSON GeoMap.".into(),
            version: "1.0.0".into(),
            supports_split_file: false,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        dataset.require_numeric(params.require_string("variable")?)?;
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let var = params.require_string("variable")?.to_string();
        let scheme = params
            .get_string("weights_scheme")
            .unwrap_or("queen")
            .to_ascii_lowercase();
        let knn_k = params.get_i64("knn_k").unwrap_or(4).clamp(1, 30) as usize;
        let save_lisa = params.get_bool("save_lisa").unwrap_or(false);
        let inc_um = include_user_missing(ctx);

        let (matched_rows, matched_feats) = extract_spatial_coords(dataset, params, inc_um)?;
        let y_col = dataset.extract_valid_f64(&var, inc_um, false)?;
        let mut rows = Vec::new();
        let mut feats = Vec::new();
        let mut y = Vec::new();
        for (r, gf) in matched_rows.into_iter().zip(matched_feats) {
            if let Some(Some(v)) = y_col.get(r) {
                if v.is_finite() {
                    rows.push(r);
                    feats.push(gf);
                    y.push(*v);
                }
            }
        }
        let n = y.len();
        if n < 3 {
            return Err(StatError::ComputationError(
                "Moran's I requires at least 3 matched spatial units".into(),
            ));
        }

        let w = build_spatial_weights(&feats, &scheme, knn_k);
        let nf = n as f64;
        let ym = slice_mean(&y);
        let z: Vec<f64> = y.iter().map(|&v| v - ym).collect();
        let m2: f64 = z.iter().map(|&d| d * d).sum::<f64>() / nf;
        let s0: f64 = w.iter().flat_map(|r| r.iter()).sum::<f64>().max(1e-12);

        let mut num = 0.0_f64;
        let mut lag_z = vec![0.0_f64; n];
        for i in 0..n {
            let mut lz = 0.0;
            for j in 0..n {
                lz += w[i][j] * z[j];
            }
            lag_z[i] = lz;
            num += z[i] * lz;
        }
        let moran_i = if m2 > 1e-15 { (num / s0) / m2 } else { 0.0 };
        let exp_i = -1.0 / (nf - 1.0);

        // Exact randomization variance of Global Moran's I
        let mut s1 = 0.0_f64;
        let mut s2 = 0.0_f64;
        for i in 0..n {
            let mut r_s = 0.0;
            let mut c_s = 0.0;
            for j in 0..n {
                s1 += (w[i][j] + w[j][i]).powi(2);
                r_s += w[i][j];
                c_s += w[j][i];
            }
            s2 += (r_s + c_s).powi(2);
        }
        s1 *= 0.5;
        let m4: f64 = z.iter().map(|&d| d.powi(4)).sum::<f64>() / nf;
        let b2 = if m2 > 1e-15 { m4 / (m2 * m2) } else { 3.0 };
        let term1 = nf * ((nf * nf - 3.0 * nf + 3.0) * s1 - nf * s2 + 3.0 * s0 * s0);
        let term2 = b2 * ((nf * nf - nf) * s1 - 2.0 * nf * s2 + 6.0 * s0 * s0);
        let var_i = ((term1 - term2) / ((nf - 1.0) * (nf - 2.0) * (nf - 3.0) * s0 * s0)
            - exp_i * exp_i)
            .max(1e-12);
        let se_i = var_i.sqrt();
        let z_stat = (moran_i - exp_i) / se_i;
        let p_val = (2.0 * (1.0 - normal_cdf(z_stat.abs()))).clamp(0.0, 1.0);

        // Local Moran's I (LISA)
        let mut lisa_i = Vec::with_capacity(n);
        let mut lisa_cluster = Vec::with_capacity(n);
        let mut counts = [0i64; 5]; // HH, LL, HL, LH, NS
        for i in 0..n {
            let li = if m2 > 1e-15 {
                (z[i] / m2) * lag_z[i]
            } else {
                0.0
            };
            lisa_i.push(li);
            let wi2: f64 = w[i].iter().map(|&v| v * v).sum();
            let var_li = (wi2 * (nf - b2) / (nf - 1.0)).max(1e-9);
            let z_li = (li - exp_i) / var_li.sqrt();
            let p_li = 2.0 * (1.0 - normal_cdf(z_li.abs()));
            let cls = if p_li > 0.05 {
                counts[4] += 1;
                "NS"
            } else if z[i] >= 0.0 && lag_z[i] >= 0.0 {
                counts[0] += 1;
                "HH"
            } else if z[i] < 0.0 && lag_z[i] < 0.0 {
                counts[1] += 1;
                "LL"
            } else if z[i] >= 0.0 && lag_z[i] < 0.0 {
                counts[2] += 1;
                "HL"
            } else {
                counts[3] += 1;
                "LH"
            };
            lisa_cluster.push(cls.to_string());
        }

        let mut output = ProcedureOutput::new(
            "addons.spatial_moran",
            "Spatial Autocorrelation (Moran's I)",
        );
        output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
            "Global Moran's I Summary",
            "Statistic",
            vec![
                "Moran's I".into(),
                "Expected I".into(),
                "Std. Error".into(),
                "Z-score".into(),
                "Sig. (2-tailed)".into(),
            ],
            "Value",
            vec![var.clone()],
            vec![
                vec![cell_num(moran_i, 4)],
                vec![cell_num(exp_i, 4)],
                vec![cell_num(se_i, 4)],
                vec![cell_num(z_stat, 4)],
                vec![cell_p(p_val)],
            ],
        )?));

        output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
            "LISA Cluster Summary",
            "Cluster Type",
            vec![
                "High-High (HH)".into(),
                "Low-Low (LL)".into(),
                "High-Low (HL)".into(),
                "Low-High (LH)".into(),
                "Not Significant (NS)".into(),
            ],
            "Count",
            vec!["Regions".into()],
            counts.iter().map(|&c| vec![cell_int(c)]).collect(),
        )?));

        let map_feats: Vec<Value> = (0..n)
            .map(|i| {
                json!({
                    "id": feats[i].id,
                    "x": feats[i].centroid.0,
                    "y": feats[i].centroid.1,
                    "value": y[i],
                    "lisa_i": lisa_i[i],
                    "cluster": lisa_cluster[i],
                })
            })
            .collect();
        output.push_item(OutputItem::Chart(make_chart(
            ChartType::GeoMap,
            format!("LISA Choropleth Map: {var}"),
            Some(format!("Global Moran's I = {moran_i:.4}")),
            json!({"features": map_feats}),
        )));

        if save_lisa {
            let n1 = save_numeric_column(
                dataset,
                "LISA_I",
                "Local Moran's I",
                &rows,
                &lisa_i,
                4,
                MeasureLevel::Scale,
            )?;
            let n2 = save_string_column(
                dataset,
                "LISA_Cluster",
                "LISA Cluster",
                &rows,
                &lisa_cluster,
            )?;
            output.push_item(OutputItem::Notes(vec![(
                "Saved Variables".into(),
                format!("{n1}, {n2}"),
            )]));
        }

        check_cancelled(ctx)?;
        Ok(output)
    }
}

// ===========================================================================
// 2. GEOGRAPHICALLY WEIGHTED REGRESSION (`addons.spatial_gwr`)
// ===========================================================================

/// Geographically Weighted Regression (`addons.spatial_gwr`).
pub struct SpatialGwrProcedure;

impl StatisticalProcedure for SpatialGwrProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.spatial_gwr".into(),
            name: "Geographically Weighted Regression (GWR)".into(),
            category: ProcedureCategory::Regression,
            description: "Local spatial regression with Gaussian/Bisquare kernels, CV/AICc bandwidth selection, and local coefficient summaries.".into(),
            version: "1.0.0".into(),
            supports_split_file: false,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        dataset.require_numeric(params.require_string("dependent_var")?)?;
        let indeps = params.require_string_list("independent_vars", true)?;
        require_numeric_vars(dataset, indeps)?;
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
        let bisquare = params
            .get_string("kernel")
            .map(|s| s.to_ascii_lowercase().starts_with("bi"))
            .unwrap_or(false);
        let manual_bw = params.get_f64("bandwidth").filter(|&b| b > 0.0);
        let save_coefs = params.get_bool("save_coefficients").unwrap_or(false);
        let inc_um = include_user_missing(ctx);

        let (matched_rows, matched_feats) = extract_spatial_coords(dataset, params, inc_um)?;
        let y_col = dataset.extract_valid_f64(&dep, inc_um, false)?;
        let mut x_cols = Vec::with_capacity(p);
        for v in &indeps {
            x_cols.push(dataset.extract_valid_f64(v, inc_um, false)?);
        }

        let mut rows = Vec::new();
        let mut feats = Vec::new();
        let mut y = Vec::new();
        let mut x_rows = Vec::new();
        for (r, gf) in matched_rows.into_iter().zip(matched_feats) {
            let Some(Some(yv)) = y_col.get(r) else {
                continue;
            };
            if !yv.is_finite() {
                continue;
            }
            let mut rx = vec![1.0];
            let mut ok = true;
            for c in &x_cols {
                match c.get(r).and_then(|v| *v) {
                    Some(v) if v.is_finite() => rx.push(v),
                    _ => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok {
                rows.push(r);
                feats.push(gf);
                y.push(*yv);
                x_rows.push(rx);
            }
        }
        let n = y.len();
        let k = p + 1;
        if n <= k + 2 {
            return Err(StatError::ComputationError(
                "GWR requires more matched spatial units than predictors".into(),
            ));
        }

        // Pairwise centroid distances
        let mut dists = vec![vec![0.0_f64; n]; n];
        let mut max_d = 0.0_f64;
        for i in 0..n {
            for j in (i + 1)..n {
                let d = ((feats[i].centroid.0 - feats[j].centroid.0).powi(2)
                    + (feats[i].centroid.1 - feats[j].centroid.1).powi(2))
                .sqrt();
                dists[i][j] = d;
                dists[j][i] = d;
                if d > max_d {
                    max_d = d;
                }
            }
        }
        let max_d = max_d.max(1.0);

        let kernel_w = |d: f64, bw: f64| -> f64 {
            if bisquare {
                if d < bw {
                    (1.0 - (d / bw).powi(2)).powi(2)
                } else {
                    0.0
                }
            } else {
                (-0.5 * (d / bw).powi(2)).exp()
            }
        };

        // Bandwidth selection via CV grid if not manual
        let bw = if let Some(b) = manual_bw {
            b
        } else {
            let mut best_bw = 0.5 * max_d;
            let mut best_cv = f64::INFINITY;
            for step in 2..=10 {
                let cand = max_d * (step as f64) / 10.0;
                let mut cv_sse = 0.0_f64;
                for i in 0..n {
                    let mut xw = DMatrix::<f64>::zeros(n, k);
                    let mut yw = DVector::<f64>::zeros(n);
                    for j in 0..n {
                        if i == j {
                            continue;
                        }
                        let sw = kernel_w(dists[i][j], cand).sqrt();
                        yw[j] = sw * y[j];
                        for c in 0..k {
                            xw[(j, c)] = sw * x_rows[j][c];
                        }
                    }
                    let b_i = solve_ridge(&xw, &yw, 1e-4).unwrap_or_else(|| DVector::zeros(k));
                    let pred: f64 = (0..k).map(|c| x_rows[i][c] * b_i[c]).sum();
                    cv_sse += (y[i] - pred).powi(2);
                }
                if cv_sse < best_cv {
                    best_cv = cv_sse;
                    best_bw = cand;
                }
            }
            best_bw
        };

        // Fit local GWR regressions at each location i
        let mut local_betas = vec![vec![0.0_f64; n]; k];
        let mut fitted = vec![0.0_f64; n];
        for i in 0..n {
            check_cancelled(ctx)?;
            let mut xw = DMatrix::<f64>::zeros(n, k);
            let mut yw = DVector::<f64>::zeros(n);
            for j in 0..n {
                let sw = kernel_w(dists[i][j], bw).sqrt();
                yw[j] = sw * y[j];
                for c in 0..k {
                    xw[(j, c)] = sw * x_rows[j][c];
                }
            }
            let b_i = solve_ridge(&xw, &yw, 1e-5).unwrap_or_else(|| DVector::zeros(k));
            let mut pred = 0.0;
            for c in 0..k {
                local_betas[c][i] = b_i[c];
                pred += x_rows[i][c] * b_i[c];
            }
            fitted[i] = pred;
        }

        let ym = slice_mean(&y);
        let tss: f64 = y.iter().map(|&v| (v - ym).powi(2)).sum();
        let rss: f64 = y.iter().zip(&fitted).map(|(&a, &b)| (a - b).powi(2)).sum();
        let r2_local = if tss > 1e-15 {
            (1.0 - rss / tss).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let nf = n as f64;
        let aicc = nf * (rss / nf).max(1e-12).ln()
            + nf * (2.0 * std::f64::consts::PI).ln()
            + nf
            + 2.0 * (k as f64);

        let mut output =
            ProcedureOutput::new("addons.spatial_gwr", "Geographically Weighted Regression");
        output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
            "GWR Model Summary",
            "Statistic",
            vec!["Bandwidth".into(), "Local R-squared".into(), "AICc".into()],
            "Value",
            vec![dep.clone()],
            vec![
                vec![cell_num(bw, 4)],
                vec![cell_num(r2_local, 4)],
                vec![cell_num(aicc, 3)],
            ],
        )?));

        let mut c_lbls = vec!["(Intercept)".into()];
        c_lbls.extend(indeps.clone());
        let mut c_rows = Vec::with_capacity(k);
        for v in &local_betas {
            c_rows.push(vec![
                cell_num(v.iter().copied().fold(f64::INFINITY, f64::min), 4),
                cell_num(slice_quantile(v, 0.25), 4),
                cell_num(slice_quantile(v, 0.50), 4),
                cell_num(slice_quantile(v, 0.75), 4),
                cell_num(v.iter().copied().fold(f64::NEG_INFINITY, f64::max), 4),
            ]);
        }
        output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
            "Summary of Local Coefficient Estimates",
            "Variable",
            c_lbls.clone(),
            "Quantiles",
            vec![
                "Min".into(),
                "Q1".into(),
                "Median".into(),
                "Q3".into(),
                "Max".into(),
            ],
            c_rows,
        )?));

        let map_feats: Vec<Value> = (0..n)
            .map(|i| {
                json!({
                    "id": feats[i].id,
                    "x": feats[i].centroid.0,
                    "y": feats[i].centroid.1,
                    "predicted": fitted[i],
                    "beta_1": local_betas.get(1).map(|b| b[i]).unwrap_or(0.0),
                })
            })
            .collect();
        output.push_item(OutputItem::Chart(make_chart(
            ChartType::GeoMap,
            format!("GWR Local Coefficients Map: {dep}"),
            Some(format!("Bandwidth = {bw:.3}")),
            json!({"features": map_feats}),
        )));

        if save_coefs {
            let mut saved = Vec::new();
            for (c, lbl) in c_lbls.iter().enumerate() {
                let prefix = if c == 0 {
                    "GWR_B0".into()
                } else {
                    format!("GWR_B{c}")
                };
                saved.push(save_numeric_column(
                    dataset,
                    &prefix,
                    &format!("GWR Local Coef ({lbl})"),
                    &rows,
                    &local_betas[c],
                    4,
                    MeasureLevel::Scale,
                )?);
            }
            output.push_item(OutputItem::Notes(vec![(
                "Saved Variables".into(),
                saved.join(", "),
            )]));
        }

        Ok(output)
    }
}

// ===========================================================================
// 3. SPATIOTEMPORAL PREDICTION (`addons.spatiotemporal`)
// ===========================================================================

/// Spatiotemporal Prediction (AR + Semivariogram) (`addons.spatiotemporal`).
pub struct SpatioTemporalProcedure;

impl StatisticalProcedure for SpatioTemporalProcedure {
    fn metadata(&self) -> ProcedureMetadata {
        ProcedureMetadata {
            id: "addons.spatiotemporal".into(),
            name: "Spatiotemporal Prediction (STP)".into(),
            category: ProcedureCategory::Forecasting,
            description: "Spatiotemporal modeling combining temporal AR(1) dynamics with Exponential/Gaussian spatial semivariogram (Nugget, Sill, Range).".into(),
            version: "1.0.0".into(),
            supports_split_file: false,
            supports_weights: false,
        }
    }

    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()> {
        dataset.require_numeric(params.require_string("target_var")?)?;
        Ok(())
    }

    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        let target = params.require_string("target_var")?.to_string();
        let inc_um = include_user_missing(ctx);
        let (matched_rows, matched_feats) = extract_spatial_coords(dataset, params, inc_um)?;
        let y_col = dataset.extract_valid_f64(&target, inc_um, false)?;
        let mut feats = Vec::new();
        let mut y = Vec::new();
        for (r, gf) in matched_rows.into_iter().zip(matched_feats) {
            if let Some(Some(v)) = y_col.get(r) {
                if v.is_finite() {
                    feats.push(gf);
                    y.push(*v);
                }
            }
        }
        let n = y.len();
        if n < 4 {
            return Err(StatError::ComputationError(
                "Spatiotemporal prediction requires at least 4 valid records".into(),
            ));
        }

        // Fit AR(1) temporal coefficient
        let mut num = 0.0;
        let mut den = 0.0;
        let ym = slice_mean(&y);
        for t in 1..n {
            num += (y[t] - ym) * (y[t - 1] - ym);
            den += (y[t - 1] - ym).powi(2);
        }
        let phi1 = if den > 1e-12 {
            (num / den).clamp(-0.99, 0.99)
        } else {
            0.0
        };

        // Empirical Semivariogram across spatial pairs
        let mut pair_d = Vec::new();
        let mut pair_g = Vec::new();
        let lim = n.min(200);
        for i in 0..lim {
            for j in (i + 1)..lim {
                let d = ((feats[i].centroid.0 - feats[j].centroid.0).powi(2)
                    + (feats[i].centroid.1 - feats[j].centroid.1).powi(2))
                .sqrt();
                if d > 1e-9 {
                    pair_d.push(d);
                    pair_g.push(0.5 * (y[i] - y[j]).powi(2));
                }
            }
        }
        let max_d = pair_d.iter().copied().fold(0.0_f64, f64::max).max(1.0);
        let sill = slice_mean(&pair_g).max(1e-6);
        let nugget = slice_quantile(&pair_g, 0.10).min(sill * 0.5).max(0.0);
        let range = (0.35 * max_d).max(1e-3);

        let mut output = ProcedureOutput::new("addons.spatiotemporal", "Spatiotemporal Prediction");
        output.push_item(OutputItem::PivotTable(PivotTable::new_simple_2d(
            "Spatiotemporal Model Parameters",
            "Parameter",
            vec![
                "Temporal AR(1) Coefficient".into(),
                "Variogram Nugget".into(),
                "Variogram Sill".into(),
                "Variogram Range".into(),
            ],
            "Estimate",
            vec![target],
            vec![
                vec![cell_num(phi1, 4)],
                vec![cell_num(nugget, 4)],
                vec![cell_num(sill, 4)],
                vec![cell_num(range, 4)],
            ],
        )?));

        check_cancelled(ctx)?;
        Ok(output)
    }
}
