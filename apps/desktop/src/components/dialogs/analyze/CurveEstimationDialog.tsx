import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

const CURVE_MODELS = [
  ["linear", "Linear"],
  ["logarithmic", "Logarithmic"],
  ["inverse", "Inverse"],
  ["quadratic", "Quadratic"],
  ["cubic", "Cubic"],
  ["compound", "Compound"],
  ["power", "Power"],
  ["s", "S"],
  ["growth", "Growth"],
  ["exponential", "Exponential"],
  ["logistic", "Logistic"],
] as const;

export const CurveEstimationDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_curve_estimation");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [dep, setDep] = useState<string[]>([]);
  const [indep, setIndep] = useState<string[]>([]);
  const [models, setModels] = useState<string[]>(["linear", "quadratic", "exponential"]);
  const [upperBound, setUpperBound] = useState("");
  const [savePred, setSavePred] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const toggle = (m: string) =>
    setModels((prev) => (prev.includes(m) ? prev.filter((x) => x !== m) : [...prev, m]));

  const canRun = dep.length > 0 && indep.length > 0 && models.length > 0;
  const buildParams = (): ProcedureParams =>
    buildProcParams({
      dependent_var: dep[0],
      independent_var: indep[0],
      models,
      upper_bound: upperBound.trim() ? Number(upperBound) : undefined,
      save_predicted: savePred,
    });

  const handleReset = () => {
    setDep([]);
    setIndep([]);
    setModels(["linear", "quadratic", "exponential"]);
    setUpperBound("");
    setSavePred(false);
    setError(null);
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure("glm.curve_estimation", buildParams());
      pushToast(`Curve Estimation selesai (${models.length} model)`, "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Curve Estimation"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() =>
        canRun ? { procedureId: "glm.curve_estimation", params: buildParams() } : null
      }
      helpText="Membandingkan hingga 11 model kurva non-linear klasik SPSS sekaligus dengan R², F, Sig., dan koefisien parameter."
    >
      <div className="space-y-3 text-xs">
        <VariableTransferList
          variables={variables}
          sourceFilter="numeric"
          sourceHeightClass="h-40"
          buckets={[
            {
              id: "dep",
              label: "Dependent:",
              mode: "single",
              filter: "numeric",
              selected: dep,
              onChange: setDep,
              heightClass: "h-12",
            },
            {
              id: "indep",
              label: "Independent:",
              mode: "single",
              filter: "numeric",
              selected: indep,
              onChange: setIndep,
              heightClass: "h-12",
            },
          ]}
        />
        <fieldset className="border border-slate-300 dark:border-slate-600 rounded p-2">
          <legend className="px-1 font-semibold">Models</legend>
          <div className="grid grid-cols-4 gap-1.5">
            {CURVE_MODELS.map(([id, label]) => (
              <label key={id} className="flex items-center gap-1.5">
                <input type="checkbox" checked={models.includes(id)} onChange={() => toggle(id)} />
                <span>{label}</span>
              </label>
            ))}
          </div>
          <div className="mt-2 flex items-center gap-4">
            <label className="flex items-center gap-1.5">
              <span>Logistic upper bound:</span>
              <input
                type="number"
                value={upperBound}
                onChange={(e) => setUpperBound(e.target.value)}
                placeholder="auto"
                className="w-20 border border-slate-300 dark:border-slate-600 rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
              />
            </label>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={savePred}
                onChange={(e) => setSavePred(e.target.checked)}
              />
              <span>Save predicted values (first model)</span>
            </label>
          </div>
        </fieldset>
      </div>
    </SpssDialogShell>
  );
};
