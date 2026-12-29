import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

export const FactorAnalysisDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_factor");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [selected, setSelected] = useState<string[]>([]);
  const [extraction, setExtraction] = useState("pca");
  const [criterion, setCriterion] = useState<"eigenvalue" | "fixed">("eigenvalue");
  const [eigenCutoff, setEigenCutoff] = useState(1.0);
  const [nFactors, setNFactors] = useState(2);
  const [rotation, setRotation] = useState("varimax");
  const [suppressSmall, setSuppressSmall] = useState(0.0);
  const [sortBySize, setSortBySize] = useState(true);
  const [saveScores, setSaveScores] = useState(false);
  const [scoreMethod, setScoreMethod] = useState("regression");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const canRun = selected.length >= 2;
  const buildParams = (): ProcedureParams =>
    buildProcParams(
      {
        variables: selected,
        extraction,
        extraction_criterion: criterion,
        eigenvalue_cutoff: eigenCutoff,
        ...(criterion === "fixed" ? { n_factors: nFactors } : {}),
        rotation,
        suppress_small: suppressSmall,
        sort_by_size: sortBySize,
        save_scores: saveScores,
        score_method: scoreMethod,
      },
      new Set(["n_factors"]),
    );

  const handleReset = () => {
    setSelected([]);
    setExtraction("pca");
    setCriterion("eigenvalue");
    setEigenCutoff(1.0);
    setNFactors(2);
    setRotation("varimax");
    setSuppressSmall(0.0);
    setSortBySize(true);
    setSaveScores(false);
    setScoreMethod("regression");
    setError(null);
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure("ml.factor_analysis", buildParams());
      pushToast("Factor Analysis selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Factor Analysis"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() =>
        canRun ? { procedureId: "ml.factor_analysis", params: buildParams() } : null
      }
      helpText="Ekstraksi PCA/PAF/ULS/GLS/ML, KMO & Bartlett, rotasi orthogonal/oblique, Scree Plot, dan penyimpanan skor faktor (FACi_1)."
    >
      <div className="space-y-3 text-xs">
        <VariableTransferList
          variables={variables}
          sourceFilter="numeric"
          buckets={[
            {
              id: "vars",
              label: "Variables (min. 2 numeric):",
              mode: "multiple",
              filter: "numeric",
              selected,
              onChange: setSelected,
              heightClass: "h-36",
            },
          ]}
        />
        <div className="grid grid-cols-2 gap-3">
          <label className="flex flex-col gap-1">
            <span className="font-medium">Extraction Method:</span>
            <select
              value={extraction}
              onChange={(e) => setExtraction(e.target.value)}
              className="border border-slate-300 dark:border-slate-600 rounded px-2 py-1 bg-white dark:bg-slate-800"
            >
              <option value="pca">Principal Components (PCA)</option>
              <option value="paf">Principal Axis Factoring (PAF)</option>
              <option value="uls">Unweighted Least Squares (ULS)</option>
              <option value="gls">Generalized Least Squares (GLS)</option>
              <option value="ml">Maximum Likelihood (ML)</option>
            </select>
          </label>
          <label className="flex flex-col gap-1">
            <span className="font-medium">Rotation:</span>
            <select
              value={rotation}
              onChange={(e) => setRotation(e.target.value)}
              className="border border-slate-300 dark:border-slate-600 rounded px-2 py-1 bg-white dark:bg-slate-800"
            >
              <option value="none">None</option>
              <option value="varimax">Varimax (Kaiser)</option>
              <option value="quartimax">Quartimax</option>
              <option value="equamax">Equamax</option>
              <option value="direct_oblimin">Direct Oblimin (Oblique)</option>
              <option value="promax">Promax (Oblique)</option>
            </select>
          </label>
        </div>

        <div className="grid grid-cols-2 gap-3 border-t border-slate-200 dark:border-slate-700 pt-2">
          <div className="space-y-1.5">
            <span className="font-medium block">Extract:</span>
            <label className="flex items-center gap-2">
              <input
                type="radio"
                checked={criterion === "eigenvalue"}
                onChange={() => setCriterion("eigenvalue")}
              />
              <span>Eigenvalues &gt;</span>
              <input
                type="number"
                step="0.1"
                min={0}
                value={eigenCutoff}
                disabled={criterion !== "eigenvalue"}
                onChange={(e) => setEigenCutoff(Number(e.target.value))}
                className="w-16 border border-slate-300 dark:border-slate-600 rounded px-1 py-0.5 bg-white dark:bg-slate-800"
              />
            </label>
            <label className="flex items-center gap-2">
              <input
                type="radio"
                checked={criterion === "fixed"}
                onChange={() => setCriterion("fixed")}
              />
              <span>Fixed number of factors:</span>
              <input
                type="number"
                min={1}
                max={Math.max(1, selected.length)}
                value={nFactors}
                disabled={criterion !== "fixed"}
                onChange={(e) => setNFactors(Math.max(1, Number(e.target.value)))}
                className="w-16 border border-slate-300 dark:border-slate-600 rounded px-1 py-0.5 bg-white dark:bg-slate-800"
              />
            </label>
          </div>

          <div className="space-y-1.5">
            <span className="font-medium block">Options &amp; Scores:</span>
            <label className="flex items-center gap-2">
              <input
                type="checkbox"
                checked={sortBySize}
                onChange={(e) => setSortBySize(e.target.checked)}
              />
              <span>Sorted by size</span>
            </label>
            <label className="flex items-center gap-2">
              <span>Suppress small (&lt;):</span>
              <input
                type="number"
                step="0.05"
                min={0}
                max={0.9}
                value={suppressSmall}
                onChange={(e) => setSuppressSmall(Number(e.target.value))}
                className="w-16 border border-slate-300 dark:border-slate-600 rounded px-1 py-0.5 bg-white dark:bg-slate-800"
              />
            </label>
            <div className="flex items-center gap-2">
              <label className="flex items-center gap-1.5">
                <input
                  type="checkbox"
                  checked={saveScores}
                  onChange={(e) => setSaveScores(e.target.checked)}
                />
                <span>Save scores:</span>
              </label>
              <select
                value={scoreMethod}
                disabled={!saveScores}
                onChange={(e) => setScoreMethod(e.target.value)}
                className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
              >
                <option value="regression">Regression</option>
                <option value="bartlett">Bartlett</option>
                <option value="anderson_rubin">Anderson-Rubin</option>
              </select>
            </div>
          </div>
        </div>
      </div>
    </SpssDialogShell>
  );
};
