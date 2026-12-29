import React, { useEffect, useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { SplitFileConfig } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";

export const SplitFileDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const activeDataset = useAppStore((s) => s.activeDataset);
  const variableList = useAppStore((s) => s.variableList);
  const applySnapshot = useAppStore((s) => s.applySnapshot);

  const open = activeDialog === "split_file";
  const [mode, setMode] = useState<"off" | "compare_groups" | "organize_output_by_groups">("off");
  const [vars, setVars] = useState<string[]>([]);
  const [sortFile, setSortFile] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open || !activeDataset) return;
    const sf = activeDataset.split_file;
    setMode(sf.mode);
    setVars(sf.mode === "off" ? [] : [...sf.variables]);
    setError(null);
  }, [open, activeDataset]);

  const handleOk = async () => {
    setError(null);
    const config: SplitFileConfig =
      mode === "off"
        ? { mode: "off" }
        : { mode, variables: vars };
    if (mode !== "off" && vars.length === 0) {
      setError("Pilih minimal 1 variabel pengelompokan.");
      return;
    }
    setBusy(true);
    try {
      const resp = await tauriApi.dataSplitFile(config, sortFile);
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
      title="Split File"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      buildPasteRequest={() => ({
        operation: "split_file",
        config: mode === "off" ? { mode: "off" } : { mode, variables: vars },
      })}
      onReset={() => {
        setMode("off");
        setVars([]);
        setSortFile(true);
      }}
      busy={busy}
      error={error}
    >
      <div className="space-y-3">
        <div className="space-y-1.5 rounded-sm border p-2.5" style={{ borderColor: "var(--snv-border)" }}>
          <label className="flex cursor-pointer items-center gap-2">
            <input type="radio" checked={mode === "off"} onChange={() => setMode("off")} />
            <span>Analyze all cases, do not create groups</span>
          </label>
          <label className="flex cursor-pointer items-center gap-2">
            <input
              type="radio"
              checked={mode === "compare_groups"}
              onChange={() => setMode("compare_groups")}
            />
            <span>Compare groups</span>
          </label>
          <label className="flex cursor-pointer items-center gap-2">
            <input
              type="radio"
              checked={mode === "organize_output_by_groups"}
              onChange={() => setMode("organize_output_by_groups")}
            />
            <span>Organize output by groups</span>
          </label>
        </div>

        <div className={mode === "off" ? "pointer-events-none opacity-45" : ""}>
          <VariableTransferList
            variables={variableList}
            sourceHeightClass="h-40"
            buckets={[
              {
                id: "split_vars",
                label: "Groups Based on:",
                mode: "multiple",
                selected: vars,
                onChange: setVars,
                heightClass: "h-32",
              },
            ]}
          />
          <label className="mt-2 flex cursor-pointer items-center gap-2">
            <input
              type="checkbox"
              checked={sortFile}
              onChange={(e) => setSortFile(e.target.checked)}
            />
            <span>Sort the file by grouping variables</span>
          </label>
        </div>
      </div>
    </SpssDialogShell>
  );
};
