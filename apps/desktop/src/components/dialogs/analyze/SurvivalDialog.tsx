import React, { useEffect, useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

type SurvTab = "life_tables" | "kaplan_meier" | "cox";

export const SurvivalDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const open =
    activeDialog === "analyze_life_tables" ||
    activeDialog === "analyze_kaplan_meier" ||
    activeDialog === "analyze_cox_regression";
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [tab, setTab] = useState<SurvTab>("kaplan_meier");
  const [timeVar, setTimeVar] = useState<string[]>([]);
  const [statusVar, setStatusVar] = useState<string[]>([]);
  const [eventValue, setEventValue] = useState("1");
  const [factorVar, setFactorVar] = useState<string[]>([]);
  const [covariates, setCovariates] = useState<string[]>([]);
  const [strataVar, setStrataVar] = useState<string[]>([]);
  const [ties, setTies] = useState("breslow");
  const [timeDepExpr, setTimeDepExpr] = useState("");
  const [intervalWidth, setIntervalWidth] = useState(5);
  const [saveSurv, setSaveSurv] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (activeDialog === "analyze_life_tables") setTab("life_tables");
    else if (activeDialog === "analyze_kaplan_meier") setTab("kaplan_meier");
    else if (activeDialog === "analyze_cox_regression") setTab("cox");
  }, [activeDialog]);

  const procedureId =
    tab === "life_tables"
      ? "addons.life_tables"
      : tab === "kaplan_meier"
        ? "addons.kaplan_meier"
        : "addons.cox_regression";

  const canRun =
    timeVar.length === 1 &&
    statusVar.length === 1 &&
    (tab !== "cox" || covariates.length >= 1);

  const buildParams = (): ProcedureParams => {
    if (tab === "life_tables") {
      return buildProcParams({
        time_var: timeVar[0],
        status_var: statusVar[0],
        event_value: eventValue.trim() || "1",
        ...(factorVar[0] ? { factor_var: factorVar[0] } : {}),
        interval_width: intervalWidth,
      });
    }
    if (tab === "kaplan_meier") {
      return buildProcParams({
        time_var: timeVar[0],
        status_var: statusVar[0],
        event_value: eventValue.trim() || "1",
        ...(factorVar[0] ? { factor_var: factorVar[0] } : {}),
      });
    }
    return buildProcParams({
      time_var: timeVar[0],
      status_var: statusVar[0],
      event_value: eventValue.trim() || "1",
      covariates,
      ...(strataVar[0] ? { strata_var: strataVar[0] } : {}),
      ties,
      ...(timeDepExpr.trim() ? { time_dep_expr: timeDepExpr.trim() } : {}),
      save_survival: saveSurv,
      save_hazard: saveSurv,
      save_xb: saveSurv,
    });
  };

  const handleReset = () => {
    setTimeVar([]);
    setStatusVar([]);
    setFactorVar([]);
    setCovariates([]);
    setStrataVar([]);
    setEventValue("1");
    setTimeDepExpr("");
    setSaveSurv(false);
    setError(null);
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure(procedureId, buildParams());
      pushToast("Survival Analysis selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Survival Analysis"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() => (canRun ? { procedureId, params: buildParams() } : null)}
      helpText="Life Tables (Gehan-Wilcoxon), Kaplan-Meier (Log Rank/Breslow/Tarone-Ware), dan Cox Regression (Breslow/Efron, Schoenfeld PH)."
    >
      <div className="space-y-3 text-xs">
        <div className="flex gap-1 border-b border-slate-200 dark:border-slate-700 pb-2">
          {(
            [
              ["life_tables", "Life Tables"],
              ["kaplan_meier", "Kaplan-Meier"],
              ["cox", "Cox Regression"],
            ] as const
          ).map(([id, label]) => (
            <button
              key={id}
              type="button"
              onClick={() => setTab(id)}
              className={`px-2.5 py-1 rounded font-medium ${
                tab === id
                  ? "bg-blue-600 text-white"
                  : "bg-slate-100 dark:bg-slate-800 text-slate-700 dark:text-slate-300"
              }`}
            >
              {label}
            </button>
          ))}
        </div>

        <VariableTransferList
          variables={variables}
          sourceFilter="all"
          buckets={[
            {
              id: "time",
              label: "Time Variable (numeric):",
              mode: "single",
              filter: "numeric",
              selected: timeVar,
              onChange: setTimeVar,
              heightClass: "h-12",
            },
            {
              id: "status",
              label: "Status Variable:",
              mode: "single",
              filter: "all",
              selected: statusVar,
              onChange: setStatusVar,
              heightClass: "h-12",
            },
            ...(tab === "cox"
              ? [
                  {
                    id: "covs",
                    label: "Covariates (numeric):",
                    mode: "multiple" as const,
                    filter: "numeric" as const,
                    selected: covariates,
                    onChange: setCovariates,
                    heightClass: "h-20",
                  },
                  {
                    id: "strata",
                    label: "Strata (optional):",
                    mode: "single" as const,
                    filter: "all" as const,
                    selected: strataVar,
                    onChange: setStrataVar,
                    heightClass: "h-12",
                  },
                ]
              : [
                  {
                    id: "factor",
                    label: "Factor (optional):",
                    mode: "single" as const,
                    filter: "all" as const,
                    selected: factorVar,
                    onChange: setFactorVar,
                    heightClass: "h-12",
                  },
                ]),
          ]}
        />

        <div className="flex flex-wrap items-center gap-4">
          <label className="flex items-center gap-1.5">
            <span>Event Value:</span>
            <input
              type="text"
              value={eventValue}
              onChange={(e) => setEventValue(e.target.value)}
              className="w-16 border border-slate-300 dark:border-slate-600 rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
            />
          </label>
          {tab === "life_tables" && (
            <label className="flex items-center gap-1.5">
              <span>Interval Width:</span>
              <input
                type="number"
                step="0.5"
                min={0.1}
                value={intervalWidth}
                onChange={(e) => setIntervalWidth(Number(e.target.value))}
                className="w-16 border border-slate-300 dark:border-slate-600 rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
              />
            </label>
          )}
          {tab === "cox" && (
            <>
              <label className="flex items-center gap-1.5">
                <span>Ties:</span>
                <select
                  value={ties}
                  onChange={(e) => setTies(e.target.value)}
                  className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
                >
                  <option value="breslow">Breslow</option>
                  <option value="efron">Efron</option>
                </select>
              </label>
              <label className="flex items-center gap-1.5">
                <input
                  type="checkbox"
                  checked={saveSurv}
                  onChange={(e) => setSaveSurv(e.target.checked)}
                />
                <span>Save SUR/HAZ/XBE</span>
              </label>
              <label className="flex items-center gap-1.5 w-full">
                <span>Time-Dependent Expr (using T_):</span>
                <input
                  type="text"
                  value={timeDepExpr}
                  onChange={(e) => setTimeDepExpr(e.target.value)}
                  placeholder="e.g. T_ * age"
                  className="flex-1 border border-slate-300 dark:border-slate-600 rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
                />
              </label>
            </>
          )}
        </div>
      </div>
    </SpssDialogShell>
  );
};
