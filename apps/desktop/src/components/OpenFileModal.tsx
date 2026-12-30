import React, { useEffect, useState } from "react";
import { X } from "lucide-react";
import { useAppStore } from "../store/useAppStore";

export const OpenFileModal: React.FC = () => {
  const pending = useAppStore((s) => s.pendingImport);
  const setPendingImport = useAppStore((s) => s.setPendingImport);
  const confirmPendingImport = useAppStore((s) => s.confirmPendingImport);

  const [sheet, setSheet] = useState<string>("");
  const [cellRange, setCellRange] = useState<string>("");
  const [hasHeader, setHasHeader] = useState<boolean>(true);
  const [delimiter, setDelimiter] = useState<string>("auto");
  const [decimalComma, setDecimalComma] = useState<boolean>(false);

  useEffect(() => {
    if (pending) {
      setSheet(pending.sheets[0]?.name ?? "");
      setCellRange("");
      setHasHeader(true);
      setDelimiter(pending.format === "tsv" ? "\t" : "auto");
      setDecimalComma(false);
    }
  }, [pending]);

  if (!pending) return null;

  const fileName = pending.path.split(/[\\/]/).pop() ?? pending.path;

  const handleConfirm = (e: React.FormEvent) => {
    e.preventDefault();
    if (pending.mode === "excel") {
      void confirmPendingImport({
        sheet: sheet || undefined,
        cell_range: cellRange.trim() || undefined,
        has_header: hasHeader,
      });
    } else {
      void confirmPendingImport({
        delimiter: delimiter === "auto" ? undefined : delimiter,
        has_header: hasHeader,
        decimal_comma: decimalComma,
      });
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/40">
      <form
        onSubmit={handleConfirm}
        className="w-[440px] rounded-sm border shadow-xl"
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
          <span className="font-semibold">
            {pending.mode === "excel" ? "Read Excel Data Source" : "Read CSV / Text Data Source"}
          </span>
          <button
            type="button"
            onClick={() => setPendingImport(null)}
            className="rounded-sm p-0.5 hover:bg-[var(--snv-chrome-hover)]"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>

        <div className="space-y-3 p-3 text-[12px]">
          <div className="rounded-sm border px-2 py-1.5 text-[12.5px]" style={{ borderColor: "var(--snv-border-subtle)", backgroundColor: "var(--snv-surface-muted)" }}>
            <div className="font-medium truncate" title={pending.path}>{fileName}</div>
            <div className="text-[var(--snv-text-subtle)] truncate">{pending.path}</div>
          </div>

          {pending.mode === "excel" ? (
            <>
              <div>
                <label className="mb-1 block font-medium">Worksheet:</label>
                <select
                  value={sheet}
                  onChange={(e) => setSheet(e.target.value)}
                  className="w-full rounded-sm border px-2 py-1 text-[12px]"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                >
                  {pending.sheets.map((s) => (
                    <option key={s.name} value={s.name}>
                      {s.name} ({s.row_count} rows × {s.col_count} cols)
                    </option>
                  ))}
                </select>
              </div>
              <div>
                <label className="mb-1 block font-medium">Range (optional, e.g. A1:F100):</label>
                <input
                  type="text"
                  value={cellRange}
                  onChange={(e) => setCellRange(e.target.value)}
                  placeholder="Leave blank for entire used range"
                  className="w-full rounded-sm border px-2 py-1 text-[12px]"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                />
              </div>
            </>
          ) : (
            <>
              <div>
                <label className="mb-1 block font-medium">Delimiter:</label>
                <select
                  value={delimiter}
                  onChange={(e) => setDelimiter(e.target.value)}
                  className="w-full rounded-sm border px-2 py-1 text-[12px]"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                >
                  <option value="auto">Auto-detect (, ; Tab |)</option>
                  <option value=",">Comma (,)</option>
                  <option value=";">Semicolon (;)</option>
                  <option value={"\t"}>Tab (\t)</option>
                  <option value="|">Pipe (|)</option>
                </select>
              </div>

              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={decimalComma}
                  onChange={(e) => setDecimalComma(e.target.checked)}
                />
                <span>Use comma (,) as decimal separator</span>
              </label>
            </>
          )}

          <label className="flex items-center gap-2">
            <input
              type="checkbox"
              checked={hasHeader}
              onChange={(e) => setHasHeader(e.target.checked)}
            />
            <span>Read variable names from the first row of data</span>
          </label>
        </div>

        <div
          className="flex justify-end gap-2 border-t px-3 py-2"
          style={{
            backgroundColor: "var(--snv-chrome-bg)",
            borderColor: "var(--snv-border)",
          }}
        >
          <button
            type="button"
            onClick={() => setPendingImport(null)}
            className="rounded-sm border px-3 py-1 text-[12px] hover:bg-[var(--snv-chrome-hover)]"
            style={{ borderColor: "var(--snv-border)" }}
          >
            Cancel
          </button>
          <button
            type="submit"
            className="rounded-sm px-3 py-1 text-[12px] font-medium text-white"
            style={{ backgroundColor: "var(--snv-accent)" }}
          >
            OK
          </button>
        </div>
      </form>
    </div>
  );
};
