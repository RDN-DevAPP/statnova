import React, { useState } from "react";
import { X } from "lucide-react";
import { useAppStore } from "../../../store/useAppStore";
import type { FindOptions } from "../../../types/ipc";

export const FindReplaceModal: React.FC = () => {
  const findReplaceModal = useAppStore((s) => s.findReplaceModal);
  const openFindReplaceModal = useAppStore((s) => s.openFindReplaceModal);
  const closeFindReplaceModal = useAppStore((s) => s.closeFindReplaceModal);
  const variableList = useAppStore((s) => s.variableList);
  const focusedCell = useAppStore((s) => s.focusedCell);
  const findNextInDataset = useAppStore((s) => s.findNextInDataset);
  const replaceInDataset = useAppStore((s) => s.replaceInDataset);

  const [query, setQuery] = useState("");
  const [replacement, setReplacement] = useState("");
  const [scope, setScope] = useState<"all" | "current">("all");
  const [matchCase, setMatchCase] = useState(false);
  const [matchEntire, setMatchEntire] = useState(false);
  const [searchLabels, setSearchLabels] = useState(true);
  const [searchBackwards, setSearchBackwards] = useState(false);

  if (!findReplaceModal.open) return null;

  const currentVar = focusedCell.varName ?? variableList[0]?.name ?? null;

  const buildOptions = (): FindOptions => ({
    query,
    column: scope === "current" ? currentVar : null,
    match_case: matchCase,
    match_entire_cell: matchEntire,
    search_value_labels: searchLabels,
    search_backwards: searchBackwards,
  });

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
          <span className="font-semibold">Find and Replace</span>
          <button
            type="button"
            onClick={closeFindReplaceModal}
            className="rounded p-0.5 hover:bg-black/10"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="flex border-b px-3 pt-2" style={{ borderColor: "var(--snv-border)" }}>
          <button
            type="button"
            onClick={() => openFindReplaceModal("find")}
            className="border-b-2 px-3 py-1 text-[12px] font-medium"
            style={{
              borderColor: findReplaceModal.tab === "find" ? "var(--snv-accent)" : "transparent",
              color:
                findReplaceModal.tab === "find" ? "var(--snv-accent)" : "var(--snv-text-muted)",
            }}
          >
            Find
          </button>
          <button
            type="button"
            onClick={() => openFindReplaceModal("replace")}
            className="border-b-2 px-3 py-1 text-[12px] font-medium"
            style={{
              borderColor:
                findReplaceModal.tab === "replace" ? "var(--snv-accent)" : "transparent",
              color:
                findReplaceModal.tab === "replace"
                  ? "var(--snv-accent)"
                  : "var(--snv-text-muted)",
            }}
          >
            Replace
          </button>
        </div>

        <div className="space-y-3 p-4">
          <label className="flex flex-col gap-1">
            <span className="text-[11.5px]" style={{ color: "var(--snv-text-muted)" }}>
              Find what:
            </span>
            <input
              type="text"
              autoFocus
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && query.trim()) {
                  void findNextInDataset(buildOptions());
                }
              }}
              className="h-7 rounded border px-2 outline-none"
              style={{
                backgroundColor: "var(--snv-surface)",
                borderColor: "var(--snv-border)",
              }}
            />
          </label>

          {findReplaceModal.tab === "replace" && (
            <label className="flex flex-col gap-1">
              <span className="text-[11.5px]" style={{ color: "var(--snv-text-muted)" }}>
                Replace with:
              </span>
              <input
                type="text"
                value={replacement}
                onChange={(e) => setReplacement(e.target.value)}
                className="h-7 rounded border px-2 outline-none"
                style={{
                  backgroundColor: "var(--snv-surface)",
                  borderColor: "var(--snv-border)",
                }}
              />
            </label>
          )}

          <div className="grid grid-cols-2 gap-3 pt-1">
            <label className="flex flex-col gap-1">
              <span className="text-[11px]" style={{ color: "var(--snv-text-muted)" }}>
                Column Scope:
              </span>
              <select
                value={scope}
                onChange={(e) => setScope(e.target.value as "all" | "current")}
                className="h-7 rounded border px-2 outline-none"
                style={{
                  backgroundColor: "var(--snv-surface)",
                  borderColor: "var(--snv-border)",
                }}
              >
                <option value="all">All Variables</option>
                <option value="current" disabled={!currentVar}>
                  Current ({currentVar ?? "none"})
                </option>
              </select>
            </label>

            <div className="space-y-1.5 text-[11.5px]">
              <label className="flex cursor-pointer items-center gap-2">
                <input
                  type="checkbox"
                  checked={matchEntire}
                  onChange={(e) => setMatchEntire(e.target.checked)}
                />
                <span>Match entire cell</span>
              </label>
              <label className="flex cursor-pointer items-center gap-2">
                <input
                  type="checkbox"
                  checked={matchCase}
                  onChange={(e) => setMatchCase(e.target.checked)}
                />
                <span>Match case</span>
              </label>
              <label className="flex cursor-pointer items-center gap-2">
                <input
                  type="checkbox"
                  checked={searchLabels}
                  onChange={(e) => setSearchLabels(e.target.checked)}
                />
                <span>Search Value Labels</span>
              </label>
              <label className="flex cursor-pointer items-center gap-2">
                <input
                  type="checkbox"
                  checked={searchBackwards}
                  onChange={(e) => setSearchBackwards(e.target.checked)}
                />
                <span>Search backwards</span>
              </label>
            </div>
          </div>
        </div>

        <div
          className="flex flex-wrap justify-end gap-2 border-t px-4 py-2.5"
          style={{ borderColor: "var(--snv-border)" }}
        >
          <button
            type="button"
            disabled={!query.trim()}
            onClick={() => void findNextInDataset(buildOptions())}
            className="rounded px-3 py-1 font-medium disabled:opacity-45"
            style={{
              backgroundColor: "var(--snv-accent)",
              color: "var(--snv-accent-fg)",
            }}
          >
            Find Next
          </button>
          {findReplaceModal.tab === "replace" && (
            <>
              <button
                type="button"
                disabled={!query.trim()}
                onClick={() => void replaceInDataset(buildOptions(), replacement, false)}
                className="rounded border px-3 py-1 hover:bg-black/5 disabled:opacity-45"
                style={{ borderColor: "var(--snv-border)" }}
              >
                Replace
              </button>
              <button
                type="button"
                disabled={!query.trim()}
                onClick={() => void replaceInDataset(buildOptions(), replacement, true)}
                className="rounded border px-3 py-1 hover:bg-black/5 disabled:opacity-45"
                style={{ borderColor: "var(--snv-border)" }}
              >
                Replace All
              </button>
            </>
          )}
          <button
            type="button"
            onClick={closeFindReplaceModal}
            className="rounded border px-3 py-1 hover:bg-black/5"
            style={{ borderColor: "var(--snv-border)" }}
          >
            Close
          </button>
        </div>
      </div>
    </div>
  );
};
