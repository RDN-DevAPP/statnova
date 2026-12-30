import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ParamValue, ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";

export function buildProcParams(
  entries: Record<string, boolean | number | string | string[] | null | undefined>,
  intKeys: Set<string> = new Set(),
): ProcedureParams {
  const params: Record<string, ParamValue> = {};
  for (const [k, v] of Object.entries(entries)) {
    if (v === null || v === undefined) continue;
    if (typeof v === "boolean") {
      params[k] = { type: "bool", value: v };
    } else if (typeof v === "number") {
      params[k] = intKeys.has(k)
        ? { type: "int", value: Math.round(v) }
        : { type: "float", value: v };
    } else if (typeof v === "string") {
      params[k] = { type: "string", value: v };
    } else if (Array.isArray(v)) {
      params[k] = { type: "string_list", value: v };
    }
  }
  return { params };
}

export const FrequenciesDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_frequencies");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [selectedVars, setSelectedVars] = useState<string[]>([]);
  const [displayTables, setDisplayTables] = useState(true);
  const [quartiles, setQuartiles] = useState(false);
  const [customPcts, setCustomPcts] = useState("");
  const [chartType, setChartType] = useState<"none" | "bar" | "pie" | "histogram">("none");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const buildParams = (): ProcedureParams => {
    const pctList = customPcts
      .split(/[,;\s]+/)
      .map((s) => s.trim())
      .filter((s) => s.length > 0);
    return buildProcParams({
      variables: selectedVars,
      display_frequency_tables: displayTables,
      quartiles,
      percentiles: pctList.length > 0 ? pctList : undefined,
      chart_type: chartType,
    });
  };

  const handleReset = () => {
    setSelectedVars([]);
    setDisplayTables(true);
    setQuartiles(false);
    setCustomPcts("");
    setChartType("none");
    setError(null);
  };

  const handleOk = async () => {
    if (selectedVars.length === 0) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure("base.frequencies", buildParams());
      pushToast(`Frequencies selesai (${selectedVars.length} variabel)`, "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Frequencies"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={selectedVars.length === 0}
      busy={busy}
      error={error}
      buildProcedurePaste={() =>
        selectedVars.length > 0 ? { procedureId: "base.frequencies", params: buildParams() } : null
      }
      helpText="Menghitung tabel frekuensi, persentase valid & kumulatif, statistik deskriptif, kuartil/persentil, dan grafik opsional."
    >
      <div className="flex flex-col gap-3">
        <VariableTransferList
          variables={variables}
          buckets={[
            {
              id: "vars",
              label: "Variable(s):",
              mode: "multiple",
              selected: selectedVars,
              onChange: setSelectedVars,
              heightClass: "h-44",
            },
          ]}
        />

        <div
          className="grid grid-cols-2 gap-3 rounded-sm border p-2.5"
          style={{ borderColor: "var(--snv-border)" }}
        >
          <div className="flex flex-col gap-1.5">
            <span className="text-[12.5px] font-semibold">Tables & Percentiles</span>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={displayTables}
                onChange={(e) => setDisplayTables(e.target.checked)}
              />
              <span>Display frequency tables</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={quartiles}
                onChange={(e) => setQuartiles(e.target.checked)}
              />
              <span>Quartiles (25th, 50th, 75th)</span>
            </label>
            <label className="flex flex-col gap-0.5 text-[12.5px]">
              <span>Custom Percentiles (pisah koma, misal: 10, 90):</span>
              <input
                type="text"
                value={customPcts}
                onChange={(e) => setCustomPcts(e.target.value)}
                placeholder="10, 90"
                className="h-6 rounded-sm border px-1.5 text-[13px]"
                style={{
                  backgroundColor: "var(--snv-surface)",
                  borderColor: "var(--snv-border)",
                }}
              />
            </label>
          </div>

          <div className="flex flex-col gap-1.5">
            <span className="text-[12.5px] font-semibold">Charts</span>
            {(
              [
                ["none", "None"],
                ["bar", "Bar charts"],
                ["pie", "Pie charts"],
                ["histogram", "Histograms (with normal curve)"],
              ] as const
            ).map(([val, lbl]) => (
              <label key={val} className="flex items-center gap-1.5">
                <input
                  type="radio"
                  name="freq_chart"
                  checked={chartType === val}
                  onChange={() => setChartType(val)}
                />
                <span>{lbl}</span>
              </label>
            ))}
          </div>
        </div>
      </div>
    </SpssDialogShell>
  );
};
