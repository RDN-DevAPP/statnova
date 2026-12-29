import React, { useEffect, useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

type Mode = "multinomial" | "ordinal" | "probit";

export const MultinomialOrdinalDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const open =
    activeDialog === "analyze_multinomial_logistic" ||
    activeDialog === "analyze_ordinal_regression" ||
    activeDialog === "analyze_probit";
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [mode, setMode] = useState<Mode>("multinomial");
  const [dep, setDep] = useState<string[]>([]);
  const [totalVar, setTotalVar] = useState<string[]>([]);
  const [covs, setCovs] = useState<string[]>([]);
  const [link, setLink] = useState("logit");
  const [probitModel, setProbitModel] = useState("probit");
  const [transform, setTransform] = useState("none");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (activeDialog === "analyze_multinomial_logistic") setMode("multinomial");
    else if (activeDialog === "analyze_ordinal_regression") setMode("ordinal");
    else if (activeDialog === "analyze_probit") setMode("probit");
  }, [activeDialog]);

  const procedureId =
    mode === "multinomial"
      ? "glm.multinomial_logistic"
      : mode === "ordinal"
        ? "glm.ordinal_regression"
        : "glm.probit";

  const canRun =
    mode === "probit" ? dep.length > 0 && covs.length > 0 : dep.length > 0 && covs.length > 0;

  const buildParams = (): ProcedureParams => {
    if (mode === "multinomial") {
      return buildProcParams({ dependent_var: dep[0], covariates: covs });
    }
    if (mode === "ordinal") {
      return buildProcParams({ dependent_var: dep[0], covariates: covs, link });
    }
    return buildProcParams({
      response_var: dep[0],
      dose_var: covs[0],
      total_var: totalVar[0],
      model: probitModel,
      transform,
    });
  };

  const handleReset = () => {
    setDep([]);
    setTotalVar([]);
    setCovs([]);
    setLink("logit");
    setProbitModel("probit");
    setTransform("none");
    setError(null);
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure(procedureId, buildParams());
      pushToast(`Prosedur ${mode} selesai`, "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const title =
    mode === "multinomial"
      ? "Multinomial Logistic Regression"
      : mode === "ordinal"
        ? "Ordinal Regression (PLUM)"
        : "Probit Analysis";

  return (
    <SpssDialogShell
      title={title}
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() => (canRun ? { procedureId, params: buildParams() } : null)}
    >
      <div className="space-y-3 text-xs">
        <div className="flex gap-1 border-b border-slate-300 dark:border-slate-600 pb-2">
          {(
            [
              ["multinomial", "Multinomial Logistic"],
              ["ordinal", "Ordinal (PLUM)"],
              ["probit", "Probit (LD50/ED50)"],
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
          sourceHeightClass="h-44"
          buckets={
            mode === "probit"
              ? [
                  {
                    id: "resp",
                    label: "Response Frequency / Binary Y:",
                    mode: "single",
                    filter: "numeric",
                    selected: dep,
                    onChange: setDep,
                    heightClass: "h-12",
                  },
                  {
                    id: "tot",
                    label: "Total Observed (optional):",
                    mode: "single",
                    filter: "numeric",
                    selected: totalVar,
                    onChange: setTotalVar,
                    heightClass: "h-12",
                  },
                  {
                    id: "dose",
                    label: "Dose / Stimulus Covariate:",
                    mode: "single",
                    filter: "numeric",
                    selected: covs,
                    onChange: setCovs,
                    heightClass: "h-12",
                  },
                ]
              : [
                  {
                    id: "dep",
                    label: "Dependent:",
                    mode: "single",
                    selected: dep,
                    onChange: setDep,
                    heightClass: "h-12",
                  },
                  {
                    id: "covs",
                    label: "Covariate(s):",
                    mode: "multiple",
                    filter: "numeric",
                    selected: covs,
                    onChange: setCovs,
                    heightClass: "h-28",
                  },
                ]
          }
        />

        {mode === "ordinal" && (
          <label className="flex items-center gap-2">
            <span>Link function:</span>
            <select
              value={link}
              onChange={(e) => setLink(e.target.value)}
              className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
            >
              <option value="logit">Logit</option>
              <option value="probit">Probit</option>
              <option value="cloglog">Complementary log-log</option>
              <option value="nloglog">Negative log-log</option>
              <option value="cauchit">Cauchit</option>
            </select>
          </label>
        )}

        {mode === "probit" && (
          <div className="flex items-center gap-6">
            <label className="flex items-center gap-2">
              <span>Model:</span>
              <select
                value={probitModel}
                onChange={(e) => setProbitModel(e.target.value)}
                className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
              >
                <option value="probit">Probit</option>
                <option value="logit">Logit</option>
              </select>
            </label>
            <label className="flex items-center gap-2">
              <span>Transform:</span>
              <select
                value={transform}
                onChange={(e) => setTransform(e.target.value)}
                className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
              >
                <option value="none">None</option>
                <option value="log10">Log base 10</option>
                <option value="ln">Natural log</option>
              </select>
            </label>
          </div>
        )}
      </div>
    </SpssDialogShell>
  );
};
