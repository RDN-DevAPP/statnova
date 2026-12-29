import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

export const RocAnalysisDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_roc");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [testVars, setTestVars] = useState<string[]>([]);
  const [stateVar, setStateVar] = useState<string[]>([]);
  const [stateValue, setStateValue] = useState("1");
  const [direction, setDirection] = useState("larger");
  const [seMethod, setSeMethod] = useState("delong");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const canRun = testVars.length >= 1 && stateVar.length === 1 && stateValue.trim().length > 0;
  const buildParams = (): ProcedureParams =>
    buildProcParams({
      test_vars: testVars,
      state_var: stateVar[0],
      state_value: stateValue.trim(),
      direction,
      se_method: seMethod,
    });

  const handleReset = () => {
    setTestVars([]);
    setStateVar([]);
    setStateValue("1");
    setDirection("larger");
    setSeMethod("delong");
    setError(null);
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure("ml.roc_curve", buildParams());
      pushToast("ROC Analysis selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="ROC Analysis"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() =>
        canRun ? { procedureId: "ml.roc_curve", params: buildParams() } : null
      }
      helpText="Kurva ROC, AUC eksak, SE DeLong/Hanley-McNeil, Pairwise DeLong Test (>= 2 variabel), Youden's J cutoff optimal, dan PR-AUC."
    >
      <div className="space-y-3 text-xs">
        <VariableTransferList
          variables={variables}
          sourceFilter="all"
          buckets={[
            {
              id: "tests",
              label: "Test Variable(s) (numeric):",
              mode: "multiple",
              filter: "numeric",
              selected: testVars,
              onChange: setTestVars,
              heightClass: "h-28",
            },
            {
              id: "state",
              label: "State Variable:",
              mode: "single",
              filter: "all",
              selected: stateVar,
              onChange: setStateVar,
              heightClass: "h-14",
            },
          ]}
        />
        <div className="grid grid-cols-3 gap-2">
          <label className="flex flex-col gap-1">
            <span>Value of State Variable:</span>
            <input
              type="text"
              value={stateValue}
              onChange={(e) => setStateValue(e.target.value)}
              placeholder="e.g. 1"
              className="border border-slate-300 dark:border-slate-600 rounded px-2 py-1 bg-white dark:bg-slate-800"
            />
          </label>
          <label className="flex flex-col gap-1">
            <span>Test Direction:</span>
            <select
              value={direction}
              onChange={(e) => setDirection(e.target.value)}
              className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-1 bg-white dark:bg-slate-800"
            >
              <option value="larger">Larger test result indicates positive</option>
              <option value="smaller">Smaller test result indicates positive</option>
            </select>
          </label>
          <label className="flex flex-col gap-1">
            <span>Std. Error Method:</span>
            <select
              value={seMethod}
              onChange={(e) => setSeMethod(e.target.value)}
              className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-1 bg-white dark:bg-slate-800"
            >
              <option value="delong">DeLong (Default + Pairwise)</option>
              <option value="hanley_mcneil">Hanley-McNeil</option>
            </select>
          </label>
        </div>
      </div>
    </SpssDialogShell>
  );
};
