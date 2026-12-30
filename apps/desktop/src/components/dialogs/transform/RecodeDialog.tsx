import React, { useState } from "react";
import { Plus, Trash2 } from "lucide-react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { NewValueSpec, OldValueSpec, RecodeRule } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";

type OldKind =
  | "value"
  | "system_missing"
  | "system_or_user_missing"
  | "range"
  | "lowest_thru"
  | "thru_highest"
  | "else";

type NewKind = "value" | "system_missing" | "copy_old_value";

function formatRule(r: RecodeRule): string {
  const oldStr = (() => {
    switch (r.old.kind) {
      case "value":
        return String(r.old.value.value);
      case "system_missing":
        return "SYSMIS";
      case "system_or_user_missing":
        return "MISSING";
      case "range":
        return `${r.old.low} THRU ${r.old.high}`;
      case "lowest_thru":
        return `LO THRU ${r.old.high}`;
      case "thru_highest":
        return `${r.old.low} THRU HI`;
      case "else":
        return "ELSE";
    }
  })();
  const newStr = (() => {
    switch (r.new.kind) {
      case "value":
        return String(r.new.value.value);
      case "system_missing":
        return "SYSMIS";
      case "copy_old_value":
        return "COPY";
    }
  })();
  return `${oldStr}  -->  ${newStr}`;
}

export const RecodeDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variableList = useAppStore((s) => s.variableList);
  const applySnapshot = useAppStore((s) => s.applySnapshot);

  const isDiff = activeDialog === "recode_diff";
  const open = activeDialog === "recode_same" || isDiff;

  const [selectedVars, setSelectedVars] = useState<string[]>([]);
  const [targetNames, setTargetNames] = useState<Record<string, string>>({});
  const [outputKind, setOutputKind] = useState<"numeric" | "string">("numeric");
  const [rules, setRules] = useState<RecodeRule[]>([]);

  const [oldKind, setOldKind] = useState<OldKind>("value");
  const [oldVal, setOldVal] = useState("");
  const [oldLow, setOldLow] = useState("");
  const [oldHigh, setOldHigh] = useState("");
  const [newKind, setNewKind] = useState<NewKind>("value");
  const [newVal, setNewVal] = useState("");
  const [ifCondition, setIfCondition] = useState("");

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const firstVarMeta = variableList.find((v) => v.name === selectedVars[0]);
  const srcIsString = firstVarMeta?.var_type.kind === "string";

  const addRule = () => {
    setError(null);
    let oldSpec: OldValueSpec;
    switch (oldKind) {
      case "value": {
        if (!oldVal.trim()) {
          setError("Masukkan Old Value.");
          return;
        }
        if (srcIsString) {
          oldSpec = { kind: "value", value: { type: "string", value: oldVal } };
        } else {
          const n = Number(oldVal.trim().replace(",", "."));
          if (!Number.isFinite(n)) {
            setError("Old Value harus berupa angka.");
            return;
          }
          oldSpec = { kind: "value", value: { type: "numeric", value: n } };
        }
        break;
      }
      case "range": {
        const lo = Number(oldLow.trim().replace(",", "."));
        const hi = Number(oldHigh.trim().replace(",", "."));
        if (!Number.isFinite(lo) || !Number.isFinite(hi)) {
          setError("Masukkan batas Low dan High yang valid.");
          return;
        }
        oldSpec = { kind: "range", low: lo, high: hi };
        break;
      }
      case "lowest_thru": {
        const hi = Number(oldHigh.trim().replace(",", "."));
        if (!Number.isFinite(hi)) {
          setError("Masukkan batas atas LO THRU yang valid.");
          return;
        }
        oldSpec = { kind: "lowest_thru", high: hi };
        break;
      }
      case "thru_highest": {
        const lo = Number(oldLow.trim().replace(",", "."));
        if (!Number.isFinite(lo)) {
          setError("Masukkan batas bawah THRU HI yang valid.");
          return;
        }
        oldSpec = { kind: "thru_highest", low: lo };
        break;
      }
      default:
        oldSpec = { kind: oldKind };
    }

    let newSpec: NewValueSpec;
    if (newKind === "value") {
      if (!newVal.trim()) {
        setError("Masukkan New Value.");
        return;
      }
      const targetStr = isDiff ? outputKind === "string" : srcIsString;
      if (targetStr) {
        newSpec = { kind: "value", value: { type: "string", value: newVal } };
      } else {
        const n = Number(newVal.trim().replace(",", "."));
        if (!Number.isFinite(n)) {
          setError("New Value harus berupa angka.");
          return;
        }
        newSpec = { kind: "value", value: { type: "numeric", value: n } };
      }
    } else {
      newSpec = { kind: newKind };
    }

    setRules((prev) => [...prev, { old: oldSpec, new: newSpec }]);
    setOldVal("");
    setOldLow("");
    setOldHigh("");
    setNewVal("");
  };

  const reset = () => {
    setSelectedVars([]);
    setTargetNames({});
    setRules([]);
    setIfCondition("");
    setError(null);
  };

  const handleOk = async () => {
    setError(null);
    if (selectedVars.length === 0) {
      setError("Pilih minimal 1 variabel.");
      return;
    }
    if (rules.length === 0) {
      setError("Tambahkan minimal 1 aturan Old -> New Values.");
      return;
    }
    setBusy(true);
    try {
      const resp = isDiff
        ? await tauriApi.transformRecodeDifferent({
            mappings: selectedVars.map((v) => ({
              source_variable: v,
              target_variable: (targetNames[v] || `${v}_rec`).trim(),
              target_label: null,
            })),
            rules,
            output_type:
              outputKind === "string" ? { kind: "string", max_bytes: 32 } : { kind: "numeric" },
            if_condition: ifCondition.trim() || null,
          })
        : await tauriApi.transformRecodeSame({
            variables: selectedVars,
            rules,
            if_condition: ifCondition.trim() || null,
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
      title={isDiff ? "Recode into Different Variables" : "Recode into Same Variables"}
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      buildPasteRequest={() => {
        if (selectedVars.length === 0 || rules.length === 0) return null;
        return isDiff
          ? {
              operation: "recode_different",
              config: {
                mappings: selectedVars.map((v) => ({
                  source_variable: v,
                  target_variable: (targetNames[v] || `${v}_rec`).trim(),
                  target_label: null,
                })),
                rules,
                output_type:
                  outputKind === "string" ? { kind: "string", max_bytes: 32 } : { kind: "numeric" },
                if_condition: ifCondition.trim() || null,
              },
            }
          : {
              operation: "recode_same",
              config: {
                variables: selectedVars,
                rules,
                if_condition: ifCondition.trim() || null,
              },
            };
      }}
      onReset={reset}
      busy={busy}
      error={error}
      okDisabled={selectedVars.length === 0 || rules.length === 0}
      maxWidthClass="max-w-[740px]"
    >
      <div className="space-y-3">
        <VariableTransferList
          variables={variableList}
          sourceHeightClass="h-36"
          buckets={[
            {
              id: "vars",
              label: isDiff ? "Input Variables:" : "Variables to Recode:",
              mode: "multiple",
              selected: selectedVars,
              onChange: setSelectedVars,
              heightClass: "h-28",
            },
          ]}
        />

        {isDiff && selectedVars.length > 0 && (
          <div
            className="rounded-sm border p-2"
            style={{ backgroundColor: "var(--snv-surface-muted)", borderColor: "var(--snv-border)" }}
          >
            <div className="mb-1.5 flex items-center justify-between">
              <span className="text-[12.5px] font-semibold">Output Variables:</span>
              <select
                value={outputKind}
                onChange={(e) => setOutputKind(e.target.value as "numeric" | "string")}
                className="h-6 rounded-sm border px-1.5 text-[12.5px]"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              >
                <option value="numeric">Output: Numeric</option>
                <option value="string">Output: String</option>
              </select>
            </div>
            <div className="grid grid-cols-2 gap-1.5">
              {selectedVars.map((v) => (
                <div key={v} className="flex items-center gap-1.5">
                  <span className="w-24 truncate text-[12.5px] font-medium">{v} →</span>
                  <input
                    type="text"
                    value={targetNames[v] ?? `${v}_rec`}
                    onChange={(e) =>
                      setTargetNames((prev) => ({ ...prev, [v]: e.target.value }))
                    }
                    className="h-6 flex-1 rounded-sm border px-1.5 text-[13px]"
                    style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
                  />
                </div>
              ))}
            </div>
          </div>
        )}

        {/* Old and New Values Panel */}
        <div
          className="grid grid-cols-12 gap-3 rounded-sm border p-2.5"
          style={{ borderColor: "var(--snv-border)" }}
        >
          <div className="col-span-5 space-y-1.5">
            <div className="text-[12.5px] font-semibold">Old Value</div>
            <select
              value={oldKind}
              onChange={(e) => setOldKind(e.target.value as OldKind)}
              className="h-7 w-full rounded-sm border px-1.5 text-[13px]"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            >
              <option value="value">Value</option>
              <option value="system_missing">System-missing (SYSMIS)</option>
              <option value="system_or_user_missing">System- or user-missing</option>
              <option value="range">Range (Low through High)</option>
              <option value="lowest_thru">Range, LOWEST through value</option>
              <option value="thru_highest">Range, value through HIGHEST</option>
              <option value="else">All other values (ELSE)</option>
            </select>
            {oldKind === "value" && (
              <input
                type="text"
                value={oldVal}
                onChange={(e) => setOldVal(e.target.value)}
                placeholder="Nilai lama..."
                className="h-7 w-full rounded-sm border px-2 text-[13px]"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              />
            )}
            {oldKind === "range" && (
              <div className="grid grid-cols-2 gap-1.5">
                <input
                  type="text"
                  value={oldLow}
                  onChange={(e) => setOldLow(e.target.value)}
                  placeholder="Low"
                  className="h-7 rounded-sm border px-2 text-[13px]"
                  style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
                />
                <input
                  type="text"
                  value={oldHigh}
                  onChange={(e) => setOldHigh(e.target.value)}
                  placeholder="High"
                  className="h-7 rounded-sm border px-2 text-[13px]"
                  style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
                />
              </div>
            )}
            {oldKind === "lowest_thru" && (
              <input
                type="text"
                value={oldHigh}
                onChange={(e) => setOldHigh(e.target.value)}
                placeholder="Batas atas (LO THRU ...)"
                className="h-7 w-full rounded-sm border px-2 text-[13px]"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              />
            )}
            {oldKind === "thru_highest" && (
              <input
                type="text"
                value={oldLow}
                onChange={(e) => setOldLow(e.target.value)}
                placeholder="Batas bawah (... THRU HI)"
                className="h-7 w-full rounded-sm border px-2 text-[13px]"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              />
            )}
          </div>

          <div className="col-span-3 space-y-1.5">
            <div className="text-[12.5px] font-semibold">New Value</div>
            <select
              value={newKind}
              onChange={(e) => setNewKind(e.target.value as NewKind)}
              className="h-7 w-full rounded-sm border px-1.5 text-[13px]"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            >
              <option value="value">Value</option>
              <option value="system_missing">System-missing</option>
              <option value="copy_old_value">Copy old value(s)</option>
            </select>
            {newKind === "value" && (
              <input
                type="text"
                value={newVal}
                onChange={(e) => setNewVal(e.target.value)}
                placeholder="Nilai baru..."
                className="h-7 w-full rounded-sm border px-2 text-[13px]"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              />
            )}
            <button
              type="button"
              onClick={addRule}
              className="flex w-full items-center justify-center gap-1 rounded-sm border py-1 text-[13px] font-medium hover:bg-[var(--snv-chrome-hover)]"
              style={{ borderColor: "var(--snv-border)" }}
            >
              <Plus className="h-3.5 w-3.5" /> Add Rule
            </button>
          </div>

          <div className="col-span-4 flex flex-col gap-1">
            <div className="text-[12.5px] font-semibold">Old --&gt; New ({rules.length}):</div>
            <div
              className="h-28 overflow-y-auto rounded-sm border p-1"
              style={{ backgroundColor: "var(--snv-surface-muted)", borderColor: "var(--snv-border)" }}
            >
              {rules.map((r, idx) => (
                <div
                  key={idx}
                  className="flex items-center justify-between rounded-sm px-1.5 py-0.5 font-mono-code text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
                >
                  <span className="truncate">{formatRule(r)}</span>
                  <button
                    type="button"
                    onClick={() => setRules((prev) => prev.filter((_, i) => i !== idx))}
                    className="ml-1 text-red-600 dark:text-red-400"
                  >
                    <Trash2 className="h-3 w-3" />
                  </button>
                </div>
              ))}
            </div>
          </div>
        </div>

        <label className="flex items-center gap-2">
          <span className="shrink-0 text-[13px]" style={{ color: "var(--snv-text-muted)" }}>
            Optional If condition:
          </span>
          <input
            type="text"
            value={ifCondition}
            onChange={(e) => setIfCondition(e.target.value)}
            placeholder="mis. usia >= 18"
            className="h-6 flex-1 rounded-sm border px-2 font-mono-code text-[13px]"
            style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
          />
        </label>
      </div>
    </SpssDialogShell>
  );
};
