import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

type BayesTab = "ttest" | "anova" | "regression" | "corr" | "counts";

export const BayesianDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_bayesian");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [tab, setTab] = useState<BayesTab>("ttest");
  const [ttestMode, setTtestMode] = useState("one_sample");
  const [countsMode, setCountsMode] = useState("binomial");
  const [varA, setVarA] = useState<string[]>([]);
  const [varB, setVarB] = useState<string[]>([]);
  const [multiVars, setMultiVars] = useState<string[]>([]);
  const [priorScale, setPriorScale] = useState(0.707);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const procedureId =
    tab === "ttest"
      ? "addons.bayes_ttest"
      : tab === "anova"
        ? "addons.bayes_anova"
        : tab === "regression"
          ? "addons.bayes_regression"
          : tab === "corr"
            ? "addons.bayes_corr"
            : "addons.bayes_counts";

  const canRun =
    tab === "ttest"
      ? varA.length === 1 && (ttestMode === "one_sample" || varB.length === 1)
      : tab === "anova"
        ? varA.length === 1 && varB.length === 1
        : tab === "regression"
          ? varA.length === 1 && multiVars.length >= 1
          : tab === "corr"
            ? multiVars.length >= 2
            : countsMode === "contingency"
              ? varA.length === 1 && varB.length === 1
              : varA.length === 1;

  const buildParams = (): ProcedureParams => {
    if (tab === "ttest") {
      if (ttestMode === "paired") {
        return buildProcParams({ mode: "paired", var1: varA[0], var2: varB[0], prior_scale: priorScale });
      }
      return buildProcParams({
        mode: ttestMode,
        test_var: varA[0],
        ...(ttestMode === "independent" ? { grouping_var: varB[0] } : {}),
        prior_scale: priorScale,
      });
    }
    if (tab === "anova") {
      return buildProcParams({ dependent_var: varA[0], factor_var: varB[0], prior_scale: priorScale });
    }
    if (tab === "regression") {
      return buildProcParams({ dependent_var: varA[0], independent_vars: multiVars, prior_scale: priorScale });
    }
    if (tab === "corr") {
      return buildProcParams({ variables: multiVars });
    }
    if (countsMode === "contingency") {
      return buildProcParams({ mode: "contingency", row_var: varA[0], col_var: varB[0] });
    }
    return buildProcParams({ mode: countsMode, variable: varA[0] });
  };

  const handleReset = () => {
    setVarA([]);
    setVarB([]);
    setMultiVars([]);
    setError(null);
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure(procedureId, buildParams());
      pushToast("Bayesian Analysis selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Bayesian Statistics"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() => (canRun ? { procedureId, params: buildParams() } : null)}
      helpText="Inferensi Bayes (BF10/BF01, Jeffreys scale, Posterior & 95% Credible Interval) untuk T-Test, ANOVA, Regresi, Korelasi, dan Counts."
    >
      <div className="space-y-3 text-xs">
        <div className="flex flex-wrap gap-1 border-b border-slate-200 dark:border-slate-700 pb-2">
          {(
            [
              ["ttest", "T-Test"],
              ["anova", "One-Way ANOVA"],
              ["regression", "Linear Regression"],
              ["corr", "Pearson Corr"],
              ["counts", "Binomial/Poisson/Loglinear"],
            ] as const
          ).map(([id, label]) => (
            <button
              key={id}
              type="button"
              onClick={() => setTab(id)}
              className={`px-2 py-1 rounded font-medium ${
                tab === id
                  ? "bg-blue-600 text-white"
                  : "bg-slate-100 dark:bg-slate-800 text-slate-700 dark:text-slate-300"
              }`}
            >
              {label}
            </button>
          ))}
        </div>

        {tab === "ttest" && (
          <div className="flex items-center gap-3">
            <span>Type:</span>
            <select value={ttestMode} onChange={(e) => setTtestMode(e.target.value)} className="border rounded px-2 py-0.5 bg-white dark:bg-slate-800">
              <option value="one_sample">One-Sample</option>
              <option value="independent">Independent Samples</option>
              <option value="paired">Paired Samples</option>
            </select>
            <span>Cauchy r:</span>
            <input type="number" step="0.05" min={0.1} max={3} value={priorScale} onChange={(e) => setPriorScale(Number(e.target.value))} className="w-16 border rounded px-1 py-0.5 bg-white dark:bg-slate-800" />
          </div>
        )}

        {tab === "counts" && (
          <div className="flex items-center gap-3">
            <span>Model:</span>
            <select value={countsMode} onChange={(e) => setCountsMode(e.target.value)} className="border rounded px-2 py-0.5 bg-white dark:bg-slate-800">
              <option value="binomial">Binomial (Beta Prior)</option>
              <option value="poisson">Poisson (Gamma Prior)</option>
              <option value="contingency">2-Way Independence (Dirichlet)</option>
            </select>
          </div>
        )}

        <VariableTransferList
          variables={variables}
          sourceFilter="all"
          buckets={[
            ...(tab === "corr"
              ? [
                  {
                    id: "corr_vars",
                    label: "Variables (min. 2 numeric):",
                    mode: "multiple" as const,
                    filter: "numeric" as const,
                    selected: multiVars,
                    onChange: setMultiVars,
                    heightClass: "h-32",
                  },
                ]
              : [
                  {
                    id: "varA",
                    label:
                      tab === "counts" && countsMode === "contingency"
                        ? "Row Variable:"
                        : "Target / Dependent Variable:",
                    mode: "single" as const,
                    filter: tab === "counts" ? ("all" as const) : ("numeric" as const),
                    selected: varA,
                    onChange: setVarA,
                    heightClass: "h-14",
                  },
                  ...(tab === "regression"
                    ? [
                        {
                          id: "indeps",
                          label: "Independent Variables:",
                          mode: "multiple" as const,
                          filter: "numeric" as const,
                          selected: multiVars,
                          onChange: setMultiVars,
                          heightClass: "h-24",
                        },
                      ]
                    : tab === "anova" ||
                        (tab === "ttest" && ttestMode !== "one_sample") ||
                        (tab === "counts" && countsMode === "contingency")
                      ? [
                          {
                            id: "varB",
                            label:
                              tab === "ttest" && ttestMode === "paired"
                                ? "Second Variable:"
                                : "Factor / Group / Column Variable:",
                            mode: "single" as const,
                            filter: "all" as const,
                            selected: varB,
                            onChange: setVarB,
                            heightClass: "h-14",
                          },
                        ]
                      : []),
                ]),
          ]}
        />
      </div>
    </SpssDialogShell>
  );
};
