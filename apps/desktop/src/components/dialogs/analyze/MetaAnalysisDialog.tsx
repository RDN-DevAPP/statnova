import React, { useEffect, useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

type MetaTab = "continuous" | "binary" | "precalculated" | "regression";

export const MetaAnalysisDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const open =
    activeDialog === "analyze_meta_continuous" ||
    activeDialog === "analyze_meta_binary" ||
    activeDialog === "analyze_meta_precalculated" ||
    activeDialog === "analyze_meta_regression";

  const [tab, setTab] = useState<MetaTab>("continuous");
  const [studyVar, setStudyVar] = useState("");
  const [subgroupVar, setSubgroupVar] = useState("");
  const [estimator, setEstimator] = useState("dl");
  const [knappHartung, setKnappHartung] = useState(false);

  // Continuous
  const [n1Var, setN1Var] = useState("");
  const [mean1Var, setMean1Var] = useState("");
  const [sd1Var, setSd1Var] = useState("");
  const [n2Var, setN2Var] = useState("");
  const [mean2Var, setMean2Var] = useState("");
  const [sd2Var, setSd2Var] = useState("");
  const [contEffect, setContEffect] = useState("hedges_g");

  // Binary
  const [ev1Var, setEv1Var] = useState("");
  const [nev1Var, setNev1Var] = useState("");
  const [ev2Var, setEv2Var] = useState("");
  const [nev2Var, setNev2Var] = useState("");
  const [binEffect, setBinEffect] = useState("log_or");

  // Precalculated / Regression
  const [effectVar, setEffectVar] = useState("");
  const [seVar, setSeVar] = useState("");
  const [covariates, setCovariates] = useState<string[]>([]);

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (activeDialog === "analyze_meta_continuous") setTab("continuous");
    else if (activeDialog === "analyze_meta_binary") setTab("binary");
    else if (activeDialog === "analyze_meta_precalculated") setTab("precalculated");
    else if (activeDialog === "analyze_meta_regression") setTab("regression");
  }, [activeDialog]);

  const numVars = variables.filter((v) => v.var_type.kind === "numeric");

  const procId =
    tab === "continuous"
      ? "addons.meta_continuous"
      : tab === "binary"
        ? "addons.meta_binary"
        : tab === "precalculated"
          ? "addons.meta_precalculated"
          : "addons.meta_regression";

  const canRun =
    tab === "continuous"
      ? Boolean(n1Var && mean1Var && sd1Var && n2Var && mean2Var && sd2Var)
      : tab === "binary"
        ? Boolean(ev1Var && nev1Var && ev2Var && nev2Var)
        : tab === "precalculated"
          ? Boolean(effectVar && seVar)
          : Boolean(effectVar && seVar && covariates.length > 0);

  const buildParams = (): ProcedureParams => {
    const common: Record<string, unknown> = {
      estimator,
      knapp_hartung: knappHartung,
      ...(studyVar ? { study_var: studyVar } : {}),
      ...(subgroupVar ? { subgroup_var: subgroupVar } : {}),
    };
    if (tab === "continuous") {
      return buildProcParams({
        ...common,
        n1_var: n1Var,
        mean1_var: mean1Var,
        sd1_var: sd1Var,
        n2_var: n2Var,
        mean2_var: mean2Var,
        sd2_var: sd2Var,
        effect_type: contEffect,
      });
    }
    if (tab === "binary") {
      return buildProcParams({
        ...common,
        event1_var: ev1Var,
        nonevent1_var: nev1Var,
        event2_var: ev2Var,
        nonevent2_var: nev2Var,
        effect_type: binEffect,
      });
    }
    if (tab === "precalculated") {
      return buildProcParams({ ...common, effect_var: effectVar, se_var: seVar });
    }
    return buildProcParams({
      ...common,
      effect_var: effectVar,
      se_var: seVar,
      covariates,
    });
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure(procId, buildParams());
      pushToast("Meta-Analysis selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const selectNum = (label: string, value: string, onChange: (v: string) => void) => (
    <label className="flex flex-col gap-1">
      <span>{label}:</span>
      <select
        value={value}
        onChange={(e) => onChange(e.target.value)}
        className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
      >
        <option value="">-- Select --</option>
        {numVars.map((v) => (
          <option key={v.name} value={v.name}>
            {v.name}
          </option>
        ))}
      </select>
    </label>
  );

  return (
    <SpssDialogShell
      title="Meta-Analysis"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={() => {
        setStudyVar("");
        setSubgroupVar("");
        setN1Var("");
        setMean1Var("");
        setSd1Var("");
        setN2Var("");
        setMean2Var("");
        setSd2Var("");
        setEv1Var("");
        setNev1Var("");
        setEv2Var("");
        setNev2Var("");
        setEffectVar("");
        setSeVar("");
        setCovariates([]);
        setError(null);
      }}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() => (canRun ? { procedureId: procId, params: buildParams() } : null)}
      helpText="Fixed/Random-Effects Meta-Analysis (DL, REML, PM, HS) dengan Knapp-Hartung, Subgroup, Egger's Test, Trim-and-Fill, Forest & Funnel Plot."
    >
      <div className="space-y-3 text-xs">
        <div className="flex gap-1 border-b border-slate-200 dark:border-slate-700 pb-2">
          {(
            [
              ["continuous", "Continuous"],
              ["binary", "Binary"],
              ["precalculated", "Pre-Calculated"],
              ["regression", "Meta-Regression"],
            ] as const
          ).map(([id, label]) => (
            <button
              key={id}
              type="button"
              onClick={() => setTab(id)}
              className={`px-2.5 py-1 rounded text-xs font-medium ${
                tab === id
                  ? "bg-blue-600 text-white"
                  : "bg-slate-100 dark:bg-slate-800 text-slate-700 dark:text-slate-300"
              }`}
            >
              {label}
            </button>
          ))}
        </div>

        {tab === "continuous" && (
          <div className="grid grid-cols-3 gap-2">
            {selectNum("N1 (Treatment)", n1Var, setN1Var)}
            {selectNum("Mean1", mean1Var, setMean1Var)}
            {selectNum("SD1", sd1Var, setSd1Var)}
            {selectNum("N2 (Control)", n2Var, setN2Var)}
            {selectNum("Mean2", mean2Var, setMean2Var)}
            {selectNum("SD2", sd2Var, setSd2Var)}
            <label className="flex flex-col gap-1 col-span-3">
              <span>Effect Size Metric:</span>
              <select
                value={contEffect}
                onChange={(e) => setContEffect(e.target.value)}
                className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
              >
                <option value="hedges_g">Hedges&apos; g (Unbiased SMD)</option>
                <option value="cohen_d">Cohen&apos;s d (SMD)</option>
                <option value="mean_diff">Mean Difference (MD)</option>
              </select>
            </label>
          </div>
        )}

        {tab === "binary" && (
          <div className="grid grid-cols-2 gap-2">
            {selectNum("Events (Group 1)", ev1Var, setEv1Var)}
            {selectNum("Non-Events (Group 1)", nev1Var, setNev1Var)}
            {selectNum("Events (Group 2)", ev2Var, setEv2Var)}
            {selectNum("Non-Events (Group 2)", nev2Var, setNev2Var)}
            <label className="flex flex-col gap-1 col-span-2">
              <span>Effect Size Metric:</span>
              <select
                value={binEffect}
                onChange={(e) => setBinEffect(e.target.value)}
                className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
              >
                <option value="log_or">Log Odds Ratio</option>
                <option value="log_rr">Log Risk Ratio</option>
                <option value="rd">Risk Difference</option>
              </select>
            </label>
          </div>
        )}

        {(tab === "precalculated" || tab === "regression") && (
          <div className="space-y-2">
            <div className="grid grid-cols-2 gap-2">
              {selectNum("Effect Size Variable", effectVar, setEffectVar)}
              {selectNum("Standard Error Variable", seVar, setSeVar)}
            </div>
            {tab === "regression" && (
              <VariableTransferList
                variables={numVars}
                buckets={[
                  {
                    id: "covariates",
                    label: "Moderator / Covariates",
                    mode: "multiple",
                    selected: covariates,
                    onChange: setCovariates,
                  },
                ]}
              />
            )}
          </div>
        )}

        <div className="grid grid-cols-3 gap-2 pt-1 border-t border-slate-200 dark:border-slate-700">
          <label className="flex flex-col gap-1">
            <span>Estimator:</span>
            <select
              value={estimator}
              onChange={(e) => setEstimator(e.target.value)}
              className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
            >
              <option value="dl">Random: DerSimonian-Laird</option>
              <option value="reml">Random: REML</option>
              <option value="pm">Random: Paule-Mandel</option>
              <option value="hs">Random: Hunter-Schmidt</option>
              <option value="fixed">Fixed-Effect (IV)</option>
            </select>
          </label>
          <label className="flex flex-col gap-1">
            <span>Study ID (optional):</span>
            <select
              value={studyVar}
              onChange={(e) => setStudyVar(e.target.value)}
              className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
            >
              <option value="">-- Row Index --</option>
              {variables.map((v) => (
                <option key={v.name} value={v.name}>
                  {v.name}
                </option>
              ))}
            </select>
          </label>
          <label className="flex flex-col gap-1">
            <span>Subgroup (optional):</span>
            <select
              value={subgroupVar}
              onChange={(e) => setSubgroupVar(e.target.value)}
              className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
            >
              <option value="">-- None --</option>
              {variables.map((v) => (
                <option key={v.name} value={v.name}>
                  {v.name}
                </option>
              ))}
            </select>
          </label>
        </div>

        <label className="flex items-center gap-1.5">
          <input
            type="checkbox"
            checked={knappHartung}
            onChange={(e) => setKnappHartung(e.target.checked)}
          />
          <span>Apply Knapp-Hartung standard error adjustment</span>
        </label>
      </div>
    </SpssDialogShell>
  );
};
