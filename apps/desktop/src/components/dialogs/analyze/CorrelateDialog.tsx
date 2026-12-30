import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

export const CorrelateDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const isBiv = activeDialog === "analyze_bivariate_corr";
  const isPart = activeDialog === "analyze_partial_corr";
  const isDist = activeDialog === "analyze_distances";
  const open = isBiv || isPart || isDist;

  const [selectedVars, setSelectedVars] = useState<string[]>([]);
  const [controlVars, setControlVars] = useState<string[]>([]);

  // Bivariate
  const [pearson, setPearson] = useState(true);
  const [spearman, setSpearman] = useState(false);
  const [kendall, setKendall] = useState(false);
  const [twoTailed, setTwoTailed] = useState(true);
  const [flagSig, setFlagSig] = useState(true);
  const [missingMode, setMissingMode] = useState<"pairwise" | "listwise">("pairwise");

  // Partial
  const [zeroOrder, setZeroOrder] = useState(true);

  // Distances
  const [metric, setMetric] = useState("euclidean");
  const [standardize, setStandardize] = useState("none");
  const [between, setBetween] = useState<"variables" | "cases">("variables");

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const buildReq = (): { procedureId: string; params: ProcedureParams } | null => {
    if (selectedVars.length < 2) return null;
    if (isBiv) {
      if (!pearson && !spearman && !kendall) return null;
      return {
        procedureId: "base.bivariate_corr",
        params: buildProcParams({
          variables: selectedVars,
          pearson,
          spearman,
          kendall,
          two_tailed: twoTailed,
          flag_significant: flagSig,
          missing: missingMode,
        }),
      };
    }
    if (isPart) {
      if (controlVars.length === 0) return null;
      return {
        procedureId: "base.partial_corr",
        params: buildProcParams({
          variables: selectedVars,
          control_vars: controlVars,
          two_tailed: twoTailed,
          zero_order: zeroOrder,
        }),
      };
    }
    return {
      procedureId: "base.distances",
      params: buildProcParams({
        variables: selectedVars,
        metric,
        standardize,
        between,
      }),
    };
  };

  const handleReset = () => {
    setSelectedVars([]);
    setControlVars([]);
    setPearson(true);
    setSpearman(false);
    setKendall(false);
    setTwoTailed(true);
    setFlagSig(true);
    setMissingMode("pairwise");
    setZeroOrder(true);
    setMetric("euclidean");
    setStandardize("none");
    setBetween("variables");
    setError(null);
  };

  const handleOk = async () => {
    const req = buildReq();
    if (!req) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure(
        req.procedureId,
        req.params,
        isBiv ? missingMode : "listwise",
      );
      pushToast("Analisis korelasi/jarak selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const title = isBiv
    ? "Bivariate Correlations"
    : isPart
      ? "Partial Correlations"
      : "Distances (Proximities)";

  return (
    <SpssDialogShell
      title={title}
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={buildReq() === null}
      busy={busy}
      error={error}
      buildProcedurePaste={buildReq}
      helpText="Matriks korelasi Pearson, Spearman, Kendall tau-b, korelasi parsial terkontrol, serta matriks jarak/kedekatan."
    >
      <div className="flex flex-col gap-3">
        <VariableTransferList
          variables={variables}
          sourceFilter="numeric"
          buckets={
            isPart
              ? [
                  {
                    id: "vars",
                    label: "Variables (min 2):",
                    mode: "multiple",
                    filter: "numeric",
                    selected: selectedVars,
                    onChange: setSelectedVars,
                    heightClass: "h-24",
                  },
                  {
                    id: "ctrl",
                    label: "Controlling for:",
                    mode: "multiple",
                    filter: "numeric",
                    selected: controlVars,
                    onChange: setControlVars,
                    heightClass: "h-20",
                  },
                ]
              : [
                  {
                    id: "vars",
                    label: "Variables (min 2):",
                    mode: "multiple",
                    filter: "numeric",
                    selected: selectedVars,
                    onChange: setSelectedVars,
                    heightClass: "h-40",
                  },
                ]
          }
        />

        {isBiv && (
          <div
            className="grid grid-cols-2 gap-3 rounded-sm border p-2.5"
            style={{ borderColor: "var(--snv-border)" }}
          >
            <div className="flex flex-col gap-1">
              <span className="text-[12.5px] font-semibold">Correlation Coefficients</span>
              <label className="flex items-center gap-1.5">
                <input
                  type="checkbox"
                  checked={pearson}
                  onChange={(e) => setPearson(e.target.checked)}
                />
                <span>Pearson</span>
              </label>
              <label className="flex items-center gap-1.5">
                <input
                  type="checkbox"
                  checked={kendall}
                  onChange={(e) => setKendall(e.target.checked)}
                />
                <span>Kendall&apos;s tau-b</span>
              </label>
              <label className="flex items-center gap-1.5">
                <input
                  type="checkbox"
                  checked={spearman}
                  onChange={(e) => setSpearman(e.target.checked)}
                />
                <span>Spearman</span>
              </label>
            </div>
            <div className="flex flex-col gap-1">
              <span className="text-[12.5px] font-semibold">Test of Significance & Missing</span>
              <div className="flex items-center gap-3">
                <label className="flex items-center gap-1">
                  <input
                    type="radio"
                    checked={twoTailed}
                    onChange={() => setTwoTailed(true)}
                  />
                  <span>Two-tailed</span>
                </label>
                <label className="flex items-center gap-1">
                  <input
                    type="radio"
                    checked={!twoTailed}
                    onChange={() => setTwoTailed(false)}
                  />
                  <span>One-tailed</span>
                </label>
              </div>
              <label className="flex items-center gap-1.5">
                <input
                  type="checkbox"
                  checked={flagSig}
                  onChange={(e) => setFlagSig(e.target.checked)}
                />
                <span>Flag significant correlations (* / **)</span>
              </label>
              <div className="flex items-center gap-3 text-[12.5px]">
                <label className="flex items-center gap-1">
                  <input
                    type="radio"
                    checked={missingMode === "pairwise"}
                    onChange={() => setMissingMode("pairwise")}
                  />
                  <span>Pairwise</span>
                </label>
                <label className="flex items-center gap-1">
                  <input
                    type="radio"
                    checked={missingMode === "listwise"}
                    onChange={() => setMissingMode("listwise")}
                  />
                  <span>Listwise</span>
                </label>
              </div>
            </div>
          </div>
        )}

        {isPart && (
          <div
            className="flex flex-wrap items-center gap-4 rounded-sm border p-2.5"
            style={{ borderColor: "var(--snv-border)" }}
          >
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={zeroOrder}
                onChange={(e) => setZeroOrder(e.target.checked)}
              />
              <span>Display zero-order correlations</span>
            </label>
            <label className="flex items-center gap-1">
              <input type="radio" checked={twoTailed} onChange={() => setTwoTailed(true)} />
              <span>Two-tailed</span>
            </label>
            <label className="flex items-center gap-1">
              <input type="radio" checked={!twoTailed} onChange={() => setTwoTailed(false)} />
              <span>One-tailed</span>
            </label>
          </div>
        )}

        {isDist && (
          <div
            className="grid grid-cols-3 gap-2.5 rounded-sm border p-2.5"
            style={{ borderColor: "var(--snv-border)" }}
          >
            <label className="flex flex-col gap-0.5 text-[12.5px]">
              <span className="font-semibold">Measure:</span>
              <select
                value={metric}
                onChange={(e) => setMetric(e.target.value)}
                className="h-6 rounded-sm border px-1.5"
                style={{
                  backgroundColor: "var(--snv-surface)",
                  borderColor: "var(--snv-border)",
                }}
              >
                <option value="euclidean">Euclidean distance</option>
                <option value="squared_euclidean">Squared Euclidean</option>
                <option value="manhattan">Manhattan (Block)</option>
                <option value="chebychev">Chebychev</option>
                <option value="minkowski">Minkowski</option>
                <option value="cosine">Cosine similarity</option>
                <option value="pearson">Pearson correlation</option>
              </select>
            </label>
            <label className="flex flex-col gap-0.5 text-[12.5px]">
              <span className="font-semibold">Standardize:</span>
              <select
                value={standardize}
                onChange={(e) => setStandardize(e.target.value)}
                className="h-6 rounded-sm border px-1.5"
                style={{
                  backgroundColor: "var(--snv-surface)",
                  borderColor: "var(--snv-border)",
                }}
              >
                <option value="none">None</option>
                <option value="zscore">Z scores</option>
                <option value="range0to1">Range 0 to 1</option>
              </select>
            </label>
            <label className="flex flex-col gap-0.5 text-[12.5px]">
              <span className="font-semibold">Compute Between:</span>
              <select
                value={between}
                onChange={(e) => setBetween(e.target.value as "variables" | "cases")}
                className="h-6 rounded-sm border px-1.5"
                style={{
                  backgroundColor: "var(--snv-surface)",
                  borderColor: "var(--snv-border)",
                }}
              >
                <option value="variables">Variables</option>
                <option value="cases">Cases</option>
              </select>
            </label>
          </div>
        )}
      </div>
    </SpssDialogShell>
  );
};
