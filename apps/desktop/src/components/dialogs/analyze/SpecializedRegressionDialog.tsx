import React, { useEffect, useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

type Mode = "nonlinear" | "wls" | "2sls" | "quantile";

export const SpecializedRegressionDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const open =
    activeDialog === "analyze_nonlinear" ||
    activeDialog === "analyze_weight_estimation" ||
    activeDialog === "analyze_2sls" ||
    activeDialog === "analyze_quantile_regression";
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [mode, setMode] = useState<Mode>("nonlinear");
  const [dep, setDep] = useState<string[]>([]);
  const [preds, setPreds] = useState<string[]>([]);
  const [extraVars, setExtraVars] = useState<string[]>([]);
  // Nonlinear fields
  const [expr, setExpr] = useState("a * x / (b + x)");
  const [paramNames, setParamNames] = useState("a, b");
  const [initialVals, setInitialVals] = useState("10, 2");
  const [savePred, setSavePred] = useState(false);
  const [saveResid, setSaveResid] = useState(false);
  // WLS fields
  const [powerLow, setPowerLow] = useState(-2);
  const [powerHigh, setPowerHigh] = useState(2);
  const [powerStep, setPowerStep] = useState(0.5);
  const [saveWeight, setSaveWeight] = useState(false);
  // Quantile fields
  const [quantiles, setQuantiles] = useState("0.25, 0.50, 0.75");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (activeDialog === "analyze_nonlinear") setMode("nonlinear");
    else if (activeDialog === "analyze_weight_estimation") setMode("wls");
    else if (activeDialog === "analyze_2sls") setMode("2sls");
    else if (activeDialog === "analyze_quantile_regression") setMode("quantile");
  }, [activeDialog]);

  const procedureId =
    mode === "nonlinear"
      ? "glm.nonlinear"
      : mode === "wls"
        ? "glm.weight_estimation"
        : mode === "2sls"
          ? "glm.two_stage_ls"
          : "glm.quantile_regression";

  const splitList = (raw: string) =>
    raw
      .split(/[,;\s]+/)
      .map((s) => s.trim())
      .filter((s) => s.length > 0);

  const canRun =
    mode === "nonlinear"
      ? dep.length > 0 && expr.trim().length > 0 && splitList(paramNames).length > 0
      : mode === "wls"
        ? dep.length > 0 && preds.length > 0 && extraVars.length > 0
        : mode === "2sls"
          ? dep.length > 0 && preds.length > 0 && extraVars.length > 0
          : dep.length > 0 && preds.length > 0;

  const buildParams = (): ProcedureParams => {
    if (mode === "nonlinear") {
      return buildProcParams({
        dependent_var: dep[0],
        model_expression: expr.trim(),
        param_names: splitList(paramNames),
        initial_values: splitList(initialVals),
        save_predicted: savePred,
        save_residuals: saveResid,
      });
    }
    if (mode === "wls") {
      return buildProcParams({
        dependent_var: dep[0],
        independent_vars: preds,
        weight_source_var: extraVars[0],
        power_low: powerLow,
        power_high: powerHigh,
        power_step: powerStep,
        save_weight: saveWeight,
      });
    }
    if (mode === "2sls") {
      return buildProcParams({
        dependent_var: dep[0],
        explanatory_vars: preds,
        instrumental_vars: extraVars,
      });
    }
    return buildProcParams({
      dependent_var: dep[0],
      independent_vars: preds,
      quantiles: splitList(quantiles),
    });
  };

  const handleReset = () => {
    setDep([]);
    setPreds([]);
    setExtraVars([]);
    setExpr("a * x / (b + x)");
    setParamNames("a, b");
    setInitialVals("10, 2");
    setSavePred(false);
    setSaveResid(false);
    setPowerLow(-2);
    setPowerHigh(2);
    setPowerStep(0.5);
    setSaveWeight(false);
    setQuantiles("0.25, 0.50, 0.75");
    setError(null);
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure(procedureId, buildParams());
      pushToast(`Regresi ${mode.toUpperCase()} selesai`, "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Specialized Regression"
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
          {(
            [
              ["nonlinear", "Nonlinear (NLR)"],
              ["wls", "Weight Estimation (WLS)"],
              ["2sls", "2-Stage Least Squares"],
              ["quantile", "Quantile Regression"],
            ] as const
          ).map(([id, label]) => (
            <button
              key={id}
              type="button"
              onClick={() => {
                setMode(id);
                setError(null);
              }}
              className={`px-2.5 py-1 rounded text-xs font-medium ${
                mode === id
                  ? "bg-blue-600 text-white"
                  : "bg-slate-200 dark:bg-slate-700 text-slate-800 dark:text-slate-200"
              }`}
            >
              {label}
            </button>
          ))}
        </div>

        <VariableTransferList
          variables={variables}
          sourceFilter="numeric"
          sourceHeightClass="h-44"
          buckets={
            mode === "nonlinear"
              ? [
                  {
                    id: "dep",
                    label: "Dependent:",
                    mode: "single",
                    filter: "numeric",
                    selected: dep,
                    onChange: setDep,
                    heightClass: "h-12",
                  },
                ]
              : mode === "wls"
                ? [
                    {
                      id: "dep",
                      label: "Dependent:",
                      mode: "single",
                      filter: "numeric",
                      selected: dep,
                      onChange: setDep,
                      heightClass: "h-12",
                    },
                    {
                      id: "preds",
                      label: "Independent(s):",
                      mode: "multiple",
                      filter: "numeric",
                      selected: preds,
                      onChange: setPreds,
                      heightClass: "h-20",
                    },
                    {
                      id: "wsrc",
                      label: "Weight Variable:",
                      mode: "single",
                      filter: "numeric",
                      selected: extraVars,
                      onChange: setExtraVars,
                      heightClass: "h-12",
                    },
                  ]
                : mode === "2sls"
                  ? [
                      {
                        id: "dep",
                        label: "Dependent:",
                        mode: "single",
                        filter: "numeric",
                        selected: dep,
                        onChange: setDep,
                        heightClass: "h-12",
                      },
                      {
                        id: "exps",
                        label: "Explanatory:",
                        mode: "multiple",
                        filter: "numeric",
                        selected: preds,
                        onChange: setPreds,
                        heightClass: "h-16",
                      },
                      {
                        id: "insts",
                        label: "Instrumental:",
                        mode: "multiple",
                        filter: "numeric",
                        selected: extraVars,
                        onChange: setExtraVars,
                        heightClass: "h-16",
                      },
                    ]
                  : [
                      {
                        id: "dep",
                        label: "Dependent:",
                        mode: "single",
                        filter: "numeric",
                        selected: dep,
                        onChange: setDep,
                        heightClass: "h-12",
                      },
                      {
                        id: "preds",
                        label: "Independent(s):",
                        mode: "multiple",
                        filter: "numeric",
                        selected: preds,
                        onChange: setPreds,
                        heightClass: "h-28",
                      },
                    ]
          }
        />

        {mode === "nonlinear" && (
          <div className="space-y-2 border border-slate-300 dark:border-slate-600 rounded p-2">
            <label className="block">
              <span className="font-semibold">Model Expression:</span>
              <input
                type="text"
                value={expr}
                onChange={(e) => setExpr(e.target.value)}
                className="mt-1 w-full font-mono border border-slate-300 dark:border-slate-600 rounded px-2 py-1 bg-white dark:bg-slate-800"
              />
            </label>
            <div className="grid grid-cols-2 gap-2">
              <label className="block">
                <span>Parameters (comma-separated):</span>
                <input
                  type="text"
                  value={paramNames}
                  onChange={(e) => setParamNames(e.target.value)}
                  className="mt-0.5 w-full font-mono border border-slate-300 dark:border-slate-600 rounded px-2 py-0.5 bg-white dark:bg-slate-800"
                />
              </label>
              <label className="block">
                <span>Initial values:</span>
                <input
                  type="text"
                  value={initialVals}
                  onChange={(e) => setInitialVals(e.target.value)}
                  className="mt-0.5 w-full font-mono border border-slate-300 dark:border-slate-600 rounded px-2 py-0.5 bg-white dark:bg-slate-800"
                />
              </label>
            </div>
            <div className="flex gap-4">
              <label className="flex items-center gap-1.5"><input type="checkbox" checked={savePred} onChange={(e) => setSavePred(e.target.checked)} /><span>Save predicted</span></label>
              <label className="flex items-center gap-1.5"><input type="checkbox" checked={saveResid} onChange={(e) => setSaveResid(e.target.checked)} /><span>Save residuals</span></label>
            </div>
          </div>
        )}

        {mode === "wls" && (
          <div className="flex flex-wrap items-center gap-4 border border-slate-300 dark:border-slate-600 rounded p-2">
            <label className="flex items-center gap-1">
              <span>Power from:</span>
              <input type="number" step="0.5" value={powerLow} onChange={(e) => setPowerLow(Number(e.target.value))} className="w-16 border border-slate-300 dark:border-slate-600 rounded px-1 py-0.5 bg-white dark:bg-slate-800" />
            </label>
            <label className="flex items-center gap-1">
              <span>to:</span>
              <input type="number" step="0.5" value={powerHigh} onChange={(e) => setPowerHigh(Number(e.target.value))} className="w-16 border border-slate-300 dark:border-slate-600 rounded px-1 py-0.5 bg-white dark:bg-slate-800" />
            </label>
            <label className="flex items-center gap-1">
              <span>step:</span>
              <input type="number" step="0.1" value={powerStep} onChange={(e) => setPowerStep(Number(e.target.value))} className="w-16 border border-slate-300 dark:border-slate-600 rounded px-1 py-0.5 bg-white dark:bg-slate-800" />
            </label>
            <label className="flex items-center gap-1.5">
              <input type="checkbox" checked={saveWeight} onChange={(e) => setSaveWeight(e.target.checked)} />
              <span>Save optimal weight (WGT_1)</span>
            </label>
          </div>
        )}

        {mode === "quantile" && (
          <label className="flex items-center gap-2 border border-slate-300 dark:border-slate-600 rounded p-2">
            <span>Quantiles (tau):</span>
            <input
              type="text"
              value={quantiles}
              onChange={(e) => setQuantiles(e.target.value)}
              className="flex-1 font-mono border border-slate-300 dark:border-slate-600 rounded px-2 py-0.5 bg-white dark:bg-slate-800"
            />
          </label>
        )}
      </div>
    </SpssDialogShell>
  );
};
