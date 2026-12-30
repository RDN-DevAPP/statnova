import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";

export const DummyVariablesDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variableList = useAppStore((s) => s.variableList);
  const applySnapshot = useAppStore((s) => s.applySnapshot);

  const [selected, setSelected] = useState<string[]>([]);
  const [rootText, setRootText] = useState("");
  const [dropFirst, setDropFirst] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handleOk = async () => {
    setError(null);
    setBusy(true);
    try {
      const roots = rootText
        .split(",")
        .map((s) => s.trim())
        .filter(Boolean);
      const resp = await tauriApi.transformDummyVariables({
        variables: selected,
        root_names: roots,
        drop_first_reference: dropFirst,
      });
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
      title="Create Dummy Variables"
      open={activeDialog === "dummy_vars"}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={() => {
        setSelected([]);
        setRootText("");
        setDropFirst(false);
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
              id: "dummy",
              label: "Create Dummy Variables for:",
              mode: "multiple",
              selected,
              onChange: setSelected,
            },
          ]}
        />
        <label className="flex flex-col gap-1">
          <span className="text-[12.5px] font-medium" style={{ color: "var(--snv-text-muted)" }}>
            Root Names (pisahkan dengan koma; kosong = nama variabel asal):
          </span>
          <input
            type="text"
            value={rootText}
            onChange={(e) => setRootText(e.target.value)}
            placeholder="mis. d_gender, d_kota"
            className="h-7 rounded-sm border px-2"
            style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
          />
        </label>
        <label className="flex cursor-pointer items-center gap-2">
          <input
            type="checkbox"
            checked={dropFirst}
            onChange={(e) => setDropFirst(e.target.checked)}
          />
          <span>Drop first category as reference (hindari dummy variable trap)</span>
        </label>
      </div>
    </SpssDialogShell>
  );
};
