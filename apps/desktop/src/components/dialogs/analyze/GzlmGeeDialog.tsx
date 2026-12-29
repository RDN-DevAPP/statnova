import React, { useEffect, useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

type Mode = "gzlm" | "gee";

export const GzlmGeeDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const open = activeDialog === "analyze_gzlm" || activeDialog === "analyze_gee";
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [mode, setMode] = useState<Mode>("gzlm");
  const [dep, setDep] = useState<string[]>([]);
  const [subject, setSubject] = useState<string[]>([]);
  const [factors, setFactors] = useState<string[]>([]);
  const [covariates, setCovariates] = useState<string[]>([]);
  const [distribution, setDistribution] = useState("poisson");
  const [link, setLink] = useState("log");
  const [covEstimator, setCovEstimator] = useState("model");
  const [workingCorr, setWorkingCorr] = useState("exchangeable");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (activeDialog === "analyze_gzlm") {
      setMode("gzlm");
      setDistribution("poisson");
      setLink("log");
    } else if (activeDialog === "analyze_gee") {
      setMode("gee");
      setDistribution("normal");
      setLink("identity");
    }
  }, [activeDialog]);

  const procedureId = mode === "gzlm" ? "glm.gzlm" : "glm.gee";
  const canRun =
    mode === "gzlm"
      ? dep.length > 0 && (factors.length > 0 || covariates.length > 0)
      : dep.length > 0 && subject.length > 0 && covariates.length > 0;

  const buildParams = (): ProcedureParams => {
    if (mode === "gzlm") {
      return buildProcParams({
        dependent_var: dep[0],
        factors: factors.length > 0 ? factors : undefined,
        covariates: covariates.length > 0 ? covariates : undefined,
        distribution,
        link,
        covariance_estimator: covEstimator,
      });
    }
    return buildProcParams({
      dependent_var: dep[0],
      subject_var: subject[0],
      covariates,
      distribution,
      link,
      working_correlation: workingCorr,
    });
  };

  const handleReset = () => {
    setDep([]);
    setSubject([]);
    setFactors([]);
    setCovariates([]);
    setDistribution(mode === "gzlm" ? "poisson" : "normal");
    setLink(mode === "gzlm" ? "log" : "identity");
    setCovEstimator("model");
    setWorkingCorr("exchangeable");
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
      title={mode === "gzlm" ? "Generalized Linear Models (GZLM)" : "Generalized Estimating Equations (GEE)"}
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
            onClick={() => setMode("gzlm")}
            className={`px-2.5 py-1 rounded text-xs font-medium ${mode === "gzlm" ? "bg-blue-600 text-white" : "bg-slate-200 dark:bg-slate-700"}`}
          >
            GZLM
          </button>
          <button
            type="button"
            onClick={() => setMode("gee")}
            className={`px-2.5 py-1 rounded text-xs font-medium ${mode === "gee" ? "bg-blue-600 text-white" : "bg-slate-200 dark:bg-slate-700"}`}
          >
            GEE (Clustered / Longitudinal)
          </button>
        </div>

        <VariableTransferList
          variables={variables}
          sourceHeightClass="h-48"
          buckets={
            mode === "gzlm"
              ? [
                  { id: "dep", label: "Response (Dependent):", mode: "single", filter: "numeric", selected: dep, onChange: setDep, heightClass: "h-12" },
                  { id: "facs", label: "Factor(s):", mode: "multiple", selected: factors, onChange: setFactors, heightClass: "h-16" },
                  { id: "covs", label: "Covariate(s):", mode: "multiple", filter: "numeric", selected: covariates, onChange: setCovariates, heightClass: "h-16" },
                ]
              : [
                  { id: "dep", label: "Response (Dependent):", mode: "single", filter: "numeric", selected: dep, onChange: setDep, heightClass: "h-12" },
                  { id: "subj", label: "Subject / Cluster ID:", mode: "single", selected: subject, onChange: setSubject, heightClass: "h-12" },
                  { id: "covs", label: "Covariate(s):", mode: "multiple", filter: "numeric", selected: covariates, onChange: setCovariates, heightClass: "h-20" },
                ]
          }
        />

        <div className="grid grid-cols-3 gap-2 border border-slate-300 dark:border-slate-600 rounded p-2">
          <label className="flex flex-col gap-0.5">
            <span>Distribution:</span>
            <select
              value={distribution}
              onChange={(e) => setDistribution(e.target.value)}
              className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
            >
              <option value="normal">Normal</option>
              <option value="poisson">Poisson</option>
              <option value="negbin">Negative Binomial</option>
              <option value="gamma">Gamma</option>
              <option value="invgauss">Inverse Gaussian</option>
              <option value="binomial">Binomial</option>
              <option value="tweedie">Tweedie</option>
            </select>
          </label>
          <label className="flex flex-col gap-0.5">
            <span>Link Function:</span>
            <select
              value={link}
              onChange={(e) => setLink(e.target.value)}
              className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
            >
              <option value="identity">Identity</option>
              <option value="log">Log</option>
              <option value="logit">Logit</option>
              <option value="probit">Probit</option>
              <option value="inverse">Inverse</option>
              <option value="sqrt">Square Root</option>
            </select>
          </label>
          {mode === "gzlm" ? (
            <label className="flex flex-col gap-0.5">
              <span>Covariance Estimator:</span>
              <select
                value={covEstimator}
                onChange={(e) => setCovEstimator(e.target.value)}
                className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
              >
                <option value="model">Model-based</option>
                <option value="robust">Robust Sandwich (Huber-White)</option>
              </select>
            </label>
          ) : (
            <label className="flex flex-col gap-0.5">
              <span>Working Correlation:</span>
              <select
                value={workingCorr}
                onChange={(e) => setWorkingCorr(e.target.value)}
                className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
              >
                <option value="independent">Independent</option>
                <option value="exchangeable">Exchangeable</option>
                <option value="ar1">AR(1)</option>
              </select>
            </label>
          )}
        </div>
      </div>
    </SpssDialogShell>
  );
};
