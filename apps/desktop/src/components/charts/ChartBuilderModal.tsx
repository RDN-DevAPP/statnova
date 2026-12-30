import React, { useMemo, useState } from "react";
import { BarChart3, LineChart, PieChart, ScatterChart, X } from "lucide-react";
import { extractErrorMessage, tauriApi } from "../../lib/tauriApi";
import { useAppStore } from "../../store/useAppStore";
import type { ChartSpec, ChartType } from "../../types/ipc";
import { EChartCanvas } from "./EChartCanvas";

const GALLERY: Array<{ id: ChartType; label: string; group: string; stacked?: boolean; pyramid?: boolean }> = [
  { id: "bar", label: "Simple Bar", group: "Bar" },
  { id: "bar", label: "Stacked Bar", group: "Bar", stacked: true },
  { id: "bar", label: "Population Pyramid", group: "Bar", pyramid: true },
  { id: "line", label: "Line Chart", group: "Line" },
  { id: "area", label: "Area Chart", group: "Area" },
  { id: "pie", label: "Pie Chart", group: "Pie" },
  { id: "histogram", label: "Histogram (+ Normal)", group: "Histogram" },
  { id: "boxplot", label: "Boxplot", group: "Boxplot" },
  { id: "scatter", label: "Scatter / Dot", group: "Scatter" },
  { id: "scatter3_d", label: "3D / Bubble Scatter", group: "Scatter" },
];

export const ChartBuilderModal: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "graphs_chart_builder");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const isDark = useAppStore((s) => s.uiPrefs.theme === "modern_dark");
  const pushToast = useAppStore((s) => s.pushToast);

  const [selectedIdx, setSelectedIdx] = useState(0);
  const [xVar, setXVar] = useState("");
  const [yVar, setYVar] = useState("");
  const [groupVar, setGroupVar] = useState("");
  const [panelVar, setPanelVar] = useState("");
  const [weightVar, setWeightVar] = useState("");
  const [agg, setAgg] = useState<"mean" | "count" | "sum" | "median" | "percent">("mean");
  const [title, setTitle] = useState("Chart Builder Output");
  const [subtitle, setSubtitle] = useState("");
  const [normalOverlay, setNormalOverlay] = useState(true);
  const [draggedVar, setDraggedVar] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const chosen = GALLERY[selectedIdx] ?? GALLERY[0];

  const previewSpec: ChartSpec = useMemo(() => {
    const sampleCats = ["Cat A", "Cat B", "Cat C", "Cat D"];
    const baseSpec: Record<string, unknown> =
      chosen.id === "scatter" || chosen.id === "scatter3_d"
        ? {
            x: [1, 2, 3, 4, 5, 6],
            y: [2.1, 3.8, 3.2, 5.1, 5.9, 7.2],
            x_label: xVar || "X-Axis",
            y_label: yVar || "Y-Axis",
          }
        : chosen.id === "pie"
          ? { labels: sampleCats, values: [28, 34, 22, 16] }
          : chosen.id === "histogram"
            ? {
                bins: ["0-20", "20-40", "40-60", "60-80", "80-100"],
                counts: [4, 12, 20, 11, 5],
                normal_curve: normalOverlay ? [3.5, 11.8, 19.6, 11.8, 3.5] : [],
                x_label: xVar || "Variable",
              }
            : chosen.id === "boxplot"
              ? {
                  categories: ["Group 1", "Group 2"],
                  boxes: [
                    [10, 18, 24, 31, 42],
                    [15, 22, 29, 38, 49],
                  ],
                  y_label: yVar || "Value",
                }
              : {
                  categories: sampleCats,
                  stacked: Boolean(chosen.stacked),
                  pyramid: Boolean(chosen.pyramid),
                  x_label: xVar || "X-Axis",
                  y_label: yVar ? `${agg.toUpperCase()}(${yVar})` : agg.toUpperCase(),
                  series: chosen.pyramid
                    ? [
                        { name: "Group A", values: [-12, -18, -22, -14] },
                        { name: "Group B", values: [14, 20, 19, 16] },
                      ]
                    : [{ name: yVar || "Preview", values: [14, 26, 19, 31] }],
                };
    return {
      id: "preview",
      chart_type: chosen.id,
      title: title || chosen.label,
      subtitle: subtitle || null,
      spec_json: baseSpec,
    };
  }, [chosen, xVar, yVar, agg, title, subtitle, normalOverlay]);

  if (!open) return null;

  const canRun = Boolean(xVar || yVar);

  const handleDropZone = (setter: (v: string) => void) => (e: React.DragEvent) => {
    e.preventDefault();
    const v = e.dataTransfer.getData("text/plain") || draggedVar;
    if (v) setter(v);
    setDraggedVar(null);
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.buildChartFromDataset({
        chart_type: chosen.id,
        title: title.trim() || chosen.label,
        subtitle: subtitle.trim() || null,
        x_var: xVar || null,
        y_var: yVar || null,
        group_var: groupVar || null,
        panel_var: panelVar || null,
        weight_var: weightVar || null,
        aggregation: agg,
        stacked: Boolean(chosen.stacked),
        pyramid: Boolean(chosen.pyramid),
        normal_curve: normalOverlay,
      });
      pushToast(`Grafik '${title || chosen.label}' ditambahkan ke Output Viewer`, "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const handlePaste = async () => {
    const syntax = `GGRAPH\n  /GRAPHDATASET NAME="graphdataset" VARIABLES=${[xVar, yVar, groupVar].filter(Boolean).join(" ")}\n  /GRAPHSPEC SOURCE=INLINE\n  /* ${chosen.label}: X=${xVar || "-"}, Y=${yVar || "-"}, AGG=${agg.toUpperCase()} */.`;
    try {
      await tauriApi.pasteSyntaxToEditor(syntax);
      pushToast("Sintaks GGRAPH disalin ke Syntax Editor", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    }
  };

  const dropBox = (label: string, val: string, setter: (v: string) => void) => (
    <div
      onDragOver={(e) => e.preventDefault()}
      onDrop={handleDropZone(setter)}
      className="flex items-center justify-between rounded border border-dashed border-slate-400 dark:border-slate-600 px-2 py-1.5 text-xs bg-slate-50 dark:bg-slate-800/60"
    >
      <span className="font-medium text-slate-600 dark:text-slate-300">{label}:</span>
      <div className="flex items-center gap-1">
        <select
          value={val}
          onChange={(e) => setter(e.target.value)}
          className="border rounded px-1.5 py-0.5 text-xs bg-white dark:bg-slate-900 text-slate-900 dark:text-slate-100 max-w-[140px]"
        >
          <option value="">(Drop or select)</option>
          {variables.map((v) => (
            <option key={v.name} value={v.name}>
              {v.name}
            </option>
          ))}
        </select>
        {val && (
          <button
            type="button"
            onClick={() => setter("")}
            className="text-slate-500 dark:text-slate-300 hover:text-red-500"
            title="Clear"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        )}
      </div>
    </div>
  );

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-4">
      <div className="flex w-full max-w-5xl max-h-[90vh] flex-col rounded border border-slate-300 dark:border-slate-700 bg-white dark:bg-slate-900 text-slate-900 dark:text-slate-100 shadow-2xl overflow-hidden text-xs">
        <div className="flex items-center justify-between border-b border-slate-200 dark:border-slate-700 px-4 py-2.5 bg-slate-100 dark:bg-slate-800">
          <div className="flex items-center gap-2 font-semibold text-sm">
            <BarChart3 className="h-4 w-4 text-[var(--snv-accent-text)]" />
            <span>Chart Builder (Apache ECharts)</span>
          </div>
          <button type="button" onClick={closeDialog} className="p-1 hover:bg-slate-200 dark:hover:bg-slate-700 rounded">
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="grid grid-cols-12 gap-3 p-4 overflow-y-auto flex-1">
          {/* Left: Variable palette */}
          <div className="col-span-3 flex flex-col gap-2 border-r border-slate-200 dark:border-slate-700 pr-3">
            <div className="font-semibold text-[12.5px] uppercase text-slate-600 dark:text-slate-300">
              Variables (Drag to drop zones)
            </div>
            <div className="flex-1 overflow-y-auto border rounded p-1.5 space-y-1 max-h-56 bg-slate-50 dark:bg-slate-950">
              {variables.length === 0 ? (
                <div className="text-slate-500 dark:text-slate-300 p-2 italic">No variables in active dataset</div>
              ) : (
                variables.map((v) => (
                  <div
                    key={v.name}
                    draggable
                    onDragStart={(e) => {
                      setDraggedVar(v.name);
                      e.dataTransfer.setData("text/plain", v.name);
                    }}
                    className="cursor-grab rounded border border-slate-200 dark:border-slate-700 bg-white dark:bg-slate-800 px-2 py-1 hover:border-blue-500 flex items-center justify-between"
                  >
                    <span className="truncate font-medium">{v.name}</span>
                    <span className="text-xs text-slate-500 dark:text-slate-300 uppercase">{v.measure}</span>
                  </div>
                ))
              )}
            </div>

            <div className="font-semibold text-[12.5px] uppercase text-slate-600 dark:text-slate-300 pt-1">Gallery</div>
            <div className="grid grid-cols-2 gap-1.5 max-h-52 overflow-y-auto">
              {GALLERY.map((g, idx) => (
                <button
                  key={`${g.id}-${g.label}`}
                  type="button"
                  onClick={() => setSelectedIdx(idx)}
                  className={`flex items-center gap-1.5 rounded border p-1.5 text-left text-[12.5px] ${
                    selectedIdx === idx
                      ? "border-blue-600 bg-blue-50 dark:bg-blue-950/60 font-semibold"
                      : "border-slate-200 dark:border-slate-700 hover:bg-slate-50 dark:hover:bg-slate-800"
                  }`}
                >
                  {g.id === "pie" ? (
                    <PieChart className="h-3.5 w-3.5 shrink-0" />
                  ) : g.id === "line" || g.id === "area" ? (
                    <LineChart className="h-3.5 w-3.5 shrink-0" />
                  ) : g.id === "scatter" || g.id === "scatter3_d" ? (
                    <ScatterChart className="h-3.5 w-3.5 shrink-0" />
                  ) : (
                    <BarChart3 className="h-3.5 w-3.5 shrink-0" />
                  )}
                  <span className="truncate">{g.label}</span>
                </button>
              ))}
            </div>
          </div>

          {/* Center: Live preview */}
          <div className="col-span-6 flex flex-col gap-2">
            <div className="font-semibold text-[12.5px] uppercase text-slate-600 dark:text-slate-300">
              Live Chart Preview
            </div>
            <div className="rounded border border-slate-200 dark:border-slate-700 p-2 bg-white dark:bg-slate-950">
              <EChartCanvas spec={previewSpec} isDark={isDark} height={270} />
            </div>
            <div className="grid grid-cols-2 gap-2">
              {dropBox("X-Axis", xVar, setXVar)}
              {dropBox("Y-Axis", yVar, setYVar)}
              {dropBox("Group / Color", groupVar, setGroupVar)}
              {dropBox("Panel / Facet", panelVar, setPanelVar)}
              {dropBox("Weight", weightVar, setWeightVar)}
              <div className="flex items-center justify-between rounded border border-slate-200 dark:border-slate-700 px-2 py-1.5">
                <span className="font-medium">Statistic:</span>
                <select
                  value={agg}
                  onChange={(e) => setAgg(e.target.value as typeof agg)}
                  className="border rounded px-1.5 py-0.5 bg-white dark:bg-slate-900 text-slate-900 dark:text-slate-100"
                >
                  <option value="mean">Mean</option>
                  <option value="count">Count</option>
                  <option value="sum">Sum</option>
                  <option value="median">Median</option>
                  <option value="percent">Percentage (%)</option>
                </select>
              </div>
            </div>
          </div>

          {/* Right: Element Properties */}
          <div className="col-span-3 flex flex-col gap-2.5 border-l border-slate-200 dark:border-slate-700 pl-3">
            <div className="font-semibold text-[12.5px] uppercase text-slate-600 dark:text-slate-300">
              Element Properties
            </div>
            <label className="flex flex-col gap-1">
              <span>Chart Title:</span>
              <input
                type="text"
                value={title}
                onChange={(e) => setTitle(e.target.value)}
                className="border rounded px-2 py-1 bg-white dark:bg-slate-800"
              />
            </label>
            <label className="flex flex-col gap-1">
              <span>Subtitle (optional):</span>
              <input
                type="text"
                value={subtitle}
                onChange={(e) => setSubtitle(e.target.value)}
                className="border rounded px-2 py-1 bg-white dark:bg-slate-800"
              />
            </label>
            {chosen.id === "histogram" && (
              <label className="flex items-center gap-1.5 pt-1">
                <input
                  type="checkbox"
                  checked={normalOverlay}
                  onChange={(e) => setNormalOverlay(e.target.checked)}
                />
                <span>Display Normal Curve Overlay</span>
              </label>
            )}
            {error && (
              <div className="rounded border border-red-300 bg-red-50 p-2 text-red-800 dark:border-red-800 dark:bg-red-950/70 dark:text-red-200 text-[12.5px]">
                {error}
              </div>
            )}
          </div>
        </div>

        <div className="flex items-center justify-end gap-2 border-t border-slate-200 dark:border-slate-700 px-4 py-2.5 bg-slate-50 dark:bg-slate-800/70">
          <button
            type="button"
            onClick={() => {
              setXVar("");
              setYVar("");
              setGroupVar("");
              setPanelVar("");
              setWeightVar("");
              setError(null);
            }}
            className="rounded border border-slate-300 dark:border-slate-600 px-3 py-1 hover:bg-slate-100 dark:hover:bg-slate-700"
          >
            Reset
          </button>
          <button
            type="button"
            disabled={!canRun || busy}
            onClick={() => void handlePaste()}
            className="rounded border border-slate-300 dark:border-slate-600 px-3 py-1 hover:bg-slate-100 dark:hover:bg-slate-700 disabled:opacity-50"
          >
            Paste
          </button>
          <button
            type="button"
            onClick={closeDialog}
            className="rounded border border-slate-300 dark:border-slate-600 px-3 py-1 hover:bg-slate-100 dark:hover:bg-slate-700"
          >
            Cancel
          </button>
          <button
            type="button"
            disabled={!canRun || busy}
            onClick={() => void handleOk()}
            className="rounded bg-[#0F4C81] px-4 py-1 font-medium text-white hover:bg-[#0D3D68] disabled:opacity-50"
          >
            {busy ? "Building..." : "OK"}
          </button>
        </div>
      </div>
    </div>
  );
};
