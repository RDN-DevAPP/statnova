import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../lib/tauriApi";
import { useAppStore, type ActiveDialogId } from "../../store/useAppStore";
import type { ChartType } from "../../types/ipc";
import { SpssDialogShell } from "../dialogs/shared/SpssDialogShell";

const LEGACY_MAP: Partial<
  Record<
    ActiveDialogId,
    { title: string; chartType: ChartType; stacked?: boolean; pyramid?: boolean; needsY?: boolean }
  >
> = {
  graphs_graphboard: { title: "Graphboard Template Chooser", chartType: "bar", needsY: true },
  graphs_compare_subgroups: { title: "Compare Subgroups", chartType: "bar", needsY: true },
  graphs_reg_plots: { title: "Regression Variable Plots", chartType: "scatter", needsY: true },
  graphs_legacy_bar: { title: "Legacy Dialogs: Bar Chart", chartType: "bar" },
  graphs_legacy_line: { title: "Legacy Dialogs: Line Chart", chartType: "line", needsY: true },
  graphs_legacy_area: { title: "Legacy Dialogs: Area Chart", chartType: "area", needsY: true },
  graphs_legacy_pie: { title: "Legacy Dialogs: Pie Chart", chartType: "pie" },
  graphs_legacy_highlow: { title: "Legacy Dialogs: High-Low Chart", chartType: "boxplot", needsY: true },
  graphs_legacy_boxplot: { title: "Legacy Dialogs: Boxplot", chartType: "boxplot", needsY: true },
  graphs_legacy_errorbar: { title: "Legacy Dialogs: Error Bar", chartType: "boxplot", needsY: true },
  graphs_legacy_pyramid: {
    title: "Legacy Dialogs: Population Pyramid",
    chartType: "bar",
    pyramid: true,
  },
  graphs_legacy_scatter: { title: "Legacy Dialogs: Scatter/Dot", chartType: "scatter", needsY: true },
  graphs_legacy_hist: { title: "Legacy Dialogs: Histogram", chartType: "histogram" },
};

export const LegacyChartDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const cfg = activeDialog ? LEGACY_MAP[activeDialog] : undefined;
  const open = Boolean(cfg);

  const [xVar, setXVar] = useState("");
  const [yVar, setYVar] = useState("");
  const [groupVar, setGroupVar] = useState("");
  const [agg, setAgg] = useState<"mean" | "count" | "sum" | "median" | "percent">("mean");
  const [normalCurve, setNormalCurve] = useState(true);
  const [title, setTitle] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  if (!cfg) return null;

  const canRun = cfg.needsY ? Boolean(xVar && yVar) : Boolean(xVar);

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.buildChartFromDataset({
        chart_type: cfg.chartType,
        title: title.trim() || `${cfg.title}: ${yVar || xVar}`,
        subtitle: groupVar ? `Grouped by ${groupVar}` : null,
        x_var: xVar || null,
        y_var: yVar || null,
        group_var: groupVar || null,
        panel_var: null,
        weight_var: null,
        aggregation: agg,
        stacked: Boolean(cfg.stacked),
        pyramid: Boolean(cfg.pyramid),
        normal_curve: normalCurve,
      });
      pushToast(`${cfg.title} dibuat di Output Viewer`, "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title={cfg.title}
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={() => {
        setXVar("");
        setYVar("");
        setGroupVar("");
        setTitle("");
        setError(null);
      }}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      helpText="Menghasilkan grafik interaktif Apache ECharts langsung ke Output Viewer (double-click grafik untuk membuka Chart Editor)."
    >
      <div className="space-y-3 text-xs">
        <div className="grid grid-cols-2 gap-3">
          <label className="flex flex-col gap-1">
            <span className="font-medium">
              {cfg.chartType === "histogram" ? "Variable:" : "Category / X-Axis Variable:"}
            </span>
            <select
              value={xVar}
              onChange={(e) => setXVar(e.target.value)}
              className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
            >
              <option value="">-- Select --</option>
              {variables.map((v) => (
                <option key={v.name} value={v.name}>
                  {v.name}
                </option>
              ))}
            </select>
          </label>
          {cfg.chartType !== "histogram" && cfg.chartType !== "pie" && (
            <label className="flex flex-col gap-1">
              <span className="font-medium">Y-Axis / Scale Variable:</span>
              <select
                value={yVar}
                onChange={(e) => setYVar(e.target.value)}
                className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
              >
                <option value="">-- Optional (Counts) --</option>
                {variables
                  .filter((v) => v.var_type.kind === "numeric")
                  .map((v) => (
                    <option key={v.name} value={v.name}>
                      {v.name}
                    </option>
                  ))}
              </select>
            </label>
          )}
        </div>

        <div className="grid grid-cols-2 gap-3">
          <label className="flex flex-col gap-1">
            <span>Split / Group Variable (optional):</span>
            <select
              value={groupVar}
              onChange={(e) => setGroupVar(e.target.value)}
              className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
            >
              <option value="">-- None --</option>
              {variables.map((v) => (
                <option key={v.name} value={v.name}>
                  {v.name}
                </option>
              ))}
            </select>
          </label>
          <label className="flex flex-col gap-1">
            <span>Summary Statistic:</span>
            <select
              value={agg}
              onChange={(e) => setAgg(e.target.value as typeof agg)}
              className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
            >
              <option value="mean">Mean</option>
              <option value="count">Count</option>
              <option value="sum">Sum</option>
              <option value="median">Median</option>
              <option value="percent">Percent (%)</option>
            </select>
          </label>
        </div>

        <label className="flex flex-col gap-1">
          <span>Custom Title (optional):</span>
          <input
            type="text"
            value={title}
            onChange={(e) => setTitle(e.target.value)}
            placeholder={cfg.title}
            className="border rounded px-2 py-1 bg-white dark:bg-slate-800"
          />
        </label>

        {cfg.chartType === "histogram" && (
          <label className="flex items-center gap-1.5">
            <input
              type="checkbox"
              checked={normalCurve}
              onChange={(e) => setNormalCurve(e.target.checked)}
            />
            <span>Display Normal Distribution Curve</span>
          </label>
        )}
      </div>
    </SpssDialogShell>
  );
};
