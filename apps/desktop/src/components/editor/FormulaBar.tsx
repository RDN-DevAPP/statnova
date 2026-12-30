import React, { useEffect, useState } from "react";
import { useAppStore } from "../../store/useAppStore";

export const FormulaBar: React.FC = () => {
  const focusedCell = useAppStore((s) => s.focusedCell);
  const variableList = useAppStore((s) => s.variableList);
  const setCellValue = useAppStore((s) => s.setCellValue);
  const setCellByColIndex = useAppStore((s) => s.setCellByColIndex);

  const [draft, setDraft] = useState(focusedCell.rawText);

  useEffect(() => {
    setDraft(focusedCell.rawText);
  }, [focusedCell.rowIndex, focusedCell.colIndex, focusedCell.varName, focusedCell.rawText]);

  const coordLabel = `${focusedCell.rowIndex + 1} : ${focusedCell.varName ?? `var${focusedCell.colIndex + 1}`}`;
  const activeVar = focusedCell.varName
    ? variableList.find((v) => v.name === focusedCell.varName)
    : undefined;

  const commit = async () => {
    const valueToSend = draft === "" ? null : draft;
    if (focusedCell.varName) {
      await setCellValue(focusedCell.rowIndex, focusedCell.varName, valueToSend);
    } else {
      await setCellByColIndex(focusedCell.rowIndex, focusedCell.colIndex, valueToSend);
    }
  };

  return (
    <div
      className="flex h-7 shrink-0 items-center gap-2 border-b px-2 text-[12px]"
      style={{
        backgroundColor: "var(--snv-chrome-bg)",
        borderColor: "var(--snv-border)",
      }}
    >
      <div
        className="min-w-[125px] max-w-[200px] truncate rounded border px-2 py-0.5 font-mono-code text-[12.5px] font-medium"
        style={{
          backgroundColor: "var(--snv-surface)",
          borderColor: "var(--snv-border)",
          color: "var(--snv-text-muted)",
        }}
        title={activeVar?.label ?? coordLabel}
      >
        {coordLabel}
      </div>

      <input
        type="text"
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            void commit();
          } else if (e.key === "Escape") {
            setDraft(focusedCell.rawText);
            (e.currentTarget as HTMLInputElement).blur();
          }
        }}
        placeholder="Ketik nilai sel lalu tekan Enter..."
        className="h-5 flex-1 rounded border px-2 text-[12px] outline-none focus:ring-1"
        style={{
          backgroundColor: "var(--snv-surface)",
          borderColor: "var(--snv-border)",
          color: "var(--snv-text)",
        }}
      />
    </div>
  );
};
