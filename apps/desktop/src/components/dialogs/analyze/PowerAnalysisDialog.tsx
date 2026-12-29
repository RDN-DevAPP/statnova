import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { buildProcParams } from "./FrequenciesDialog";

export const PowerAnalysisDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_power_analysis");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const pushToast = useAppStore((s) => s.pushToast);

  const [testType, setTestType] = useState("independent_t");
  const [goal, setGoal] = useState<"sample_size" | "power">("sample_size");
  const [alpha, setAlpha] = useState(0.05);
  const [power, setPower] = useState(0.8);
  const [effectSize, setEffectSize] = useState(0.5);
  const [sampleSize, setSampleSize] = useState(64);
  const [nGroups, setNGroups] = useState(3);
  const [nPredictors, setNPredictors] = useState(3);
  const [twoSided, setTwoSided] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const buildParams = (): ProcedureParams =>
    buildProcParams({
      test_type: testType,
      goal,
      alpha,
      power,
      effect_size: effectSize,
      sample_size: sampleSize,
      n_groups: nGroups,
      n_predictors: nPredictors,
      two_sided: twoSided,
    });

  const handleOk = async () => {
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure("addons.power_analysis", buildParams());
      pushToast("Power Analysis selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Power Analysis"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={() => {
        setTestType("independent_t");
        setGoal("sample_size");
        setAlpha(0.05);
        setPower(0.8);
        setEffectSize(0.5);
        setSampleSize(64);
        setNGroups(3);
        setNPredictors(3);
        setTwoSided(true);
        setError(null);
      }}
      busy={busy}
      error={error}
      buildProcedurePaste={() => ({
        procedureId: "addons.power_analysis",
        params: buildParams(),
      })}
      helpText="Estimasi ukuran sampel atau power statistik (berjalan pada dataset kosong/0 baris) dengan grafik kurva Power vs N."
    >
      <div className="space-y-3 text-xs">
        <div className="grid grid-cols-2 gap-3">
          <label className="flex flex-col gap-1">
            <span className="font-medium">Statistical Test:</span>
            <select
              value={testType}
              onChange={(e) => setTestType(e.target.value)}
              className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
            >
              <option value="one_sample_t">Means: One-Sample T Test (d)</option>
              <option value="independent_t">Means: Independent-Samples T Test (d)</option>
              <option value="paired_t">Means: Paired-Samples T Test (dz)</option>
              <option value="one_way_anova">Means: One-Way ANOVA (Cohen&apos;s f)</option>
              <option value="one_proportion">Proportions: One-Sample (h / p-p0)</option>
              <option value="two_proportions">Proportions: Two Independent (h)</option>
              <option value="mcnemar">Proportions: Related / McNemar</option>
              <option value="pearson_corr">Correlations: Pearson r</option>
              <option value="spearman_corr">Correlations: Spearman rho</option>
              <option value="linear_regression">Regression: Linear (f^2 or R^2)</option>
            </select>
          </label>
          <label className="flex flex-col gap-1">
            <span className="font-medium">Test Assumption / Goal:</span>
            <select
              value={goal}
              onChange={(e) => setGoal(e.target.value as "sample_size" | "power")}
              className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
            >
              <option value="sample_size">Estimate Sample Size</option>
              <option value="power">Estimate Power</option>
            </select>
          </label>
        </div>

        <div className="grid grid-cols-3 gap-3">
          <label className="flex flex-col gap-1">
            <span>Significance (Alpha):</span>
            <input
              type="number"
              step="0.01"
              min={0.0001}
              max={0.5}
              value={alpha}
              onChange={(e) => setAlpha(Number(e.target.value) || 0.05)}
              className="border rounded px-2 py-1 bg-white dark:bg-slate-800"
            />
          </label>
          <label className="flex flex-col gap-1">
            <span>Effect Size:</span>
            <input
              type="number"
              step="0.05"
              min={0.01}
              max={10}
              value={effectSize}
              onChange={(e) => setEffectSize(Number(e.target.value) || 0.5)}
              className="border rounded px-2 py-1 bg-white dark:bg-slate-800"
            />
          </label>
          {goal === "sample_size" ? (
            <label className="flex flex-col gap-1">
              <span>Target Power (1 - Beta):</span>
              <input
                type="number"
                step="0.05"
                min={0.1}
                max={0.999}
                value={power}
                onChange={(e) => setPower(Number(e.target.value) || 0.8)}
                className="border rounded px-2 py-1 bg-white dark:bg-slate-800"
              />
            </label>
          ) : (
            <label className="flex flex-col gap-1">
              <span>Sample Size (per group / N):</span>
              <input
                type="number"
                min={4}
                max={100000}
                value={sampleSize}
                onChange={(e) => setSampleSize(Number(e.target.value) || 64)}
                className="border rounded px-2 py-1 bg-white dark:bg-slate-800"
              />
            </label>
          )}
        </div>

        <div className="flex items-center gap-4">
          {testType === "one_way_anova" && (
            <label className="flex items-center gap-1.5">
              <span>Groups (k):</span>
              <input
                type="number"
                min={2}
                max={50}
                value={nGroups}
                onChange={(e) => setNGroups(Number(e.target.value) || 3)}
                className="w-16 border rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
              />
            </label>
          )}
          {testType === "linear_regression" && (
            <label className="flex items-center gap-1.5">
              <span>Predictors (p):</span>
              <input
                type="number"
                min={1}
                max={50}
                value={nPredictors}
                onChange={(e) => setNPredictors(Number(e.target.value) || 3)}
                className="w-16 border rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
              />
            </label>
          )}
          <label className="flex items-center gap-1.5">
            <input
              type="checkbox"
              checked={twoSided}
              onChange={(e) => setTwoSided(e.target.checked)}
            />
            <span>Two-sided test</span>
          </label>
        </div>
      </div>
    </SpssDialogShell>
  );
};
