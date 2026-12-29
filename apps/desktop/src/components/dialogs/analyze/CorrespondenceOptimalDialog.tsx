import React, { useEffect, useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

type DimMode = "correspondence" | "catpca" | "catreg";

export const CorrespondenceOptimalDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const open =
    activeDialog === "analyze_correspondence" || activeDialog === "analyze_optimal_scaling";
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [mode, setMode] = useState<DimMode>("correspondence");
  const [rowVar, setRowVar] = useState<string[]>([]);
  const [colVar, setColVar] = useState<string[]>([]);
  const [vars, setVars] = useState<string[]>([]);
  const [depVar, setDepVar] = useState<string[]>([]);
  const [indepVars, setIndepVars] = useState<string[]>([]);
  const [nDims, setNDims] = useState(2);
  const [defaultScaling, setDefaultScaling] = useState("ordinal");
  const [saveScores, setSaveScores] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (activeDialog === "analyze_correspondence") {
      setMode("correspondence");
    } else if (activeDialog === "analyze_optimal_scaling") {
      setMode("catpca");
    }
  }, [activeDialog]);

  const procedureId =
    mode === "correspondence"
      ? "ml.correspondence"
      : mode === "catpca"
        ? "ml.catpca"
        : "ml.catreg";

  const canRun =
    mode === "correspondence"
      ? (rowVar.length === 1 && colVar.length === 1) || vars.length >= 2
      : mode === "catpca"
        ? vars.length >= 2
        : depVar.length === 1 && indepVars.length >= 1;

  const buildParams = (): ProcedureParams => {
    if (mode === "correspondence") {
      if (rowVar.length === 1 && colVar.length === 1 && vars.length === 0) {
        return buildProcParams(
          { row_var: rowVar[0], col_var: colVar[0], n_dimensions: nDims },
          new Set(["n_dimensions"]),
        );
      }
      return buildProcParams(
        { variables: vars, n_dimensions: nDims },
        new Set(["n_dimensions"]),
      );
    }
    if (mode === "catpca") {
      return buildProcParams(
        {
          variables: vars,
          n_dimensions: nDims,
          default_scaling: defaultScaling,
          save_object_scores: saveScores,
        },
        new Set(["n_dimensions"]),
      );
    }
    return buildProcParams({
      dependent_var: depVar[0],
      independent_vars: indepVars,
      default_scaling: defaultScaling,
    });
  };

  const handleReset = () => {
    setRowVar([]);
    setColVar([]);
    setVars([]);
    setDepVar([]);
    setIndepVars([]);
    setNDims(2);
    setDefaultScaling("ordinal");
    setSaveScores(false);
    setError(null);
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure(procedureId, buildParams());
      pushToast("Analisis dimensi selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Correspondence & Optimal Scaling"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() => (canRun ? { procedureId, params: buildParams() } : null)}
      helpText="Simple/Multiple Correspondence Analysis (CA/MCA), Categorical PCA (CATPCA), dan Categorical Regression (CATREG)."
    >
      <div className="space-y-3 text-xs">
        <div className="flex gap-1 border-b border-slate-200 dark:border-slate-700 pb-2">
          {(
            [
              ["correspondence", "Correspondence (CA/MCA)"],
              ["catpca", "CATPCA (Optimal Scaling)"],
              ["catreg", "CATREG (Regression)"],
            ] as const
          ).map(([id, label]) => (
            <button
              key={id}
              type="button"
              onClick={() => setMode(id)}
              className={`px-2.5 py-1 rounded font-medium ${
                mode === id
                  ? "bg-blue-600 text-white"
                  : "bg-slate-100 dark:bg-slate-800 text-slate-700 dark:text-slate-300"
              }`}
            >
              {label}
            </button>
          ))}
        </div>

        {mode === "correspondence" && (
          <VariableTransferList
            variables={variables}
            sourceFilter="all"
            buckets={[
              {
                id: "row",
                label: "Row Variable (Simple CA):",
                mode: "single",
                filter: "all",
                selected: rowVar,
                onChange: setRowVar,
                heightClass: "h-12",
              },
              {
                id: "col",
                label: "Column Variable (Simple CA):",
                mode: "single",
                filter: "all",
                selected: colVar,
                onChange: setColVar,
                heightClass: "h-12",
              },
              {
                id: "mca",
                label: "Or 3+ Variables for MCA (HOMALS):",
                mode: "multiple",
                filter: "all",
                selected: vars,
                onChange: setVars,
                heightClass: "h-20",
              },
            ]}
          />
        )}

        {mode === "catpca" && (
          <VariableTransferList
            variables={variables}
            sourceFilter="all"
            buckets={[
              {
                id: "vars",
                label: "Analysis Variables (min. 2):",
                mode: "multiple",
                filter: "all",
                selected: vars,
                onChange: setVars,
                heightClass: "h-36",
              },
            ]}
          />
        )}

        {mode === "catreg" && (
          <VariableTransferList
            variables={variables}
            sourceFilter="all"
            buckets={[
              {
                id: "dep",
                label: "Dependent Variable:",
                mode: "single",
                filter: "all",
                selected: depVar,
                onChange: setDepVar,
                heightClass: "h-14",
              },
              {
                id: "indep",
                label: "Independent Variables:",
                mode: "multiple",
                filter: "all",
                selected: indepVars,
                onChange: setIndepVars,
                heightClass: "h-28",
              },
            ]}
          />
        )}

        <div className="flex flex-wrap items-center gap-4 pt-1">
          {mode !== "catreg" && (
            <label className="flex items-center gap-2">
              <span>Dimensions:</span>
              <input
                type="number"
                min={1}
                max={10}
                value={nDims}
                onChange={(e) => setNDims(Math.max(1, Number(e.target.value)))}
                className="w-16 border border-slate-300 dark:border-slate-600 rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
              />
            </label>
          )}
          {mode !== "correspondence" && (
            <label className="flex items-center gap-2">
              <span>Optimal Scaling Level:</span>
              <select
                value={defaultScaling}
                onChange={(e) => setDefaultScaling(e.target.value)}
                className="border border-slate-300 dark:border-slate-600 rounded px-2 py-0.5 bg-white dark:bg-slate-800"
              >
                <option value="nominal">Nominal</option>
                <option value="ordinal">Ordinal (Monotonic PAVA)</option>
                <option value="numeric">Numeric (Linear)</option>
              </select>
            </label>
          )}
          {mode === "catpca" && (
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={saveScores}
                onChange={(e) => setSaveScores(e.target.checked)}
              />
              <span>Save object scores</span>
            </label>
          )}
        </div>
      </div>
    </SpssDialogShell>
  );
};
