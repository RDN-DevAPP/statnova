import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

export const DescriptivesDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_descriptives");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [selectedVars, setSelectedVars] = useState<string[]>([]);
  const [saveZScores, setSaveZScores] = useState(false);
  const [displayOrder, setDisplayOrder] = useState<
    "variable_list" | "alphabetic" | "ascending_means" | "descending_means"
  >("variable_list");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const buildParams = (): ProcedureParams =>
    buildProcParams({
      variables: selectedVars,
      save_z_scores: saveZScores,
      display_order: displayOrder,
    });

  const handleReset = () => {
    setSelectedVars([]);
    setSaveZScores(false);
    setDisplayOrder("variable_list");
    setError(null);
  };

  const handleOk = async () => {
    if (selectedVars.length === 0) return;
    setBusy(true);
    setError(null);
    try {
      const res = await tauriApi.runStatisticalProcedure("base.descriptives", buildParams());
      pushToast(
        res.dataset_mutated
          ? "Descriptives selesai & variabel Z-score ditambahkan ke Data Editor"
          : "Descriptives selesai",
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
      title="Descriptives"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={selectedVars.length === 0}
      busy={busy}
      error={error}
      buildProcedurePaste={() =>
        selectedVars.length > 0 ? { procedureId: "base.descriptives", params: buildParams() } : null
      }
      helpText="Statistik deskriptif ringkas (N, Min, Max, Mean, SE, SD, Variance, Skewness, Kurtosis) + opsi simpan skor Z (Zvar)."
    >
      <div className="flex flex-col gap-3">
        <VariableTransferList
          variables={variables}
          sourceFilter="numeric"
          buckets={[
            {
              id: "vars",
              label: "Variable(s):",
              mode: "multiple",
              filter: "numeric",
              selected: selectedVars,
              onChange: setSelectedVars,
              heightClass: "h-44",
            },
          ]}
        />

        <div
          className="grid grid-cols-2 gap-3 rounded-sm border p-2.5"
          style={{ borderColor: "var(--snv-border)" }}
        >
          <div className="flex flex-col gap-1.5">
            <span className="text-[12.5px] font-semibold">Standardized Values</span>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={saveZScores}
                onChange={(e) => setSaveZScores(e.target.checked)}
              />
              <span>Save standardized values as variables (Z-Scores)</span>
            </label>
          </div>
          <div className="flex flex-col gap-1">
            <span className="text-[12.5px] font-semibold">Display Order</span>
            <select
              value={displayOrder}
              onChange={(e) =>
                setDisplayOrder(e.target.value as typeof displayOrder)
              }
              className="h-6 rounded-sm border px-1.5 text-[13px]"
              style={{
                backgroundColor: "var(--snv-surface)",
                borderColor: "var(--snv-border)",
              }}
            >
              <option value="variable_list">Variable list</option>
              <option value="alphabetic">Alphabetic</option>
              <option value="ascending_means">Ascending means</option>
              <option value="descending_means">Descending means</option>
            </select>
          </div>
        </div>
      </div>
    </SpssDialogShell>
  );
};
