import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

export const GlmMultivariateDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_glm_multivariate");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [deps, setDeps] = useState<string[]>([]);
  const [factors, setFactors] = useState<string[]>([]);
  const [covariates, setCovariates] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const canRun = deps.length >= 2 && factors.length > 0;
  const buildParams = (): ProcedureParams =>
    buildProcParams({
      dependent_vars: deps,
      fixed_factors: factors,
      covariates: covariates.length > 0 ? covariates : undefined,
    });

  const handleReset = () => {
    setDeps([]);
    setFactors([]);
    setCovariates([]);
    setError(null);
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure("glm.multivariate", buildParams());
      pushToast(`MANOVA selesai (${deps.length} DV)`, "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Multivariate (MANOVA)"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() =>
        canRun ? { procedureId: "glm.multivariate", params: buildParams() } : null
      }
      helpText="MANOVA dengan Box's M, Pillai's Trace, Wilks' Lambda, Hotelling's Trace, Roy's Largest Root, dan Tests of Between-Subjects Effects."
    >
      <VariableTransferList
        variables={variables}
        sourceHeightClass="h-52"
        buckets={[
          {
            id: "deps",
            label: "Dependent Variables (min 2):",
            mode: "multiple",
            filter: "numeric",
            selected: deps,
            onChange: setDeps,
            heightClass: "h-20",
          },
          {
            id: "facs",
            label: "Fixed Factor(s):",
            mode: "multiple",
            selected: factors,
            onChange: setFactors,
            heightClass: "h-16",
          },
          {
            id: "covs",
            label: "Covariate(s):",
            mode: "multiple",
            filter: "numeric",
            selected: covariates,
            onChange: setCovariates,
            heightClass: "h-14",
          },
        ]}
      />
    </SpssDialogShell>
  );
};
