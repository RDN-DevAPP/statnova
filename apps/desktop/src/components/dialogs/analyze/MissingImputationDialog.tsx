import React, { useEffect, useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

export const MissingImputationDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const open = activeDialog === "analyze_mva" || activeDialog === "analyze_mi";
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [tab, setTab] = useState<"mva" | "mi">("mva");
  const [vars, setVars] = useState<string[]>([]);
  const [nImp, setNImp] = useState(5);
  const [method, setMethod] = useState("fcs");
  const [pmm, setPmm] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (activeDialog === "analyze_mva") setTab("mva");
    else if (activeDialog === "analyze_mi") setTab("mi");
  }, [activeDialog]);

  const procedureId = tab === "mva" ? "addons.mva" : "addons.multiple_imputation";
  const canRun = tab === "mva" ? vars.length >= 2 : vars.length >= 1;

  const buildParams = (): ProcedureParams =>
    tab === "mva"
      ? buildProcParams({ variables: vars })
      : buildProcParams(
          { variables: vars, n_imputations: nImp, method, pmm, replace_active: true },
          new Set(["n_imputations"]),
        );

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure(procedureId, buildParams());
      pushToast(tab === "mva" ? "MVA selesai" : "Multiple Imputation selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Missing Values & Multiple Imputation"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={() => {
        setVars([]);
        setError(null);
      }}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() => (canRun ? { procedureId, params: buildParams() } : null)}
      helpText="Missing Value Analysis (EM & Little's MCAR Test) dan Multiple Imputation (FCS/MICE PMM, Imputation_, Rubin's Rules)."
    >
      <div className="space-y-3 text-xs">
        <div className="flex gap-1 border-b border-slate-200 dark:border-slate-700 pb-2">
          {(
            [
              ["mva", "Missing Value Analysis (MVA)"],
              ["mi", "Multiple Imputation (MICE / FCS)"],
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
          sourceFilter="numeric"
          buckets={[
            {
              id: "vars",
              label: "Quantitative Variables:",
              mode: "multiple",
              filter: "numeric",
              selected: vars,
              onChange: setVars,
              heightClass: "h-32",
            },
          ]}
        />

        {tab === "mi" && (
          <div className="flex flex-wrap items-center gap-4">
            <label className="flex items-center gap-1.5">
              <span>Imputations (m):</span>
              <input type="number" min={1} max={20} value={nImp} onChange={(e) => setNImp(Number(e.target.value))} className="w-14 border rounded px-1 py-0.5 bg-white dark:bg-slate-800" />
            </label>
            <label className="flex items-center gap-1.5">
              <span>Method:</span>
              <select value={method} onChange={(e) => setMethod(e.target.value)} className="border rounded px-1.5 py-0.5 bg-white dark:bg-slate-800">
                <option value="fcs">FCS (MICE)</option>
                <option value="monotone">Monotone</option>
              </select>
            </label>
            <label className="flex items-center gap-1.5">
              <input type="checkbox" checked={pmm} onChange={(e) => setPmm(e.target.checked)} />
              <span>Predictive Mean Matching (PMM)</span>
            </label>
          </div>
        )}
      </div>
    </SpssDialogShell>
  );
};
