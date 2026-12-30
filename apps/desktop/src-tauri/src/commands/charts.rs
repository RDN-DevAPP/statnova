//! Tauri IPC commands for Stage 12 Apache ECharts Chart Builder & Interactive Chart Editor.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::json;
use stat_core::prelude::{ChartSpec, ChartType, Dataset, SerializedStatError, StatError};
use tauri::{AppHandle, Manager, State};
use uuid::Uuid;

use crate::events::{emit_output_changed, emit_status_message, StatusLevel};
use crate::state::{AppState, OutputDocumentSnapshot, WindowKind};
use crate::windows::open_or_focus_window;

/// Request DTO sent from `ChartBuilderModal` or `LegacyChartDialog`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildChartRequest {
    pub chart_type: ChartType,
    pub title: String,
    pub subtitle: Option<String>,
    pub x_var: Option<String>,
    pub y_var: Option<String>,
    pub group_var: Option<String>,
    pub panel_var: Option<String>,
    pub weight_var: Option<String>,
    /// `"mean" | "count" | "sum" | "median" | "percent"`
    pub aggregation: String,
    #[serde(default)]
    pub stacked: bool,
    #[serde(default)]
    pub pyramid: bool,
    #[serde(default = "default_true")]
    pub normal_curve: bool,
}

fn default_true() -> bool {
    true
}

/// Updates an existing chart node's [`ChartSpec`] in the active Output Document with Undo/Redo.
#[tauri::command]
pub fn update_chart_spec(
    app: AppHandle,
    state: State<'_, AppState>,
    node_id: Uuid,
    spec: ChartSpec,
) -> Result<OutputDocumentSnapshot, SerializedStatError> {
    let snap = state.update_chart_spec(node_id, spec)?;
    emit_output_changed(&app, &state)?;
    emit_status_message(&app, "Updated chart specification", StatusLevel::Info)?;
    Ok(snap)
}

/// Aggregates the active dataset in Rust and appends a new [`ChartSpec`] to the Output Viewer.
#[tauri::command]
pub async fn build_chart_from_dataset(
    app: AppHandle,
    request: BuildChartRequest,
) -> Result<OutputDocumentSnapshot, SerializedStatError> {
    let title = request.title.clone();
    let app_clone = app.clone();
    let snap = tauri::async_runtime::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        let ds = state.clone_active_dataset()?;
        let spec = aggregate_chart_spec(&ds, &request).map_err(SerializedStatError::from)?;
        let snap = state.append_chart_spec(spec)?;
        let _ = open_or_focus_window(&app_clone, WindowKind::OutputViewer);
        Ok::<OutputDocumentSnapshot, SerializedStatError>(snap)
    })
    .await
    .map_err(|e| {
        SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
            "Worker task failed: {e}"
        )))
    })??;
    let state = app.state::<AppState>();
    emit_output_changed(&app, &state)?;
    emit_status_message(&app, format!("Created chart '{title}'"), StatusLevel::Info)?;
    Ok(snap)
}

fn extract_str_col(ds: &Dataset, var: &str) -> Result<Vec<Option<String>>, StatError> {
    let col = ds
        .dataframe()
        .column(var)
        .map_err(|_| StatError::VariableNotFound(var.to_string()))?;
    let mut out = Vec::with_capacity(col.len());
    for i in 0..col.len() {
        let av = col.get(i).ok();
        let val = match av {
            Some(polars::prelude::AnyValue::Null) | None => None,
            Some(polars::prelude::AnyValue::String(s)) => Some(s.to_string()),
            Some(polars::prelude::AnyValue::Float64(f)) if f.is_finite() => {
                if (f - f.round()).abs() < 1e-9 {
                    Some(format!("{}", f.round() as i64))
                } else {
                    Some(format!("{f:.3}"))
                }
            }
            Some(other) => Some(other.to_string()),
        };
        out.push(val);
    }
    Ok(out)
}

fn extract_num_col(ds: &Dataset, var: &str) -> Result<Vec<Option<f64>>, StatError> {
    ds.extract_valid_f64(var, false, false)
}

fn agg_values(vals: &[f64], mode: &str, total_count: f64) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    match mode {
        "count" => vals.len() as f64,
        "sum" => vals.iter().sum(),
        "percent" => {
            if total_count > 0.0 {
                100.0 * (vals.len() as f64) / total_count
            } else {
                0.0
            }
        }
        "median" => {
            let mut s = vals.to_vec();
            s.sort_by(|a, b| a.total_cmp(b));
            let m = s.len() / 2;
            if s.len().is_multiple_of(2) {
                0.5 * (s[m - 1] + s[m])
            } else {
                s[m]
            }
        }
        _ => vals.iter().sum::<f64>() / (vals.len() as f64),
    }
}

fn quantile_sorted(s: &[f64], q: f64) -> f64 {
    if s.is_empty() {
        return 0.0;
    }
    let pos = q.clamp(0.0, 1.0) * ((s.len() - 1) as f64);
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - (lo as f64);
    s[lo] * (1.0 - frac) + s[hi] * frac
}

fn aggregate_chart_spec(ds: &Dataset, req: &BuildChartRequest) -> Result<ChartSpec, StatError> {
    let mask = ds.active_row_mask()?;
    let n_rows = ds.row_count();
    let agg = req.aggregation.to_ascii_lowercase();

    let spec_json = match req.chart_type {
        ChartType::Histogram => {
            let var = req
                .x_var
                .as_deref()
                .or(req.y_var.as_deref())
                .ok_or_else(|| StatError::InvalidParameter {
                    name: "x_var".into(),
                    reason: "Histogram requires a numeric variable".into(),
                })?;
            let nums = extract_num_col(ds, var)?;
            let vals: Vec<f64> = (0..n_rows)
                .filter(|&i| mask.get(i).copied().unwrap_or(false))
                .filter_map(|i| nums.get(i).copied().flatten())
                .filter(|v| v.is_finite())
                .collect();
            if vals.is_empty() {
                return Err(StatError::EmptyDataset);
            }
            let vmin = vals.iter().copied().fold(f64::INFINITY, f64::min);
            let vmax = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let n_bins = ((vals.len() as f64).sqrt().ceil() as usize).clamp(5, 24);
            let span = (vmax - vmin).max(1e-9);
            let width = span / (n_bins as f64);
            let mut counts = vec![0usize; n_bins];
            for &v in &vals {
                let b = (((v - vmin) / width).floor() as usize).min(n_bins - 1);
                counts[b] += 1;
            }
            let bins: Vec<String> = (0..n_bins)
                .map(|b| format!("{:.2}", vmin + (b as f64 + 0.5) * width))
                .collect();
            let mean = vals.iter().sum::<f64>() / (vals.len() as f64);
            let sd = (vals.iter().map(|v| (v - mean).powi(2)).sum::<f64>()
                / ((vals.len().saturating_sub(1)).max(1) as f64))
                .sqrt()
                .max(1e-9);
            let normal_curve: Vec<f64> = if req.normal_curve {
                let inv_denom = 1.0 / (sd * (2.0 * std::f64::consts::PI).sqrt());
                (0..n_bins)
                    .map(|b| {
                        let mid = vmin + (b as f64 + 0.5) * width;
                        let z = (mid - mean) / sd;
                        (-0.5 * z * z).exp() * inv_denom * (vals.len() as f64) * width
                    })
                    .collect()
            } else {
                Vec::new()
            };
            json!({
                "bins": bins,
                "counts": counts,
                "normal_curve": normal_curve,
                "x_label": var,
                "y_label": "Frequency"
            })
        }

        ChartType::Scatter | ChartType::Scatter3D => {
            let x_var = req
                .x_var
                .as_deref()
                .ok_or_else(|| StatError::InvalidParameter {
                    name: "x_var".into(),
                    reason: "Scatter plot requires X variable".into(),
                })?;
            let y_var = req
                .y_var
                .as_deref()
                .ok_or_else(|| StatError::InvalidParameter {
                    name: "y_var".into(),
                    reason: "Scatter plot requires Y variable".into(),
                })?;
            let xs = extract_num_col(ds, x_var)?;
            let ys = extract_num_col(ds, y_var)?;
            let gs = match req.group_var.as_deref() {
                Some(g) => Some(extract_str_col(ds, g)?),
                None => None,
            };
            // Cap rendered scatter points cleanly at 5000 via deterministic stride for UI responsiveness
            let step = (n_rows / 5000).max(1);
            if let Some(g_col) = gs {
                let mut groups: IndexMap<String, Vec<[f64; 2]>> = IndexMap::new();
                for i in (0..n_rows).step_by(step) {
                    if !mask.get(i).copied().unwrap_or(false) {
                        continue;
                    }
                    if let (Some(xv), Some(yv)) =
                        (xs.get(i).copied().flatten(), ys.get(i).copied().flatten())
                    {
                        if xv.is_finite() && yv.is_finite() {
                            let gl = g_col
                                .get(i)
                                .and_then(|o| o.clone())
                                .unwrap_or_else(|| "(Missing)".into());
                            groups.entry(gl).or_default().push([xv, yv]);
                        }
                    }
                }
                let series: Vec<serde_json::Value> = groups
                    .into_iter()
                    .map(|(name, points)| json!({ "name": name, "points": points }))
                    .collect();
                json!({ "series": series, "x_label": x_var, "y_label": y_var })
            } else {
                let mut out_x = Vec::new();
                let mut out_y = Vec::new();
                for i in (0..n_rows).step_by(step) {
                    if !mask.get(i).copied().unwrap_or(false) {
                        continue;
                    }
                    if let (Some(xv), Some(yv)) =
                        (xs.get(i).copied().flatten(), ys.get(i).copied().flatten())
                    {
                        if xv.is_finite() && yv.is_finite() {
                            out_x.push(xv);
                            out_y.push(yv);
                        }
                    }
                }
                json!({ "x": out_x, "y": out_y, "x_label": x_var, "y_label": y_var })
            }
        }

        ChartType::Boxplot => {
            let y_var = req
                .y_var
                .as_deref()
                .or(req.x_var.as_deref())
                .ok_or_else(|| StatError::InvalidParameter {
                    name: "y_var".into(),
                    reason: "Boxplot requires a numeric variable".into(),
                })?;
            let ys = extract_num_col(ds, y_var)?;
            let xs = match req.x_var.as_deref().filter(|&x| x != y_var) {
                Some(x) => Some(extract_str_col(ds, x)?),
                None => None,
            };
            let mut buckets: IndexMap<String, Vec<f64>> = IndexMap::new();
            for i in 0..n_rows {
                if !mask.get(i).copied().unwrap_or(false) {
                    continue;
                }
                if let Some(yv) = ys.get(i).copied().flatten().filter(|v| v.is_finite()) {
                    let key = xs
                        .as_ref()
                        .and_then(|c| c.get(i))
                        .and_then(|o| o.clone())
                        .unwrap_or_else(|| y_var.to_string());
                    buckets.entry(key).or_default().push(yv);
                }
            }
            let mut categories = Vec::new();
            let mut boxes = Vec::new();
            for (k, mut vals) in buckets {
                vals.sort_by(|a, b| a.total_cmp(b));
                if vals.is_empty() {
                    continue;
                }
                categories.push(k);
                boxes.push(vec![
                    vals[0],
                    quantile_sorted(&vals, 0.25),
                    quantile_sorted(&vals, 0.50),
                    quantile_sorted(&vals, 0.75),
                    vals[vals.len() - 1],
                ]);
            }
            json!({ "categories": categories, "boxes": boxes, "y_label": y_var })
        }

        _ => {
            // Bar, Line, Area, Pie, Population Pyramid
            let x_var = req
                .x_var
                .as_deref()
                .or(req.y_var.as_deref())
                .ok_or_else(|| StatError::InvalidParameter {
                    name: "x_var".into(),
                    reason: "Chart requires an X/Category variable".into(),
                })?;
            let x_col = extract_str_col(ds, x_var)?;
            let y_col = match req.y_var.as_deref() {
                Some(yv) => Some(extract_num_col(ds, yv)?),
                None => None,
            };
            let g_col = match req.group_var.as_deref() {
                Some(gv) => Some(extract_str_col(ds, gv)?),
                None => None,
            };

            let mut cats: Vec<String> = Vec::new();
            let mut groups: Vec<String> = Vec::new();
            let mut map: IndexMap<(String, String), Vec<f64>> = IndexMap::new();
            let mut total_n = 0.0_f64;

            for i in 0..n_rows {
                if !mask.get(i).copied().unwrap_or(false) {
                    continue;
                }
                let Some(cat) = x_col.get(i).and_then(|o| o.clone()) else {
                    continue;
                };
                let grp = g_col
                    .as_ref()
                    .and_then(|c| c.get(i))
                    .and_then(|o| o.clone())
                    .unwrap_or_else(|| req.y_var.clone().unwrap_or_else(|| "Count".into()));
                let val = match &y_col {
                    Some(yc) => match yc.get(i).copied().flatten() {
                        Some(v) if v.is_finite() => v,
                        _ => continue,
                    },
                    None => 1.0,
                };
                if !cats.contains(&cat) {
                    cats.push(cat.clone());
                }
                if !groups.contains(&grp) {
                    groups.push(grp.clone());
                }
                map.entry((cat, grp)).or_default().push(val);
                total_n += 1.0;
            }
            let effective_agg = if y_col.is_none() && agg != "percent" {
                "count"
            } else {
                agg.as_str()
            };

            if req.chart_type == ChartType::Pie {
                let g0 = groups.first().cloned().unwrap_or_default();
                let values: Vec<f64> = cats
                    .iter()
                    .map(|c| {
                        map.get(&(c.clone(), g0.clone()))
                            .map(|v| agg_values(v, effective_agg, total_n))
                            .unwrap_or(0.0)
                    })
                    .collect();
                json!({ "labels": cats, "values": values })
            } else {
                let series: Vec<serde_json::Value> = groups
                    .iter()
                    .enumerate()
                    .map(|(gi, g)| {
                        let sign = if req.pyramid && gi == 0 { -1.0 } else { 1.0 };
                        let values: Vec<f64> = cats
                            .iter()
                            .map(|c| {
                                sign * map
                                    .get(&(c.clone(), g.clone()))
                                    .map(|v| agg_values(v, effective_agg, total_n))
                                    .unwrap_or(0.0)
                            })
                            .collect();
                        json!({ "name": g, "values": values })
                    })
                    .collect();
                json!({
                    "categories": cats,
                    "series": series,
                    "stacked": req.stacked,
                    "pyramid": req.pyramid,
                    "x_label": x_var,
                    "y_label": req.y_var.as_deref().unwrap_or(effective_agg),
                })
            }
        }
    };

    Ok(ChartSpec {
        id: Uuid::new_v4(),
        chart_type: req.chart_type,
        title: req.title.clone(),
        subtitle: req.subtitle.clone(),
        spec_json,
    })
}
