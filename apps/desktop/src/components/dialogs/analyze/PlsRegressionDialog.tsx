import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

export const PlsRegressionDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_pls");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [deps, setDeps] = useState<string[]>([]);
  const [indeps, setIndeps] = useState<string[]>([]);
  const [maxFactors, setMaxFactors] = useState(2);
  const [saveScores, setSaveScores] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const canRun = deps.length > 0 && indeps.length > 0;
  const buildParams = (): ProcedureParams =>
    buildProcParams(
      {
        dependent_vars: deps,
        independent_vars: indeps,
        max_factors: maxFactors,
        save_scores: saveScores,
      },
      new Set(["max_factors"]),
    );

  const handleReset = () => {
    setDeps([]);
    setIndeps([]);
    setMaxFactors(2);
    setSaveScores(false);
    setError(null);
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure("glm.pls", buildParams());
      pushToast("Partial Least Squares selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Partial Least Squares (PLS)"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() => (canRun ? { procedureId: "glm.pls", params: buildParams() } : null)}
      helpText="Regresi PLS berbasis NIPALS untuk prediktor kolinear, menghasilkan Variance Explained, VIP, loadings, dan skor laten."
    >
      <div className="space-y-3 text-xs">
        <VariableTransferList
          variables={variables}
          sourceFilter="numeric"
          buckets={[
            {
              id: "deps",
              label: "Dependent Variables:",
              mode: "multiple",
              filter: "numeric",
              selected: deps,
              onChange: setDeps,
              heightClass: "h-20",
            },
            {
              id: "indeps",
              label: "Independent Variables:",
              mode: "multiple",
              filter: "numeric",
              selected: indeps,
              onChange: setIndeps,
              heightClass: "h-28",
            },
          ]}
        />
        <div className="flex items-center gap-6">
          <label className="flex items-center gap-2">
            <span>Maximum latent factors:</span>
            <input
              type="number"
              min={1}
              max={20}
              value={maxFactors}
              onChange={(e) => setMaxFactors(Math.max(1, Number(e.target.value)))}
              className="w-16 border border-slate-300 dark:border-slate-600 rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
            />
          </label>
          <label className="flex items-center gap-1.5">
            <input
              type="checkbox"
              checked={saveScores}
              onChange={(e) => setSaveScores(e.target.checked)}
            />
            <span>Save latent factor scores</span>
          </label>
        </div>
      </div>
    </SpssDialogShell>
  );
};
