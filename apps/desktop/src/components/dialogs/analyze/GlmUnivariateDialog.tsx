import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

export const GlmUnivariateDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_glm_univariate");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [dep, setDep] = useState<string[]>([]);
  const [factors, setFactors] = useState<string[]>([]);
  const [covariates, setCovariates] = useState<string[]>([]);
  const [ssType, setSsType] = useState("type_iii");
  const [descriptives, setDescriptives] = useState(true);
  const [homogeneity, setHomogeneity] = useState(true);
  const [paramEst, setParamEst] = useState(true);
  const [emmeans, setEmmeans] = useState(true);
  const [profilePlot, setProfilePlot] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const canRun = dep.length > 0 && (factors.length > 0 || covariates.length > 0);
  const buildParams = (): ProcedureParams =>
    buildProcParams({
      dependent_var: dep[0],
      fixed_factors: factors.length > 0 ? factors : undefined,
      covariates: covariates.length > 0 ? covariates : undefined,
      ss_type: ssType,
      descriptives,
      homogeneity,
      parameter_estimates: paramEst,
      emmeans,
      profile_plot: profilePlot,
    });

  const handleReset = () => {
    setDep([]);
    setFactors([]);
    setCovariates([]);
    setSsType("type_iii");
    setDescriptives(true);
    setHomogeneity(true);
    setParamEst(true);
    setEmmeans(true);
    setProfilePlot(false);
    setError(null);
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure("glm.univariate", buildParams());
      pushToast(`GLM Univariate selesai (${dep[0]})`, "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Univariate (GLM)"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      maxWidthClass="max-w-[780px]"
      buildProcedurePaste={() =>
        canRun ? { procedureId: "glm.univariate", params: buildParams() } : null
      }
      helpText="GLM Univariate (ANOVA/ANCOVA Faktorial) dengan Type I–IV Sums of Squares, Partial Eta², Observed Power, Levene's Test, Parameter Estimates, dan Estimated Marginal Means."
    >
      <div className="space-y-3 text-xs">
        <VariableTransferList
          variables={variables}
          sourceHeightClass="h-52"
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
              id: "facs",
              label: "Fixed Factor(s):",
              mode: "multiple",
              selected: factors,
              onChange: setFactors,
              heightClass: "h-20",
            },
            {
              id: "covs",
              label: "Covariate(s):",
              mode: "multiple",
              filter: "numeric",
              selected: covariates,
              onChange: setCovariates,
              heightClass: "h-16",
            },
          ]}
        />
        <div className="flex flex-wrap items-center gap-4 border border-slate-300 dark:border-slate-600 rounded p-2">
          <label className="flex items-center gap-1.5">
            <span className="font-semibold">Sum of Squares:</span>
            <select
              value={ssType}
              onChange={(e) => setSsType(e.target.value)}
              className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
            >
              <option value="type_i">Type I (Sequential)</option>
              <option value="type_ii">Type II (Hierarchical)</option>
              <option value="type_iii">Type III (SPSS Default)</option>
              <option value="type_iv">Type IV</option>
            </select>
          </label>
          <label className="flex items-center gap-1"><input type="checkbox" checked={descriptives} onChange={(e) => setDescriptives(e.target.checked)} /><span>Descriptives</span></label>
          <label className="flex items-center gap-1"><input type="checkbox" checked={homogeneity} onChange={(e) => setHomogeneity(e.target.checked)} /><span>Levene</span></label>
          <label className="flex items-center gap-1"><input type="checkbox" checked={paramEst} onChange={(e) => setParamEst(e.target.checked)} /><span>Parameters</span></label>
          <label className="flex items-center gap-1"><input type="checkbox" checked={emmeans} onChange={(e) => setEmmeans(e.target.checked)} /><span>EMMeans</span></label>
          <label className="flex items-center gap-1"><input type="checkbox" checked={profilePlot} onChange={(e) => setProfilePlot(e.target.checked)} /><span>Profile Plot</span></label>
        </div>
      </div>
    </SpssDialogShell>
  );
};
