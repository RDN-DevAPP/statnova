import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

export const DecisionTreeDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_decision_tree");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [depVar, setDepVar] = useState<string[]>([]);
  const [indepVars, setIndepVars] = useState<string[]>([]);
  const [method, setMethod] = useState("chaid");
  const [impurity, setImpurity] = useState("gini");
  const [validation, setValidation] = useState("none");
  const [maxDepth, setMaxDepth] = useState(4);
  const [minParent, setMinParent] = useState(10);
  const [minChild, setMinChild] = useState(5);
  const [saveNode, setSaveNode] = useState(false);
  const [savePred, setSavePred] = useState(false);
  const [saveProb, setSaveProb] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const canRun = depVar.length === 1 && indepVars.length >= 1;
  const buildParams = (): ProcedureParams =>
    buildProcParams(
      {
        dependent_var: depVar[0],
        independent_vars: indepVars,
        method,
        impurity,
        validation,
        max_depth: maxDepth,
        min_parent_size: minParent,
        min_child_size: minChild,
        save_node_id: saveNode,
        save_predicted_value: savePred,
        save_predicted_prob: saveProb,
      },
      new Set(["max_depth", "min_parent_size", "min_child_size"]),
    );

  const handleReset = () => {
    setDepVar([]);
    setIndepVars([]);
    setMethod("chaid");
    setImpurity("gini");
    setValidation("none");
    setMaxDepth(4);
    setMinParent(10);
    setMinChild(5);
    setSaveNode(false);
    setSavePred(false);
    setSaveProb(false);
    setError(null);
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure("ml.decision_tree", buildParams());
      pushToast("Decision Tree selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Decision Tree"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() =>
        canRun ? { procedureId: "ml.decision_tree", params: buildParams() } : null
      }
      helpText="Pohon Keputusan klasifikasi & regresi (CHAID, Exhaustive CHAID, CRT dengan pruning, dan QUEST)."
    >
      <div className="space-y-3 text-xs">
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
        <div className="grid grid-cols-3 gap-2">
          <label className="flex flex-col gap-1">
            <span>Growing Method:</span>
            <select
              value={method}
              onChange={(e) => setMethod(e.target.value)}
              className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-1 bg-white dark:bg-slate-800"
            >
              <option value="chaid">CHAID</option>
              <option value="exhaustive_chaid">Exhaustive CHAID</option>
              <option value="crt">CRT (CART)</option>
              <option value="quest">QUEST</option>
            </select>
          </label>
          <label className="flex flex-col gap-1">
            <span>CRT Impurity:</span>
            <select
              value={impurity}
              disabled={method !== "crt"}
              onChange={(e) => setImpurity(e.target.value)}
              className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-1 bg-white dark:bg-slate-800"
            >
              <option value="gini">Gini</option>
              <option value="twoing">Twoing</option>
            </select>
          </label>
          <label className="flex flex-col gap-1">
            <span>Validation:</span>
            <select
              value={validation}
              onChange={(e) => setValidation(e.target.value)}
              className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-1 bg-white dark:bg-slate-800"
            >
              <option value="none">None</option>
              <option value="split_sample">Split-Sample (70/30)</option>
              <option value="cross_validation">Cross-Validation (5-Fold)</option>
            </select>
          </label>
        </div>
        <div className="flex flex-wrap items-center gap-4">
          <label className="flex items-center gap-1.5">
            <span>Max Depth:</span>
            <input
              type="number"
              min={1}
              max={15}
              value={maxDepth}
              onChange={(e) => setMaxDepth(Number(e.target.value))}
              className="w-14 border border-slate-300 dark:border-slate-600 rounded px-1 py-0.5 bg-white dark:bg-slate-800"
            />
          </label>
          <label className="flex items-center gap-1.5">
            <span>Min Parent:</span>
            <input
              type="number"
              min={2}
              value={minParent}
              onChange={(e) => setMinParent(Number(e.target.value))}
              className="w-16 border border-slate-300 dark:border-slate-600 rounded px-1 py-0.5 bg-white dark:bg-slate-800"
            />
          </label>
          <label className="flex items-center gap-1.5">
            <span>Min Child:</span>
            <input
              type="number"
              min={1}
              value={minChild}
              onChange={(e) => setMinChild(Number(e.target.value))}
              className="w-16 border border-slate-300 dark:border-slate-600 rounded px-1 py-0.5 bg-white dark:bg-slate-800"
            />
          </label>
        </div>
        <div className="flex flex-wrap items-center gap-4">
          <label className="flex items-center gap-1.5">
            <input
              type="checkbox"
              checked={saveNode}
              onChange={(e) => setSaveNode(e.target.checked)}
            />
            <span>Save NodeID</span>
          </label>
          <label className="flex items-center gap-1.5">
            <input
              type="checkbox"
              checked={savePred}
              onChange={(e) => setSavePred(e.target.checked)}
            />
            <span>Save PredVal</span>
          </label>
          <label className="flex items-center gap-1.5">
            <input
              type="checkbox"
              checked={saveProb}
              onChange={(e) => setSaveProb(e.target.checked)}
            />
            <span>Save PredProb</span>
          </label>
        </div>
      </div>
    </SpssDialogShell>
  );
};
