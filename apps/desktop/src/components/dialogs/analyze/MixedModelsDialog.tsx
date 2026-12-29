import React, { useEffect, useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

type Mode = "lmm" | "glmm";

export const MixedModelsDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const open = activeDialog === "analyze_mixed_linear" || activeDialog === "analyze_mixed_glmm";
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [mode, setMode] = useState<Mode>("lmm");
  const [dep, setDep] = useState<string[]>([]);
  const [subject, setSubject] = useState<string[]>([]);
  const [covs, setCovs] = useState<string[]>([]);
  const [estMethod, setEstMethod] = useState("reml");
  const [glmmDist, setGlmmDist] = useState("binary_logistic");
  const [saveFixed, setSaveFixed] = useState(false);
  const [saveBlup, setSaveBlup] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (activeDialog === "analyze_mixed_linear") setMode("lmm");
    else if (activeDialog === "analyze_mixed_glmm") setMode("glmm");
  }, [activeDialog]);

  const procedureId = mode === "lmm" ? "glm.lmm" : "glm.glmm";
  const canRun =
    mode === "lmm"
      ? dep.length > 0 && subject.length > 0
      : dep.length > 0 && subject.length > 0 && covs.length > 0;

  const buildParams = (): ProcedureParams => {
    if (mode === "lmm") {
      return buildProcParams({
        dependent_var: dep[0],
        subject_var: subject[0],
        fixed_covariates: covs.length > 0 ? covs : undefined,
        estimation_method: estMethod,
        save_predicted_fixed: saveFixed,
        save_predicted_blup: saveBlup,
      });
    }
    return buildProcParams({
      dependent_var: dep[0],
      subject_var: subject[0],
      fixed_covariates: covs,
      distribution: glmmDist,
    });
  };

  const handleReset = () => {
    setDep([]);
    setSubject([]);
    setCovs([]);
    setEstMethod("reml");
    setGlmmDist("binary_logistic");
    setSaveFixed(false);
    setSaveBlup(false);
    setError(null);
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure(procedureId, buildParams());
      pushToast(`${mode.toUpperCase()} selesai (${dep[0]})`, "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title={mode === "lmm" ? "Linear Mixed Models (LMM)" : "Generalized Linear Mixed Models (GLMM)"}
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      maxWidthClass="max-w-[780px]"
      buildProcedurePaste={() => (canRun ? { procedureId, params: buildParams() } : null)}
    >
      <div className="space-y-3 text-xs">
        <div className="flex gap-1 border-b border-slate-300 dark:border-slate-600 pb-2">
          <button
            type="button"
            onClick={() => setMode("lmm")}
            className={`px-2.5 py-1 rounded text-xs font-medium ${mode === "lmm" ? "bg-blue-600 text-white" : "bg-slate-200 dark:bg-slate-700"}`}
          >
            Linear Mixed (REML / ML)
          </button>
          <button
            type="button"
            onClick={() => setMode("glmm")}
            className={`px-2.5 py-1 rounded text-xs font-medium ${mode === "glmm" ? "bg-blue-600 text-white" : "bg-slate-200 dark:bg-slate-700"}`}
          >
            Generalized Linear Mixed (PQL)
          </button>
        </div>

        <VariableTransferList
          variables={variables}
          sourceHeightClass="h-48"
          buckets={[
            { id: "dep", label: "Target (Dependent):", mode: "single", filter: "numeric", selected: dep, onChange: setDep, heightClass: "h-12" },
            { id: "subj", label: "Subject / Cluster (Random Intercept):", mode: "single", selected: subject, onChange: setSubject, heightClass: "h-12" },
            { id: "covs", label: mode === "glmm" ? "Fixed Covariates (min 1):" : "Fixed Covariates (optional):", mode: "multiple", filter: "numeric", selected: covs, onChange: setCovs, heightClass: "h-20" },
          ]}
        />

        {mode === "lmm" ? (
          <div className="flex flex-wrap items-center gap-6 border border-slate-300 dark:border-slate-600 rounded p-2">
            <label className="flex items-center gap-2">
              <span className="font-semibold">Estimation:</span>
              <select
                value={estMethod}
                onChange={(e) => setEstMethod(e.target.value)}
                className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
              >
                <option value="reml">REML</option>
                <option value="ml">ML</option>
              </select>
            </label>
            <label className="flex items-center gap-1.5">
              <input type="checkbox" checked={saveFixed} onChange={(e) => setSaveFixed(e.target.checked)} />
              <span>Save fixed predicted</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input type="checkbox" checked={saveBlup} onChange={(e) => setSaveBlup(e.target.checked)} />
              <span>Save EBLUP predicted</span>
            </label>
          </div>
        ) : (
          <label className="flex items-center gap-2 border border-slate-300 dark:border-slate-600 rounded p-2">
            <span className="font-semibold">Target Distribution:</span>
            <select
              value={glmmDist}
              onChange={(e) => setGlmmDist(e.target.value)}
              className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
            >
              <option value="binary_logistic">Binary Logistic</option>
              <option value="poisson">Poisson (Log)</option>
            </select>
          </label>
        )}
      </div>
    </SpssDialogShell>
  );
};
