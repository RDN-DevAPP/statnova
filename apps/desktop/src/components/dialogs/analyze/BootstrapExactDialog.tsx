import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

export const BootstrapExactDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_bootstrap_exact");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [tab, setTab] = useState<"bootstrap" | "exact">("bootstrap");
  const [vars, setVars] = useState<string[]>([]);
  const [varA, setVarA] = useState<string[]>([]);
  const [varB, setVarB] = useState<string[]>([]);
  const [stat, setStat] = useState("mean");
  const [ciMethod, setCiMethod] = useState("bca");
  const [nSamples, setNSamples] = useState(1000);
  const [exactTest, setExactTest] = useState("fisher_rxc");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const procedureId = tab === "bootstrap" ? "addons.bootstrap_runner" : "addons.exact_tests";
  const canRun = tab === "bootstrap" ? vars.length >= 1 : varA.length === 1 && varB.length === 1;

  const buildParams = (): ProcedureParams => {
    if (tab === "bootstrap") {
      return buildProcParams(
        { variables: vars, statistic: stat, ci_method: ciMethod, n_samples: nSamples },
        new Set(["n_samples"]),
      );
    }
    if (exactTest === "fisher_rxc") {
      return buildProcParams(
        { test: "fisher_rxc", row_var: varA[0], col_var: varB[0], n_samples: nSamples },
        new Set(["n_samples"]),
      );
    }
    if (exactTest === "mann_whitney" || exactTest === "kruskal_wallis") {
      return buildProcParams(
        { test: exactTest, test_var: varA[0], grouping_var: varB[0], n_samples: nSamples },
        new Set(["n_samples"]),
      );
    }
    return buildProcParams(
      { test: exactTest, var1: varA[0], var2: varB[0], n_samples: nSamples },
      new Set(["n_samples"]),
    );
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure(procedureId, buildParams());
      pushToast("Resampling / Exact Test selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Bootstrap & Exact Tests"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={() => {
        setVars([]);
        setVarA([]);
        setVarB([]);
        setError(null);
      }}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() => (canRun ? { procedureId, params: buildParams() } : null)}
      helpText="Bootstrap BCa/Percentile (Simple/Stratified) dan Monte Carlo Exact p-values (Fisher RxC, Mann-Whitney/Kruskal-Wallis, Spearman/Pearson)."
    >
      <div className="space-y-3 text-xs">
        <div className="flex gap-1 border-b border-slate-200 dark:border-slate-700 pb-2">
          {(
            [
              ["bootstrap", "Bootstrap (BCa / Percentile)"],
              ["exact", "Exact / Monte Carlo Tests"],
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

        {tab === "bootstrap" ? (
          <>
            <VariableTransferList
              variables={variables}
              sourceFilter="numeric"
              buckets={[
                {
                  id: "vars",
                  label: "Variables (numeric):",
                  mode: "multiple",
                  filter: "numeric",
                  selected: vars,
                  onChange: setVars,
                  heightClass: "h-28",
                },
              ]}
            />
            <div className="flex flex-wrap items-center gap-3">
              <label className="flex items-center gap-1.5">
                <span>Statistic:</span>
                <select value={stat} onChange={(e) => setStat(e.target.value)} className="border rounded px-1.5 py-0.5 bg-white dark:bg-slate-800">
                  <option value="mean">Mean</option>
                  <option value="correlation">Correlation (First 2)</option>
                  <option value="regression">Linear Regression (Y ~ X...)</option>
                </select>
              </label>
              <label className="flex items-center gap-1.5">
                <span>CI Method:</span>
                <select value={ciMethod} onChange={(e) => setCiMethod(e.target.value)} className="border rounded px-1.5 py-0.5 bg-white dark:bg-slate-800">
                  <option value="bca">BCa (Bias-Corrected &amp; Accelerated)</option>
                  <option value="percentile">Percentile</option>
                </select>
              </label>
              <label className="flex items-center gap-1.5">
                <span>Samples:</span>
                <input type="number" min={50} max={10000} value={nSamples} onChange={(e) => setNSamples(Number(e.target.value))} className="w-20 border rounded px-1 py-0.5 bg-white dark:bg-slate-800" />
              </label>
            </div>
          </>
        ) : (
          <>
            <div className="flex items-center gap-3">
              <span>Test:</span>
              <select value={exactTest} onChange={(e) => setExactTest(e.target.value)} className="border rounded px-2 py-0.5 bg-white dark:bg-slate-800">
                <option value="fisher_rxc">Fisher-Freeman-Halton RxC</option>
                <option value="mann_whitney">Mann-Whitney U (Permutation)</option>
                <option value="kruskal_wallis">Kruskal-Wallis (Permutation)</option>
                <option value="spearman">Spearman Rho (Permutation)</option>
                <option value="pearson">Pearson r (Permutation)</option>
              </select>
              <span>MC Samples:</span>
              <input type="number" min={200} max={50000} value={nSamples} onChange={(e) => setNSamples(Number(e.target.value))} className="w-20 border rounded px-1 py-0.5 bg-white dark:bg-slate-800" />
            </div>
            <VariableTransferList
              variables={variables}
              sourceFilter="all"
              buckets={[
                { id: "a", label: "Variable 1 / Row / Test:", mode: "single", filter: "all", selected: varA, onChange: setVarA, heightClass: "h-14" },
                { id: "b", label: "Variable 2 / Col / Group:", mode: "single", filter: "all", selected: varB, onChange: setVarB, heightClass: "h-14" },
              ]}
            />
          </>
        )}
      </div>
    </SpssDialogShell>
  );
};
