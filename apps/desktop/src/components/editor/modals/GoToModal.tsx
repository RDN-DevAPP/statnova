import React, { useEffect, useMemo, useState } from "react";
import { X } from "lucide-react";
import { useAppStore } from "../../../store/useAppStore";

export const GoToModal: React.FC = () => {
  const goToModal = useAppStore((s) => s.goToModal);
  const closeGoToModal = useAppStore((s) => s.closeGoToModal);
  const openGoToModal = useAppStore((s) => s.openGoToModal);
  const activeDataset = useAppStore((s) => s.activeDataset);
  const variableList = useAppStore((s) => s.variableList);
  const activeTab = useAppStore((s) => s.activeTab);
  const focusedCell = useAppStore((s) => s.focusedCell);
  const setActiveTab = useAppStore((s) => s.setActiveTab);
  const requestScrollToCell = useAppStore((s) => s.requestScrollToCell);
  const jumpToVariableInView = useAppStore((s) => s.jumpToVariableInView);
  const pushToast = useAppStore((s) => s.pushToast);

  const [caseNumber, setCaseNumber] = useState("1");
  const [varFilter, setVarFilter] = useState("");
  const [selectedVar, setSelectedVar] = useState("");

  useEffect(() => {
    if (!goToModal.open) return;
    setCaseNumber(String(focusedCell.rowIndex + 1));
    setVarFilter("");
    setSelectedVar(focusedCell.varName ?? variableList[0]?.name ?? "");
  }, [goToModal.open, focusedCell.rowIndex, focusedCell.varName, variableList]);

  const filteredVars = useMemo(() => {
    const q = varFilter.trim().toLowerCase();
    if (!q) return variableList;
    return variableList.filter(
      (v) => v.name.toLowerCase().includes(q) || (v.label?.toLowerCase().includes(q) ?? false),
    );
  }, [variableList, varFilter]);

  if (!goToModal.open) return null;

  const handleGoCase = () => {
    const total = activeDataset?.row_count ?? 0;
    const n = Number.parseInt(caseNumber, 10);
    if (!Number.isFinite(n) || n < 1) {
      pushToast("Nomor kasus harus >= 1", "warning");
      return;
    }
    const clamped = total > 0 ? Math.min(n, total) : n;
    setActiveTab("data");
    requestScrollToCell(clamped - 1, focusedCell.colIndex, focusedCell.varName ?? undefined);
    closeGoToModal();
  };

  const handleGoVar = () => {
    const target = selectedVar || filteredVars[0]?.name;
    if (!target) {
      pushToast("Pilih variabel tujuan terlebih dahulu", "warning");
      return;
    }
    jumpToVariableInView(target, activeTab);
    closeGoToModal();
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4">
      <div
        className="w-full max-w-[380px] rounded border shadow-xl"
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
          <span className="font-semibold">Go to Case / Variable</span>
          <button
            type="button"
            onClick={closeGoToModal}
            className="rounded p-0.5 hover:bg-black/10"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="flex border-b px-3 pt-2" style={{ borderColor: "var(--snv-border)" }}>
          <button
            type="button"
            onClick={() => openGoToModal("case")}
            className="border-b-2 px-3 py-1 text-[12px] font-medium"
            style={{
              borderColor: goToModal.tab === "case" ? "var(--snv-accent)" : "transparent",
              color: goToModal.tab === "case" ? "var(--snv-accent)" : "var(--snv-text-muted)",
            }}
          >
            Case
          </button>
          <button
            type="button"
            onClick={() => openGoToModal("variable")}
            className="border-b-2 px-3 py-1 text-[12px] font-medium"
            style={{
              borderColor: goToModal.tab === "variable" ? "var(--snv-accent)" : "transparent",
              color: goToModal.tab === "variable" ? "var(--snv-accent)" : "var(--snv-text-muted)",
            }}
          >
            Variable
          </button>
        </div>

        <div className="p-4">
          {goToModal.tab === "case" ? (
            <div className="space-y-2">
              <label className="flex flex-col gap-1">
                <span className="text-[13px]" style={{ color: "var(--snv-text-muted)" }}>
                  Case Number (1 – {Math.max(1, activeDataset?.row_count ?? 1)}):
                </span>
                <input
                  type="number"
                  min={1}
                  autoFocus
                  value={caseNumber}
                  onChange={(e) => setCaseNumber(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") handleGoCase();
                  }}
                  className="h-7 rounded border px-2 outline-none"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                />
              </label>
            </div>
          ) : (
            <div className="space-y-2">
              <input
                type="text"
                autoFocus
                value={varFilter}
                onChange={(e) => setVarFilter(e.target.value)}
                placeholder="Cari nama atau label variabel..."
                className="h-7 w-full rounded border px-2 outline-none"
                style={{
                  backgroundColor: "var(--snv-surface)",
                  borderColor: "var(--snv-border)",
                }}
              />
              <div
                className="h-44 overflow-y-auto rounded border p-1"
                style={{
                  backgroundColor: "var(--snv-surface-muted)",
                  borderColor: "var(--snv-border)",
                }}
              >
                {filteredVars.map((v) => (
                  <button
                    key={v.name}
                    type="button"
                    onClick={() => setSelectedVar(v.name)}
                    onDoubleClick={() => {
                      jumpToVariableInView(v.name, activeTab);
                      closeGoToModal();
                    }}
                    className="flex w-full items-center justify-between rounded px-2 py-1 text-left text-[12px]"
                    style={{
                      backgroundColor:
                        selectedVar === v.name ? "var(--snv-chrome-active)" : "transparent",
                    }}
                  >
                    <span className="font-medium">{v.name}</span>
                    {v.label && (
                      <span
                        className="ml-2 truncate text-[12.5px]"
                        style={{ color: "var(--snv-text-subtle)" }}
                      >
                        {v.label}
                      </span>
                    )}
                  </button>
                ))}
              </div>
            </div>
          )}
        </div>

        <div
          className="flex justify-end gap-2 border-t px-4 py-2.5"
          style={{ borderColor: "var(--snv-border)" }}
        >
          <button
            type="button"
            onClick={goToModal.tab === "case" ? handleGoCase : handleGoVar}
            className="rounded px-4 py-1 font-medium"
            style={{
              backgroundColor: "var(--snv-accent)",
              color: "var(--snv-accent-fg)",
            }}
          >
            Go
          </button>
          <button
            type="button"
            onClick={closeGoToModal}
            className="rounded border px-4 py-1 hover:bg-black/5"
            style={{ borderColor: "var(--snv-border)" }}
          >
            Close
          </button>
        </div>
      </div>
    </div>
  );
};
