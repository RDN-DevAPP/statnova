import React, { useEffect, useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

type NnTab = "mlp" | "rbf";

export const NeuralNetworkDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const open = activeDialog === "analyze_mlp" || activeDialog === "analyze_rbf";
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [tab, setTab] = useState<NnTab>("mlp");
  const [depVar, setDepVar] = useState<string[]>([]);
  const [covariates, setCovariates] = useState<string[]>([]);
  const [factors, setFactors] = useState<string[]>([]);

  // MLP options
  const [hidden1, setHidden1] = useState(8);
  const [hidden2, setHidden2] = useState(0);
  const [hiddenAct, setHiddenAct] = useState("tanh");
  const [optimizer, setOptimizer] = useState("adam");
  const [maxEpochs, setMaxEpochs] = useState(300);
  const [showWeights, setShowWeights] = useState(false);

  // RBF options
  const [rbfAutoH, setRbfAutoH] = useState(true);
  const [rbfH, setRbfH] = useState(6);

  const [savePred, setSavePred] = useState(false);
  const [saveProbs, setSaveProbs] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (activeDialog === "analyze_mlp") setTab("mlp");
    else if (activeDialog === "analyze_rbf") setTab("rbf");
  }, [activeDialog]);

  const procedureId = tab === "mlp" ? "ml.mlp" : "ml.rbf";
  const canRun = depVar.length === 1 && (covariates.length > 0 || factors.length > 0);

  const buildParams = (): ProcedureParams => {
    if (tab === "mlp") {
      return buildProcParams(
        {
          dependent_var: depVar[0],
          covariates,
          factors,
          hidden_units_1: hidden1,
          ...(hidden2 > 0 ? { hidden_units_2: hidden2 } : {}),
          hidden_activation: hiddenAct,
          optimizer,
          max_epochs: maxEpochs,
          show_weights: showWeights,
          save_predicted: savePred,
          save_probabilities: saveProbs,
        },
        new Set(["hidden_units_1", "hidden_units_2", "max_epochs"]),
      );
    }
    return buildProcParams(
      {
        dependent_var: depVar[0],
        covariates,
        factors,
        ...(rbfAutoH ? {} : { hidden_units: rbfH }),
        save_predicted: savePred,
      },
      new Set(["hidden_units"]),
    );
  };

  const handleReset = () => {
    setDepVar([]);
    setCovariates([]);
    setFactors([]);
    setHidden1(8);
    setHidden2(0);
    setHiddenAct("tanh");
    setOptimizer("adam");
    setMaxEpochs(300);
    setShowWeights(false);
    setRbfAutoH(true);
    setRbfH(6);
    setSavePred(false);
    setSaveProbs(false);
    setError(null);
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure(procedureId, buildParams());
      pushToast(
        tab === "mlp" ? "Multilayer Perceptron selesai" : "Radial Basis Function selesai",
        "info",
      );
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Neural Networks (MLP & RBF)"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() => (canRun ? { procedureId, params: buildParams() } : null)}
      helpText="Jaringan Saraf Tiruan Multilayer Perceptron (MLP) dan Radial Basis Function (RBF) dengan standardisasi, one-hot otomatis, dan Permutation Importance."
    >
      <div className="space-y-3 text-xs">
        <div className="flex gap-1 border-b border-slate-200 dark:border-slate-700 pb-2">
          {(
            [
              ["mlp", "Multilayer Perceptron (MLP)"],
              ["rbf", "Radial Basis Function (RBF)"],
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
              id: "dep",
              label: "Dependent Variable:",
              mode: "single",
              filter: "all",
              selected: depVar,
              onChange: setDepVar,
              heightClass: "h-12",
            },
            {
              id: "covs",
              label: "Covariates (numeric):",
              mode: "multiple",
              filter: "numeric",
              selected: covariates,
              onChange: setCovariates,
              heightClass: "h-20",
            },
            {
              id: "facs",
              label: "Factors (categorical):",
              mode: "multiple",
              filter: "all",
              selected: factors,
              onChange: setFactors,
              heightClass: "h-16",
            },
          ]}
        />

        {tab === "mlp" ? (
          <div className="space-y-2">
            <div className="grid grid-cols-3 gap-2">
              <label className="flex flex-col gap-1">
                <span>Hidden Layer 1 Units:</span>
                <input
                  type="number"
                  min={1}
                  max={128}
                  value={hidden1}
                  onChange={(e) => setHidden1(Math.max(1, Number(e.target.value)))}
                  className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                />
              </label>
              <label className="flex flex-col gap-1">
                <span>Hidden Layer 2 (0=None):</span>
                <input
                  type="number"
                  min={0}
                  max={128}
                  value={hidden2}
                  onChange={(e) => setHidden2(Math.max(0, Number(e.target.value)))}
                  className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                />
              </label>
              <label className="flex flex-col gap-1">
                <span>Max Epochs:</span>
                <input
                  type="number"
                  min={20}
                  max={2000}
                  value={maxEpochs}
                  onChange={(e) => setMaxEpochs(Number(e.target.value))}
                  className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                />
              </label>
            </div>
            <div className="grid grid-cols-2 gap-2">
              <label className="flex flex-col gap-1">
                <span>Hidden Activation:</span>
                <select
                  value={hiddenAct}
                  onChange={(e) => setHiddenAct(e.target.value)}
                  className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                >
                  <option value="tanh">Hyperbolic Tangent (Tanh)</option>
                  <option value="sigmoid">Sigmoid</option>
                  <option value="relu">ReLU</option>
                </select>
              </label>
              <label className="flex flex-col gap-1">
                <span>Optimizer:</span>
                <select
                  value={optimizer}
                  onChange={(e) => setOptimizer(e.target.value)}
                  className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                >
                  <option value="adam">Adam</option>
                  <option value="momentum_sgd">Momentum SGD</option>
                  <option value="rprop">Rprop</option>
                </select>
              </label>
            </div>
            <div className="flex flex-wrap items-center gap-4">
              <label className="flex items-center gap-1.5">
                <input
                  type="checkbox"
                  checked={showWeights}
                  onChange={(e) => setShowWeights(e.target.checked)}
                />
                <span>Display synaptic weights</span>
              </label>
              <label className="flex items-center gap-1.5">
                <input
                  type="checkbox"
                  checked={savePred}
                  onChange={(e) => setSavePred(e.target.checked)}
                />
                <span>Save MLP_Predicted</span>
              </label>
              <label className="flex items-center gap-1.5">
                <input
                  type="checkbox"
                  checked={saveProbs}
                  onChange={(e) => setSaveProbs(e.target.checked)}
                />
                <span>Save probabilities</span>
              </label>
            </div>
          </div>
        ) : (
          <div className="flex flex-wrap items-center gap-4">
            <label className="flex items-center gap-1.5">
              <input type="radio" checked={rbfAutoH} onChange={() => setRbfAutoH(true)} />
              <span>Auto-select hidden units (2..10)</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input type="radio" checked={!rbfAutoH} onChange={() => setRbfAutoH(false)} />
              <span>Fixed H:</span>
              <input
                type="number"
                min={2}
                max={30}
                disabled={rbfAutoH}
                value={rbfH}
                onChange={(e) => setRbfH(Number(e.target.value))}
                className="w-14 border border-slate-300 dark:border-slate-600 rounded px-1 py-0.5 bg-white dark:bg-slate-800"
              />
            </label>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={savePred}
                onChange={(e) => setSavePred(e.target.checked)}
              />
              <span>Save RBF_Predicted</span>
            </label>
          </div>
        )}
      </div>
    </SpssDialogShell>
  );
};
