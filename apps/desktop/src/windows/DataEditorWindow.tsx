import React, { Suspense, lazy, useEffect } from "react";
import { Database, FolderOpen, Sparkles, X } from "lucide-react";
import { MenuBar } from "../components/MenuBar";
import { StatusBar } from "../components/StatusBar";
import { ToastHost } from "../components/ToastHost";
import { Toolbar } from "../components/Toolbar";
import { UnsavedChangesModal, useUnsavedCloseGuard } from "../components/UnsavedChangesModal";
import { isTauriRuntime, tauriApi } from "../lib/tauriApi";
import { DataViewGrid } from "../components/editor/DataViewGrid";
import { FormulaBar } from "../components/editor/FormulaBar";
import { AnalyzeDialogsHost } from "../components/dialogs/analyze/AnalyzeDialogsHost";
import { useAppStore } from "../store/useAppStore";

const VariableViewGrid = lazy(() =>
  import("../components/editor/VariableViewGrid").then((m) => ({ default: m.VariableViewGrid })),
);
const OpenFileModal = lazy(() =>
  import("../components/OpenFileModal").then((m) => ({ default: m.OpenFileModal })),
);
const AboutModal = lazy(() =>
  import("../components/AboutModal").then((m) => ({ default: m.AboutModal })),
);
const VariableTypeModal = lazy(() =>
  import("../components/editor/modals/VariableTypeModal").then((m) => ({
    default: m.VariableTypeModal,
  })),
);
const ValueLabelsModal = lazy(() =>
  import("../components/editor/modals/ValueLabelsModal").then((m) => ({
    default: m.ValueLabelsModal,
  })),
);
const MissingValuesModal = lazy(() =>
  import("../components/editor/modals/MissingValuesModal").then((m) => ({
    default: m.MissingValuesModal,
  })),
);
const GoToModal = lazy(() =>
  import("../components/editor/modals/GoToModal").then((m) => ({ default: m.GoToModal })),
);
const FindReplaceModal = lazy(() =>
  import("../components/editor/modals/FindReplaceModal").then((m) => ({
    default: m.FindReplaceModal,
  })),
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
const OmsControlPanelModal = lazy(() =>
  import("../components/output/OmsControlPanelModal").then((m) => ({
    default: m.OmsControlPanelModal,
  })),
);

const LazyEditorModals: React.FC = () => {
  const pendingImport = useAppStore((s) => s.pendingImport);
  const aboutOpen = useAppStore((s) => s.aboutOpen);
  const variableModal = useAppStore((s) => s.variableModal);
  const goToOpen = useAppStore((s) => s.goToModal.open);
  const findReplaceOpen = useAppStore((s) => s.findReplaceModal.open);
  const productionModalOpen = useAppStore((s) => s.productionModalOpen);
  const scriptBridgeModalOpen = useAppStore((s) => s.scriptBridgeModalOpen);
  const omsModalOpen = useAppStore((s) => s.omsModalOpen);

  return (
    <Suspense fallback={null}>
      {pendingImport && <OpenFileModal />}
      {aboutOpen && <AboutModal />}
      {variableModal?.kind === "type" && <VariableTypeModal />}
      {variableModal?.kind === "values" && <ValueLabelsModal />}
      {variableModal?.kind === "missing" && <MissingValuesModal />}
      {goToOpen && <GoToModal />}
      {findReplaceOpen && <FindReplaceModal />}
      {productionModalOpen && <ProductionFacilityModal />}
      {scriptBridgeModalOpen && <ScriptBridgeSettingsModal />}
      {omsModalOpen && <OmsControlPanelModal />}
    </Suspense>
  );
};

export const DataEditorWindow: React.FC = () => {
  const activeDataset = useAppStore((s) => s.activeDataset);
  const openDatasets = useAppStore((s) => s.openDatasets);
  const activeTab = useAppStore((s) => s.activeTab);

  const setActiveTab = useAppStore((s) => s.setActiveTab);
  const setActiveDataset = useAppStore((s) => s.setActiveDataset);
  const closeDataset = useAppStore((s) => s.closeDataset);
  const openFileFlow = useAppStore((s) => s.openFileFlow);
  const loadSampleDataset = useAppStore((s) => s.loadSampleDataset);
  const setProductionModalOpen = useAppStore((s) => s.setProductionModalOpen);
  const pushToast = useAppStore((s) => s.pushToast);

  const { modalProps: unsavedModalProps, requestExitApp } = useUnsavedCloseGuard("all");

  useEffect(() => {
    if (!isTauriRuntime()) return;
    void tauriApi
      .consumeStartupFiles()
      .then((rep) => {
        if (rep.production_job_path) {
          setProductionModalOpen(true);
          pushToast(`Production Job siap dibuka: ${rep.production_job_path}`, "info");
        }
        if (rep.errors.length > 0) {
          pushToast(rep.errors.join("; "), "warning");
        }
      })
      .catch(() => {});
  }, [setProductionModalOpen, pushToast]);

  const isEmptyDataset = !activeDataset || activeDataset.var_count === 0;

  return (
    <div className="flex h-screen flex-col overflow-hidden">
      <MenuBar onRequestExit={() => void requestExitApp()} />
      <Toolbar />

      {/* Open Dataset Switcher Bar (shown when multiple datasets are open) */}
      {openDatasets.length > 1 && (
        <div
          className="flex h-6 shrink-0 items-center gap-1 border-b px-2 text-[12.5px]"
          style={{
            backgroundColor: "var(--snv-header-bg)",
            borderColor: "var(--snv-border)",
          }}
        >
          <span className="mr-1 text-[var(--snv-text-subtle)]">Datasets:</span>
          {openDatasets.map((ds) => {
            const isAct = ds.id === activeDataset?.id;
            return (
              <div
                key={ds.id}
                className="flex items-center gap-1 rounded-sm border px-2 py-0.5"
                style={{
                  backgroundColor: isAct ? "var(--snv-surface)" : "transparent",
                  borderColor: isAct ? "var(--snv-accent)" : "var(--snv-border)",
                }}
              >
                <button
                  type="button"
                  onClick={() => void setActiveDataset(ds.id)}
                  className={isAct ? "font-semibold" : "font-normal"}
                >
                  {ds.name} ({ds.row_count}×{ds.var_count})
                </button>
                <button
                  type="button"
                  title={`Close ${ds.name}`}
                  onClick={() => void closeDataset(ds.id)}
                  className="rounded-sm hover:bg-[var(--snv-chrome-hover)]"
                >
                  <X className="h-3 w-3" />
                </button>
              </div>
            );
          })}
        </div>
      )}

      {/* Formula / Cell Editor Bar (Data View only) */}
      {activeTab === "data" && <FormulaBar />}

      {/* Compact Quick-Start Strip when dataset is empty */}
      {isEmptyDataset && (
        <div
          className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b px-3 py-1.5 text-[13px]"
          style={{
            backgroundColor: "var(--snv-surface-muted)",
            borderColor: "var(--snv-border)",
          }}
        >
          <div className="flex items-center gap-2 text-[13px]" style={{ color: "var(--snv-text-muted)" }}>
            <Database className="h-4 w-4 text-[var(--snv-accent-text)]" />
            <span>
              Dataset kosong — ketik langsung di sel mana saja untuk membuat variabel baru, atau muat
              data:
            </span>
          </div>
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={() => void openFileFlow()}
              className="flex items-center gap-1.5 rounded-sm px-3 py-1 text-xs font-medium text-white"
              style={{ backgroundColor: "var(--snv-accent)" }}
            >
              <FolderOpen className="h-3.5 w-3.5" />
              Open Data File...
            </button>
            <button
              type="button"
              onClick={() => void loadSampleDataset()}
              className="flex items-center gap-1.5 rounded-sm border px-3 py-1 text-xs font-medium hover:bg-[var(--snv-chrome-hover)]"
              style={{ borderColor: "var(--snv-border)", color: "var(--snv-text)" }}
            >
              <Sparkles className="h-3.5 w-3.5 text-[var(--snv-accent-text)]" />
              Load Sample Dataset (50 Kasus)
            </button>
          </div>
        </div>
      )}

      {/* Interactive AG Grid Workspace */}
      {activeTab === "data" ? (
        <DataViewGrid />
      ) : (
        <Suspense fallback={<div className="flex-1" />}>
          <VariableViewGrid />
        </Suspense>
      )}

      {/* Bottom Sheet Tabs: Data View | Variable View */}
      <div
        className="flex h-8 shrink-0 items-center border-t px-1 text-[13px]"
        style={{
          backgroundColor: "var(--snv-chrome-bg)",
          borderColor: "var(--snv-border)",
        }}
      >
        <button
          type="button"
          onClick={() => setActiveTab("data")}
          className="h-full border-r px-4 font-medium"
          style={{
            borderColor: "var(--snv-border)",
            backgroundColor: activeTab === "data" ? "var(--snv-surface)" : "transparent",
            color: activeTab === "data" ? "var(--snv-accent-text)" : "var(--snv-text-muted)",
          }}
        >
          Data View
        </button>
        <button
          type="button"
          onClick={() => setActiveTab("variable")}
          className="h-full border-r px-4 font-medium"
          style={{
            borderColor: "var(--snv-border)",
            backgroundColor: activeTab === "variable" ? "var(--snv-surface)" : "transparent",
            color: activeTab === "variable" ? "var(--snv-accent-text)" : "var(--snv-text-muted)",
          }}
        >
          Variable View
        </button>
      </div>

      <StatusBar />
      <LazyEditorModals />
      <AnalyzeDialogsHost />
      <UnsavedChangesModal {...unsavedModalProps} />
      <ToastHost />
    </div>
  );
};
