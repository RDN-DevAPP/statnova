import React, { useEffect, useState } from "react";
import { X } from "lucide-react";
import { useAppStore } from "../../../store/useAppStore";
import type { VariableType } from "../../../types/ipc";

type TypeChoice =
  | "numeric"
  | "comma"
  | "dot"
  | "scientific"
  | "date"
  | "dollar"
  | "custom_currency"
  | "string"
  | "restricted_numeric";

const TYPE_OPTIONS: { id: TypeChoice; label: string }[] = [
  { id: "numeric", label: "Numeric" },
  { id: "comma", label: "Comma" },
  { id: "dot", label: "Dot" },
  { id: "scientific", label: "Scientific notation" },
  { id: "date", label: "Date" },
  { id: "dollar", label: "Dollar" },
  { id: "custom_currency", label: "Custom currency" },
  { id: "string", label: "String" },
  { id: "restricted_numeric", label: "Restricted Numeric" },
];

const DATE_FORMATS: { id: string; label: string }[] = [
  { id: "dd_mmm_yyyy", label: "dd-mmm-yyyy (15-MAR-2026)" },
  { id: "mm_dd_yyyy", label: "mm/dd/yyyy (03/15/2026)" },
  { id: "yyyy_mm_dd", label: "yyyy/mm/dd (2026/03/15)" },
  { id: "dd_mm_yyyy", label: "dd.mm.yyyy (15.03.2026)" },
  { id: "iso_date", label: "yyyy-mm-dd (ISO Date)" },
  { id: "iso_date_time", label: "yyyy-mm-ddThh:mm:ss (ISO DateTime)" },
  { id: "time_hh_mm_ss", label: "hh:mm:ss (Time)" },
  { id: "date_time_dd_mmm_yyyy_hh_mm_ss", label: "dd-mmm-yyyy hh:mm:ss" },
  { id: "quarter_year", label: "q Q yyyy (1 Q 2026)" },
  { id: "month_year", label: "mmm yyyy (MAR 2026)" },
  { id: "week_year", label: "ww WK yyyy (11 WK 2026)" },
];

export const VariableTypeModal: React.FC = () => {
  const variableModal = useAppStore((s) => s.variableModal);
  const variableList = useAppStore((s) => s.variableList);
  const closeVariableModal = useAppStore((s) => s.closeVariableModal);
  const changeVariableType = useAppStore((s) => s.changeVariableType);
  const pushToast = useAppStore((s) => s.pushToast);

  const meta =
    variableModal?.kind === "type"
      ? variableList.find((v) => v.name === variableModal.varName)
      : undefined;

  const [choice, setChoice] = useState<TypeChoice>("numeric");
  const [width, setWidth] = useState<number>(8);
  const [decimals, setDecimals] = useState<number>(2);
  const [dateFormat, setDateFormat] = useState<string>("dd_mmm_yyyy");
  const [currencyId, setCurrencyId] = useState<number>(1);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    if (!meta) return;
    setChoice(meta.var_type.kind);
    setWidth(meta.width);
    setDecimals(meta.decimals);
    if (meta.var_type.kind === "date") {
      setDateFormat(meta.var_type.format);
    } else if (meta.var_type.kind === "custom_currency") {
      setCurrencyId(meta.var_type.id);
    }
  }, [meta]);

  if (!meta) return null;

  const handleSelectChoice = (next: TypeChoice) => {
    setChoice(next);
    if (next === "string") {
      setWidth((w) => Math.max(1, Math.min(32767, w || 16)));
      setDecimals(0);
    } else if (next === "date") {
      setWidth(11);
      setDecimals(0);
    } else {
      setWidth((w) => Math.max(1, Math.min(40, w > 40 ? 8 : w)));
    }
  };

  const handleOk = async () => {
    const cleanWidth =
      choice === "string"
        ? Math.max(1, Math.min(32767, Math.trunc(width) || 8))
        : Math.max(1, Math.min(40, Math.trunc(width) || 8));
    const cleanDecimals =
      choice === "string" ? 0 : Math.max(0, Math.min(16, Math.trunc(decimals) || 0));

    if (choice !== "string" && choice !== "scientific" && cleanDecimals >= cleanWidth) {
      pushToast("Decimal places harus lebih kecil dari Width", "warning");
      return;
    }

    let varType: VariableType;
    switch (choice) {
      case "date":
        varType = { kind: "date", format: dateFormat };
        break;
      case "custom_currency":
        varType = { kind: "custom_currency", id: currencyId };
        break;
      case "string":
        varType = { kind: "string", max_bytes: cleanWidth };
        break;
      default:
        varType = { kind: choice };
        break;
    }

    setSaving(true);
    const ok = await changeVariableType(meta.name, varType, cleanWidth, cleanDecimals);
    setSaving(false);
    if (ok) closeVariableModal();
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4">
      <div
        className="w-full max-w-[490px] rounded border shadow-xl"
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
          <span className="font-semibold">Variable Type — {meta.name}</span>
          <button
            type="button"
            onClick={closeVariableModal}
            className="rounded p-0.5 hover:bg-black/10"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="grid grid-cols-12 gap-4 p-4">
          <div
            className="col-span-5 rounded border p-2"
            style={{
              backgroundColor: "var(--snv-surface-muted)",
              borderColor: "var(--snv-border)",
            }}
          >
            <div className="space-y-1">
              {TYPE_OPTIONS.map((opt) => (
                <label
                  key={opt.id}
                  className="flex cursor-pointer items-center gap-2 rounded px-1.5 py-1 hover:bg-black/5"
                >
                  <input
                    type="radio"
                    name="spss-var-type"
                    checked={choice === opt.id}
                    onChange={() => handleSelectChoice(opt.id)}
                  />
                  <span>{opt.label}</span>
                </label>
              ))}
            </div>
          </div>

          <div className="col-span-7 flex flex-col gap-3">
            {choice === "string" ? (
              <label className="flex flex-col gap-1">
                <span className="text-[12.5px] font-medium" style={{ color: "var(--snv-text-muted)" }}>
                  Characters (1 – 32767 bytes):
                </span>
                <input
                  type="number"
                  min={1}
                  max={32767}
                  value={width}
                  onChange={(e) => setWidth(Number(e.target.value))}
                  className="h-7 rounded border px-2 outline-none"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                />
              </label>
            ) : (
              <>
                <div className="grid grid-cols-2 gap-3">
                  <label className="flex flex-col gap-1">
                    <span
                      className="text-[12.5px] font-medium"
                      style={{ color: "var(--snv-text-muted)" }}
                    >
                      Width (1 – 40):
                    </span>
                    <input
                      type="number"
                      min={1}
                      max={40}
                      value={width}
                      onChange={(e) => setWidth(Number(e.target.value))}
                      className="h-7 rounded border px-2 outline-none"
                      style={{
                        backgroundColor: "var(--snv-surface)",
                        borderColor: "var(--snv-border)",
                      }}
                    />
                  </label>
                  <label className="flex flex-col gap-1">
                    <span
                      className="text-[12.5px] font-medium"
                      style={{ color: "var(--snv-text-muted)" }}
                    >
                      Decimal Places:
                    </span>
                    <input
                      type="number"
                      min={0}
                      max={16}
                      disabled={choice === "date"}
                      value={choice === "date" ? 0 : decimals}
                      onChange={(e) => setDecimals(Number(e.target.value))}
                      className="h-7 rounded border px-2 outline-none disabled:opacity-50"
                      style={{
                        backgroundColor: "var(--snv-surface)",
                        borderColor: "var(--snv-border)",
                      }}
                    />
                  </label>
                </div>

                {choice === "date" && (
                  <label className="flex flex-col gap-1">
                    <span
                      className="text-[12.5px] font-medium"
                      style={{ color: "var(--snv-text-muted)" }}
                    >
                      Date / Time Format:
                    </span>
                    <select
                      size={7}
                      value={dateFormat}
                      onChange={(e) => setDateFormat(e.target.value)}
                      className="rounded border p-1 text-[13px] outline-none"
                      style={{
                        backgroundColor: "var(--snv-surface)",
                        borderColor: "var(--snv-border)",
                      }}
                    >
                      {DATE_FORMATS.map((f) => (
                        <option key={f.id} value={f.id}>
                          {f.label}
                        </option>
                      ))}
                    </select>
                  </label>
                )}

                {choice === "custom_currency" && (
                  <label className="flex flex-col gap-1">
                    <span
                      className="text-[12.5px] font-medium"
                      style={{ color: "var(--snv-text-muted)" }}
                    >
                      Custom Currency Slot:
                    </span>
                    <select
                      value={currencyId}
                      onChange={(e) => setCurrencyId(Number(e.target.value))}
                      className="h-7 rounded border px-2 outline-none"
                      style={{
                        backgroundColor: "var(--snv-surface)",
                        borderColor: "var(--snv-border)",
                      }}
                    >
                      {[1, 2, 3, 4, 5].map((id) => (
                        <option key={id} value={id}>
                          CC{String.fromCharCode(64 + id)}
                        </option>
                      ))}
                    </select>
                  </label>
                )}
              </>
            )}

            <p className="mt-auto text-[12.5px]" style={{ color: "var(--snv-text-subtle)" }}>
              Konversi String ke Numeric otomatis mengubah teks non-numerik menjadi System-Missing (.).
            </p>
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
