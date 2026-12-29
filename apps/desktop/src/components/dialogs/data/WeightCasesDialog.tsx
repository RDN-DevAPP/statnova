import React, { useEffect, useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";

export const WeightCasesDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const activeDataset = useAppStore((s) => s.activeDataset);
  const variableList = useAppStore((s) => s.variableList);
  const applySnapshot = useAppStore((s) => s.applySnapshot);

  const open = activeDialog === "weight_cases";
  const [weighted, setWeighted] = useState(false);
  const [selected, setSelected] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    const w = activeDataset?.weight_variable ?? null;
    setWeighted(Boolean(w));
    setSelected(w ? [w] : []);
    setError(null);
  }, [open, activeDataset]);

  const handleOk = async () => {
    setError(null);
    if (weighted && selected.length === 0) {
      setError("Pilih 1 variabel numerik sebagai Frequency Variable.");
      return;
    }
    setBusy(true);
    try {
      const resp = await tauriApi.dataWeightCases(weighted ? selected[0] : null);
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
      title="Weight Cases"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      buildPasteRequest={() => ({
        operation: "weight_cases",
        variable: weighted ? (selected[0] ?? null) : null,
      })}
      onReset={() => {
        setWeighted(false);
        setSelected([]);
      }}
      busy={busy}
      error={error}
      maxWidthClass="max-w-[540px]"
    >
      <div className="space-y-3">
        <div className="space-y-1.5">
          <label className="flex cursor-pointer items-center gap-2">
            <input type="radio" checked={!weighted} onChange={() => setWeighted(false)} />
            <span>Do not weight cases</span>
          </label>
          <label className="flex cursor-pointer items-center gap-2">
            <input type="radio" checked={weighted} onChange={() => setWeighted(true)} />
            <span>Weight cases by:</span>
          </label>
        </div>

        <div className={!weighted ? "pointer-events-none opacity-45" : ""}>
          <VariableTransferList
            variables={variableList}
            sourceFilter="numeric"
            sourceHeightClass="h-44"
            buckets={[
              {
                id: "weight_var",
                label: "Frequency Variable:",
                mode: "single",
                filter: "numeric",
                selected,
                onChange: setSelected,
              },
            ]}
          />
        </div>
      </div>
    </SpssDialogShell>
  );
};
