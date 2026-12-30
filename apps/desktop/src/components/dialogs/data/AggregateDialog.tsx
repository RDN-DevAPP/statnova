import React, { useState } from "react";
import { Plus, Trash2 } from "lucide-react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { AggregateFunc, AggregateSpec } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";

type FuncChoice =
  | "mean"
  | "median"
  | "sum"
  | "std_dev"
  | "min"
  | "max"
  | "first"
  | "last"
  | "valid_n"
  | "missing_n"
  | "total_n";

export const AggregateDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variableList = useAppStore((s) => s.variableList);
  const applySnapshot = useAppStore((s) => s.applySnapshot);

  const [breakVars, setBreakVars] = useState<string[]>([]);
  const [specs, setSpecs] = useState<AggregateSpec[]>([]);
  const [srcVar, setSrcVar] = useState("");
  const [funcChoice, setFuncChoice] = useState<FuncChoice>("mean");
  const [targetName, setTargetName] = useState("");
  const [outMode, setOutMode] = useState<"active" | "new">("active");
  const [newDsName, setNewDsName] = useState("AggregatedData");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const addSpec = () => {
    const chosen = srcVar || variableList[0]?.name;
    if (!chosen) return;
    const func: AggregateFunc = { kind: funcChoice };
    const tgt = targetName.trim() || `${chosen}_${funcChoice}`;
    setSpecs((prev) => [
      ...prev,
      {
        source_variable: chosen,
        target_variable: tgt,
        func,
        target_label: null,
      },
    ]);
    setTargetName("");
  };

  const handleOk = async () => {
    setError(null);
    if (specs.length === 0) {
      setError("Tambahkan minimal 1 variabel ringkasan (Summaries of Variable).");
      return;
    }
    setBusy(true);
    try {
      const resp = await tauriApi.dataAggregate({
        break_variables: breakVars,
        aggregations: specs,
        output_mode:
          outMode === "active"
            ? { mode: "add_to_active_dataset" }
            : { mode: "create_new_dataset", name: newDsName.trim() || "AggregatedData" },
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
      title="Aggregate Data"
      open={activeDialog === "aggregate"}
      onClose={closeDialog}
      onOk={handleOk}
      buildPasteRequest={() =>
        specs.length > 0
          ? {
              operation: "aggregate",
              config: {
                break_variables: breakVars,
                aggregations: specs,
                output_mode:
                  outMode === "active"
                    ? { mode: "add_to_active_dataset" }
                    : { mode: "create_new_dataset", name: newDsName.trim() || "AggregatedData" },
              },
            }
          : null
      }
      onReset={() => {
        setBreakVars([]);
        setSpecs([]);
        setError(null);
      }}
      busy={busy}
      error={error}
      okDisabled={specs.length === 0}
      maxWidthClass="max-w-[700px]"
    >
      <div className="space-y-3">
        <VariableTransferList
          variables={variableList}
          sourceHeightClass="h-36"
          buckets={[
            {
              id: "agg_break",
              label: "Break Variable(s) (kosong = agregasi global):",
              mode: "multiple",
              selected: breakVars,
              onChange: setBreakVars,
              heightClass: "h-28",
            },
          ]}
        />

        <div className="space-y-2 rounded-sm border p-2.5" style={{ borderColor: "var(--snv-border)" }}>
          <div className="text-[12.5px] font-semibold">Summaries of Variable(s)</div>
          <div className="grid grid-cols-12 items-end gap-2">
            <select
              value={srcVar || variableList[0]?.name || ""}
              onChange={(e) => setSrcVar(e.target.value)}
              className="col-span-4 h-7 rounded-sm border px-1.5"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            >
              {variableList.map((v) => (
                <option key={v.name} value={v.name}>
                  {v.name}
                </option>
              ))}
            </select>
            <select
              value={funcChoice}
              onChange={(e) => setFuncChoice(e.target.value as FuncChoice)}
              className="col-span-3 h-7 rounded-sm border px-1.5"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            >
              <option value="mean">Mean</option>
              <option value="median">Median</option>
              <option value="sum">Sum</option>
              <option value="std_dev">Std. Deviation</option>
              <option value="min">Minimum</option>
              <option value="max">Maximum</option>
              <option value="first">First</option>
              <option value="last">Last</option>
              <option value="valid_n">Valid N</option>
              <option value="missing_n">Missing N</option>
              <option value="total_n">Total N</option>
            </select>
            <input
              type="text"
              value={targetName}
              onChange={(e) => setTargetName(e.target.value)}
              placeholder="Nama output..."
              className="col-span-3 h-7 rounded-sm border px-2"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            />
            <button
              type="button"
              onClick={addSpec}
              className="col-span-2 flex h-7 items-center justify-center gap-1 rounded-sm border font-medium hover:bg-[var(--snv-chrome-hover)]"
              style={{ borderColor: "var(--snv-border)" }}
            >
              <Plus className="h-3.5 w-3.5" /> Add
            </button>
          </div>

          <div
            className="max-h-24 overflow-y-auto rounded-sm border p-1"
            style={{ backgroundColor: "var(--snv-surface-muted)", borderColor: "var(--snv-border)" }}
          >
            {specs.length === 0 ? (
              <div className="px-2 py-1 text-[12.5px] italic" style={{ color: "var(--snv-text-subtle)" }}>
                Belum ada variabel agregasi ditambahkan
              </div>
            ) : (
              specs.map((s, idx) => (
                <div key={idx} className="flex items-center justify-between px-2 py-0.5 font-mono-code text-[12.5px]">
                  <span>
                    {s.target_variable} = {s.func.kind.toUpperCase()}({s.source_variable})
                  </span>
                  <button
                    type="button"
                    onClick={() => setSpecs((p) => p.filter((_, i) => i !== idx))}
                    className="text-red-600 dark:text-red-400"
                  >
                    <Trash2 className="h-3 w-3" />
                  </button>
                </div>
              ))
            )}
          </div>
        </div>

        <div className="space-y-1.5">
          <label className="flex cursor-pointer items-center gap-2">
            <input type="radio" checked={outMode === "active"} onChange={() => setOutMode("active")} />
            <span>Add aggregated variables to active dataset</span>
          </label>
          <div className="flex items-center gap-2">
            <label className="flex cursor-pointer items-center gap-2">
              <input type="radio" checked={outMode === "new"} onChange={() => setOutMode("new")} />
              <span>Create a new dataset containing only the aggregated variables:</span>
            </label>
            <input
              type="text"
              disabled={outMode !== "new"}
              value={newDsName}
              onChange={(e) => setNewDsName(e.target.value)}
              className="h-6 w-40 rounded-sm border px-2 disabled:opacity-45"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            />
          </div>
        </div>
      </div>
    </SpssDialogShell>
  );
};
