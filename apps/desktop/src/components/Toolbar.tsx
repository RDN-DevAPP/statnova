import React from "react";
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
import { useAppStore } from "../store/useAppStore";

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
    className="flex h-6 items-center gap-1 rounded-sm border px-1.5 text-[11px] transition-colors disabled:opacity-40"
    style={{
      backgroundColor: active ? "var(--snv-chrome-active)" : "transparent",
      borderColor: active ? "var(--snv-accent)" : "transparent",
      color: active ? "var(--snv-accent)" : "var(--snv-text)",
    }}
  >
    {children}
  </button>
);

const Separator: React.FC = () => (
  <div className="mx-1 h-4 w-px shrink-0" style={{ backgroundColor: "var(--snv-border)" }} />
);

export const Toolbar: React.FC = () => {
  const uiPrefs = useAppStore((s) => s.uiPrefs);
  const activeDataset = useAppStore((s) => s.activeDataset);
  const openFileFlow = useAppStore((s) => s.openFileFlow);
  const saveActiveFlow = useAppStore((s) => s.saveActiveFlow);
  const toggleValueLabels = useAppStore((s) => s.toggleValueLabels);
  const openWindow = useAppStore((s) => s.openWindow);
  const setActiveTab = useAppStore((s) => s.setActiveTab);
  const pushToast = useAppStore((s) => s.pushToast);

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

  if (!uiPrefs.show_toolbar) {
    return null;
  }

  const splitActive = Boolean(activeDataset && activeDataset.split_file.mode !== "off");
  const filterActive = Boolean(activeDataset?.filter_variable);
  const weightActive = Boolean(activeDataset?.weight_variable);

  const stub = (label: string, stage: string) => {
    pushToast(`Toolbar '${label}' dijadwalkan pada ${stage}`, "info");
  };

  return (
    <div
      className="flex h-8 shrink-0 items-center justify-between border-b px-1.5"
      style={{
        backgroundColor: "var(--snv-chrome-bg)",
        borderColor: "var(--snv-border)",
      }}
    >
      <div className="flex items-center overflow-x-auto">
        {/* Group 1: File */}
        <ToolbarButton title="Open Data Document (Ctrl+O)" onClick={() => void openFileFlow()}>
          <FolderOpen className="h-3.5 w-3.5 text-[#D97706]" />
        </ToolbarButton>
        <ToolbarButton title="Save This Document (Ctrl+S)" onClick={() => void saveActiveFlow(false)}>
          <Save className="h-3.5 w-3.5 text-[#1D4ED8]" />
        </ToolbarButton>
        <ToolbarButton title="Print" onClick={() => stub("Print", "Tahap 7")}>
          <Printer className="h-3.5 w-3.5" />
        </ToolbarButton>

        <Separator />

        {/* Group 2: Recall / Undo / Redo */}
        <ToolbarButton
          title="Recall Recently Used Dialogs"
          onClick={() => stub("Recall Recently Used Dialogs", "Tahap 8")}
        >
          <History className="h-3.5 w-3.5" />
        </ToolbarButton>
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
          <FileText className="h-3.5 w-3.5 text-[#0F4C81]" />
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
