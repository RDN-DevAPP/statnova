import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { buildProcParams } from "./FrequenciesDialog";

export const CustomTablesDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_custom_tables");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [rowSpec, setRowSpec] = useState("");
  const [colSpec, setColSpec] = useState("");
  const [scaleVar, setScaleVar] = useState("");
  const [summaryStat, setSummaryStat] = useState("count_col_pct");
  const [showTotals, setShowTotals] = useState(true);
  const [compareCols, setCompareCols] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const canRun = rowSpec.trim().length > 0;
  const buildParams = (): ProcedureParams =>
    buildProcParams({
      row_spec: rowSpec.trim(),
      ...(colSpec.trim() ? { col_spec: colSpec.trim() } : {}),
      ...(scaleVar ? { scale_var: scaleVar } : {}),
      summary_stat: summaryStat,
      show_totals: showTotals,
      compare_columns: compareCols,
    });

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure("addons.custom_tables", buildParams());
      pushToast("Custom Tables selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Custom Tables"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={() => {
        setRowSpec("");
        setColSpec("");
        setScaleVar("");
        setError(null);
      }}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() =>
        canRun ? { procedureId: "addons.custom_tables", params: buildParams() } : null
      }
      helpText="Gunakan '+' untuk stacking dan '>' untuk nesting (misal: wilayah > gender). Mendukung Totals dan uji Z perbandingan kolom (A/B/C)."
    >
      <div className="space-y-3 text-xs">
        <div className="text-[12.5px] text-slate-600 dark:text-slate-400">
          Variabel tersedia:{" "}
          <span className="font-mono">{variables.map((v) => v.name).join(", ") || "(kosong)"}</span>
        </div>
        <label className="flex flex-col gap-1">
          <span className="font-medium">Rows Expression (use &gt; for nesting, + for stacking):</span>
          <input
            type="text"
            value={rowSpec}
            onChange={(e) => setRowSpec(e.target.value)}
            placeholder="e.g. wilayah > gender"
            className="border border-slate-300 dark:border-slate-600 rounded px-2 py-1 bg-white dark:bg-slate-800"
          />
        </label>
        <label className="flex flex-col gap-1">
          <span className="font-medium">Columns Expression (optional):</span>
          <input
            type="text"
            value={colSpec}
            onChange={(e) => setColSpec(e.target.value)}
            placeholder="e.g. produk"
            className="border border-slate-300 dark:border-slate-600 rounded px-2 py-1 bg-white dark:bg-slate-800"
          />
        </label>
        <div className="grid grid-cols-2 gap-3">
          <label className="flex flex-col gap-1">
            <span>Scale Summary Variable (optional):</span>
            <select value={scaleVar} onChange={(e) => setScaleVar(e.target.value)} className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800">
              <option value="">-- Categorical Counts / % --</option>
              {variables.filter((v) => v.var_type.kind === "numeric").map((v) => (
                <option key={v.name} value={v.name}>{v.name}</option>
              ))}
            </select>
          </label>
          <label className="flex flex-col gap-1">
            <span>Summary Statistic:</span>
            <select value={summaryStat} onChange={(e) => setSummaryStat(e.target.value)} className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800">
              <option value="count_col_pct">Count (Column %)</option>
              <option value="count">Count</option>
              <option value="row_pct">Row %</option>
              <option value="col_pct">Column %</option>
              <option value="total_pct">Total %</option>
              <option value="mean">Mean (Scale)</option>
              <option value="sd">Std. Deviation (Scale)</option>
              <option value="median">Median (Scale)</option>
            </select>
          </label>
        </div>
        <div className="flex items-center gap-4">
          <label className="flex items-center gap-1.5">
            <input type="checkbox" checked={showTotals} onChange={(e) => setShowTotals(e.target.checked)} />
            <span>Include Totals</span>
          </label>
          <label className="flex items-center gap-1.5">
            <input type="checkbox" checked={compareCols} onChange={(e) => setCompareCols(e.target.checked)} />
            <span>Compare Column Proportions / Means (Bonferroni A/B/C)</span>
          </label>
        </div>
      </div>
    </SpssDialogShell>
  );
};
