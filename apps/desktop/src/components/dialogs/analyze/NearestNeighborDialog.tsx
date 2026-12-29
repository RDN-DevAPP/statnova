import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

export const NearestNeighborDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_knn");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [target, setTarget] = useState<string[]>([]);
  const [features, setFeatures] = useState<string[]>([]);
  const [task, setTask] = useState("auto");
  const [distance, setDistance] = useState("euclidean");
  const [autoK, setAutoK] = useState(true);
  const [kVal, setKVal] = useState(3);
  const [kMin, setKMin] = useState(3);
  const [kMax, setKMax] = useState(9);
  const [trainRatio, setTrainRatio] = useState(0.7);
  const [savePred, setSavePred] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const canRun = target.length === 1 && features.length >= 1;
  const buildParams = (): ProcedureParams =>
    buildProcParams(
      {
        target_var: target[0],
        feature_vars: features,
        ...(task !== "auto" ? { task } : {}),
        distance,
        auto_k: autoK,
        k: kVal,
        k_min: kMin,
        k_max: kMax,
        train_ratio: trainRatio,
        save_predicted: savePred,
      },
      new Set(["k", "k_min", "k_max"]),
    );

  const handleReset = () => {
    setTarget([]);
    setFeatures([]);
    setTask("auto");
    setDistance("euclidean");
    setAutoK(true);
    setKVal(3);
    setKMin(3);
    setKMax(9);
    setTrainRatio(0.7);
    setSavePred(false);
    setError(null);
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure("ml.knn", buildParams());
      pushToast("Nearest Neighbor (KNN) selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Nearest Neighbor Analysis (KNN)"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() => (canRun ? { procedureId: "ml.knn", params: buildParams() } : null)}
      helpText="K-Nearest Neighbors klasifikasi & regresi dengan normalisasi min-max, auto-k V-Fold CV, Predictor Importance, dan Peers."
    >
      <div className="space-y-3 text-xs">
        <VariableTransferList
          variables={variables}
          sourceFilter="all"
          buckets={[
            {
              id: "target",
              label: "Target Variable:",
              mode: "single",
              filter: "all",
              selected: target,
              onChange: setTarget,
              heightClass: "h-14",
            },
            {
              id: "features",
              label: "Features (numeric):",
              mode: "multiple",
              filter: "numeric",
              selected: features,
              onChange: setFeatures,
              heightClass: "h-28",
            },
          ]}
        />
        <div className="grid grid-cols-3 gap-2">
          <label className="flex flex-col gap-1">
            <span>Task:</span>
            <select
              value={task}
              onChange={(e) => setTask(e.target.value)}
              className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-1 bg-white dark:bg-slate-800"
            >
              <option value="auto">Auto-detect</option>
              <option value="classification">Classification</option>
              <option value="regression">Regression</option>
            </select>
          </label>
          <label className="flex flex-col gap-1">
            <span>Distance Metric:</span>
            <select
              value={distance}
              onChange={(e) => setDistance(e.target.value)}
              className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-1 bg-white dark:bg-slate-800"
            >
              <option value="euclidean">Euclidean</option>
              <option value="manhattan">City Block (Manhattan)</option>
            </select>
          </label>
          <label className="flex flex-col gap-1">
            <span>Training Split Ratio:</span>
            <input
              type="number"
              step="0.05"
              min={0.4}
              max={0.95}
              value={trainRatio}
              onChange={(e) => setTrainRatio(Number(e.target.value))}
              className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-1 bg-white dark:bg-slate-800"
            />
          </label>
        </div>
        <div className="flex flex-wrap items-center gap-4">
          <label className="flex items-center gap-1.5">
            <input type="radio" checked={!autoK} onChange={() => setAutoK(false)} />
            <span>Fixed k:</span>
            <input
              type="number"
              min={1}
              max={50}
              disabled={autoK}
              value={kVal}
              onChange={(e) => setKVal(Number(e.target.value))}
              className="w-14 border border-slate-300 dark:border-slate-600 rounded px-1 py-0.5 bg-white dark:bg-slate-800"
            />
          </label>
          <label className="flex items-center gap-1.5">
            <input type="radio" checked={autoK} onChange={() => setAutoK(true)} />
            <span>Auto-k CV range:</span>
            <input
              type="number"
              min={1}
              max={30}
              disabled={!autoK}
              value={kMin}
              onChange={(e) => setKMin(Number(e.target.value))}
              className="w-12 border border-slate-300 dark:border-slate-600 rounded px-1 py-0.5 bg-white dark:bg-slate-800"
            />
            <span>to</span>
            <input
              type="number"
              min={1}
              max={50}
              disabled={!autoK}
              value={kMax}
              onChange={(e) => setKMax(Number(e.target.value))}
              className="w-12 border border-slate-300 dark:border-slate-600 rounded px-1 py-0.5 bg-white dark:bg-slate-800"
            />
          </label>
          <label className="flex items-center gap-1.5">
            <input
              type="checkbox"
              checked={savePred}
              onChange={(e) => setSavePred(e.target.checked)}
            />
            <span>Save KNN_Predicted</span>
          </label>
        </div>
      </div>
    </SpssDialogShell>
  );
};
