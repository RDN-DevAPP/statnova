import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

export const GlmRepeatedMeasuresDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_glm_repeated");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [factorName, setFactorName] = useState("Time");
  const [withinVars, setWithinVars] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const canRun = withinVars.length >= 2;
  const buildParams = (): ProcedureParams =>
    buildProcParams({
      within_factor_name: factorName.trim() || "Time",
      within_variables: withinVars,
    });

  const handleReset = () => {
    setFactorName("Time");
    setWithinVars([]);
    setError(null);
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure("glm.repeated_measures", buildParams());
      pushToast(`GLM Repeated Measures selesai (${withinVars.length} level)`, "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Repeated Measures (GLM)"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() =>
        canRun ? { procedureId: "glm.repeated_measures", params: buildParams() } : null
      }
      helpText="GLM Repeated Measures dengan Mauchly's Test of Sphericity serta koreksi Greenhouse-Geisser, Huynh-Feldt, dan Lower-bound."
    >
      <div className="space-y-3 text-xs">
        <label className="flex items-center gap-2">
          <span className="font-semibold">Within-Subject Factor Name:</span>
          <input
            type="text"
            value={factorName}
            onChange={(e) => setFactorName(e.target.value)}
            className="w-40 border border-slate-300 dark:border-slate-600 rounded px-2 py-0.5 bg-white dark:bg-slate-800"
          />
        </label>
        <VariableTransferList
          variables={variables}
          sourceFilter="numeric"
          buckets={[
            {
              id: "within",
              label: "Within-Subjects Variables (min 2):",
              mode: "multiple",
              filter: "numeric",
              selected: withinVars,
              onChange: setWithinVars,
              heightClass: "h-44",
            },
          ]}
        />
      </div>
    </SpssDialogShell>
  );
};
