import React, { Suspense, lazy, useRef, useState } from "react";
import {
  BookOpen,
  Code2,
  Copy,
  Download,
  FilePlus2,
  FolderOpen,
  LayoutPanelLeft,
  Radio,
  Redo2,
  Save,
  Sparkles,
  Table2,
  Trash2,
  Undo2,
} from "lucide-react";
import { MenuBar } from "../components/MenuBar";
import { AnalyzeDialogsHost } from "../components/dialogs/analyze/AnalyzeDialogsHost";
import { OutputItemCard } from "../components/output/OutputItemCard";
import { OutputOutlineTree } from "../components/output/OutputOutlineTree";
import { copyRichTableToClipboard } from "../components/output/PivotTableRenderer";
import { StatusBar } from "../components/StatusBar";
import { ToastHost } from "../components/ToastHost";
import { UnsavedChangesModal, useUnsavedCloseGuard } from "../components/UnsavedChangesModal";
import { extractErrorMessage, tauriApi } from "../lib/tauriApi";
import { useAppStore } from "../store/useAppStore";
import type { MoveDirection, OutputNode } from "../types/ipc";

const AboutModal = lazy(() =>
  import("../components/AboutModal").then((m) => ({ default: m.AboutModal })),
);
const OpenFileModal = lazy(() =>
  import("../components/OpenFileModal").then((m) => ({ default: m.OpenFileModal })),
);
const ProductionFacilityModal = lazy(() =>
  import("../components/dialogs/ProductionFacilityModal").then((m) => ({
    default: m.ProductionFacilityModal,
  })),
);
const ScriptBridgeSettingsModal = lazy(() =>
  import("../components/dialogs/ScriptBridgeSettingsModal").then((m) => ({
    default: m.ScriptBridgeSettingsModal,
  })),
);
const ExportOutputModal = lazy(() =>
  import("../components/output/ExportOutputModal").then((m) => ({
    default: m.ExportOutputModal,
  })),
);
const OmsControlPanelModal = lazy(() =>
  import("../components/output/OmsControlPanelModal").then((m) => ({
    default: m.OmsControlPanelModal,
  })),
);
const PivotTableEditorModal = lazy(() =>
  import("../components/output/PivotTableEditorModal").then((m) => ({
    default: m.PivotTableEditorModal,
  })),
);
const WorkbookCanvas = lazy(() =>
  import("../components/output/WorkbookCanvas").then((m) => ({ default: m.WorkbookCanvas })),
);

function findFirstPivotId(nodes: OutputNode[], preferredIds: string[]): string | null {
  for (const pid of preferredIds) {
    const match = findNodeById(nodes, pid);
    if (match?.kind.kind === "item" && match.kind.item.type === "pivot_table") {
      return match.id;
    }
  }
  for (const n of nodes) {
    if (n.kind.kind === "item" && n.kind.item.type === "pivot_table") return n.id;
    if (n.kind.kind === "procedure_group") {
      const child = findFirstPivotId(n.kind.children, []);
      if (child) return child;
    }
  }
  return null;
}

function findNodeById(nodes: OutputNode[], id: string): OutputNode | null {
  for (const n of nodes) {
    if (n.id === id) return n;
    if (n.kind.kind === "procedure_group") {
      const f = findNodeById(n.kind.children, id);
      if (f) return f;
    }
  }
  return null;
}

export const OutputViewerWindow: React.FC = () => {
  const uiPrefs = useAppStore((s) => s.uiPrefs);
  const activeDataset = useAppStore((s) => s.activeDataset);
  const outputSnapshot = useAppStore((s) => s.outputSnapshot);
  const updatePrefs = useAppStore((s) => s.updatePrefs);
  const openWindow = useAppStore((s) => s.openWindow);
  const newOutputDocument = useAppStore((s) => s.newOutputDocument);
  const openOutputFileFlow = useAppStore((s) => s.openOutputFileFlow);
  const saveOutputFileFlow = useAppStore((s) => s.saveOutputFileFlow);
  const loadSampleOutputDocument = useAppStore((s) => s.loadSampleOutputDocument);
  const undoOutputEdit = useAppStore((s) => s.undoOutputEdit);
  const redoOutputEdit = useAppStore((s) => s.redoOutputEdit);
  const setExportOutputModalOpen = useAppStore((s) => s.setExportOutputModalOpen);
  const setOmsModalOpen = useAppStore((s) => s.setOmsModalOpen);
  const pushToast = useAppStore((s) => s.pushToast);

  const { modalProps: unsavedModalProps, requestExitApp } = useUnsavedCloseGuard("output");

  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const [highlightedId, setHighlightedId] = useState<string | null>(null);
  const [outlineWidth, setOutlineWidth] = useState(260);
  const [pivotEditor, setPivotEditor] = useState<{
    nodeId: string;
    activeLayers: number[];
  } | null>(null);
  const draggingRef = useRef(false);

  const activeDoc = outputSnapshot?.active_document ?? null;
  const nodes = activeDoc?.nodes ?? [];
  const isWorkbook = uiPrefs.output_mode === "workbook_mode";
  const isDark = uiPrefs.theme === "modern_dark";

  const handleSelectNode = (id: string, multi: boolean) => {
    setSelectedIds((prev) => {
      if (multi) {
        return prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id];
      }
      return [id];
    });
    setHighlightedId(id);
    const el = document.getElementById(`out-node-${id}`);
    el?.scrollIntoView({ behavior: "smooth", block: "start" });
    window.setTimeout(() => {
      setHighlightedId((curr) => (curr === id ? null : curr));
    }, 1400);
  };

  const handleDeleteNodes = async (ids: string[]) => {
    if (ids.length === 0) return;
    try {
      await tauriApi.deleteOutputNodes(ids);
      setSelectedIds((prev) => prev.filter((x) => !ids.includes(x)));
    } catch (err) {
      pushToast(extractErrorMessage(err), "error");
    }
  };

  const handleToggleVisibility = async (id: string, visible: boolean) => {
    try {
      await tauriApi.setOutputNodeVisibility(id, visible);
    } catch (err) {
      pushToast(extractErrorMessage(err), "error");
    }
  };

  const handleRename = async (id: string, newLabel: string) => {
    try {
      await tauriApi.renameOutputNode(id, newLabel);
    } catch (err) {
      pushToast(extractErrorMessage(err), "error");
    }
  };

  const handleMove = async (id: string, direction: MoveDirection) => {
    try {
      await tauriApi.moveOutputNode(id, direction);
    } catch (err) {
      pushToast(extractErrorMessage(err), "error");
    }
  };

  const handleCopySelectedTable = async () => {
    const targetPivotId = findFirstPivotId(nodes, selectedIds);
    if (!targetPivotId) {
      pushToast("Tidak ada Pivot Table untuk disalin.", "warning");
      return;
    }
    try {
      await copyRichTableToClipboard(targetPivotId, []);
      pushToast("Tabel APA disalin ke clipboard (siap paste ke MS Word / Google Docs)", "info");
    } catch (err) {
      pushToast(extractErrorMessage(err), "error");
    }
  };

  const startResize = () => {
    draggingRef.current = true;
    const onMove = (e: MouseEvent) => {
      if (!draggingRef.current) return;
      setOutlineWidth(Math.max(180, Math.min(460, e.clientX)));
    };
    const onUp = () => {
      draggingRef.current = false;
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  const handleOutputMenuAction = (action: string) => {
    switch (action) {
      case "new":
        void newOutputDocument();
        break;
      case "open":
        void openOutputFileFlow();
        break;
      case "save":
        void saveOutputFileFlow(false);
        break;
      case "save_as":
        void saveOutputFileFlow(true);
        break;
      case "export":
        setExportOutputModalOpen(true);
        break;
      case "print":
        window.print();
        break;
      case "undo":
        void undoOutputEdit();
        break;
      case "redo":
        void redoOutputEdit();
        break;
      case "copy":
        void handleCopySelectedTable();
        break;
      case "clear":
        if (selectedIds.length > 0) {
          void handleDeleteNodes(selectedIds);
        } else {
          pushToast("Pilih item pada Outline terlebih dahulu untuk dihapus.", "info");
        }
        break;
    }
  };

  const renderClassicNode = (node: OutputNode): React.ReactNode => {
    if (!node.visible) return null;
    if (node.kind.kind === "procedure_group") {
      return (
        <section
          key={node.id}
          id={`out-node-${node.id}`}
          className="space-y-3 rounded-sm border p-3.5"
          style={{
            backgroundColor: "var(--snv-surface)",
            borderColor: highlightedId === node.id ? "var(--snv-accent)" : "var(--snv-border)",
          }}
        >
          <div
            className="flex items-center justify-between border-b pb-1.5"
            style={{ borderColor: "var(--snv-border-subtle)" }}
          >
            <h2 className="text-[13.5px] font-bold" style={{ color: "var(--snv-accent)" }}>
              {node.label}
            </h2>
            <span className="font-mono text-xs text-[var(--snv-text-subtle)]">
              {node.kind.procedure_id} · {node.kind.execution_time_ms}ms
            </span>
          </div>
          {node.kind.children.map((ch) => renderClassicNode(ch))}
        </section>
      );
    }
    if (node.kind.kind === "item") {
      return (
        <OutputItemCard
          key={node.id}
          nodeId={node.id}
          item={node.kind.item}
          highlighted={highlightedId === node.id}
          onOpenPivotEditor={(nid, layers) => setPivotEditor({ nodeId: nid, activeLayers: layers })}
        />
      );
    }
    if (node.kind.kind === "workbook_note") {
      return (
        <div
          key={node.id}
          id={`out-node-${node.id}`}
          className="rounded-sm border-l-4 p-3 text-[12px]"
          style={{
            borderColor: "var(--snv-accent)",
            backgroundColor: "var(--snv-surface-muted)",
          }}
        >
          {node.kind.markdown.split("\n").map((l, i) => (
            <p key={i} className={l.startsWith("#") ? "font-bold" : ""}>
              {l.replace(/^#+\s*/, "")}
            </p>
          ))}
        </div>
      );
    }
    if (node.kind.kind === "workbook_syntax") {
      return (
        <pre
          key={node.id}
          id={`out-node-${node.id}`}
          className="overflow-x-auto rounded-sm border p-2.5 font-mono text-[13px]"
          style={{
            borderColor: "var(--snv-border-subtle)",
            backgroundColor: "var(--snv-surface-muted)",
          }}
        >
          {node.kind.code}
        </pre>
      );
    }
    return null;
  };

  return (
    <div className="flex h-screen flex-col overflow-hidden">
      <MenuBar
        onOutputAction={handleOutputMenuAction}
        onRequestExit={() => void requestExitApp()}
      />

      {/* Output Viewer Toolbar */}
      {uiPrefs.show_toolbar && (
        <div
          className="no-print flex h-9 shrink-0 items-center justify-between border-b px-2 text-[13px]"
          style={{
            backgroundColor: "var(--snv-chrome-bg)",
            borderColor: "var(--snv-border)",
          }}
        >
          <div className="flex items-center gap-1">
            <button
              type="button"
              title="New Output Document"
              onClick={() => void newOutputDocument()}
              className="flex h-6 items-center rounded-sm px-1.5 hover:bg-[var(--snv-chrome-hover)]"
            >
              <FilePlus2 className="h-3.5 w-3.5" />
            </button>
            <button
              type="button"
              title="Open Output (.snvo)"
              onClick={() => void openOutputFileFlow()}
              className="flex h-6 items-center rounded-sm px-1.5 hover:bg-[var(--snv-chrome-hover)]"
            >
              <FolderOpen className="h-3.5 w-3.5 text-[#D97706]" />
            </button>
            <button
              type="button"
              title="Save Output (.snvo)"
              onClick={() => void saveOutputFileFlow(false)}
              className="flex h-6 items-center rounded-sm px-1.5 hover:bg-[var(--snv-chrome-hover)]"
            >
              <Save className="h-3.5 w-3.5 text-[#1D4ED8]" />
            </button>
            <button
              type="button"
              title="Export Output (Word / Excel / PDF / HTML / LaTeX)"
              onClick={() => setExportOutputModalOpen(true)}
              className="flex h-6 items-center gap-1 rounded-sm px-2 hover:bg-[var(--snv-chrome-hover)]"
            >
              <Download className="h-3.5 w-3.5 text-[#0F766E]" />
              <span className="text-[12.5px] font-medium">Export...</span>
            </button>

            <div className="mx-1 h-4 w-px" style={{ backgroundColor: "var(--snv-border)" }} />

            <button
              type="button"
              disabled={!outputSnapshot?.can_undo}
              title={outputSnapshot?.undo_label ? `Undo: ${outputSnapshot.undo_label}` : "Undo"}
              onClick={() => void undoOutputEdit()}
              className="flex h-6 items-center rounded-sm px-1.5 hover:bg-[var(--snv-chrome-hover)] disabled:opacity-35"
            >
              <Undo2 className="h-3.5 w-3.5" />
            </button>
            <button
              type="button"
              disabled={!outputSnapshot?.can_redo}
              title={outputSnapshot?.redo_label ? `Redo: ${outputSnapshot.redo_label}` : "Redo"}
              onClick={() => void redoOutputEdit()}
              className="flex h-6 items-center rounded-sm px-1.5 hover:bg-[var(--snv-chrome-hover)] disabled:opacity-35"
            >
              <Redo2 className="h-3.5 w-3.5" />
            </button>
            <button
              type="button"
              title="Copy Selected / Active Pivot Table as Rich APA HTML (MS Word)"
              onClick={() => void handleCopySelectedTable()}
              className="flex h-6 items-center gap-1 rounded-sm px-1.5 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
            >
              <Copy className="h-3.5 w-3.5 text-[var(--snv-accent-text)]" />
              <span>Copy APA</span>
            </button>
            <button
              type="button"
              disabled={selectedIds.length === 0}
              title="Delete Selected Outline Items"
              onClick={() => void handleDeleteNodes(selectedIds)}
              className="flex h-6 items-center rounded-sm px-1.5 hover:bg-[var(--snv-chrome-hover)] disabled:opacity-35"
            >
              <Trash2 className="h-3.5 w-3.5 text-red-600 dark:text-red-400" />
            </button>

            <div className="mx-1 h-4 w-px" style={{ backgroundColor: "var(--snv-border)" }} />

            {/* Segmented Toggle: Classic Viewer | Workbook Mode */}
            <div
              className="flex overflow-hidden rounded-sm border text-[12.5px]"
              style={{ borderColor: "var(--snv-border)" }}
            >
              <button
                type="button"
                onClick={() => void updatePrefs({ output_mode: "classic_viewer" })}
                className="flex h-6 items-center gap-1 px-2 font-medium"
                style={{
                  backgroundColor: !isWorkbook ? "var(--snv-accent)" : "transparent",
                  color: !isWorkbook ? "#FFFFFF" : "var(--snv-text)",
                }}
              >
                <LayoutPanelLeft className="h-3 w-3" />
                <span>Classic Viewer</span>
              </button>
              <button
                type="button"
                onClick={() => void updatePrefs({ output_mode: "workbook_mode" })}
                className="flex h-6 items-center gap-1 border-l px-2 font-medium"
                style={{
                  borderColor: "var(--snv-border)",
                  backgroundColor: isWorkbook ? "var(--snv-accent)" : "transparent",
                  color: isWorkbook ? "#FFFFFF" : "var(--snv-text)",
                }}
              >
                <BookOpen className="h-3 w-3" />
                <span>Workbook</span>
              </button>
            </div>
          </div>

          <div className="flex items-center gap-1.5">
            <button
              type="button"
              onClick={() => void loadSampleOutputDocument()}
              className="flex h-6 items-center gap-1 rounded-sm border px-2 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
              style={{ borderColor: "var(--snv-border)" }}
              title="Load rich sample APA output (Descriptives, 3D Crosstabs, ANOVA & Regression)"
            >
              <Sparkles className="h-3.5 w-3.5 text-[#D97706]" />
              <span>Sample Output</span>
            </button>
            <button
              type="button"
              onClick={() => setOmsModalOpen(true)}
              className="flex h-6 items-center gap-1 rounded-sm border px-2 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
              style={{ borderColor: "var(--snv-border)" }}
              title="Open Output Management System (OMS) Control Panel"
            >
              <Radio className="h-3.5 w-3.5 text-[#0F766E]" />
              <span>OMS ({outputSnapshot?.oms_rule_count ?? 0})</span>
            </button>
            <button
              type="button"
              onClick={() => void openWindow("syntax_editor")}
              className="flex h-6 items-center gap-1 rounded-sm border px-2 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
              style={{ borderColor: "var(--snv-border)" }}
            >
              <Code2 className="h-3.5 w-3.5 text-[#7C3AED]" />
              <span>Syntax</span>
            </button>
            <button
              type="button"
              onClick={() => void openWindow("data_editor")}
              className="flex h-6 items-center gap-1 rounded-sm border px-2 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
              style={{ borderColor: "var(--snv-border)" }}
            >
              <Table2 className="h-3.5 w-3.5 text-[var(--snv-accent-text)]" />
              <span>Data</span>
            </button>
          </div>
        </div>
      )}

      {/* Main Content: Classic Resizable Split-Pane OR Interactive Workbook Mode */}
      {!isWorkbook ? (
        <div className="flex flex-1 overflow-hidden">
          {/* Left Outline Tree */}
          <div
            style={{
              width: `${outlineWidth}px`,
              backgroundColor: "var(--snv-surface-muted)",
              borderColor: "var(--snv-border)",
            }}
            className="shrink-0 overflow-hidden border-r"
          >
            <OutputOutlineTree
              nodes={nodes}
              selectedIds={selectedIds}
              onSelect={handleSelectNode}
              onToggleVisibility={(id, v) => void handleToggleVisibility(id, v)}
              onRename={(id, lbl) => void handleRename(id, lbl)}
              onMove={(id, dir) => void handleMove(id, dir)}
              onDelete={(ids) => void handleDeleteNodes(ids)}
            />
          </div>

          {/* Drag Splitter */}
          <div
            onMouseDown={startResize}
            className="w-1 shrink-0 cursor-col-resize hover:bg-[var(--snv-accent)]/40"
            title="Drag to resize Outline pane"
          />

          {/* Right Output Document Canvas */}
          <div
            className="flex-1 overflow-y-auto p-5"
            style={{ backgroundColor: "var(--snv-surface)" }}
          >
            <div className="mx-auto max-w-4xl space-y-4 pb-12">
              <div className="border-b pb-2" style={{ borderColor: "var(--snv-border)" }}>
                <h1 className="text-[15px] font-bold" style={{ color: "var(--snv-accent)" }}>
                  {activeDoc?.title ?? "Output1"}
                  {activeDoc?.is_modified ? " *" : ""}
                </h1>
                <p className="text-[12.5px]" style={{ color: "var(--snv-text-muted)" }}>
                  Active Dataset: <strong>{activeDataset?.name ?? "None"}</strong> (
                  {activeDataset?.row_count ?? 0} cases × {activeDataset?.var_count ?? 0} variables)
                  · Double-click any Pivot Table to open the Interactive Pivot Table Editor.
                </p>
              </div>

              {nodes.length === 0 ? (
                <div
                  className="rounded-sm border p-5 text-[12px]"
                  style={{ borderColor: "var(--snv-border)" }}
                >
                  <div className="mb-1.5 font-semibold">StatNova Output Viewer Ready</div>
                  <p className="mb-3" style={{ color: "var(--snv-text-muted)" }}>
                    Jalankan sintaks SPSS atau muat contoh dokumen riset untuk mencoba{" "}
                    <strong>Interactive Pivot Table Editor (3D Trays)</strong>,{" "}
                    <strong>Workbook Mode</strong>, <strong>Copy APA ke Word</strong>, dan ekspor{" "}
                    <code>.docx / .xlsx / .pdf / .html / .tex</code>.
                  </p>
                  <button
                    type="button"
                    onClick={() => void loadSampleOutputDocument()}
                    className="flex items-center gap-1.5 rounded-sm px-3 py-1.5 text-[12px] font-medium text-white"
                    style={{ backgroundColor: "var(--snv-accent)" }}
                  >
                    <Sparkles className="h-3.5 w-3.5" />
                    <span>Load Sample Research Output (APA + 3D Crosstabs)</span>
                  </button>
                </div>
              ) : (
                nodes.map((node) => renderClassicNode(node))
              )}
            </div>
          </div>
        </div>
      ) : (
        <Suspense fallback={<div className="flex-1" />}>
          <WorkbookCanvas
            nodes={nodes}
            isDark={isDark}
            onOpenPivotEditor={(nid, layers) => setPivotEditor({ nodeId: nid, activeLayers: layers })}
          />
        </Suspense>
      )}

      <StatusBar />
      <Suspense fallback={null}>
        <OutputViewerModals
          selectedIds={selectedIds}
          pivotEditor={pivotEditor}
          onClosePivotEditor={() => setPivotEditor(null)}
        />
      </Suspense>
      <AnalyzeDialogsHost />
      <UnsavedChangesModal {...unsavedModalProps} />
      <ToastHost />
    </div>
  );
};

const OutputViewerModals: React.FC<{
  selectedIds: string[];
  pivotEditor: { nodeId: string; activeLayers: number[] } | null;
  onClosePivotEditor: () => void;
}> = ({ selectedIds, pivotEditor, onClosePivotEditor }) => {
  const pendingImport = useAppStore((s) => s.pendingImport);
  const aboutOpen = useAppStore((s) => s.aboutOpen);
  const productionModalOpen = useAppStore((s) => s.productionModalOpen);
  const scriptBridgeModalOpen = useAppStore((s) => s.scriptBridgeModalOpen);
  const exportOutputModalOpen = useAppStore((s) => s.exportOutputModalOpen);
  const omsModalOpen = useAppStore((s) => s.omsModalOpen);

  return (
    <>
      {pendingImport && <OpenFileModal />}
      {aboutOpen && <AboutModal />}
      {productionModalOpen && <ProductionFacilityModal />}
      {scriptBridgeModalOpen && <ScriptBridgeSettingsModal />}
      {exportOutputModalOpen && <ExportOutputModal selectedIds={selectedIds} />}
      {omsModalOpen && <OmsControlPanelModal />}
      {pivotEditor && (
        <PivotTableEditorModal
          nodeId={pivotEditor.nodeId}
          initialLayers={pivotEditor.activeLayers}
          onClose={onClosePivotEditor}
        />
      )}
    </>
  );
};
