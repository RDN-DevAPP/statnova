import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

export const VarianceComponentsDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_varcomp");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [dep, setDep] = useState<string[]>([]);
  const [randomFactor, setRandomFactor] = useState<string[]>([]);
  const [method, setMethod] = useState("reml");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const canRun = dep.length > 0 && randomFactor.length > 0;
  const buildParams = (): ProcedureParams =>
    buildProcParams({
      dependent_var: dep[0],
      random_factor: randomFactor[0],
      method,
    });

  const handleReset = () => {
    setDep([]);
    setRandomFactor([]);
    setMethod("reml");
    setError(null);
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure("glm.variance_components", buildParams());
      pushToast(`Variance Components selesai (${dep[0]})`, "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Variance Components"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() =>
        canRun ? { procedureId: "glm.variance_components", params: buildParams() } : null
      }
      helpText="Estimasi komponen varians (Var[Random Factor], Var[Error], dan proporsi ICC) menggunakan metode REML, ML, atau ANOVA."
    >
      <div className="space-y-3 text-xs">
        <VariableTransferList
          variables={variables}
          sourceHeightClass="h-44"
          buckets={[
            {
              id: "dep",
              label: "Dependent Variable:",
              mode: "single",
              filter: "numeric",
              selected: dep,
              onChange: setDep,
              heightClass: "h-12",
            },
            {
              id: "rfac",
              label: "Random Factor:",
              mode: "single",
              selected: randomFactor,
              onChange: setRandomFactor,
              heightClass: "h-12",
            },
          ]}
        />
        <label className="flex items-center gap-2">
          <span className="font-semibold">Method:</span>
          <select
            value={method}
            onChange={(e) => setMethod(e.target.value)}
            className="border border-slate-300 dark:border-slate-600 rounded px-2 py-0.5 bg-white dark:bg-slate-800"
          >
            <option value="reml">REML (Restricted Maximum Likelihood)</option>
            <option value="ml">ML (Maximum Likelihood)</option>
            <option value="anova">ANOVA (Type I Method of Moments)</option>
          </select>
        </label>
      </div>
    </SpssDialogShell>
  );
};
