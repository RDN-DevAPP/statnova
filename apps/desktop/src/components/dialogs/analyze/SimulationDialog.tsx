import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { buildProcParams } from "./FrequenciesDialog";

const DEFAULT_INPUTS = JSON.stringify(
  [
    { name: "X", distribution: "normal", params: [100, 10] },
    { name: "COST", distribution: "triangular", params: [30, 45, 65] },
  ],
  null,
  2,
);

export const SimulationDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_simulation");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const pushToast = useAppStore((s) => s.pushToast);

  const [inputsJson, setInputsJson] = useState(DEFAULT_INPUTS);
  const [corrJson, setCorrJson] = useState("");
  const [targetFormula, setTargetFormula] = useState("2 * X - COST");
  const [nTrials, setNTrials] = useState(10000);
  const [threshold, setThreshold] = useState("150");
  const [saveDataset, setSaveDataset] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const canRun = targetFormula.trim().length > 0 && inputsJson.trim().length > 0;

  const buildParams = (): ProcedureParams =>
    buildProcParams({
      inputs_json: inputsJson,
      ...(corrJson.trim() ? { correlations_json: corrJson } : {}),
      target_formula: targetFormula.trim(),
      n_trials: nTrials,
      ...(threshold.trim() ? { threshold: Number(threshold) } : {}),
      save_dataset: saveDataset,
    });

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure("addons.monte_carlo_sim", buildParams());
      pushToast("Monte Carlo Simulation selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Monte Carlo Simulation"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={() => {
        setInputsJson(DEFAULT_INPUTS);
        setCorrJson("");
        setTargetFormula("2 * X - COST");
        setNTrials(10000);
        setThreshold("150");
        setSaveDataset(false);
        setError(null);
      }}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() =>
        canRun ? { procedureId: "addons.monte_carlo_sim", params: buildParams() } : null
      }
      helpText="Simulasi Monte Carlo (berjalan meski dataset 0 baris). Mendukung Normal, Lognormal, Uniform, Triangular, Exponential, Binomial, Poisson, Categorical, FitFromDataset, dan korelasi Iman-Conover."
    >
      <div className="space-y-3 text-xs">
        <label className="flex flex-col gap-1">
          <span className="font-medium">Input Distributions (JSON Array):</span>
          <textarea
            rows={5}
            value={inputsJson}
            onChange={(e) => setInputsJson(e.target.value)}
            className="font-mono text-[12.5px] border rounded p-2 bg-white dark:bg-slate-800"
          />
        </label>

        <label className="flex flex-col gap-1">
          <span className="font-medium">Target Formula (stat-transform expression):</span>
          <input
            type="text"
            value={targetFormula}
            onChange={(e) => setTargetFormula(e.target.value)}
            placeholder="e.g. 2 * X + 50"
            className="font-mono border rounded px-2 py-1 bg-white dark:bg-slate-800"
          />
        </label>

        <label className="flex flex-col gap-1">
          <span>Iman-Conover Correlation Matrix (optional JSON 2D array):</span>
          <input
            type="text"
            value={corrJson}
            onChange={(e) => setCorrJson(e.target.value)}
            placeholder="e.g. [[1.0, 0.5], [0.5, 1.0]]"
            className="font-mono border rounded px-2 py-1 bg-white dark:bg-slate-800"
          />
        </label>

        <div className="grid grid-cols-2 gap-3">
          <label className="flex flex-col gap-1">
            <span>Number of Trials:</span>
            <input
              type="number"
              min={100}
              max={200000}
              step={1000}
              value={nTrials}
              onChange={(e) => setNTrials(Number(e.target.value) || 10000)}
              className="border rounded px-2 py-1 bg-white dark:bg-slate-800"
            />
          </label>
          <label className="flex flex-col gap-1">
            <span>Target Threshold (P(Y &gt;= threshold)):</span>
            <input
              type="text"
              value={threshold}
              onChange={(e) => setThreshold(e.target.value)}
              placeholder="optional"
              className="border rounded px-2 py-1 bg-white dark:bg-slate-800"
            />
          </label>
        </div>

        <label className="flex items-center gap-1.5">
          <input
            type="checkbox"
            checked={saveDataset}
            onChange={(e) => setSaveDataset(e.target.checked)}
          />
          <span>Save simulated trials into active dataset</span>
        </label>
      </div>
    </SpssDialogShell>
  );
};
