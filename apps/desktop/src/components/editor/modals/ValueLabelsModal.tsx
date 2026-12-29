import React, { useEffect, useState } from "react";
import { X } from "lucide-react";
import { useAppStore } from "../../../store/useAppStore";
import type { ValueLabelEntry } from "../../../types/ipc";

export const ValueLabelsModal: React.FC = () => {
  const variableModal = useAppStore((s) => s.variableModal);
  const variableList = useAppStore((s) => s.variableList);
  const closeVariableModal = useAppStore((s) => s.closeVariableModal);
  const updateVariableMetadata = useAppStore((s) => s.updateVariableMetadata);
  const pushToast = useAppStore((s) => s.pushToast);

  const meta =
    variableModal?.kind === "values"
      ? variableList.find((v) => v.name === variableModal.varName)
      : undefined;

  const [entries, setEntries] = useState<ValueLabelEntry[]>([]);
  const [selectedIndex, setSelectedIndex] = useState<number | null>(null);
  const [valInput, setValInput] = useState("");
  const [lblInput, setLblInput] = useState("");
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    if (!meta) return;
    setEntries(meta.value_labels.map((e) => ({ ...e })));
    setSelectedIndex(null);
    setValInput("");
    setLblInput("");
  }, [meta]);

  if (!meta) return null;

  const isString = meta.var_type.kind === "string";

  const parseEntry = (): ValueLabelEntry | null => {
    const label = lblInput.trim();
    if (!label) {
      pushToast("Label tidak boleh kosong", "warning");
      return null;
    }
    if (isString) {
      const raw = valInput;
      if (raw === "") {
        pushToast("Value string tidak boleh kosong", "warning");
        return null;
      }
      return { key: { type: "string", value: raw }, label };
    }
    const num = Number(valInput.trim().replace(",", "."));
    if (!valInput.trim() || !Number.isFinite(num)) {
      pushToast("Value untuk variabel numerik harus berupa angka valid", "warning");
      return null;
    }
    return { key: { type: "numeric", value: num }, label };
  };

  const keysEqual = (a: ValueLabelEntry["key"], b: ValueLabelEntry["key"]) =>
    a.type === b.type && a.value === b.value;

  const handleAdd = () => {
    const entry = parseEntry();
    if (!entry) return;
    const existing = entries.findIndex((e) => keysEqual(e.key, entry.key));
    if (existing >= 0) {
      const next = [...entries];
      next[existing] = entry;
      setEntries(next);
    } else {
      setEntries([...entries, entry]);
    }
    setValInput("");
    setLblInput("");
    setSelectedIndex(null);
  };

  const handleChange = () => {
    if (selectedIndex === null) return;
    const entry = parseEntry();
    if (!entry) return;
    const next = [...entries];
    next[selectedIndex] = entry;
    setEntries(next);
    setValInput("");
    setLblInput("");
    setSelectedIndex(null);
  };

  const handleRemove = () => {
    if (selectedIndex === null) return;
    setEntries(entries.filter((_, idx) => idx !== selectedIndex));
    setValInput("");
    setLblInput("");
    setSelectedIndex(null);
  };

  const handleSelectRow = (idx: number) => {
    setSelectedIndex(idx);
    const entry = entries[idx];
    setValInput(String(entry.key.value));
    setLblInput(entry.label);
  };

  const handleOk = async () => {
    setSaving(true);
    const ok = await updateVariableMetadata(meta.name, {
      ...meta,
      value_labels: entries,
    });
    setSaving(false);
    if (ok) closeVariableModal();
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4">
      <div
        className="w-full max-w-[460px] rounded border shadow-xl"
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
          <span className="font-semibold">Value Labels — {meta.name}</span>
          <button
            type="button"
            onClick={closeVariableModal}
            className="rounded p-0.5 hover:bg-black/10"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="space-y-3 p-4">
          <div className="grid grid-cols-12 items-end gap-2">
            <label className="col-span-4 flex flex-col gap-1">
              <span className="text-[11px] font-medium" style={{ color: "var(--snv-text-muted)" }}>
                Value:
              </span>
              <input
                type="text"
                value={valInput}
                onChange={(e) => setValInput(e.target.value)}
                placeholder={isString ? "Teks kode" : "Angka, mis. 1"}
                className="h-7 rounded border px-2 outline-none"
                style={{
                  backgroundColor: "var(--snv-surface)",
                  borderColor: "var(--snv-border)",
                }}
              />
            </label>
            <label className="col-span-8 flex flex-col gap-1">
              <span className="text-[11px] font-medium" style={{ color: "var(--snv-text-muted)" }}>
                Label:
              </span>
              <input
                type="text"
                value={lblInput}
                onChange={(e) => setLblInput(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    if (selectedIndex !== null) handleChange();
                    else handleAdd();
                  }
                }}
                placeholder="Mis. Laki-laki"
                className="h-7 rounded border px-2 outline-none"
                style={{
                  backgroundColor: "var(--snv-surface)",
                  borderColor: "var(--snv-border)",
                }}
              />
            </label>
          </div>

          <div className="grid grid-cols-12 gap-3">
            <div className="col-span-3 flex flex-col gap-1.5">
              <button
                type="button"
                onClick={handleAdd}
                className="rounded border px-2 py-1 text-[11.5px] font-medium hover:bg-black/5"
                style={{ borderColor: "var(--snv-border)" }}
              >
                Add
              </button>
              <button
                type="button"
                disabled={selectedIndex === null}
                onClick={handleChange}
                className="rounded border px-2 py-1 text-[11.5px] font-medium hover:bg-black/5 disabled:opacity-40"
                style={{ borderColor: "var(--snv-border)" }}
              >
                Change
              </button>
              <button
                type="button"
                disabled={selectedIndex === null}
                onClick={handleRemove}
                className="rounded border px-2 py-1 text-[11.5px] font-medium hover:bg-black/5 disabled:opacity-40"
                style={{ borderColor: "var(--snv-border)" }}
              >
                Remove
              </button>
            </div>

            <div
              className="col-span-9 h-44 overflow-y-auto rounded border p-1"
              style={{
                backgroundColor: "var(--snv-surface-muted)",
                borderColor: "var(--snv-border)",
              }}
            >
              {entries.length === 0 ? (
                <div
                  className="flex h-full items-center justify-center text-[11px]"
                  style={{ color: "var(--snv-text-subtle)" }}
                >
                  Belum ada Value Label
                </div>
              ) : (
                entries.map((entry, idx) => (
                  <button
                    key={`${entry.key.type}-${String(entry.key.value)}-${idx}`}
                    type="button"
                    onClick={() => handleSelectRow(idx)}
                    className="flex w-full items-center gap-2 rounded px-2 py-1 text-left text-[12px]"
                    style={{
                      backgroundColor:
                        selectedIndex === idx ? "var(--snv-chrome-active)" : "transparent",
                    }}
                  >
                    <span className="font-mono-code font-medium">
                      {entry.key.type === "string"
                        ? `"${entry.key.value}"`
                        : String(entry.key.value)}
                    </span>
                    <span style={{ color: "var(--snv-text-subtle)" }}>=</span>
                    <span className="truncate">"{entry.label}"</span>
                  </button>
                ))
              )}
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
