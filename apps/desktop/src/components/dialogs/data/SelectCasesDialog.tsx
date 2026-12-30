import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { SelectionMethod, UnselectedBehavior } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";

type MethodKind = "all" | "if" | "random_pct" | "random_exact" | "range" | "filter_var";
type OutputMode = "filter_out" | "copy_to_new_dataset" | "delete_unselected";

export const SelectCasesDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const activeDataset = useAppStore((s) => s.activeDataset);
  const variableList = useAppStore((s) => s.variableList);
  const applySnapshot = useAppStore((s) => s.applySnapshot);

  const numericVars = variableList.filter((v) => v.var_type.kind !== "string");

  const [methodKind, setMethodKind] = useState<MethodKind>("all");
  const [ifExpr, setIfExpr] = useState("");
  const [randPct, setRandPct] = useState(50);
  const [randCount, setRandCount] = useState(10);
  const [randFrom, setRandFrom] = useState(50);
  const [rangeStart, setRangeStart] = useState(1);
  const [rangeEnd, setRangeEnd] = useState(20);
  const [filterVar, setFilterVar] = useState("");
  const [outputMode, setOutputMode] = useState<OutputMode>("filter_out");
  const [copyName, setCopyName] = useState("SelectedCases");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handleOk = async () => {
    setError(null);
    let method: SelectionMethod;
    switch (methodKind) {
      case "all":
        method = { kind: "all_cases" };
        break;
      case "if":
        if (!ifExpr.trim()) {
          setError("Masukkan ekspresi kondisi IF.");
          return;
        }
        method = { kind: "if_condition", expression: ifExpr.trim() };
        break;
      case "random_pct":
        method = { kind: "random_percent", percent: randPct, seed: null };
        break;
      case "random_exact":
        method = {
          kind: "random_exact",
          count: Math.max(1, randCount),
          from_first: Math.max(1, randFrom),
          seed: null,
        };
        break;
      case "range":
        method = {
          kind: "case_range",
          start_1based: Math.max(1, rangeStart),
          end_1based: Math.max(rangeStart, rangeEnd),
        };
        break;
      case "filter_var": {
        const chosen = filterVar || numericVars[0]?.name;
        if (!chosen) {
          setError("Pilih variabel filter numerik.");
          return;
        }
        method = { kind: "use_filter_variable", variable: chosen };
        break;
      }
    }

    const output: UnselectedBehavior =
      outputMode === "copy_to_new_dataset"
        ? { mode: "copy_to_new_dataset", name: copyName.trim() || "SelectedCases" }
        : { mode: outputMode };

    setBusy(true);
    try {
      const resp = await tauriApi.dataSelectCases({ method, output });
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
      title="Select Cases"
      open={activeDialog === "select_cases"}
      onClose={closeDialog}
      onOk={handleOk}
      buildPasteRequest={() => {
        let method: SelectionMethod;
        switch (methodKind) {
          case "all":
            method = { kind: "all_cases" };
            break;
          case "if":
            if (!ifExpr.trim()) return null;
            method = { kind: "if_condition", expression: ifExpr.trim() };
            break;
          case "random_pct":
            method = { kind: "random_percent", percent: randPct, seed: null };
            break;
          case "random_exact":
            method = {
              kind: "random_exact",
              count: Math.max(1, randCount),
              from_first: Math.max(1, randFrom),
              seed: null,
            };
            break;
          case "range":
            method = {
              kind: "case_range",
              start_1based: Math.max(1, rangeStart),
              end_1based: Math.max(rangeStart, rangeEnd),
            };
            break;
          case "filter_var": {
            const chosen = filterVar || numericVars[0]?.name;
            if (!chosen) return null;
            method = { kind: "use_filter_variable", variable: chosen };
            break;
          }
        }
        const output: UnselectedBehavior =
          outputMode === "copy_to_new_dataset"
            ? { mode: "copy_to_new_dataset", name: copyName.trim() || "SelectedCases" }
            : { mode: outputMode };
        return { operation: "select_cases", config: { method, output } };
      }}
      onReset={() => {
        setMethodKind("all");
        setIfExpr("");
        setOutputMode("filter_out");
        setError(null);
      }}
      busy={busy}
      error={error}
      maxWidthClass="max-w-[560px]"
    >
      <div className="space-y-3">
        <div className="space-y-2 rounded-sm border p-2.5" style={{ borderColor: "var(--snv-border)" }}>
          <div className="text-[12.5px] font-semibold">Select</div>

          <label className="flex cursor-pointer items-center gap-2">
            <input type="radio" checked={methodKind === "all"} onChange={() => setMethodKind("all")} />
            <span>All cases (hapus filter aktif)</span>
          </label>

          <div className="space-y-1">
            <label className="flex cursor-pointer items-center gap-2">
              <input type="radio" checked={methodKind === "if"} onChange={() => setMethodKind("if")} />
              <span>If condition is satisfied:</span>
            </label>
            <input
              type="text"
              disabled={methodKind !== "if"}
              value={ifExpr}
              onChange={(e) => setIfExpr(e.target.value)}
              placeholder="mis. gender = 1 AND usia >= 20"
              className="ml-5 h-7 w-[calc(100%-1.25rem)] rounded-sm border px-2 font-mono-code text-[13px] disabled:opacity-45"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            />
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <label className="flex cursor-pointer items-center gap-2">
              <input
                type="radio"
                checked={methodKind === "random_pct"}
                onChange={() => setMethodKind("random_pct")}
              />
              <span>Random sample (%):</span>
            </label>
            <input
              type="number"
              min={1}
              max={100}
              disabled={methodKind !== "random_pct"}
              value={randPct}
              onChange={(e) => setRandPct(Number(e.target.value))}
              className="h-6 w-20 rounded-sm border px-1.5 disabled:opacity-45"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            />
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <label className="flex cursor-pointer items-center gap-2">
              <input
                type="radio"
                checked={methodKind === "random_exact"}
                onChange={() => setMethodKind("random_exact")}
              />
              <span>Random exact:</span>
            </label>
            <input
              type="number"
              min={1}
              disabled={methodKind !== "random_exact"}
              value={randCount}
              onChange={(e) => setRandCount(Number(e.target.value))}
              className="h-6 w-16 rounded-sm border px-1.5 disabled:opacity-45"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            />
            <span>from first</span>
            <input
              type="number"
              min={1}
              disabled={methodKind !== "random_exact"}
              value={randFrom}
              onChange={(e) => setRandFrom(Number(e.target.value))}
              className="h-6 w-16 rounded-sm border px-1.5 disabled:opacity-45"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            />
            <span className="text-[12.5px]" style={{ color: "var(--snv-text-subtle)" }}>
              (Total: {activeDataset?.row_count ?? 0})
            </span>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <label className="flex cursor-pointer items-center gap-2">
              <input
                type="radio"
                checked={methodKind === "range"}
                onChange={() => setMethodKind("range")}
              />
              <span>Based on case range:</span>
            </label>
            <input
              type="number"
              min={1}
              disabled={methodKind !== "range"}
              value={rangeStart}
              onChange={(e) => setRangeStart(Number(e.target.value))}
              className="h-6 w-16 rounded-sm border px-1.5 disabled:opacity-45"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            />
            <span>to</span>
            <input
              type="number"
              min={1}
              disabled={methodKind !== "range"}
              value={rangeEnd}
              onChange={(e) => setRangeEnd(Number(e.target.value))}
              className="h-6 w-16 rounded-sm border px-1.5 disabled:opacity-45"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            />
          </div>

          <div className="flex items-center gap-2">
            <label className="flex cursor-pointer items-center gap-2">
              <input
                type="radio"
                checked={methodKind === "filter_var"}
                onChange={() => setMethodKind("filter_var")}
              />
              <span>Use filter variable:</span>
            </label>
            <select
              disabled={methodKind !== "filter_var"}
              value={filterVar || numericVars[0]?.name || ""}
              onChange={(e) => setFilterVar(e.target.value)}
              className="h-6 flex-1 rounded-sm border px-1.5 disabled:opacity-45"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            >
              {numericVars.map((v) => (
                <option key={v.name} value={v.name}>
                  {v.name}
                </option>
              ))}
            </select>
          </div>
        </div>

        <div
          className={`space-y-1.5 rounded-sm border p-2.5 ${methodKind === "all" ? "pointer-events-none opacity-45" : ""}`}
          style={{ borderColor: "var(--snv-border)" }}
        >
          <div className="text-[12.5px] font-semibold">Output</div>
          <label className="flex cursor-pointer items-center gap-2">
            <input
              type="radio"
              checked={outputMode === "filter_out"}
              onChange={() => setOutputMode("filter_out")}
            />
            <span>Filter out unselected cases (buat variabel filter_$)</span>
          </label>
          <div className="flex items-center gap-2">
            <label className="flex cursor-pointer items-center gap-2">
              <input
                type="radio"
                checked={outputMode === "copy_to_new_dataset"}
                onChange={() => setOutputMode("copy_to_new_dataset")}
              />
              <span>Copy selected cases to a new dataset:</span>
            </label>
            <input
              type="text"
              disabled={outputMode !== "copy_to_new_dataset"}
              value={copyName}
              onChange={(e) => setCopyName(e.target.value)}
              className="h-6 flex-1 rounded-sm border px-1.5 disabled:opacity-45"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            />
          </div>
          <label className="flex cursor-pointer items-center gap-2 text-red-600 dark:text-red-400">
            <input
              type="radio"
              checked={outputMode === "delete_unselected"}
              onChange={() => setOutputMode("delete_unselected")}
            />
            <span>Delete unselected cases (hapus permanen — dapat di-Undo)</span>
          </label>
        </div>
      </div>
    </SpssDialogShell>
  );
};
