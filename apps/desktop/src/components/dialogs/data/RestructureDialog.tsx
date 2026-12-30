import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";

export const RestructureDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variableList = useAppStore((s) => s.variableList);
  const applySnapshot = useAppStore((s) => s.applySnapshot);

  const [mode, setMode] = useState<"w2l" | "l2w">("w2l");

  // Wide -> Long
  const [fixedVars, setFixedVars] = useState<string[]>([]);
  const [stackVars, setStackVars] = useState<string[]>([]);
  const [targetName, setTargetName] = useState("trans1");
  const [indexName, setIndexName] = useState("Index1");
  const [idVarName, setIdVarName] = useState("case_id");
  const [useVarNamesIdx, setUseVarNamesIdx] = useState(false);
  const [dropEmpty, setDropEmpty] = useState(true);

  // Long -> Wide
  const [l2wIds, setL2wIds] = useState<string[]>([]);
  const [l2wIndex, setL2wIndex] = useState<string[]>([]);
  const [l2wValues, setL2wValues] = useState<string[]>([]);

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handleOk = async () => {
    setError(null);
    setBusy(true);
    try {
      const resp =
        mode === "w2l"
          ? await tauriApi.dataRestructureWideToLong({
              id_variable: fixedVars.length === 0 ? idVarName.trim() || "case_id" : null,
              fixed_variables: fixedVars,
              groups: [
                {
                  target_variable: targetName.trim() || "trans1",
                  source_variables: stackVars,
                },
              ],
              index_variable: indexName.trim() || "Index1",
              use_source_var_names_as_index: useVarNamesIdx,
              drop_empty_rows: dropEmpty,
              new_dataset_name: null,
            })
          : await tauriApi.dataRestructureLongToWide({
              id_variables: l2wIds,
              index_variable: l2wIndex[0] ?? "",
              value_variables: l2wValues,
              new_dataset_name: null,
            });
      await applySnapshot(resp.snapshot);
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const disabled =
    mode === "w2l" ? stackVars.length === 0 : l2wIds.length === 0 || l2wIndex.length === 0;

  return (
    <SpssDialogShell
      title="Restructure Data Wizard"
      open={activeDialog === "restructure"}
      onClose={closeDialog}
      onOk={handleOk}
      buildPasteRequest={() => {
        if (mode === "w2l") {
          if (stackVars.length === 0) return null;
          return {
            operation: "wide_to_long",
            config: {
              id_variable: fixedVars.length === 0 ? idVarName.trim() || "case_id" : null,
              fixed_variables: fixedVars,
              groups: [
                {
                  target_variable: targetName.trim() || "trans1",
                  source_variables: stackVars,
                },
              ],
              index_variable: indexName.trim() || "Index1",
              use_source_var_names_as_index: useVarNamesIdx,
              drop_empty_rows: dropEmpty,
              new_dataset_name: null,
            },
          };
        }
        if (l2wIds.length === 0 || l2wIndex.length === 0) return null;
        return {
          operation: "long_to_wide",
          config: {
            id_variables: l2wIds,
            index_variable: l2wIndex[0] ?? "",
            value_variables: l2wValues,
            new_dataset_name: null,
          },
        };
      }}
      busy={busy}
      error={error}
      okDisabled={disabled}
      maxWidthClass="max-w-[720px]"
    >
      <div className="space-y-3">
        <div className="flex border-b" style={{ borderColor: "var(--snv-border)" }}>
          <button
            type="button"
            onClick={() => setMode("w2l")}
            className="border-b-2 px-3 py-1 font-medium"
            style={{
              borderColor: mode === "w2l" ? "var(--snv-accent)" : "transparent",
              color: mode === "w2l" ? "var(--snv-accent)" : "var(--snv-text-muted)",
            }}
          >
            Wide to Long (Variables to Cases)
          </button>
          <button
            type="button"
            onClick={() => setMode("l2w")}
            className="border-b-2 px-3 py-1 font-medium"
            style={{
              borderColor: mode === "l2w" ? "var(--snv-accent)" : "transparent",
              color: mode === "l2w" ? "var(--snv-accent)" : "var(--snv-text-muted)",
            }}
          >
            Long to Wide (Cases to Variables)
          </button>
        </div>

        {mode === "w2l" ? (
          <div className="space-y-2.5">
            <VariableTransferList
              variables={variableList}
              sourceHeightClass="h-44"
              buckets={[
                {
                  id: "w2l_stack",
                  label: "Variables to be Transposed (Stacked Group):",
                  mode: "multiple",
                  selected: stackVars,
                  onChange: setStackVars,
                  heightClass: "h-24",
                },
                {
                  id: "w2l_fixed",
                  label: "Fixed Variable(s) (ID / Covariates):",
                  mode: "multiple",
                  selected: fixedVars,
                  onChange: setFixedVars,
                  heightClass: "h-20",
                },
              ]}
            />
            <div className="grid grid-cols-3 gap-2">
              <label className="flex flex-col gap-1">
                <span className="text-[12.5px]" style={{ color: "var(--snv-text-muted)" }}>
                  Target Variable Name:
                </span>
                <input
                  type="text"
                  value={targetName}
                  onChange={(e) => setTargetName(e.target.value)}
                  className="h-6 rounded-sm border px-2"
                  style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
                />
              </label>
              <label className="flex flex-col gap-1">
                <span className="text-[12.5px]" style={{ color: "var(--snv-text-muted)" }}>
                  Index Variable Name:
                </span>
                <input
                  type="text"
                  value={indexName}
                  onChange={(e) => setIndexName(e.target.value)}
                  className="h-6 rounded-sm border px-2"
                  style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
                />
              </label>
              <label className="flex flex-col gap-1">
                <span className="text-[12.5px]" style={{ color: "var(--snv-text-muted)" }}>
                  Auto Case ID (if no fixed):
                </span>
                <input
                  type="text"
                  disabled={fixedVars.length > 0}
                  value={idVarName}
                  onChange={(e) => setIdVarName(e.target.value)}
                  className="h-6 rounded-sm border px-2 disabled:opacity-45"
                  style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
                />
              </label>
            </div>
            <div className="flex items-center gap-4">
              <label className="flex items-center gap-1.5">
                <input
                  type="checkbox"
                  checked={useVarNamesIdx}
                  onChange={(e) => setUseVarNamesIdx(e.target.checked)}
                />
                <span>Use variable names as index values</span>
              </label>
              <label className="flex items-center gap-1.5">
                <input
                  type="checkbox"
                  checked={dropEmpty}
                  onChange={(e) => setDropEmpty(e.target.checked)}
                />
                <span>Drop rows where all transposed values are missing</span>
              </label>
            </div>
          </div>
        ) : (
          <VariableTransferList
            variables={variableList}
            sourceHeightClass="h-52"
            buckets={[
              {
                id: "l2w_id",
                label: "Identifier Variable(s):",
                mode: "multiple",
                selected: l2wIds,
                onChange: setL2wIds,
                heightClass: "h-16",
              },
              {
                id: "l2w_idx",
                label: "Index Variable (1 variabel):",
                mode: "single",
                selected: l2wIndex,
                onChange: setL2wIndex,
              },
              {
                id: "l2w_vals",
                label: "Value Variables (kosong = semua sisanya):",
                mode: "multiple",
                selected: l2wValues,
                onChange: setL2wValues,
                heightClass: "h-20",
              },
            ]}
          />
        )}
      </div>
    </SpssDialogShell>
  );
};
