import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

export const ExploreDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_explore");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [dependents, setDependents] = useState<string[]>([]);
  const [factors, setFactors] = useState<string[]>([]);
  const [mEstimators, setMEstimators] = useState(true);
  const [extremes, setExtremes] = useState(true);
  const [normalityTests, setNormalityTests] = useState(true);
  const [leveneTest, setLeveneTest] = useState(true);
  const [boxplot, setBoxplot] = useState(true);
  const [qqPlot, setQqPlot] = useState(true);
  const [confLevel, setConfLevel] = useState("95");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const buildParams = (): ProcedureParams =>
    buildProcParams({
      dependent_vars: dependents,
      factor_vars: factors.length > 0 ? factors : undefined,
      m_estimators: mEstimators,
      extremes,
      normality_tests: normalityTests,
      levene_test: leveneTest,
      boxplot,
      qq_plot: qqPlot,
      confidence_level: (parseFloat(confLevel) || 95) / 100,
    });

  const handleReset = () => {
    setDependents([]);
    setFactors([]);
    setMEstimators(true);
    setExtremes(true);
    setNormalityTests(true);
    setLeveneTest(true);
    setBoxplot(true);
    setQqPlot(true);
    setConfLevel("95");
    setError(null);
  };

  const handleOk = async () => {
    if (dependents.length === 0) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure(
        "base.explore",
        buildParams(),
        undefined,
        (parseFloat(confLevel) || 95) / 100,
      );
      pushToast("Explore (Normality & Homogeneity) selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Explore"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={dependents.length === 0}
      busy={busy}
      error={error}
      buildProcedurePaste={() =>
        dependents.length > 0 ? { procedureId: "base.explore", params: buildParams() } : null
      }
      helpText="Statistik eksplorasi: Descriptives + CI, M-Estimators, Extreme Values, Shapiro-Wilk (Royston), KS-Lilliefors, dan Levene Test."
    >
      <div className="flex flex-col gap-3">
        <VariableTransferList
          variables={variables}
          buckets={[
            {
              id: "deps",
              label: "Dependent List (Numeric):",
              mode: "multiple",
              filter: "numeric",
              selected: dependents,
              onChange: setDependents,
              heightClass: "h-24",
            },
            {
              id: "factors",
              label: "Factor List (Optional Grouping):",
              mode: "multiple",
              filter: "all",
              selected: factors,
              onChange: setFactors,
              heightClass: "h-20",
            },
          ]}
        />

        <div
          className="grid grid-cols-2 gap-3 rounded-sm border p-2.5"
          style={{ borderColor: "var(--snv-border)" }}
        >
          <div className="flex flex-col gap-1.5">
            <span className="text-[12.5px] font-semibold">Statistics</span>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={mEstimators}
                onChange={(e) => setMEstimators(e.target.checked)}
              />
              <span>M-estimators (Huber, Tukey, Hampel, Andrews)</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={extremes}
                onChange={(e) => setExtremes(e.target.checked)}
              />
              <span>Outliers / Extreme Values (Top 5 & Bottom 5)</span>
            </label>
            <label className="flex items-center gap-2 text-[12.5px]">
              <span>Confidence Interval for Mean (%):</span>
              <input
                type="number"
                min={50}
                max={99.9}
                step={1}
                value={confLevel}
                onChange={(e) => setConfLevel(e.target.value)}
                className="h-6 w-16 rounded-sm border px-1.5"
                style={{
                  backgroundColor: "var(--snv-surface)",
                  borderColor: "var(--snv-border)",
                }}
              />
            </label>
          </div>

          <div className="flex flex-col gap-1.5">
            <span className="text-[12.5px] font-semibold">Normality, Homogeneity & Plots</span>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={normalityTests}
                onChange={(e) => setNormalityTests(e.target.checked)}
              />
              <span>Normality tests (Shapiro-Wilk & KS-Lilliefors)</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={leveneTest}
                onChange={(e) => setLeveneTest(e.target.checked)}
              />
              <span>Levene test of homogeneity of variance</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={boxplot}
                onChange={(e) => setBoxplot(e.target.checked)}
              />
              <span>Boxplot</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={qqPlot}
                onChange={(e) => setQqPlot(e.target.checked)}
              />
              <span>Normal Q-Q Plot</span>
            </label>
          </div>
        </div>
      </div>
    </SpssDialogShell>
  );
};
