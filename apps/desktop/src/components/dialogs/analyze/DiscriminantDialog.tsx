import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

export const DiscriminantDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_discriminant");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [grouping, setGrouping] = useState<string[]>([]);
  const [indeps, setIndeps] = useState<string[]>([]);
  const [covMode, setCovMode] = useState("within");
  const [method, setMethod] = useState("enter");
  const [priors, setPriors] = useState("group_sizes");
  const [loo, setLoo] = useState(true);
  const [saveGroup, setSaveGroup] = useState(false);
  const [saveScores, setSaveScores] = useState(false);
  const [saveProbs, setSaveProbs] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const canRun = grouping.length === 1 && indeps.length >= 1;
  const buildParams = (): ProcedureParams =>
    buildProcParams({
      grouping_var: grouping[0],
      independent_vars: indeps,
      covariance_mode: covMode,
      method,
      priors,
      leave_one_out: loo,
      save_predicted_group: saveGroup,
      save_scores: saveScores,
      save_probabilities: saveProbs,
    });

  const handleReset = () => {
    setGrouping([]);
    setIndeps([]);
    setCovMode("within");
    setMethod("enter");
    setPriors("group_sizes");
    setLoo(true);
    setSaveGroup(false);
    setSaveScores(false);
    setSaveProbs(false);
    setError(null);
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure("ml.discriminant", buildParams());
      pushToast("Discriminant Analysis selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Discriminant Analysis"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() =>
        canRun ? { procedureId: "ml.discriminant", params: buildParams() } : null
      }
      helpText="Linear (LDA) & Quadratic (QDA) Discriminant Analysis dengan Wilks' Lambda, Box's M, Canonical Functions, Fisher, dan LOO-CV."
    >
      <div className="space-y-3 text-xs">
        <VariableTransferList
          variables={variables}
          sourceFilter="all"
          buckets={[
            {
              id: "group",
              label: "Grouping Variable:",
              mode: "single",
              filter: "all",
              selected: grouping,
              onChange: setGrouping,
              heightClass: "h-14",
            },
            {
              id: "indeps",
              label: "Independents (numeric):",
              mode: "multiple",
              filter: "numeric",
              selected: indeps,
              onChange: setIndeps,
              heightClass: "h-28",
            },
          ]}
        />
        <div className="grid grid-cols-3 gap-2">
          <label className="flex flex-col gap-1">
            <span>Covariance Matrix:</span>
            <select
              value={covMode}
              onChange={(e) => setCovMode(e.target.value)}
              className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-1 bg-white dark:bg-slate-800"
            >
              <option value="within">Within-groups (LDA)</option>
              <option value="separate">Separate-groups (QDA)</option>
            </select>
          </label>
          <label className="flex flex-col gap-1">
            <span>Selection Method:</span>
            <select
              value={method}
              onChange={(e) => setMethod(e.target.value)}
              className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-1 bg-white dark:bg-slate-800"
            >
              <option value="enter">Enter Independents Together</option>
              <option value="stepwise_wilks">Stepwise (Wilks&apos; Lambda)</option>
            </select>
          </label>
          <label className="flex flex-col gap-1">
            <span>Prior Probabilities:</span>
            <select
              value={priors}
              onChange={(e) => setPriors(e.target.value)}
              className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-1 bg-white dark:bg-slate-800"
            >
              <option value="group_sizes">Compute from group sizes</option>
              <option value="all_equal">All groups equal</option>
            </select>
          </label>
        </div>
        <div className="flex flex-wrap items-center gap-4 pt-1">
          <label className="flex items-center gap-1.5">
            <input type="checkbox" checked={loo} onChange={(e) => setLoo(e.target.checked)} />
            <span>Leave-one-out classification</span>
          </label>
          <label className="flex items-center gap-1.5">
            <input
              type="checkbox"
              checked={saveGroup}
              onChange={(e) => setSaveGroup(e.target.checked)}
            />
            <span>Save predicted group</span>
          </label>
          <label className="flex items-center gap-1.5">
            <input
              type="checkbox"
              checked={saveScores}
              onChange={(e) => setSaveScores(e.target.checked)}
            />
            <span>Save discriminant scores</span>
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
    </SpssDialogShell>
  );
};
