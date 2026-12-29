import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

type LoglinearTab = "general" | "logit" | "model_selection";

export const LoglinearDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_loglinear");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [tab, setTab] = useState<LoglinearTab>("general");
  const [factors, setFactors] = useState<string[]>([]);
  const [dependentVar, setDependentVar] = useState("");
  const [countVar, setCountVar] = useState("");
  const [alpha, setAlpha] = useState(0.05);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const procId =
    tab === "general"
      ? "addons.loglinear_general"
      : tab === "logit"
        ? "addons.loglinear_logit"
        : "addons.loglinear_model_selection";

  const canRun =
    tab === "logit" ? Boolean(dependentVar && factors.length >= 1) : factors.length >= 2;

  const buildParams = (): ProcedureParams =>
    buildProcParams({
      factors,
      ...(tab === "logit" ? { dependent_var: dependentVar } : {}),
      ...(countVar ? { count_var: countVar } : {}),
      ...(tab === "model_selection" ? { alpha } : {}),
    });

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure(procId, buildParams());
      pushToast("Loglinear Analysis selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Loglinear Analysis"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={() => {
        setFactors([]);
        setDependentVar("");
        setCountVar("");
        setAlpha(0.05);
        setError(null);
      }}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() => (canRun ? { procedureId: procId, params: buildParams() } : null)}
      helpText="Analisis tabel kontingensi multivariat: General Loglinear (IRLS Poisson), Logit Loglinear, dan Hierarchical Backward Elimination (IPF)."
    >
      <div className="space-y-3 text-xs">
        <div className="flex gap-1 border-b border-slate-200 dark:border-slate-700 pb-2">
          {(
            [
              ["general", "General (GENLOG)"],
              ["logit", "Logit (LOGLINEAR)"],
              ["model_selection", "Model Selection (HILOGLINEAR)"],
            ] as const
          ).map(([id, label]) => (
            <button
              key={id}
              type="button"
              onClick={() => setTab(id)}
              className={`px-2.5 py-1 rounded text-xs font-medium ${
                tab === id
                  ? "bg-blue-600 text-white"
                  : "bg-slate-100 dark:bg-slate-800 text-slate-700 dark:text-slate-300"
              }`}
            >
              {label}
            </button>
          ))}
        </div>

        {tab === "logit" && (
          <label className="flex flex-col gap-1">
            <span>Dependent Factor:</span>
            <select
              value={dependentVar}
              onChange={(e) => setDependentVar(e.target.value)}
              className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
            >
              <option value="">-- Select Dependent --</option>
              {variables.map((v) => (
                <option key={v.name} value={v.name}>
                  {v.name}
                </option>
              ))}
            </select>
          </label>
        )}

        <VariableTransferList
          variables={variables}
          buckets={[
            {
              id: "factors",
              label: tab === "logit" ? "Explanatory Factors" : "Factors (min. 2)",
              mode: "multiple",
              selected: factors,
              onChange: setFactors,
            },
          ]}
        />

        <div className="grid grid-cols-2 gap-3">
          <label className="flex flex-col gap-1">
            <span>Cell Count Variable (optional):</span>
            <select
              value={countVar}
              onChange={(e) => setCountVar(e.target.value)}
              className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
            >
              <option value="">-- Unaggregated Cases --</option>
              {variables
                .filter((v) => v.var_type.kind === "numeric")
                .map((v) => (
                  <option key={v.name} value={v.name}>
                    {v.name}
                  </option>
                ))}
            </select>
          </label>
          {tab === "model_selection" && (
            <label className="flex flex-col gap-1">
              <span>Removal Alpha (p-value):</span>
              <input
                type="number"
                step="0.01"
                min={0.001}
                max={0.5}
                value={alpha}
                onChange={(e) => setAlpha(Number(e.target.value) || 0.05)}
                className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
              />
            </label>
          )}
        </div>
      </div>
    </SpssDialogShell>
  );
};
