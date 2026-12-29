import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { AutoRecodeOrder } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";

export const AutomaticRecodeDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variableList = useAppStore((s) => s.variableList);
  const applySnapshot = useAppStore((s) => s.applySnapshot);

  const [selected, setSelected] = useState<string[]>([]);
  const [targets, setTargets] = useState<Record<string, string>>({});
  const [order, setOrder] = useState<AutoRecodeOrder>("ascending");
  const [blankMissing, setBlankMissing] = useState(true);
  const [sameScheme, setSameScheme] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handleOk = async () => {
    setError(null);
    setBusy(true);
    try {
      const resp = await tauriApi.transformAutoRecode({
        mappings: selected.map((v) => ({
          source_variable: v,
          target_variable: (targets[v] || `${v}_num`).trim(),
        })),
        order,
        treat_blank_string_as_missing: blankMissing,
        same_scheme_for_all_vars: sameScheme,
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
      title="Automatic Recode"
      open={activeDialog === "auto_recode"}
      onClose={closeDialog}
      onOk={handleOk}
      buildPasteRequest={() =>
        selected.length > 0
          ? {
              operation: "auto_recode",
              config: {
                mappings: selected.map((v) => ({
                  source_variable: v,
                  target_variable: (targets[v] || `${v}_num`).trim(),
                })),
                order,
                treat_blank_string_as_missing: blankMissing,
                same_scheme_for_all_vars: sameScheme,
              },
            }
          : null
      }
      onReset={() => {
        setSelected([]);
        setTargets({});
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
              id: "auto",
              label: "Variable -> New Name:",
              mode: "multiple",
              selected,
              onChange: setSelected,
            },
          ]}
        />
        {selected.length > 0 && (
          <div className="grid grid-cols-2 gap-2">
            {selected.map((v) => (
              <div key={v} className="flex items-center gap-1.5">
                <span className="w-24 truncate text-[11px] font-medium">{v} →</span>
                <input
                  type="text"
                  value={targets[v] ?? `${v}_num`}
                  onChange={(e) => setTargets((p) => ({ ...p, [v]: e.target.value }))}
                  className="h-6 flex-1 rounded-sm border px-1.5 text-[11.5px]"
                  style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
                />
              </div>
            ))}
          </div>
        )}
        <div className="flex flex-wrap items-center gap-4 pt-1">
          <label className="flex items-center gap-1.5">
            <input
              type="radio"
              checked={order === "ascending"}
              onChange={() => setOrder("ascending")}
            />
            <span>Lowest value (Ascending)</span>
          </label>
          <label className="flex items-center gap-1.5">
            <input
              type="radio"
              checked={order === "descending"}
              onChange={() => setOrder("descending")}
            />
            <span>Highest value (Descending)</span>
          </label>
        </div>
        <div className="space-y-1">
          <label className="flex items-center gap-2">
            <input
              type="checkbox"
              checked={blankMissing}
              onChange={(e) => setBlankMissing(e.target.checked)}
            />
            <span>Treat blank string values as user-missing</span>
          </label>
          <label className="flex items-center gap-2">
            <input
              type="checkbox"
              checked={sameScheme}
              onChange={(e) => setSameScheme(e.target.checked)}
            />
            <span>Use the same recoding scheme for all variables</span>
          </label>
        </div>
      </div>
    </SpssDialogShell>
  );
};
