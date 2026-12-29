import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

export const BinaryLogisticDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_binary_logistic");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [dep, setDep] = useState<string[]>([]);
  const [covariates, setCovariates] = useState<string[]>([]);
  const [factors, setFactors] = useState<string[]>([]);
  const [cutoff, setCutoff] = useState(0.5);
  const [saveProb, setSaveProb] = useState(false);
  const [saveGroup, setSaveGroup] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const canRun = dep.length > 0 && (covariates.length > 0 || factors.length > 0);
  const buildParams = (): ProcedureParams =>
    buildProcParams({
      dependent_var: dep[0],
      covariates: covariates.length > 0 ? covariates : undefined,
      factors: factors.length > 0 ? factors : undefined,
      cutoff,
      save_prob: saveProb,
      save_group: saveGroup,
    });

  const handleReset = () => {
    setDep([]);
    setCovariates([]);
    setFactors([]);
    setCutoff(0.5);
    setSaveProb(false);
    setSaveGroup(false);
    setError(null);
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure("glm.binary_logistic", buildParams());
      pushToast(`Binary Logistic Regression selesai (${dep[0]})`, "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Binary Logistic Regression"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      maxWidthClass="max-w-[760px]"
      buildProcedurePaste={() =>
        canRun ? { procedureId: "glm.binary_logistic", params: buildParams() } : null
      }
      helpText="Regresi Logistik Biner IRLS dengan Omnibus Tests, Cox & Snell / Nagelkerke R², Hosmer-Lemeshow, Classification Table, Wald, Exp(B) Odds Ratio, dan opsi simpan PRE_1/PGR_1."
    >
      <div className="space-y-3 text-xs">
        <VariableTransferList
          variables={variables}
          sourceHeightClass="h-52"
          buckets={[
            {
              id: "dep",
              label: "Dependent (Binary):",
              mode: "single",
              selected: dep,
              onChange: setDep,
              heightClass: "h-12",
            },
            {
              id: "covs",
              label: "Covariates:",
              mode: "multiple",
              filter: "numeric",
              selected: covariates,
              onChange: setCovariates,
              heightClass: "h-20",
            },
            {
              id: "facs",
              label: "Categorical Factors:",
              mode: "multiple",
              selected: factors,
              onChange: setFactors,
              heightClass: "h-16",
            },
          ]}
        />
        <div className="flex flex-wrap items-center gap-6">
          <label className="flex items-center gap-2">
            <span>Classification cutoff:</span>
            <input
              type="number"
              min={0.01}
              max={0.99}
              step={0.05}
              value={cutoff}
              onChange={(e) => setCutoff(Number(e.target.value))}
              className="w-16 border border-slate-300 dark:border-slate-600 rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
            />
          </label>
          <label className="flex items-center gap-1.5">
            <input
              type="checkbox"
              checked={saveProb}
              onChange={(e) => setSaveProb(e.target.checked)}
            />
            <span>Save probabilities (PRE_1)</span>
          </label>
          <label className="flex items-center gap-1.5">
            <input
              type="checkbox"
              checked={saveGroup}
              onChange={(e) => setSaveGroup(e.target.checked)}
            />
            <span>Save predicted group (PGR_1)</span>
          </label>
        </div>
      </div>
    </SpssDialogShell>
  );
};
