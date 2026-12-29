import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { SortKey } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";

export const SortCasesDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variableList = useAppStore((s) => s.variableList);
  const applySnapshot = useAppStore((s) => s.applySnapshot);

  const [selected, setSelected] = useState<string[]>([]);
  const [directions, setDirections] = useState<Record<string, boolean>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handleOk = async () => {
    setError(null);
    const keys: SortKey[] = selected.map((variable) => ({
      variable,
      descending: Boolean(directions[variable]),
    }));
    setBusy(true);
    try {
      const resp = await tauriApi.dataSortCases(keys);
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
      title="Sort Cases"
      open={activeDialog === "sort_cases"}
      onClose={closeDialog}
      onOk={handleOk}
      buildPasteRequest={() =>
        selected.length > 0
          ? {
              operation: "sort_cases",
              keys: selected.map((variable) => ({
                variable,
                descending: Boolean(directions[variable]),
              })),
            }
          : null
      }
      onReset={() => {
        setSelected([]);
        setDirections({});
        setError(null);
      }}
      busy={busy}
      error={error}
      okDisabled={selected.length === 0}
    >
      <div className="space-y-3">
        <VariableTransferList
          variables={variableList}
          buckets={[
            {
              id: "sort_by",
              label: "Sort by:",
              mode: "multiple",
              selected,
              onChange: setSelected,
            },
          ]}
        />
        {selected.length > 0 && (
          <div className="space-y-1 rounded-sm border p-2" style={{ borderColor: "var(--snv-border)" }}>
            <div className="text-[11px] font-semibold">Sort Order per Variable:</div>
            {selected.map((v) => (
              <div key={v} className="flex items-center justify-between text-[11.5px]">
                <span className="font-medium">{v}</span>
                <div className="flex items-center gap-3">
                  <label className="flex items-center gap-1">
                    <input
                      type="radio"
                      checked={!directions[v]}
                      onChange={() => setDirections((p) => ({ ...p, [v]: false }))}
                    />
                    <span>Ascending</span>
                  </label>
                  <label className="flex items-center gap-1">
                    <input
                      type="radio"
                      checked={Boolean(directions[v])}
                      onChange={() => setDirections((p) => ({ ...p, [v]: true }))}
                    />
                    <span>Descending</span>
                  </label>
                </div>
              </div>
            ))}
          </div>
        )}
      </div>
    </SpssDialogShell>
  );
};
