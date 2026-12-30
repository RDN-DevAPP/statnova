import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { SortVariableBy } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";

const ATTRIBUTES: { id: SortVariableBy; label: string }[] = [
  { id: "name", label: "Name" },
  { id: "type", label: "Type" },
  { id: "width", label: "Width" },
  { id: "decimals", label: "Decimals" },
  { id: "label", label: "Label" },
  { id: "values", label: "Values" },
  { id: "missing", label: "Missing" },
  { id: "columns", label: "Columns" },
  { id: "align", label: "Align" },
  { id: "measure", label: "Measure" },
  { id: "role", label: "Role" },
];

export const SortVariablesDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const applySnapshot = useAppStore((s) => s.applySnapshot);

  const [by, setBy] = useState<SortVariableBy>("name");
  const [descending, setDescending] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handleOk = async () => {
    setError(null);
    setBusy(true);
    try {
      const resp = await tauriApi.dataSortVariables(by, descending);
      await applySnapshot(resp.snapshot);
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Sort Variables"
      open={activeDialog === "sort_vars"}
      onClose={closeDialog}
      onOk={handleOk}
      buildPasteRequest={() => ({ operation: "sort_variables", by, descending })}
      busy={busy}
      error={error}
      maxWidthClass="max-w-[380px]"
    >
      <div className="space-y-3">
        <label className="flex flex-col gap-1">
          <span className="text-[12.5px] font-medium" style={{ color: "var(--snv-text-muted)" }}>
            Variable View Column:
          </span>
          <select
            size={6}
            value={by}
            onChange={(e) => setBy(e.target.value as SortVariableBy)}
            className="rounded-sm border p-1"
            style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
          >
            {ATTRIBUTES.map((a) => (
              <option key={a.id} value={a.id}>
                {a.label}
              </option>
            ))}
          </select>
        </label>

        <div className="flex items-center gap-4">
          <label className="flex items-center gap-1.5">
            <input type="radio" checked={!descending} onChange={() => setDescending(false)} />
            <span>Ascending</span>
          </label>
          <label className="flex items-center gap-1.5">
            <input type="radio" checked={descending} onChange={() => setDescending(true)} />
            <span>Descending</span>
          </label>
        </div>
      </div>
    </SpssDialogShell>
  );
};
