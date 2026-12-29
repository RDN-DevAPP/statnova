import React, { useEffect } from "react";
import { Database, FolderOpen, Sparkles, X } from "lucide-react";
import { AboutModal } from "../components/AboutModal";
import { MenuBar } from "../components/MenuBar";
import { OpenFileModal } from "../components/OpenFileModal";
import { StatusBar } from "../components/StatusBar";
import { ToastHost } from "../components/ToastHost";
import { Toolbar } from "../components/Toolbar";
import { UnsavedChangesModal, useUnsavedCloseGuard } from "../components/UnsavedChangesModal";
import { isTauriRuntime, tauriApi } from "../lib/tauriApi";
import { DataViewGrid } from "../components/editor/DataViewGrid";
import { FormulaBar } from "../components/editor/FormulaBar";
import { VariableViewGrid } from "../components/editor/VariableViewGrid";
import { FindReplaceModal } from "../components/editor/modals/FindReplaceModal";
import { GoToModal } from "../components/editor/modals/GoToModal";
import { MissingValuesModal } from "../components/editor/modals/MissingValuesModal";
import { ValueLabelsModal } from "../components/editor/modals/ValueLabelsModal";
import { VariableTypeModal } from "../components/editor/modals/VariableTypeModal";
import { ComputeVariableDialog } from "../components/dialogs/transform/ComputeVariableDialog";
import { RecodeDialog } from "../components/dialogs/transform/RecodeDialog";
import { AutomaticRecodeDialog } from "../components/dialogs/transform/AutomaticRecodeDialog";
import { DummyVariablesDialog } from "../components/dialogs/transform/DummyVariablesDialog";
import { BinningDialog } from "../components/dialogs/transform/BinningDialog";
import { RankCasesDialog } from "../components/dialogs/transform/RankCasesDialog";
import { CountValuesDialog } from "../components/dialogs/transform/CountValuesDialog";
import { ShiftValuesDialog } from "../components/dialogs/transform/ShiftValuesDialog";
import { ReplaceMissingDialog } from "../components/dialogs/transform/ReplaceMissingDialog";
import { SplitFileDialog } from "../components/dialogs/data/SplitFileDialog";
import { SelectCasesDialog } from "../components/dialogs/data/SelectCasesDialog";
import { WeightCasesDialog } from "../components/dialogs/data/WeightCasesDialog";
import { SortCasesDialog } from "../components/dialogs/data/SortCasesDialog";
import { SortVariablesDialog } from "../components/dialogs/data/SortVariablesDialog";
import { TransposeDialog } from "../components/dialogs/data/TransposeDialog";
import { MergeFilesDialog } from "../components/dialogs/data/MergeFilesDialog";
import { RestructureDialog } from "../components/dialogs/data/RestructureDialog";
import { AggregateDialog } from "../components/dialogs/data/AggregateDialog";
import { DuplicateUnusualDialog } from "../components/dialogs/data/DuplicateUnusualDialog";
import { DataValidationDialog } from "../components/dialogs/data/DataValidationDialog";
import { AutoDataPrepDialog } from "../components/dialogs/data/AutoDataPrepDialog";
import { ProductionFacilityModal } from "../components/dialogs/ProductionFacilityModal";
import { ScriptBridgeSettingsModal } from "../components/dialogs/ScriptBridgeSettingsModal";
import { AnalyzeDialogsHost } from "../components/dialogs/analyze/AnalyzeDialogsHost";
import { OmsControlPanelModal } from "../components/output/OmsControlPanelModal";
import { useAppStore } from "../store/useAppStore";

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
          className="flex h-6 shrink-0 items-center gap-1 border-b px-2 text-[11px]"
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
          className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b px-3 py-1.5 text-[11.5px]"
          style={{
            backgroundColor: "var(--snv-surface-muted)",
            borderColor: "var(--snv-border)",
          }}
        >
          <div className="flex items-center gap-2" style={{ color: "var(--snv-text-muted)" }}>
            <Database className="h-3.5 w-3.5 text-[var(--snv-accent)]" />
            <span>
              Dataset kosong — ketik langsung di sel mana saja untuk membuat variabel baru, atau muat
              data:
            </span>
          </div>
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={() => void openFileFlow()}
              className="flex items-center gap-1 rounded-sm px-2.5 py-0.5 text-[11.5px] font-medium text-white"
              style={{ backgroundColor: "var(--snv-accent)" }}
            >
              <FolderOpen className="h-3 w-3" />
              Open Data File...
            </button>
            <button
              type="button"
              onClick={() => void loadSampleDataset()}
              className="flex items-center gap-1 rounded-sm border px-2.5 py-0.5 text-[11.5px] hover:bg-[var(--snv-chrome-hover)]"
              style={{ borderColor: "var(--snv-border)", color: "var(--snv-text)" }}
            >
              <Sparkles className="h-3 w-3 text-[#0F4C81]" />
              Load Sample Dataset (50 Kasus)
            </button>
          </div>
        </div>
      )}

      {/* Interactive AG Grid Workspace */}
      {activeTab === "data" ? <DataViewGrid /> : <VariableViewGrid />}

      {/* Bottom Sheet Tabs: Data View | Variable View */}
      <div
        className="flex h-6 shrink-0 items-center border-t px-1 text-[11px]"
        style={{
          backgroundColor: "var(--snv-chrome-bg)",
          borderColor: "var(--snv-border)",
        }}
      >
        <button
          type="button"
          onClick={() => setActiveTab("data")}
          className="h-full border-r px-3 font-medium"
          style={{
            borderColor: "var(--snv-border)",
            backgroundColor: activeTab === "data" ? "var(--snv-surface)" : "transparent",
            color: activeTab === "data" ? "var(--snv-accent)" : "var(--snv-text-muted)",
          }}
        >
          Data View
        </button>
        <button
          type="button"
          onClick={() => setActiveTab("variable")}
          className="h-full border-r px-3 font-medium"
          style={{
            borderColor: "var(--snv-border)",
            backgroundColor: activeTab === "variable" ? "var(--snv-surface)" : "transparent",
            color: activeTab === "variable" ? "var(--snv-accent)" : "var(--snv-text-muted)",
          }}
        >
          Variable View
        </button>
      </div>

      <StatusBar />
      <OpenFileModal />
      <AboutModal />
      <VariableTypeModal />
      <ValueLabelsModal />
      <MissingValuesModal />
      <GoToModal />
      <FindReplaceModal />

      {/* Stage 5 Transform & Data Dialogs */}
      <ComputeVariableDialog />
      <RecodeDialog />
      <AutomaticRecodeDialog />
      <DummyVariablesDialog />
      <BinningDialog />
      <RankCasesDialog />
      <CountValuesDialog />
      <ShiftValuesDialog />
      <ReplaceMissingDialog />
      <SplitFileDialog />
      <SelectCasesDialog />
      <WeightCasesDialog />
      <SortCasesDialog />
      <SortVariablesDialog />
      <TransposeDialog />
      <MergeFilesDialog />
      <RestructureDialog />
      <AggregateDialog />
      <DuplicateUnusualDialog />
      <DataValidationDialog />
      <AutoDataPrepDialog />
      <ProductionFacilityModal />
      <ScriptBridgeSettingsModal />
      <OmsControlPanelModal />
      <AnalyzeDialogsHost />
      <UnsavedChangesModal {...unsavedModalProps} />

      <ToastHost />
    </div>
  );
};
