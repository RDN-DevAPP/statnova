import React, { useEffect, useState } from "react";
import { X } from "lucide-react";
import { useAppStore } from "../../../store/useAppStore";
import type { MissingValues } from "../../../types/ipc";

type MissingMode = "none" | "discrete" | "range";

export const MissingValuesModal: React.FC = () => {
  const variableModal = useAppStore((s) => s.variableModal);
  const variableList = useAppStore((s) => s.variableList);
  const closeVariableModal = useAppStore((s) => s.closeVariableModal);
  const updateVariableMetadata = useAppStore((s) => s.updateVariableMetadata);
  const pushToast = useAppStore((s) => s.pushToast);

  const meta =
    variableModal?.kind === "missing"
      ? variableList.find((v) => v.name === variableModal.varName)
      : undefined;

  const [mode, setMode] = useState<MissingMode>("none");
  const [d1, setD1] = useState("");
  const [d2, setD2] = useState("");
  const [d3, setD3] = useState("");
  const [lowText, setLowText] = useState("");
  const [lowLowest, setLowLowest] = useState(false);
  const [highText, setHighText] = useState("");
  const [highHighest, setHighHighest] = useState(false);
  const [rangeDiscrete, setRangeDiscrete] = useState("");
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    if (!meta) return;
    const mv = meta.missing_values;
    setD1("");
    setD2("");
    setD3("");
    setLowText("");
    setLowLowest(false);
    setHighText("");
    setHighHighest(false);
    setRangeDiscrete("");

    if (mv.kind === "none") {
      setMode("none");
    } else if (mv.kind === "discrete_numeric") {
      setMode("discrete");
      setD1(mv.value[0] !== undefined ? String(mv.value[0]) : "");
      setD2(mv.value[1] !== undefined ? String(mv.value[1]) : "");
      setD3(mv.value[2] !== undefined ? String(mv.value[2]) : "");
    } else if (mv.kind === "discrete_string") {
      setMode("discrete");
      setD1(mv.value[0] ?? "");
      setD2(mv.value[1] ?? "");
      setD3(mv.value[2] ?? "");
    } else if (mv.kind === "range_numeric") {
      setMode("range");
      setLowLowest(mv.value.low === null);
      setLowText(mv.value.low !== null ? String(mv.value.low) : "");
      setHighHighest(mv.value.high === null);
      setHighText(mv.value.high !== null ? String(mv.value.high) : "");
      setRangeDiscrete(mv.value.discrete !== null ? String(mv.value.discrete) : "");
    }
  }, [meta]);

  if (!meta) return null;

  const isString = meta.var_type.kind === "string";

  const parseNum = (raw: string): number | null => {
    const trimmed = raw.trim().replace(",", ".");
    if (!trimmed) return null;
    const n = Number(trimmed);
    return Number.isFinite(n) ? n : Number.NaN;
  };

  const handleOk = async () => {
    let nextMissing: MissingValues = { kind: "none" };

    if (mode === "discrete") {
      const inputs = [d1, d2, d3].map((x) => x.trim()).filter((x) => x !== "");
      if (inputs.length === 0) {
        pushToast("Masukkan minimal 1 nilai missing diskrit", "warning");
        return;
      }
      if (isString) {
        nextMissing = { kind: "discrete_string", value: inputs };
      } else {
        const nums: number[] = [];
        for (const item of inputs) {
          const parsed = parseNum(item);
          if (parsed === null || Number.isNaN(parsed)) {
            pushToast(`Nilai '${item}' bukan angka valid`, "warning");
            return;
          }
          nums.push(parsed);
        }
        nextMissing = { kind: "discrete_numeric", value: nums };
      }
    } else if (mode === "range") {
      if (isString) {
        pushToast("Variabel String tidak mendukung rentang missing value", "warning");
        return;
      }
      const low = lowLowest || lowText.trim().toUpperCase() === "LOWEST" ? null : parseNum(lowText);
      const high =
        highHighest || highText.trim().toUpperCase() === "HIGHEST" ? null : parseNum(highText);
      if (low !== null && Number.isNaN(low)) {
        pushToast("Batas Low tidak valid", "warning");
        return;
      }
      if (high !== null && Number.isNaN(high)) {
        pushToast("Batas High tidak valid", "warning");
        return;
      }
      if (low === null && high === null) {
        pushToast("Rentang tidak boleh LOWEST dan HIGHEST sekaligus tanpa batas", "warning");
        return;
      }
      if (low !== null && high !== null && low > high) {
        pushToast("Batas Low tidak boleh lebih besar dari High", "warning");
        return;
      }
      const discrete = rangeDiscrete.trim() ? parseNum(rangeDiscrete) : null;
      if (discrete !== null && Number.isNaN(discrete)) {
        pushToast("Nilai diskrit opsional tidak valid", "warning");
        return;
      }
      nextMissing = {
        kind: "range_numeric",
        value: { low, high, discrete },
      };
    }

    setSaving(true);
    const ok = await updateVariableMetadata(meta.name, {
      ...meta,
      missing_values: nextMissing,
    });
    setSaving(false);
    if (ok) closeVariableModal();
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4">
      <div
        className="w-full max-w-[440px] rounded border shadow-xl"
        style={{
          backgroundColor: "var(--snv-surface)",
          borderColor: "var(--snv-border)",
          color: "var(--snv-text)",
        }}
      >
        <div
          className="flex items-center justify-between border-b px-3 py-2"
          style={{
            backgroundColor: "var(--snv-chrome-bg)",
            borderColor: "var(--snv-border)",
          }}
        >
          <span className="font-semibold">Missing Values — {meta.name}</span>
          <button
            type="button"
            onClick={closeVariableModal}
            className="rounded p-0.5 hover:bg-black/10"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="space-y-3 p-4">
          <label className="flex cursor-pointer items-center gap-2 font-medium">
            <input
              type="radio"
              name="missing-mode"
              checked={mode === "none"}
              onChange={() => setMode("none")}
            />
            <span>No missing values</span>
          </label>

          <div className="space-y-1.5">
            <label className="flex cursor-pointer items-center gap-2 font-medium">
              <input
                type="radio"
                name="missing-mode"
                checked={mode === "discrete"}
                onChange={() => setMode("discrete")}
              />
              <span>Discrete missing values (maks. 3 nilai)</span>
            </label>
            <div className="grid grid-cols-3 gap-2 pl-5">
              {[
                { val: d1, set: setD1 },
                { val: d2, set: setD2 },
                { val: d3, set: setD3 },
              ].map((slot, idx) => (
                <input
                  key={idx}
                  type="text"
                  disabled={mode !== "discrete"}
                  value={slot.val}
                  onChange={(e) => slot.set(e.target.value)}
                  placeholder={`Nilai ${idx + 1}`}
                  className="h-7 rounded border px-2 outline-none disabled:opacity-45"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                />
              ))}
            </div>
          </div>

          <div className="space-y-2">
            <label
              className={`flex items-center gap-2 font-medium ${isString ? "opacity-45" : "cursor-pointer"}`}
            >
              <input
                type="radio"
                name="missing-mode"
                disabled={isString}
                checked={mode === "range"}
                onChange={() => setMode("range")}
              />
              <span>Range plus one optional discrete missing value</span>
            </label>
            <div className="space-y-2 pl-5">
              <div className="grid grid-cols-2 gap-3">
                <div className="space-y-1">
                  <div className="flex items-center justify-between text-[12.5px]">
                    <span style={{ color: "var(--snv-text-muted)" }}>Low:</span>
                    <label className="flex items-center gap-1">
                      <input
                        type="checkbox"
                        disabled={mode !== "range" || isString}
                        checked={lowLowest}
                        onChange={(e) => setLowLowest(e.target.checked)}
                      />
                      <span>LOWEST</span>
                    </label>
                  </div>
                  <input
                    type="text"
                    disabled={mode !== "range" || isString || lowLowest}
                    value={lowLowest ? "LOWEST" : lowText}
                    onChange={(e) => setLowText(e.target.value)}
                    className="h-7 w-full rounded border px-2 outline-none disabled:opacity-45"
                    style={{
                      backgroundColor: "var(--snv-surface)",
                      borderColor: "var(--snv-border)",
                    }}
                  />
                </div>
                <div className="space-y-1">
                  <div className="flex items-center justify-between text-[12.5px]">
                    <span style={{ color: "var(--snv-text-muted)" }}>High:</span>
                    <label className="flex items-center gap-1">
                      <input
                        type="checkbox"
                        disabled={mode !== "range" || isString}
                        checked={highHighest}
                        onChange={(e) => setHighHighest(e.target.checked)}
                      />
                      <span>HIGHEST</span>
                    </label>
                  </div>
                  <input
                    type="text"
                    disabled={mode !== "range" || isString || highHighest}
                    value={highHighest ? "HIGHEST" : highText}
                    onChange={(e) => setHighText(e.target.value)}
                    className="h-7 w-full rounded border px-2 outline-none disabled:opacity-45"
                    style={{
                      backgroundColor: "var(--snv-surface)",
                      borderColor: "var(--snv-border)",
                    }}
                  />
                </div>
              </div>
              <label className="flex flex-col gap-1">
                <span className="text-[12.5px]" style={{ color: "var(--snv-text-muted)" }}>
                  Discrete value (opsional):
                </span>
                <input
                  type="text"
                  disabled={mode !== "range" || isString}
                  value={rangeDiscrete}
                  onChange={(e) => setRangeDiscrete(e.target.value)}
                  className="h-7 w-40 rounded border px-2 outline-none disabled:opacity-45"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                />
              </label>
            </div>
          </div>
        </div>

        <div
          className="flex justify-end gap-2 border-t px-4 py-2.5"
          style={{ borderColor: "var(--snv-border)" }}
        >
          <button
            type="button"
            disabled={saving}
            onClick={() => void handleOk()}
            className="rounded px-4 py-1 font-medium"
            style={{
              backgroundColor: "var(--snv-accent)",
              color: "var(--snv-accent-fg)",
            }}
          >
            OK
          </button>
          <button
            type="button"
            onClick={closeVariableModal}
            className="rounded border px-4 py-1 hover:bg-black/5"
            style={{ borderColor: "var(--snv-border)" }}
          >
            Cancel
          </button>
        </div>
      </div>
    </div>
  );
};
