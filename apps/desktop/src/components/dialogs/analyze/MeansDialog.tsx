import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

export const MeansDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_means");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [dependents, setDependents] = useState<string[]>([]);
  const [independents, setIndependents] = useState<string[]>([]);
  const [anovaTable, setAnovaTable] = useState(true);
  const [eta, setEta] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const canRun = dependents.length > 0 && independents.length > 0;
  const buildParams = (): ProcedureParams =>
    buildProcParams({
      dependent_vars: dependents,
      independent_vars: independents,
      anova_table: anovaTable,
      eta,
    });

  const handleReset = () => {
    setDependents([]);
    setIndependents([]);
    setAnovaTable(true);
    setEta(true);
    setError(null);
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure("base.means", buildParams());
      pushToast("Means selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Means"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() =>
        canRun ? { procedureId: "base.means", params: buildParams() } : null
      }
      helpText="Menghitung rata-rata subgrup beserta tabel ANOVA, uji linearitas, dan Measures of Association (R, R², Eta, Eta²)."
    >
      <div className="flex flex-col gap-3">
        <VariableTransferList
          variables={variables}
          buckets={[
            {
              id: "deps",
              label: "Dependent List (Numeric):",
              mode: "multiple",
              filter: "numeric",
              selected: dependents,
              onChange: setDependents,
              heightClass: "h-24",
            },
            {
              id: "inds",
              label: "Independent List (Grouping):",
              mode: "multiple",
              filter: "all",
              selected: independents,
              onChange: setIndependents,
              heightClass: "h-24",
            },
          ]}
        />
        <div
          className="flex flex-wrap items-center gap-4 rounded-sm border p-2.5"
          style={{ borderColor: "var(--snv-border)" }}
        >
          <label className="flex items-center gap-1.5">
            <input
              type="checkbox"
              checked={anovaTable}
              onChange={(e) => setAnovaTable(e.target.checked)}
            />
            <span>ANOVA table and test for linearity</span>
          </label>
          <label className="flex items-center gap-1.5">
            <input
              type="checkbox"
              checked={eta}
              onChange={(e) => setEta(e.target.checked)}
            />
            <span>Measures of Association (R, R², Eta, Eta²)</span>
          </label>
        </div>
      </div>
    </SpssDialogShell>
  );
};
