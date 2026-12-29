import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

export const LinearRegressionDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_linear_regression");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [dependent, setDependent] = useState<string[]>([]);
  const [independents, setIndependents] = useState<string[]>([]);
  const [method, setMethod] = useState("enter");
  const [includeConstant, setIncludeConstant] = useState(true);
  const [pin, setPin] = useState(0.05);
  const [pout, setPout] = useState(0.1);
  const [robustSe, setRobustSe] = useState("none");
  const [collinearity, setCollinearity] = useState(true);
  const [collinearityDiag, setCollinearityDiag] = useState(false);
  const [durbinWatson, setDurbinWatson] = useState(true);
  const [heteroskedasticity, setHeteroskedasticity] = useState(true);
  const [casewise, setCasewise] = useState(false);
  const [plots, setPlots] = useState(true);
  const [savePred, setSavePred] = useState(false);
  const [saveZpred, setSaveZpred] = useState(false);
  const [saveResid, setSaveResid] = useState(false);
  const [saveZresid, setSaveZresid] = useState(false);
  const [saveSresid, setSaveSresid] = useState(false);
  const [saveDresid, setSaveDresid] = useState(false);
  const [saveMahal, setSaveMahal] = useState(false);
  const [saveCook, setSaveCook] = useState(false);
  const [saveLever, setSaveLever] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const canRun = dependent.length > 0 && independents.length > 0;

  const buildParams = (): ProcedureParams =>
    buildProcParams({
      dependent_var: dependent[0],
      independent_vars: independents,
      method,
      include_constant: includeConstant,
      pin,
      pout,
      robust_se: robustSe === "none" ? undefined : robustSe,
      collinearity,
      collinearity_diagnostics: collinearityDiag,
      durbin_watson: durbinWatson,
      heteroskedasticity,
      casewise,
      plots,
      save_predicted: savePred,
      save_zpred: saveZpred,
      save_residuals: saveResid,
      save_zresid: saveZresid,
      save_sresid: saveSresid,
      save_dresid: saveDresid,
      save_mahalanobis: saveMahal,
      save_cooks: saveCook,
      save_leverage: saveLever,
    });

  const handleReset = () => {
    setDependent([]);
    setIndependents([]);
    setMethod("enter");
    setIncludeConstant(true);
    setPin(0.05);
    setPout(0.1);
    setRobustSe("none");
    setCollinearity(true);
    setCollinearityDiag(false);
    setDurbinWatson(true);
    setHeteroskedasticity(true);
    setCasewise(false);
    setPlots(true);
    setSavePred(false);
    setSaveZpred(false);
    setSaveResid(false);
    setSaveZresid(false);
    setSaveSresid(false);
    setSaveDresid(false);
    setSaveMahal(false);
    setSaveCook(false);
    setSaveLever(false);
    setError(null);
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure("glm.linear_regression", buildParams());
      pushToast(`Linear Regression selesai (${dependent[0]})`, "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Linear Regression"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      maxWidthClass="max-w-[820px]"
      buildProcedurePaste={() =>
        canRun ? { procedureId: "glm.linear_regression", params: buildParams() } : null
      }
      helpText="Regresi Linear OLS/WLS dengan metode Enter/Stepwise/Forward/Backward, Tolerance & VIF, Durbin-Watson, uji Heteroskedastisitas (BP, Koenker, White, Glejser), Robust SE (HC0–HC3), dan 9 opsi Save Variables."
    >
      <div className="space-y-3 text-xs">
        <VariableTransferList
          variables={variables}
          sourceFilter="numeric"
          sourceHeightClass="h-48"
          buckets={[
            {
              id: "dep",
              label: "Dependent:",
              mode: "single",
              filter: "numeric",
              selected: dependent,
              onChange: setDependent,
              heightClass: "h-12",
            },
            {
              id: "indep",
              label: "Independent(s):",
              mode: "multiple",
              filter: "numeric",
              selected: independents,
              onChange: setIndependents,
              heightClass: "h-32",
            },
          ]}
        />

        <div className="grid grid-cols-3 gap-2.5">
          <fieldset className="border border-slate-300 dark:border-slate-600 rounded p-2 space-y-1.5">
            <legend className="px-1 font-semibold">Method & Criteria</legend>
            <label className="flex items-center justify-between gap-2">
              <span>Method:</span>
              <select
                value={method}
                onChange={(e) => setMethod(e.target.value)}
                className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
              >
                <option value="enter">Enter</option>
                <option value="stepwise">Stepwise</option>
                <option value="forward">Forward</option>
                <option value="backward">Backward</option>
                <option value="remove">Remove</option>
              </select>
            </label>
            <label className="flex items-center justify-between gap-2">
              <span>Robust SE:</span>
              <select
                value={robustSe}
                onChange={(e) => setRobustSe(e.target.value)}
                className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
              >
                <option value="none">Classical OLS</option>
                <option value="hc0">HC0 (White)</option>
                <option value="hc1">HC1</option>
                <option value="hc2">HC2</option>
                <option value="hc3">HC3 (SPSS Default)</option>
              </select>
            </label>
            <div className="flex gap-2">
              <label className="flex items-center gap-1">
                <span>Pin:</span>
                <input
                  type="number"
                  step="0.01"
                  value={pin}
                  onChange={(e) => setPin(Number(e.target.value))}
                  className="w-14 border border-slate-300 dark:border-slate-600 rounded px-1 py-0.5 bg-white dark:bg-slate-800"
                />
              </label>
              <label className="flex items-center gap-1">
                <span>Pout:</span>
                <input
                  type="number"
                  step="0.01"
                  value={pout}
                  onChange={(e) => setPout(Number(e.target.value))}
                  className="w-14 border border-slate-300 dark:border-slate-600 rounded px-1 py-0.5 bg-white dark:bg-slate-800"
                />
              </label>
            </div>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={includeConstant}
                onChange={(e) => setIncludeConstant(e.target.checked)}
              />
              <span>Include constant in equation</span>
            </label>
          </fieldset>

          <fieldset className="border border-slate-300 dark:border-slate-600 rounded p-2 space-y-1">
            <legend className="px-1 font-semibold">Statistics & Diagnostics</legend>
            <label className="flex items-center gap-1.5">
              <input type="checkbox" checked={collinearity} onChange={(e) => setCollinearity(e.target.checked)} />
              <span>Tolerance & VIF</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input type="checkbox" checked={collinearityDiag} onChange={(e) => setCollinearityDiag(e.target.checked)} />
              <span>Collinearity Diagnostics</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input type="checkbox" checked={durbinWatson} onChange={(e) => setDurbinWatson(e.target.checked)} />
              <span>Durbin-Watson</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input type="checkbox" checked={heteroskedasticity} onChange={(e) => setHeteroskedasticity(e.target.checked)} />
              <span>Heteroskedasticity (BP/White/Glejser)</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input type="checkbox" checked={casewise} onChange={(e) => setCasewise(e.target.checked)} />
              <span>Casewise Diagnostics (&gt; 3 SD)</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input type="checkbox" checked={plots} onChange={(e) => setPlots(e.target.checked)} />
              <span>Residual Charts (P-P, Hist, ZRESID)</span>
            </label>
          </fieldset>

          <fieldset className="border border-slate-300 dark:border-slate-600 rounded p-2">
            <legend className="px-1 font-semibold">Save to Dataset</legend>
            <div className="grid grid-cols-2 gap-1">
              <label className="flex items-center gap-1"><input type="checkbox" checked={savePred} onChange={(e) => setSavePred(e.target.checked)} /><span>PRE_1</span></label>
              <label className="flex items-center gap-1"><input type="checkbox" checked={saveZpred} onChange={(e) => setSaveZpred(e.target.checked)} /><span>ZPRED</span></label>
              <label className="flex items-center gap-1"><input type="checkbox" checked={saveResid} onChange={(e) => setSaveResid(e.target.checked)} /><span>RES_1</span></label>
              <label className="flex items-center gap-1"><input type="checkbox" checked={saveZresid} onChange={(e) => setSaveZresid(e.target.checked)} /><span>ZRE_1</span></label>
              <label className="flex items-center gap-1"><input type="checkbox" checked={saveSresid} onChange={(e) => setSaveSresid(e.target.checked)} /><span>SRE_1</span></label>
              <label className="flex items-center gap-1"><input type="checkbox" checked={saveDresid} onChange={(e) => setSaveDresid(e.target.checked)} /><span>DRE_1</span></label>
              <label className="flex items-center gap-1"><input type="checkbox" checked={saveMahal} onChange={(e) => setSaveMahal(e.target.checked)} /><span>MAH_1</span></label>
              <label className="flex items-center gap-1"><input type="checkbox" checked={saveCook} onChange={(e) => setSaveCook(e.target.checked)} /><span>COO_1</span></label>
              <label className="flex items-center gap-1"><input type="checkbox" checked={saveLever} onChange={(e) => setSaveLever(e.target.checked)} /><span>LEV_1</span></label>
            </div>
          </fieldset>
        </div>
      </div>
    </SpssDialogShell>
  );
};
