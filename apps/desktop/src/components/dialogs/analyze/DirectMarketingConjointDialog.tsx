import React, { useEffect, useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

type DmTab = "rfm" | "direct_marketing" | "orthogonal_design" | "conjoint";

const DEFAULT_FACTORS = JSON.stringify(
  [
    { name: "Price", levels: ["Low", "Medium", "High"] },
    { name: "Brand", levels: ["Alpha", "Beta"] },
    { name: "Warranty", levels: ["1Yr", "3Yr"] },
  ],
  null,
  2,
);

export const DirectMarketingConjointDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const open =
    activeDialog === "analyze_direct_marketing" || activeDialog === "analyze_orthogonal_design";

  const [tab, setTab] = useState<DmTab>("rfm");

  // RFM
  const [recencyVar, setRecencyVar] = useState("");
  const [frequencyVar, setFrequencyVar] = useState("");
  const [monetaryVar, setMonetaryVar] = useState("");
  const [nBins, setNBins] = useState(5);
  const [nested, setNested] = useState(true);
  const [saveScores, setSaveScores] = useState(true);

  // Direct Marketing
  const [dmMode, setDmMode] = useState("prospect_profiles");
  const [responseVar, setResponseVar] = useState("");
  const [segmentVar, setSegmentVar] = useState("");
  const [predictors, setPredictors] = useState<string[]>([]);

  // Orthogonal Design
  const [factorsJson, setFactorsJson] = useState(DEFAULT_FACTORS);
  const [holdoutCount, setHoldoutCount] = useState(2);

  // Conjoint
  const [scoreVar, setScoreVar] = useState("");
  const [factorVars, setFactorVars] = useState<string[]>([]);
  const [holdoutVar, setHoldoutVar] = useState("");

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (activeDialog === "analyze_orthogonal_design") setTab("orthogonal_design");
    else if (activeDialog === "analyze_direct_marketing") setTab("rfm");
  }, [activeDialog]);

  const numVars = variables.filter((v) => v.var_type.kind === "numeric");

  const procId =
    tab === "rfm"
      ? "addons.rfm"
      : tab === "direct_marketing"
        ? "addons.direct_marketing"
        : tab === "orthogonal_design"
          ? "addons.orthogonal_design"
          : "addons.conjoint";

  const canRun =
    tab === "rfm"
      ? Boolean(recencyVar && frequencyVar && monetaryVar)
      : tab === "direct_marketing"
        ? Boolean(responseVar && (dmMode === "propensity" ? predictors.length > 0 : segmentVar))
        : tab === "orthogonal_design"
          ? factorsJson.trim().length > 0
          : Boolean(scoreVar && factorVars.length > 0);

  const buildParams = (): ProcedureParams => {
    if (tab === "rfm") {
      return buildProcParams({
        recency_var: recencyVar,
        frequency_var: frequencyVar,
        monetary_var: monetaryVar,
        n_bins: nBins,
        nested,
        save_scores: saveScores,
      });
    }
    if (tab === "direct_marketing") {
      return buildProcParams({
        mode: dmMode,
        response_var: responseVar,
        ...(segmentVar ? { segment_var: segmentVar } : {}),
        ...(predictors.length > 0 ? { predictors } : {}),
      });
    }
    if (tab === "orthogonal_design") {
      return buildProcParams({
        factors_json: factorsJson,
        holdout_count: holdoutCount,
      });
    }
    return buildProcParams({
      score_var: scoreVar,
      factor_vars: factorVars,
      ...(holdoutVar ? { holdout_var: holdoutVar } : {}),
    });
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure(procId, buildParams());
      pushToast("Prosedur Direct Marketing / Conjoint selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Direct Marketing, Orthogonal Design & Conjoint"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={() => {
        setRecencyVar("");
        setFrequencyVar("");
        setMonetaryVar("");
        setResponseVar("");
        setSegmentVar("");
        setPredictors([]);
        setFactorsJson(DEFAULT_FACTORS);
        setScoreVar("");
        setFactorVars([]);
        setHoldoutVar("");
        setError(null);
      }}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() => (canRun ? { procedureId: procId, params: buildParams() } : null)}
      helpText="RFM Scoring, Prospect/Control/Propensity Direct Marketing, Orthogonal Design (berjalan di 0 baris), dan Conjoint Analysis."
    >
      <div className="space-y-3 text-xs">
        <div className="flex gap-1 border-b border-slate-200 dark:border-slate-700 pb-2">
          {(
            [
              ["rfm", "RFM Analysis"],
              ["direct_marketing", "Direct Marketing"],
              ["orthogonal_design", "Orthogonal Design"],
              ["conjoint", "Conjoint Analysis"],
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

        {tab === "rfm" && (
          <div className="space-y-2">
            <div className="grid grid-cols-3 gap-2">
              {(
                [
                  ["Recency", recencyVar, setRecencyVar],
                  ["Frequency", frequencyVar, setFrequencyVar],
                  ["Monetary", monetaryVar, setMonetaryVar],
                ] as const
              ).map(([label, val, setter]) => (
                <label key={label} className="flex flex-col gap-1">
                  <span>{label}:</span>
                  <select
                    value={val}
                    onChange={(e) => setter(e.target.value)}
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
              ))}
            </div>
            <div className="flex items-center gap-4">
              <label className="flex items-center gap-1.5">
                <span>Bins:</span>
                <input
                  type="number"
                  min={2}
                  max={9}
                  value={nBins}
                  onChange={(e) => setNBins(Number(e.target.value) || 5)}
                  className="w-16 border rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
                />
              </label>
              <label className="flex items-center gap-1.5">
                <input
                  type="checkbox"
                  checked={nested}
                  onChange={(e) => setNested(e.target.checked)}
                />
                <span>Nested binning</span>
              </label>
              <label className="flex items-center gap-1.5">
                <input
                  type="checkbox"
                  checked={saveScores}
                  onChange={(e) => setSaveScores(e.target.checked)}
                />
                <span>Save RFM_Score columns</span>
              </label>
            </div>
          </div>
        )}

        {tab === "direct_marketing" && (
          <div className="space-y-2">
            <div className="grid grid-cols-2 gap-2">
              <label className="flex flex-col gap-1">
                <span>Mode:</span>
                <select
                  value={dmMode}
                  onChange={(e) => setDmMode(e.target.value)}
                  className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                >
                  <option value="prospect_profiles">Prospect Profiles</option>
                  <option value="control_package">Control Package Test (Chi-Square)</option>
                  <option value="propensity">Propensity to Purchase (Lift)</option>
                </select>
              </label>
              <label className="flex flex-col gap-1">
                <span>Response Variable (0/1):</span>
                <select
                  value={responseVar}
                  onChange={(e) => setResponseVar(e.target.value)}
                  className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                >
                  <option value="">-- Select --</option>
                  {variables.map((v) => (
                    <option key={v.name} value={v.name}>
                      {v.name}
                    </option>
                  ))}
                </select>
              </label>
            </div>
            {dmMode !== "propensity" ? (
              <label className="flex flex-col gap-1">
                <span>Segment / Package Variable:</span>
                <select
                  value={segmentVar}
                  onChange={(e) => setSegmentVar(e.target.value)}
                  className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                >
                  <option value="">-- Select --</option>
                  {variables.map((v) => (
                    <option key={v.name} value={v.name}>
                      {v.name}
                    </option>
                  ))}
                </select>
              </label>
            ) : (
              <VariableTransferList
                variables={numVars}
                buckets={[
                  {
                    id: "predictors",
                    label: "Predictor Variables",
                    mode: "multiple",
                    selected: predictors,
                    onChange: setPredictors,
                  },
                ]}
              />
            )}
          </div>
        )}

        {tab === "orthogonal_design" && (
          <div className="space-y-2">
            <label className="flex flex-col gap-1">
              <span>Factors &amp; Levels (JSON Array):</span>
              <textarea
                rows={6}
                value={factorsJson}
                onChange={(e) => setFactorsJson(e.target.value)}
                className="font-mono text-[12.5px] border rounded p-2 bg-white dark:bg-slate-800"
              />
            </label>
            <label className="flex items-center gap-2">
              <span>Holdout Cards:</span>
              <input
                type="number"
                min={0}
                max={20}
                value={holdoutCount}
                onChange={(e) => setHoldoutCount(Number(e.target.value) || 0)}
                className="w-20 border rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
              />
            </label>
          </div>
        )}

        {tab === "conjoint" && (
          <div className="space-y-2">
            <div className="grid grid-cols-2 gap-2">
              <label className="flex flex-col gap-1">
                <span>Preference Score Variable:</span>
                <select
                  value={scoreVar}
                  onChange={(e) => setScoreVar(e.target.value)}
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
              <label className="flex flex-col gap-1">
                <span>Status / Holdout Variable (optional):</span>
                <select
                  value={holdoutVar}
                  onChange={(e) => setHoldoutVar(e.target.value)}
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
            <VariableTransferList
              variables={variables}
              buckets={[
                {
                  id: "factor_vars",
                  label: "Attribute Factors",
                  mode: "multiple",
                  selected: factorVars,
                  onChange: setFactorVars,
                },
              ]}
            />
          </div>
        )}
      </div>
    </SpssDialogShell>
  );
};
