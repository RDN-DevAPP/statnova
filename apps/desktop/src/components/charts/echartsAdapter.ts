import * as echarts from "echarts";
import type { ChartSpec } from "../../types/ipc";

export type ChartPaletteId =
  | "spss_classic"
  | "apa_grayscale"
  | "academic_blue"
  | "colorblind_safe";

export type FitLineKind = "none" | "linear" | "quadratic" | "loess";

export interface ChartAnnotation {
  text: string;
  x: number;
  y: number;
}

export interface ChartEditorConfig {
  palette?: ChartPaletteId;
  xLabel?: string;
  yLabel?: string;
  xScale?: "value" | "log";
  yScale?: "value" | "log";
  xMin?: number | null;
  xMax?: number | null;
  yMin?: number | null;
  yMax?: number | null;
  legendPosition?: "top" | "bottom" | "right" | "none";
  fitLine?: FitLineKind;
  annotations?: ChartAnnotation[];
  rendered_svg?: string;
  rendered_png_data_url?: string;
}

export const CHART_PALETTES: Record<ChartPaletteId, string[]> = {
  spss_classic: [
    "#0F4C81",
    "#0F766E",
    "#D97706",
    "#DC2626",
    "#7C3AED",
    "#2563EB",
    "#059669",
    "#DB2777",
  ],
  apa_grayscale: ["#111827", "#4B5563", "#9CA3AF", "#374151", "#6B7280", "#D1D5DB"],
  academic_blue: ["#1E3A8A", "#2563EB", "#0284C7", "#60A5FA", "#0EA5E9", "#38BDF8"],
  colorblind_safe: [
    "#0072B2",
    "#E69F00",
    "#009E73",
    "#CC79A7",
    "#56B4E9",
    "#D55E00",
    "#F0E442",
    "#000000",
  ],
};

function asObj(v: unknown): Record<string, unknown> {
  return v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>) : {};
}

function asNumArr(v: unknown): number[] {
  if (!Array.isArray(v)) return [];
  return v.map((x) => Number(x)).filter((n) => Number.isFinite(n));
}

function asStrArr(v: unknown): string[] {
  if (!Array.isArray(v)) return [];
  return v.map((x) => String(x));
}

function computeFitLine(points: [number, number][], kind: FitLineKind): [number, number][] {
  if (kind === "none" || points.length < 3) return [];
  const sorted = [...points].sort((a, b) => a[0] - b[0]);
  const n = sorted.length;
  const xMin = sorted[0][0];
  const xMax = sorted[n - 1][0];
  if (Math.abs(xMax - xMin) < 1e-12) return [];

  if (kind === "linear") {
    let sx = 0,
      sy = 0,
      sxx = 0,
      sxy = 0;
    for (const [x, y] of sorted) {
      sx += x;
      sy += y;
      sxx += x * x;
      sxy += x * y;
    }
    const denom = n * sxx - sx * sx;
    if (Math.abs(denom) < 1e-12) return [];
    const slope = (n * sxy - sx * sy) / denom;
    const intercept = (sy - slope * sx) / n;
    return [
      [xMin, intercept + slope * xMin],
      [xMax, intercept + slope * xMax],
    ];
  }

  if (kind === "quadratic") {
    // 3x3 normal equations for y = b0 + b1*x + b2*x^2
    let s0 = n,
      s1 = 0,
      s2 = 0,
      s3 = 0,
      s4 = 0,
      t0 = 0,
      t1 = 0,
      t2 = 0;
    for (const [x, y] of sorted) {
      const x2 = x * x;
      s1 += x;
      s2 += x2;
      s3 += x2 * x;
      s4 += x2 * x2;
      t0 += y;
      t1 += x * y;
      t2 += x2 * y;
    }
    const m = [
      [s0, s1, s2, t0],
      [s1, s2, s3, t1],
      [s2, s3, s4, t2],
    ];
    for (let i = 0; i < 3; i++) {
      const piv = m[i][i];
      if (Math.abs(piv) < 1e-12) return [];
      for (let j = i; j < 4; j++) m[i][j] /= piv;
      for (let k = 0; k < 3; k++) {
        if (k === i) continue;
        const f = m[k][i];
        for (let j = i; j < 4; j++) m[k][j] -= f * m[i][j];
      }
    }
    const [b0, b1, b2] = [m[0][3], m[1][3], m[2][3]];
    const out: [number, number][] = [];
    for (let i = 0; i <= 40; i++) {
      const x = xMin + ((xMax - xMin) * i) / 40;
      out.push([x, b0 + b1 * x + b2 * x * x]);
    }
    return out;
  }

  // Tricube-weighted local linear LOESS (bandwidth = 0.45)
  const out: [number, number][] = [];
  const bw = Math.max((xMax - xMin) * 0.45, 1e-6);
  for (let i = 0; i <= 40; i++) {
    const x0 = xMin + ((xMax - xMin) * i) / 40;
    let sw = 0,
      swx = 0,
      swy = 0,
      swxx = 0,
      swxy = 0;
    for (const [x, y] of sorted) {
      const u = Math.abs(x - x0) / bw;
      if (u >= 1) continue;
      const w = Math.pow(1 - u * u * u, 3);
      sw += w;
      swx += w * x;
      swy += w * y;
      swxx += w * x * x;
      swxy += w * x * y;
    }
    if (sw > 1e-9) {
      const det = sw * swxx - swx * swx;
      const yHat =
        Math.abs(det) > 1e-9
          ? ((swxx * swy - swx * swxy) + (sw * swxy - swx * swy) * x0) / det
          : swy / sw;
      out.push([x0, yHat]);
    }
  }
  return out;
}

export function getEditorConfig(spec: ChartSpec): ChartEditorConfig {
  const root = asObj(spec.spec_json);
  return asObj(root.editor) as ChartEditorConfig;
}

function buildLegend(pos: ChartEditorConfig["legendPosition"], textColor: string) {
  if (pos === "none") return { show: false };
  if (pos === "right") {
    return {
      show: true,
      orient: "vertical" as const,
      right: 6,
      top: "middle",
      textStyle: { color: textColor },
    };
  }
  if (pos === "top") {
    return { show: true, top: 28, textStyle: { color: textColor } };
  }
  return { show: true, bottom: 4, textStyle: { color: textColor } };
}

/**
 * Converts a renderer-agnostic `stat_core::ChartSpec` into an Apache ECharts option.
 * Registers any embedded GeoJSON map on-the-fly for `geo_map` charts.
 */
export function chartSpecToEChartsOption(
  spec: ChartSpec,
  isDark: boolean,
): echarts.EChartsOption {
  const raw = asObj(spec.spec_json);
  const editor = getEditorConfig(spec);
  const palette = CHART_PALETTES[editor.palette ?? "spss_classic"];
  const textColor = isDark ? "#E2E8F0" : "#1E293B";
  const subColor = isDark ? "#94A3B8" : "#64748B";
  const gridLine = isDark ? "#334155" : "#E2E8F0";

  const baseTitle = {
    text: spec.title,
    subtext: spec.subtitle ?? undefined,
    left: "center",
    textStyle: { color: textColor, fontSize: 13, fontWeight: 600 },
    subtextStyle: { color: subColor, fontSize: 11 },
  };

  const baseAxis = (label?: string, scale?: "value" | "log", min?: number | null, max?: number | null) => ({
    name: label,
    nameLocation: "middle" as const,
    nameGap: 28,
    nameTextStyle: { color: subColor, fontSize: 11 },
    type: scale ?? ("value" as const),
    min: min ?? undefined,
    max: max ?? undefined,
    axisLabel: { color: subColor, fontSize: 10.5 },
    splitLine: { lineStyle: { color: gridLine, type: "dashed" as const } },
  });

  const legend = buildLegend(editor.legendPosition ?? "bottom", textColor);
  const kind = String(raw.kind ?? "").toLowerCase();

  const wrapCommon = (opt: echarts.EChartsOption): echarts.EChartsOption => {
    const graphics = (editor.annotations ?? []).map((ann, idx) => ({
      id: `ann_${idx}`,
      type: "text",
      left: `${Math.min(92, Math.max(5, ann.x))}%`,
      top: `${Math.min(90, Math.max(8, ann.y))}%`,
      style: {
        text: ann.text,
        fill: textColor,
        fontSize: 11,
        fontWeight: 600,
        backgroundColor: isDark ? "rgba(15,23,42,0.8)" : "rgba(255,255,255,0.85)",
        padding: [3, 6],
        borderRadius: 3,
      },
    }));
    return {
      backgroundColor: "transparent",
      color: palette,
      title: baseTitle,
      tooltip: { trigger: "item", confine: true },
      legend,
      grid: { left: 56, right: 28, top: spec.subtitle ? 56 : 44, bottom: 52 },
      ...opt,
      graphic: graphics.length > 0 ? graphics : opt.graphic,
    };
  };

  // 1. GeoMap (GeoJSON Choropleth via echarts.registerMap)
  if (spec.chart_type === "geo_map") {
    const geojson = raw.geojson;
    const mapName = `statnova_map_${spec.id}`;
    if (geojson && typeof geojson === "object") {
      try {
        echarts.registerMap(mapName, geojson as Parameters<typeof echarts.registerMap>[1]);
      } catch {
        // Fallback handled below if geometry is non-standard
      }
    }
    const regions = Array.isArray(raw.regions)
      ? (raw.regions as Record<string, unknown>[]).map((r) => ({
          name: String(r.id ?? r.name ?? ""),
          value: Number(r.value ?? 0),
          cluster: String(r.cluster ?? ""),
        }))
      : [];
    const vals = regions.map((r) => r.value).filter(Number.isFinite);
    const vmin = vals.length ? Math.min(...vals) : 0;
    const vmax = vals.length ? Math.max(...vals) : 1;
    return wrapCommon({
      tooltip: {
        trigger: "item",
        formatter: (p: unknown) => {
          const d = asObj(p);
          const dataObj = asObj(d.data);
          const cl = dataObj.cluster ? `<br/>LISA: ${String(dataObj.cluster)}` : "";
          return `<b>${String(d.name ?? "")}</b><br/>Value: ${String(d.value ?? "N/A")}${cl}`;
        },
      },
      visualMap: {
        min: vmin,
        max: vmax === vmin ? vmin + 1 : vmax,
        left: "left",
        bottom: 12,
        textStyle: { color: subColor, fontSize: 10 },
        inRange: { color: ["#DBEAFE", "#3B82F6", "#1E3A8A"] },
        calculable: true,
      },
      series: [
        {
          name: spec.title,
          type: "map",
          map: mapName,
          roam: true,
          emphasis: { label: { show: true } },
          data: regions,
        },
      ],
    });
  }

  // 2. ROC / Precision-Recall Curve
  if (spec.chart_type === "roc") {
    const curves = Array.isArray(raw.curves) ? (raw.curves as Record<string, unknown>[]) : [];
    const series: echarts.SeriesOption[] = curves.map((c, idx) => {
      const pts = Array.isArray(c.points)
        ? (c.points as Record<string, unknown>[]).map((p) => [
            Number(p.fpr ?? p.x ?? 0),
            Number(p.tpr ?? p.y ?? 0),
          ])
        : [];
      return {
        name: String(c.name ?? c.label ?? `Curve ${idx + 1}`),
        type: "line",
        showSymbol: false,
        smooth: false,
        data: pts,
      };
    });
    series.push({
      name: "Reference (AUC = 0.5)",
      type: "line",
      showSymbol: false,
      lineStyle: { type: "dashed", color: "#94A3B8", width: 1.5 },
      data: [
        [0, 0],
        [1, 1],
      ],
    });
    return wrapCommon({
      tooltip: { trigger: "axis" },
      xAxis: baseAxis(editor.xLabel ?? "1 - Specificity (FPR)", "value", 0, 1),
      yAxis: baseAxis(editor.yLabel ?? "Sensitivity (TPR)", "value", 0, 1),
      series,
    });
  }

  // 3. Kaplan-Meier Survival Curve
  if (spec.chart_type === "kaplan_meier") {
    const curves = Array.isArray(raw.curves) ? (raw.curves as Record<string, unknown>[]) : [];
    const series: echarts.SeriesOption[] = [];
    curves.forEach((c, idx) => {
      const name = String(c.group ?? c.name ?? `Group ${idx + 1}`);
      const pts = Array.isArray(c.points)
        ? (c.points as Record<string, unknown>[]).map((p) => [
            Number(p.time ?? p.x ?? 0),
            Number(p.survival ?? p.y ?? 1),
          ])
        : [];
      const censored = Array.isArray(c.censored)
        ? (c.censored as Record<string, unknown>[]).map((p) => [
            Number(p.time ?? p.x ?? 0),
            Number(p.survival ?? p.y ?? 1),
          ])
        : [];
      series.push({
        name,
        type: "line",
        step: "end",
        showSymbol: false,
        data: pts,
      });
      if (censored.length > 0) {
        series.push({
          name: `${name} (Censored)`,
          type: "scatter",
          symbol: "path://M-4,0 L4,0 M0,-4 L0,4",
          symbolSize: 7,
          data: censored,
        });
      }
    });
    return wrapCommon({
      tooltip: { trigger: "axis" },
      xAxis: baseAxis(editor.xLabel ?? "Time", editor.xScale, editor.xMin, editor.xMax),
      yAxis: baseAxis(editor.yLabel ?? "Cum. Survival", editor.yScale, editor.yMin ?? 0, editor.yMax ?? 1.02),
      series,
    });
  }

  // 4. Forest Plot
  if (spec.chart_type === "forest_plot") {
    const studies = Array.isArray(raw.studies) ? (raw.studies as Record<string, unknown>[]) : [];
    const labels = studies.map((s, i) => String(s.label ?? s.study ?? `Study ${i + 1}`));
    const pooled = asObj(raw.pooled);
    if (Number.isFinite(Number(pooled.effect))) {
      labels.push("Overall (Pooled)");
    }
    const items = studies.map((s, idx) => [
      idx,
      Number(s.effect ?? s.es ?? 0),
      Number(s.ci_low ?? s.lower ?? 0),
      Number(s.ci_high ?? s.upper ?? 0),
      0,
    ]);
    if (Number.isFinite(Number(pooled.effect))) {
      items.push([
        studies.length,
        Number(pooled.effect),
        Number(pooled.ci_low ?? pooled.lower ?? pooled.effect),
        Number(pooled.ci_high ?? pooled.upper ?? pooled.effect),
        1,
      ]);
    }
    return wrapCommon({
      tooltip: {
        trigger: "item",
        formatter: (p: unknown) => {
          const v = (asObj(p).value as number[]) ?? [];
          return `<b>${labels[v[0]] ?? ""}</b><br/>Effect: ${v[1]?.toFixed(3)} [${v[2]?.toFixed(3)}, ${v[3]?.toFixed(3)}]`;
        },
      },
      grid: { left: 120, right: 32, top: 48, bottom: 48 },
      xAxis: baseAxis(editor.xLabel ?? "Effect Size", editor.xScale, editor.xMin, editor.xMax),
      yAxis: {
        type: "category",
        data: labels,
        inverse: true,
        axisLabel: { color: subColor, fontSize: 10.5 },
      },
      series: [
        {
          type: "custom",
          name: "Effect & 95% CI",
          renderItem: (_params, api) => {
            const yIdx = Number(api.value(0));
            const es = api.coord([Number(api.value(1)), yIdx]);
            const lo = api.coord([Number(api.value(2)), yIdx]);
            const hi = api.coord([Number(api.value(3)), yIdx]);
            const isPooled = Number(api.value(4)) === 1;
            if (isPooled) {
              return {
                type: "polygon",
                shape: {
                  points: [
                    [lo[0], es[1]],
                    [es[0], es[1] - 6],
                    [hi[0], es[1]],
                    [es[0], es[1] + 6],
                  ],
                },
                style: { fill: palette[1] ?? "#0F766E" },
              };
            }
            return {
              type: "group",
              children: [
                {
                  type: "line",
                  shape: { x1: lo[0], y1: es[1], x2: hi[0], y2: es[1] },
                  style: { stroke: palette[0], lineWidth: 1.5 },
                },
                {
                  type: "rect",
                  shape: { x: es[0] - 4, y: es[1] - 4, width: 8, height: 8 },
                  style: { fill: palette[0] },
                },
              ],
            };
          },
          markLine: {
            symbol: "none",
            lineStyle: { type: "dashed", color: "#94A3B8" },
            data: [{ xAxis: Number(raw.null_value ?? 0) }],
          },
          data: items,
        },
      ],
    });
  }

  // 5. Funnel Plot
  if (spec.chart_type === "funnel_plot") {
    const pts = Array.isArray(raw.points)
      ? (raw.points as Record<string, unknown>[]).map((p) => [
          Number(p.effect ?? p.x ?? 0),
          Number(p.se ?? p.y ?? 0),
        ])
      : [];
    const center = Number(raw.pooled_effect ?? raw.center ?? 0);
    const maxSe = Math.max(...pts.map((p) => p[1]), 0.5);
    return wrapCommon({
      xAxis: baseAxis(editor.xLabel ?? "Effect Size", editor.xScale, editor.xMin, editor.xMax),
      yAxis: {
        ...baseAxis(editor.yLabel ?? "Standard Error", editor.yScale, 0, maxSe * 1.1),
        inverse: true,
      },
      series: [
        { name: "Studies", type: "scatter", symbolSize: 8, data: pts },
        {
          name: "Pseudo 95% CI",
          type: "line",
          showSymbol: false,
          lineStyle: { type: "dashed", color: "#94A3B8" },
          data: [
            [center - 1.96 * maxSe, maxSe],
            [center, 0],
            [center + 1.96 * maxSe, maxSe],
          ],
        },
      ],
    });
  }

  // 6. ACF / PACF Correlogram
  if (spec.chart_type === "acf_pacf") {
    const pts = Array.isArray(raw.points) ? (raw.points as Record<string, unknown>[]) : [];
    const lags = pts.map((p, i) => String(p.lag ?? i + 1));
    const acf = pts.map((p) => Number(p.acf ?? p.ccf ?? 0));
    const pacf = pts.map((p) => (p.pacf !== undefined ? Number(p.pacf) : null));
    const bound = pts.length > 0 ? 1.96 * Number(pts[0].se ?? 0.2) : 0.2;
    const series: echarts.SeriesOption[] = [
      {
        name: kind === "ccf" ? "CCF" : "ACF",
        type: "bar",
        barWidth: "35%",
        data: acf,
        markLine: {
          symbol: "none",
          lineStyle: { type: "dashed", color: "#DC2626" },
          data: [{ yAxis: bound }, { yAxis: -bound }],
        },
      },
    ];
    if (pacf.some((v) => v !== null)) {
      series.push({ name: "PACF", type: "bar", barWidth: "35%", data: pacf });
    }
    return wrapCommon({
      tooltip: { trigger: "axis" },
      xAxis: { type: "category", data: lags, name: editor.xLabel ?? "Lag", axisLabel: { color: subColor } },
      yAxis: baseAxis(editor.yLabel ?? "Correlation", "value", -1, 1),
      series,
    });
  }

  // 7. Control Chart (SPC)
  if (spec.chart_type === "control_chart") {
    const values = asNumArr(raw.values ?? raw.points);
    const labels = asStrArr(raw.labels).length ? asStrArr(raw.labels) : values.map((_, i) => String(i + 1));
    const cl = Number(raw.cl ?? raw.center ?? 0);
    const ucl = Number(raw.ucl ?? cl);
    const lcl = Number(raw.lcl ?? cl);
    const violations = new Set<number>(asNumArr(raw.violations));
    return wrapCommon({
      tooltip: { trigger: "axis" },
      xAxis: { type: "category", data: labels, axisLabel: { color: subColor } },
      yAxis: baseAxis(editor.yLabel ?? "Statistic", editor.yScale, editor.yMin, editor.yMax),
      series: [
        {
          name: "Subgroup",
          type: "line",
          data: values.map((v, i) =>
            violations.has(i) ? { value: v, itemStyle: { color: "#DC2626" }, symbolSize: 9 } : v,
          ),
          markLine: {
            symbol: "none",
            data: [
              { yAxis: ucl, name: "UCL", lineStyle: { color: "#DC2626", type: "dashed" } },
              { yAxis: cl, name: "CL", lineStyle: { color: "#0F766E" } },
              { yAxis: lcl, name: "LCL", lineStyle: { color: "#DC2626", type: "dashed" } },
            ],
          },
        },
      ],
    });
  }

  // 8. Pareto Chart (Dual Axis)
  if (spec.chart_type === "pareto") {
    const categories = asStrArr(raw.categories ?? raw.labels);
    const counts = asNumArr(raw.counts ?? raw.values);
    const cumPct = asNumArr(raw.cumulative_pct ?? raw.cum_pct);
    return wrapCommon({
      tooltip: { trigger: "axis" },
      xAxis: { type: "category", data: categories, axisLabel: { color: subColor } },
      yAxis: [
        baseAxis(editor.yLabel ?? "Count"),
        { ...baseAxis("Cumulative %", "value", 0, 100), position: "right" },
      ],
      series: [
        { name: "Count", type: "bar", data: counts, yAxisIndex: 0 },
        { name: "Cumulative %", type: "line", data: cumPct, yAxisIndex: 1, smooth: false },
      ],
    });
  }

  // 9. Scree Plot
  if (spec.chart_type === "scree_plot") {
    const eigs = asNumArr(raw.eigenvalues ?? raw.values);
    return wrapCommon({
      tooltip: { trigger: "axis" },
      xAxis: {
        type: "category",
        name: editor.xLabel ?? "Component / Factor",
        data: eigs.map((_, i) => String(i + 1)),
        axisLabel: { color: subColor },
      },
      yAxis: baseAxis(editor.yLabel ?? "Eigenvalue", editor.yScale, editor.yMin, editor.yMax),
      series: [
        {
          name: "Eigenvalue",
          type: "line",
          symbolSize: 7,
          data: eigs,
          markLine: {
            symbol: "none",
            lineStyle: { type: "dashed", color: "#DC2626" },
            data: [{ yAxis: 1.0, name: "Kaiser = 1.0" }],
          },
        },
      ],
    });
  }

  // 10. Dendrogram (0..25 rescaled distance)
  if (spec.chart_type === "dendrogram") {
    if (raw.tree && typeof raw.tree === "object") {
      return wrapCommon({
        series: [
          {
            type: "tree",
            data: [raw.tree as Record<string, unknown>],
            orient: "LR",
            edgeShape: "polyline",
            label: { color: textColor, fontSize: 10 },
          },
        ],
      });
    }
    const merges = Array.isArray(raw.merges) ? (raw.merges as Record<string, unknown>[]) : [];
    const cats = merges.map((m, i) => String(m.label ?? `Stage ${i + 1}`));
    const dists = merges.map((m) => Number(m.rescaled_distance ?? m.distance ?? 0));
    return wrapCommon({
      tooltip: { trigger: "axis" },
      xAxis: baseAxis(editor.xLabel ?? "Rescaled Distance Cluster Combine", "value", 0, 25),
      yAxis: { type: "category", data: cats, axisLabel: { color: subColor, fontSize: 10 } },
      series: [{ name: "Merge Distance", type: "bar", data: dists, barWidth: "45%" }],
    });
  }

  // 11. Histogram (+ Optional Normal Overlay)
  if (spec.chart_type === "histogram") {
    const bins = asStrArr(raw.bins ?? raw.labels);
    const counts = asNumArr(raw.counts ?? raw.values);
    const normalCurve = asNumArr(raw.normal_curve);
    const series: echarts.SeriesOption[] = [
      { name: "Frequency", type: "bar", barCategoryGap: "4%", data: counts },
    ];
    if (normalCurve.length === bins.length && normalCurve.length > 0) {
      series.push({
        name: "Normal Curve",
        type: "line",
        smooth: true,
        showSymbol: false,
        lineStyle: { width: 2, color: palette[1] ?? "#0F766E" },
        data: normalCurve,
      });
    }
    return wrapCommon({
      tooltip: { trigger: "axis" },
      xAxis: { type: "category", data: bins, name: editor.xLabel ?? String(raw.x_label ?? ""), axisLabel: { color: subColor } },
      yAxis: baseAxis(editor.yLabel ?? "Frequency", editor.yScale, editor.yMin, editor.yMax),
      series,
    });
  }

  // 12. Boxplot
  if (spec.chart_type === "boxplot") {
    const cats = asStrArr(raw.categories ?? raw.labels);
    const boxes = Array.isArray(raw.boxes)
      ? (raw.boxes as number[][])
      : Array.isArray(raw.data)
        ? (raw.data as number[][])
        : [];
    return wrapCommon({
      tooltip: { trigger: "item" },
      xAxis: { type: "category", data: cats, axisLabel: { color: subColor } },
      yAxis: baseAxis(editor.yLabel ?? String(raw.y_label ?? "Value"), editor.yScale, editor.yMin, editor.yMax),
      series: [{ name: "Boxplot", type: "boxplot", data: boxes }],
    });
  }

  // 13. Pie
  if (spec.chart_type === "pie") {
    const labels = asStrArr(raw.labels ?? raw.categories);
    const values = asNumArr(raw.values ?? raw.counts);
    const data = labels.map((name, i) => ({ name, value: values[i] ?? 0 }));
    return wrapCommon({
      tooltip: { trigger: "item", formatter: "{b}: {c} ({d}%)" },
      series: [
        {
          name: spec.title,
          type: "pie",
          radius: ["0%", "64%"],
          center: ["50%", "54%"],
          label: { color: textColor, fontSize: 10.5 },
          data,
        },
      ],
    });
  }

  // 14. Q-Q / P-P Plot
  if (spec.chart_type === "qq_plot" || spec.chart_type === "pp_plot") {
    const xs = asNumArr(raw.expected ?? raw.x);
    const ys = asNumArr(raw.observed ?? raw.y);
    const pts: [number, number][] = xs.map((x, i) => [x, ys[i] ?? x]);
    const lo = pts.length ? Math.min(...pts.map((p) => p[0]), ...pts.map((p) => p[1])) : 0;
    const hi = pts.length ? Math.max(...pts.map((p) => p[0]), ...pts.map((p) => p[1])) : 1;
    return wrapCommon({
      xAxis: baseAxis(editor.xLabel ?? (spec.chart_type === "qq_plot" ? "Expected Normal" : "Expected Cum. Prob.")),
      yAxis: baseAxis(editor.yLabel ?? (spec.chart_type === "qq_plot" ? "Observed Value" : "Observed Cum. Prob.")),
      series: [
        { name: "Observed", type: "scatter", symbolSize: 6, data: pts },
        {
          name: "Reference",
          type: "line",
          showSymbol: false,
          lineStyle: { type: "dashed", color: "#DC2626" },
          data: [
            [lo, lo],
            [hi, hi],
          ],
        },
      ],
    });
  }

  // 15. Scatter / Scatter3D (projected bubble fallback + Fit Line)
  if (spec.chart_type === "scatter" || spec.chart_type === "scatter3_d") {
    const rawSeries = Array.isArray(raw.series) ? (raw.series as Record<string, unknown>[]) : [];
    const allPts: [number, number][] = [];
    const series: echarts.SeriesOption[] = [];
    if (rawSeries.length > 0) {
      rawSeries.forEach((s, idx) => {
        const pts = Array.isArray(s.points)
          ? (s.points as number[][]).map((p) => [Number(p[0]), Number(p[1]), Number(p[2] ?? 8)])
          : [];
        pts.forEach((p) => allPts.push([p[0], p[1]]));
        series.push({
          name: String(s.name ?? `Group ${idx + 1}`),
          type: "scatter",
          symbolSize: (val: unknown) => {
            const arr = Array.isArray(val) ? val : [];
            return spec.chart_type === "scatter3_d"
              ? Math.max(6, Math.min(22, Number(arr[2] ?? 8)))
              : 7;
          },
          data: pts,
        });
      });
    } else {
      const xs = asNumArr(raw.x);
      const ys = asNumArr(raw.y);
      const pts: [number, number][] = xs.map((x, i) => [x, ys[i] ?? 0]);
      allPts.push(...pts);
      series.push({ name: "Cases", type: "scatter", symbolSize: 7, data: pts });
    }
    const fitPts = computeFitLine(allPts, editor.fitLine ?? "none");
    if (fitPts.length > 0) {
      series.push({
        name: `Fit (${editor.fitLine})`,
        type: "line",
        showSymbol: false,
        smooth: editor.fitLine !== "linear",
        lineStyle: { width: 2, color: "#DC2626" },
        data: fitPts,
      });
    }
    return wrapCommon({
      xAxis: baseAxis(editor.xLabel ?? String(raw.x_label ?? "X"), editor.xScale, editor.xMin, editor.xMax),
      yAxis: baseAxis(editor.yLabel ?? String(raw.y_label ?? "Y"), editor.yScale, editor.yMin, editor.yMax),
      series,
    });
  }

  // 16. Custom: Tree / Network / Tornado / Power Curve
  if (spec.chart_type === "custom") {
    if (raw.tree && typeof raw.tree === "object") {
      return wrapCommon({
        series: [
          {
            type: "tree",
            data: [raw.tree as Record<string, unknown>],
            orient: "TB",
            label: { color: textColor, fontSize: 10 },
          },
        ],
      });
    }
    if (Array.isArray(raw.nodes) && Array.isArray(raw.links)) {
      return wrapCommon({
        series: [
          {
            type: "graph",
            layout: "force",
            roam: true,
            label: { show: true, color: textColor, fontSize: 10 },
            data: raw.nodes as Record<string, unknown>[],
            links: raw.links as Record<string, unknown>[],
          },
        ],
      });
    }
    if (kind === "tornado" || Array.isArray(raw.sensitivities)) {
      const items = Array.isArray(raw.sensitivities) ? (raw.sensitivities as Record<string, unknown>[]) : [];
      const labels = items.map((s) => String(s.name ?? s.variable ?? ""));
      const vals = items.map((s) => Number(s.correlation ?? s.value ?? 0));
      return wrapCommon({
        tooltip: { trigger: "axis" },
        grid: { left: 110, right: 28, top: 48, bottom: 44 },
        xAxis: baseAxis(editor.xLabel ?? "Sensitivity / Rank Correlation", "value", -1, 1),
        yAxis: { type: "category", data: labels, axisLabel: { color: subColor } },
        series: [{ name: "Sensitivity", type: "bar", data: vals }],
      });
    }
  }

  // 17. Bar / Line / Area (default & Population Pyramid / Stacked / Forecast)
  const categories = asStrArr(raw.categories ?? raw.labels ?? raw.x);
  const rawSeries = Array.isArray(raw.series) ? (raw.series as Record<string, unknown>[]) : [];
  const isArea = spec.chart_type === "area";
  const isLine = spec.chart_type === "line" || isArea;
  const isPyramid = Boolean(raw.pyramid);
  const isStacked = Boolean(raw.stacked);

  const series: echarts.SeriesOption[] =
    rawSeries.length > 0
      ? rawSeries.map((s, idx) => ({
          name: String(s.name ?? `Series ${idx + 1}`),
          type: isLine ? "line" : "bar",
          stack: isStacked || isPyramid ? "total" : undefined,
          areaStyle: isArea ? { opacity: 0.28 } : undefined,
          data: asNumArr(s.values ?? s.data),
        }))
      : [
          {
            name: spec.title,
            type: isLine ? "line" : "bar",
            areaStyle: isArea ? { opacity: 0.28 } : undefined,
            data: asNumArr(raw.values ?? raw.y),
          },
        ];

  if (isPyramid) {
    return wrapCommon({
      tooltip: { trigger: "axis" },
      xAxis: baseAxis(editor.xLabel ?? "Count"),
      yAxis: { type: "category", data: categories, axisLabel: { color: subColor } },
      series,
    });
  }

  return wrapCommon({
    tooltip: { trigger: "axis" },
    xAxis: {
      type: "category",
      name: editor.xLabel ?? String(raw.x_label ?? ""),
      data: categories.length ? categories : asNumArr(raw.values ?? raw.y).map((_, i) => String(i + 1)),
      axisLabel: { color: subColor, fontSize: 10.5 },
    },
    yAxis: baseAxis(editor.yLabel ?? String(raw.y_label ?? "Value"), editor.yScale, editor.yMin, editor.yMax),
    series,
  });
}
