import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

export const AutomaticLinearDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_auto_linear");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [target, setTarget] = useState<string[]>([]);
  const [predictors, setPredictors] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const canRun = target.length > 0 && predictors.length > 0;
  const buildParams = (): ProcedureParams =>
    buildProcParams({
      dependent_var: target[0],
      independent_vars: predictors,
    });

  const handleReset = () => {
    setTarget([]);
    setPredictors([]);
    setError(null);
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure("glm.automatic_linear", buildParams());
      pushToast(`Automatic Linear Modeling selesai (${target[0]})`, "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Automatic Linear Modeling"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() =>
        canRun ? { procedureId: "glm.automatic_linear", params: buildParams() } : null
      }
      helpText="Seleksi fitur otomatis berbasis Forward Stepwise AICc dan peringkat Predictor Importance."
    >
      <VariableTransferList
        variables={variables}
        sourceFilter="numeric"
        buckets={[
          {
            id: "target",
            label: "Target:",
            mode: "single",
            filter: "numeric",
            selected: target,
            onChange: setTarget,
            heightClass: "h-12",
          },
          {
            id: "predictors",
            label: "Predictors:",
            mode: "multiple",
            filter: "numeric",
            selected: predictors,
            onChange: setPredictors,
            heightClass: "h-36",
          },
        ]}
      />
    </SpssDialogShell>
  );
};
