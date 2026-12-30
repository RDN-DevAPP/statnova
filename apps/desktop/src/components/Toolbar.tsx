import React, { useEffect, useRef, useState } from "react";
import {
  ArrowDownUp,
  ArrowRightLeft,
  Code2,
  Columns3,
  FileText,
  Filter,
  FolderOpen,
  History,
  ListPlus,
  LocateFixed,
  Printer,
  Redo2,
  Rows3,
  Save,
  Scale,
  Search,
  Split,
  Tags,
  Undo2,
} from "lucide-react";
import { useAppStore, type ActiveDialogId } from "../store/useAppStore";

function formatDialogLabel(id: ActiveDialogId): string {
  return id
    .replace(/^(analyze|graphs|utilities|help|extensions|edit|transform)_/, "")
    .split("_")
    .map((word) => word.charAt(0).toUpperCase() + word.slice(1))
    .join(" ");
}

interface ToolbarButtonProps {
  title: string;
  active?: boolean;
  disabled?: boolean;
  onClick: () => void;
  children: React.ReactNode;
}

const ToolbarButton: React.FC<ToolbarButtonProps> = ({
  title,
  active,
  disabled,
  onClick,
  children,
}) => (
  <button
    type="button"
    title={title}
    disabled={disabled}
    onClick={onClick}
    className="flex h-7 items-center gap-1.5 rounded-sm border px-2 text-xs font-medium transition-colors hover:bg-[var(--snv-chrome-hover)] disabled:opacity-40"
    style={{
      backgroundColor: active ? "var(--snv-chrome-active)" : "transparent",
      borderColor: active ? "var(--snv-accent)" : "transparent",
      color: active ? "var(--snv-accent-text)" : "var(--snv-text)",
    }}
  >
    {children}
  </button>
);

const Separator: React.FC = () => (
  <div className="mx-1 h-5 w-px shrink-0" style={{ backgroundColor: "var(--snv-border)" }} />
);

export const Toolbar: React.FC = () => {
  const uiPrefs = useAppStore((s) => s.uiPrefs);
  const activeDataset = useAppStore((s) => s.activeDataset);
  const openFileFlow = useAppStore((s) => s.openFileFlow);
  const saveActiveFlow = useAppStore((s) => s.saveActiveFlow);
  const toggleValueLabels = useAppStore((s) => s.toggleValueLabels);
  const openWindow = useAppStore((s) => s.openWindow);
  const setActiveTab = useAppStore((s) => s.setActiveTab);

  const canUndo = useAppStore((s) => s.canUndo);
  const canRedo = useAppStore((s) => s.canRedo);
  const undoLabel = useAppStore((s) => s.undoLabel);
  const redoLabel = useAppStore((s) => s.redoLabel);
  const undoEdit = useAppStore((s) => s.undoEdit);
  const redoEdit = useAppStore((s) => s.redoEdit);
  const openGoToModal = useAppStore((s) => s.openGoToModal);
  const openFindReplaceModal = useAppStore((s) => s.openFindReplaceModal);
  const insertCaseAtFocused = useAppStore((s) => s.insertCaseAtFocused);
  const insertVariableAtFocused = useAppStore((s) => s.insertVariableAtFocused);
  const openDialog = useAppStore((s) => s.openDialog);
  const recentDialogs = useAppStore((s) => s.recentDialogs);
  const clearRecentDialogs = useAppStore((s) => s.clearRecentDialogs);

  const [recallOpen, setRecallOpen] = useState(false);
  const recallRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!recallOpen) return;
    const onDown = (e: MouseEvent) => {
      if (recallRef.current && !recallRef.current.contains(e.target as Node)) {
        setRecallOpen(false);
      }
    };
    window.addEventListener("mousedown", onDown);
    return () => window.removeEventListener("mousedown", onDown);
  }, [recallOpen]);

  if (!uiPrefs.show_toolbar) {
    return null;
  }

  const splitActive = Boolean(activeDataset && activeDataset.split_file.mode !== "off");
  const filterActive = Boolean(activeDataset?.filter_variable);
  const weightActive = Boolean(activeDataset?.weight_variable);

  return (
    <div
      className="no-print relative z-30 flex h-9 shrink-0 items-center justify-between border-b px-2"
      style={{
        backgroundColor: "var(--snv-chrome-bg)",
        borderColor: "var(--snv-border)",
      }}
    >
      <div className="flex items-center">
        {/* Group 1: File */}
        <ToolbarButton title="Open Data Document (Ctrl+O)" onClick={() => void openFileFlow()}>
          <FolderOpen className="h-3.5 w-3.5 text-[#D97706]" />
        </ToolbarButton>
        <ToolbarButton title="Save This Document (Ctrl+S)" onClick={() => void saveActiveFlow(false)}>
          <Save className="h-3.5 w-3.5 text-[#1D4ED8]" />
        </ToolbarButton>
        <ToolbarButton title="Print (Ctrl+P)" onClick={() => window.print()}>
          <Printer className="h-3.5 w-3.5" />
        </ToolbarButton>

        <Separator />

        {/* Group 2: Recall / Undo / Redo */}
        <div ref={recallRef} className="relative">
          <ToolbarButton
            title="Recall Recently Used Dialogs"
            active={recallOpen}
            onClick={() => setRecallOpen((v) => !v)}
          >
            <History className="h-3.5 w-3.5" />
          </ToolbarButton>
          {recallOpen && (
            <div
              className="absolute left-0 top-full z-50 mt-0.5 min-w-[220px] rounded-sm border py-1"
              style={{
                backgroundColor: "var(--snv-surface)",
                borderColor: "var(--snv-border)",
                boxShadow: "var(--snv-menu-shadow)",
              }}
            >
              <div
                className="flex items-center justify-between border-b px-2.5 py-1 text-xs font-semibold uppercase tracking-wide"
                style={{
                  borderColor: "var(--snv-border-subtle)",
                  color: "var(--snv-text-subtle)",
                }}
              >
                <span>Recently Used Dialogs</span>
                {recentDialogs.length > 0 && (
                  <button
                    type="button"
                    onClick={() => {
                      clearRecentDialogs();
                      setRecallOpen(false);
                    }}
                    className="font-normal normal-case text-[var(--snv-accent)] hover:underline"
                  >
                    Clear
                  </button>
                )}
              </div>
              {recentDialogs.length === 0 ? (
                <div className="px-2.5 py-2 text-[12.5px] text-[var(--snv-text-subtle)]">
                  Belum ada dialog yang pernah dibuka.
                </div>
              ) : (
                recentDialogs.map((dlg) => (
                  <button
                    key={dlg}
                    type="button"
                    onClick={() => {
                      setRecallOpen(false);
                      openDialog(dlg);
                    }}
                    className="flex w-full items-center justify-between px-2.5 py-1 text-left text-[13px] hover:bg-[var(--snv-chrome-active)]"
                    style={{ color: "var(--snv-text)" }}
                  >
                    <span className="truncate">{formatDialogLabel(dlg)}</span>
                  </button>
                ))
              )}
            </div>
          )}
        </div>
        <ToolbarButton
          title={undoLabel ? `Undo: ${undoLabel} (Ctrl+Z)` : "Undo (Ctrl+Z)"}
          disabled={!canUndo}
          onClick={() => void undoEdit()}
        >
          <Undo2 className="h-3.5 w-3.5" />
        </ToolbarButton>
        <ToolbarButton
          title={redoLabel ? `Redo: ${redoLabel} (Ctrl+Y)` : "Redo (Ctrl+Y)"}
          disabled={!canRedo}
          onClick={() => void redoEdit()}
        >
          <Redo2 className="h-3.5 w-3.5" />
        </ToolbarButton>

        <Separator />

        {/* Group 3: Navigation / Info */}
        <ToolbarButton title="Go to Case (Ctrl+G)" onClick={() => openGoToModal("case")}>
          <LocateFixed className="h-3.5 w-3.5" />
        </ToolbarButton>
        <ToolbarButton title="Go to Variable" onClick={() => openGoToModal("variable")}>
          <ArrowDownUp className="h-3.5 w-3.5" />
        </ToolbarButton>
        <ToolbarButton title="Variables Info (Variable View)" onClick={() => setActiveTab("variable")}>
          <Tags className="h-3.5 w-3.5" />
        </ToolbarButton>
        <ToolbarButton title="Find / Replace (Ctrl+F)" onClick={() => openFindReplaceModal("find")}>
          <Search className="h-3.5 w-3.5" />
        </ToolbarButton>

        <Separator />

        {/* Group 4: Insert */}
        <ToolbarButton title="Insert Cases" onClick={() => void insertCaseAtFocused()}>
          <Rows3 className="h-3.5 w-3.5 text-[#0F766E]" />
        </ToolbarButton>
        <ToolbarButton title="Insert Variable" onClick={() => void insertVariableAtFocused()}>
          <Columns3 className="h-3.5 w-3.5 text-[#0F766E]" />
        </ToolbarButton>

        <Separator />

        {/* Group 5: Case Selection Indicators */}
        <ToolbarButton
          title={splitActive ? "Split File: ACTIVE (klik untuk ubah)" : "Split File..."}
          active={splitActive}
          onClick={() => openDialog("split_file")}
        >
          <Split className="h-3.5 w-3.5" />
        </ToolbarButton>
        <ToolbarButton
          title={
            filterActive
              ? `Select Cases: ACTIVE (${activeDataset?.filter_variable})`
              : "Select Cases..."
          }
          active={filterActive}
          onClick={() => openDialog("select_cases")}
        >
          <Filter className="h-3.5 w-3.5" />
        </ToolbarButton>
        <ToolbarButton
          title={
            weightActive
              ? `Weight Cases: ACTIVE (${activeDataset?.weight_variable})`
              : "Weight Cases..."
          }
          active={weightActive}
          onClick={() => openDialog("weight_cases")}
        >
          <Scale className="h-3.5 w-3.5" />
        </ToolbarButton>

        <Separator />

        {/* Group 6: Value Labels Toggle (1 <-> A) */}
        <ToolbarButton
          title={`Toggle Value Labels (1 ↔ A) — Currently ${uiPrefs.show_value_labels ? "ON" : "OFF"}`}
          active={uiPrefs.show_value_labels}
          onClick={() => void toggleValueLabels()}
        >
          <ArrowRightLeft className="h-3.5 w-3.5" />
          <span className="font-semibold">1↔A</span>
        </ToolbarButton>
      </div>

      {/* Quick Switcher for Multi-Window */}
      <div className="ml-2 flex shrink-0 items-center gap-1">
        <ToolbarButton
          title="Open / Focus Output Viewer"
          onClick={() => void openWindow("output_viewer")}
        >
          <FileText className="h-3.5 w-3.5 text-[var(--snv-accent-text)]" />
          <span>Output</span>
        </ToolbarButton>
        <ToolbarButton
          title="Open / Focus Syntax Editor"
          onClick={() => void openWindow("syntax_editor")}
        >
          <Code2 className="h-3.5 w-3.5 text-[#7C3AED]" />
          <span>Syntax</span>
        </ToolbarButton>
        <ToolbarButton
          title="Open Dataset Switcher / New Empty Dataset"
          onClick={() => void useAppStore.getState().newDataset()}
        >
          <ListPlus className="h-3.5 w-3.5" />
        </ToolbarButton>
      </div>
    </div>
  );
};
