import React, { useState } from "react";
import { Plus, Trash2 } from "lucide-react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { CountCriterion } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";

export const CountValuesDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variableList = useAppStore((s) => s.variableList);
  const applySnapshot = useAppStore((s) => s.applySnapshot);

  const [targetVar, setTargetVar] = useState("");
  const [targetLabel, setTargetLabel] = useState("");
  const [vars, setVars] = useState<string[]>([]);
  const [criteria, setCriteria] = useState<CountCriterion[]>([]);
  const [kind, setKind] = useState<"exact" | "range" | "lo_thru" | "thru_hi" | "sys_mis" | "missing">("exact");
  const [val, setVal] = useState("");
  const [low, setLow] = useState("");
  const [high, setHigh] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const addCriterion = () => {
    setError(null);
    if (kind === "exact") {
      const num = Number(val.trim().replace(",", "."));
      if (!val.trim()) {
        setError("Masukkan nilai target.");
        return;
      }
      setCriteria((p) => [
        ...p,
        {
          kind: "exact",
          value: Number.isFinite(num)
            ? { type: "numeric", value: num }
            : { type: "string", value: val },
        },
      ]);
      setVal("");
    } else if (kind === "range") {
      const lo = Number(low.trim());
      const hi = Number(high.trim());
      if (!Number.isFinite(lo) || !Number.isFinite(hi)) {
        setError("Masukkan batas Low & High numerik.");
        return;
      }
      setCriteria((p) => [...p, { kind: "range", low: lo, high: hi }]);
      setLow("");
      setHigh("");
    } else if (kind === "lo_thru") {
      const hi = Number(high.trim());
      if (!Number.isFinite(hi)) return;
      setCriteria((p) => [...p, { kind: "lo_thru", high: hi }]);
      setHigh("");
    } else if (kind === "thru_hi") {
      const lo = Number(low.trim());
      if (!Number.isFinite(lo)) return;
      setCriteria((p) => [...p, { kind: "thru_hi", low: lo }]);
      setLow("");
    } else {
      setCriteria((p) => [...p, { kind }]);
    }
  };

  const handleOk = async () => {
    setError(null);
    setBusy(true);
    try {
      const resp = await tauriApi.transformCountValues({
        target_variable: targetVar.trim(),
        target_label: targetLabel.trim() || null,
        source_variables: vars,
        criteria,
        if_condition: null,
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
      title="Count Occurrences of Values within Cases"
      open={activeDialog === "count_values"}
      onClose={closeDialog}
      onOk={handleOk}
      buildPasteRequest={() =>
        targetVar.trim() && vars.length > 0 && criteria.length > 0
          ? {
              operation: "count_values",
              config: {
                target_variable: targetVar.trim(),
                target_label: targetLabel.trim() || null,
                source_variables: vars,
                criteria,
                if_condition: null,
              },
            }
          : null
      }
      onReset={() => {
        setTargetVar("");
        setTargetLabel("");
        setVars([]);
        setCriteria([]);
        setError(null);
      }}
      busy={busy}
      error={error}
      okDisabled={!targetVar.trim() || vars.length === 0 || criteria.length === 0}
    >
      <div className="space-y-3">
        <div className="grid grid-cols-2 gap-3">
          <label className="flex flex-col gap-1">
            <span className="text-[12.5px] font-medium" style={{ color: "var(--snv-text-muted)" }}>
              Target Variable:
            </span>
            <input
              type="text"
              value={targetVar}
              onChange={(e) => setTargetVar(e.target.value)}
              placeholder="mis. jumlah_tinggi"
              className="h-7 rounded-sm border px-2"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            />
          </label>
          <label className="flex flex-col gap-1">
            <span className="text-[12.5px] font-medium" style={{ color: "var(--snv-text-muted)" }}>
              Target Label (opsional):
            </span>
            <input
              type="text"
              value={targetLabel}
              onChange={(e) => setTargetLabel(e.target.value)}
              className="h-7 rounded-sm border px-2"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            />
          </label>
        </div>

        <VariableTransferList
          variables={variableList}
          sourceHeightClass="h-36"
          buckets={[
            {
              id: "cnt_vars",
              label: "Variables to Count Across:",
              mode: "multiple",
              selected: vars,
              onChange: setVars,
              heightClass: "h-28",
            },
          ]}
        />

        <div className="grid grid-cols-12 gap-2 rounded-sm border p-2.5" style={{ borderColor: "var(--snv-border)" }}>
          <div className="col-span-6 space-y-1.5">
            <select
              value={kind}
              onChange={(e) =>
                setKind(e.target.value as "exact" | "range" | "lo_thru" | "thru_hi" | "sys_mis" | "missing")
              }
              className="h-7 w-full rounded-sm border px-2"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            >
              <option value="exact">Exact Value</option>
              <option value="range">Range (Low through High)</option>
              <option value="lo_thru">LOWEST through value</option>
              <option value="thru_hi">Value through HIGHEST</option>
              <option value="sys_mis">System-missing</option>
              <option value="missing">System- or user-missing</option>
            </select>
            {kind === "exact" && (
              <input
                type="text"
                value={val}
                onChange={(e) => setVal(e.target.value)}
                placeholder="Nilai..."
                className="h-7 w-full rounded-sm border px-2"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              />
            )}
            {kind === "range" && (
              <div className="grid grid-cols-2 gap-1.5">
                <input
                  type="text"
                  value={low}
                  onChange={(e) => setLow(e.target.value)}
                  placeholder="Low"
                  className="h-7 rounded-sm border px-2"
                  style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
                />
                <input
                  type="text"
                  value={high}
                  onChange={(e) => setHigh(e.target.value)}
                  placeholder="High"
                  className="h-7 rounded-sm border px-2"
                  style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
                />
              </div>
            )}
            {kind === "lo_thru" && (
              <input
                type="text"
                value={high}
                onChange={(e) => setHigh(e.target.value)}
                placeholder="Batas atas"
                className="h-7 w-full rounded-sm border px-2"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              />
            )}
            {kind === "thru_hi" && (
              <input
                type="text"
                value={low}
                onChange={(e) => setLow(e.target.value)}
                placeholder="Batas bawah"
                className="h-7 w-full rounded-sm border px-2"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              />
            )}
            <button
              type="button"
              onClick={addCriterion}
              className="flex w-full items-center justify-center gap-1 rounded-sm border py-1 font-medium hover:bg-[var(--snv-chrome-hover)]"
              style={{ borderColor: "var(--snv-border)" }}
            >
              <Plus className="h-3.5 w-3.5" /> Add Value to Count
            </button>
          </div>
          <div className="col-span-6">
            <div className="mb-1 text-[12.5px] font-semibold">Values to Count ({criteria.length}):</div>
            <div
              className="h-24 overflow-y-auto rounded-sm border p-1"
              style={{ backgroundColor: "var(--snv-surface-muted)", borderColor: "var(--snv-border)" }}
            >
              {criteria.map((c, idx) => (
                <div key={idx} className="flex items-center justify-between px-1.5 py-0.5 font-mono-code text-[12.5px]">
                  <span>
                    {c.kind === "exact"
                      ? String(c.value.value)
                      : c.kind === "range"
                        ? `${c.low} THRU ${c.high}`
                        : c.kind === "lo_thru"
                          ? `LO THRU ${c.high}`
                          : c.kind === "thru_hi"
                            ? `${c.low} THRU HI`
                            : c.kind.toUpperCase()}
                  </span>
                  <button
                    type="button"
                    onClick={() => setCriteria((p) => p.filter((_, i) => i !== idx))}
                    className="text-red-600 dark:text-red-400"
                  >
                    <Trash2 className="h-3 w-3" />
                  </button>
                </div>
              ))}
            </div>
          </div>
        </div>
      </div>
    </SpssDialogShell>
  );
};
