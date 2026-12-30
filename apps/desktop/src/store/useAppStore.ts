import { create } from "zustand";
import { extractErrorMessage, tauriApi } from "../lib/tauriApi";
import type {
  ActiveSessionSnapshot,
  BulkPasteResponse,
  CellDisplayValue,
  DatasetPage,
  DatasetSummary,
  ExcelSheetInfo,
  FileFormat,
  FindMatch,
  FindOptions,
  OpenFileRequest,
  OutputDocumentSnapshot,
  ProcedureOutput,
  RecentFileEntry,
  SaveFileRequest,
  SyntaxDocument,
  SyntaxPastedPayload,
  UiPreferences,
  UiPreferencesPatch,
  VariableMetadata,
  VariableType,
  WindowInfo,
  WindowKind,
} from "../types/ipc";

export type DataEditorTab = "data" | "variable";

export interface ToastItem {
  id: number;
  message: string;
  level: "info" | "warning" | "error";
}

export interface PendingImportState {
  path: string;
  format: FileFormat;
  mode: "excel" | "csv";
  sheets: ExcelSheetInfo[];
}

export interface FocusedCellCoord {
  rowIndex: number;
  colIndex: number;
  varName: string | null;
  rawText: string;
  displayText: string;
}

export interface ScrollRequest {
  seq: number;
  rowIndex: number;
  colIndex: number;
  varName?: string;
}

export interface GoToModalState {
  open: boolean;
  tab: "case" | "variable";
}

export interface FindReplaceModalState {
  open: boolean;
  tab: "find" | "replace";
}

export interface VariableModalTarget {
  kind: "type" | "values" | "missing";
  varName: string;
}

export type ActiveDialogId =
  | "compute"
  | "count_values"
  | "shift_values"
  | "replace_missing"
  | "recode_same"
  | "recode_diff"
  | "auto_recode"
  | "dummy_vars"
  | "visual_binning"
  | "optimal_binning"
  | "rank_cases"
  | "split_file"
  | "select_cases"
  | "weight_cases"
  | "sort_cases"
  | "sort_vars"
  | "transpose"
  | "merge_add_cases"
  | "merge_add_vars"
  | "restructure"
  | "aggregate"
  | "duplicates"
  | "unusual"
  | "data_validation"
  | "auto_data_prep"
  // Stage 8: Analyze (stat-base)
  | "analyze_frequencies"
  | "analyze_descriptives"
  | "analyze_explore"
  | "analyze_crosstabs"
  | "analyze_ratio"
  | "analyze_qq"
  | "analyze_pp"
  | "analyze_means"
  | "analyze_one_sample_t"
  | "analyze_independent_t"
  | "analyze_paired_t"
  | "analyze_oneway_anova"
  | "analyze_bivariate_corr"
  | "analyze_partial_corr"
  | "analyze_distances"
  | "analyze_reliability"
  | "analyze_mds"
  | "analyze_npar_one_sample"
  | "analyze_npar_independent"
  | "analyze_npar_related"
  | "analyze_mr_define"
  | "analyze_mr_frequencies"
  | "analyze_mr_crosstabs"
  | "analyze_control_chart"
  | "analyze_pareto"
  // Stage 9: Regression, GLM, GZLM, Mixed Models (stat-glm)
  | "analyze_linear_regression"
  | "analyze_auto_linear"
  | "analyze_curve_estimation"
  | "analyze_pls"
  | "analyze_binary_logistic"
  | "analyze_multinomial_logistic"
  | "analyze_ordinal_regression"
  | "analyze_probit"
  | "analyze_nonlinear"
  | "analyze_weight_estimation"
  | "analyze_2sls"
  | "analyze_quantile_regression"
  | "analyze_glm_univariate"
  | "analyze_glm_multivariate"
  | "analyze_glm_repeated"
  | "analyze_varcomp"
  | "analyze_gzlm"
  | "analyze_gee"
  | "analyze_mixed_linear"
  | "analyze_mixed_glmm"
  // Stage 10: Dimension Reduction, Classify, ROC, Neural Networks (stat-ml)
  | "analyze_factor"
  | "analyze_correspondence"
  | "analyze_optimal_scaling"
  | "analyze_twostep_cluster"
  | "analyze_kmeans_cluster"
  | "analyze_hierarchical_cluster"
  | "analyze_discriminant"
  | "analyze_knn"
  | "analyze_roc"
  | "analyze_decision_tree"
  | "analyze_mlp"
  | "analyze_rbf"
  // Stage 11: Specialist & Enterprise Add-ons (stat-addons)
  | "analyze_life_tables"
  | "analyze_kaplan_meier"
  | "analyze_cox_regression"
  | "analyze_ts_modeler"
  | "analyze_ts_decompose"
  | "analyze_ts_acf"
  | "analyze_ts_ccf"
  | "analyze_ts_spectral"
  | "analyze_ts_tcm"
  | "analyze_bayesian"
  | "analyze_bootstrap_exact"
  | "analyze_mva"
  | "analyze_mi"
  | "analyze_complex_samples"
  | "analyze_custom_tables"
  | "analyze_meta_continuous"
  | "analyze_meta_binary"
  | "analyze_meta_precalculated"
  | "analyze_meta_regression"
  | "analyze_loglinear"
  | "analyze_simulation"
  | "analyze_direct_marketing"
  | "analyze_orthogonal_design"
  | "analyze_power_analysis"
  | "analyze_geospatial"
  // Stage 12: Graphs, Extensions, Utilities & Help
  | "graphs_chart_builder"
  | "graphs_graphboard"
  | "graphs_compare_subgroups"
  | "graphs_reg_plots"
  | "graphs_legacy_bar"
  | "graphs_legacy_line"
  | "graphs_legacy_area"
  | "graphs_legacy_pie"
  | "graphs_legacy_highlow"
  | "graphs_legacy_boxplot"
  | "graphs_legacy_errorbar"
  | "graphs_legacy_pyramid"
  | "graphs_legacy_scatter"
  | "graphs_legacy_hist"
  | "extensions_hub"
  | "extensions_dialog_builder"
  | "utilities_variables"
  | "utilities_var_sets"
  | "utilities_scoring"
  | "help_docs"
  | "help_shortcuts"
  | "help_engine_health"
  | "help_check_updates"
  | "help_licenses"
  | "edit_options"
  | "transform_rng"
  | "import_database";

const RECENT_DIALOGS_KEY = "statnova.recent_dialogs";

function loadRecentDialogs(): ActiveDialogId[] {
  try {
    const raw = window.localStorage.getItem(RECENT_DIALOGS_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.filter((x): x is ActiveDialogId => typeof x === "string").slice(0, 12);
  } catch {
    return [];
  }
}

function saveRecentDialogs(items: ActiveDialogId[]) {
  try {
    window.localStorage.setItem(RECENT_DIALOGS_KEY, JSON.stringify(items));
  } catch {
    // ignore storage errors
  }
}

interface AppStoreState {
  initialized: boolean;
  loading: boolean;
  activeDataset: DatasetSummary | null;
  openDatasets: DatasetSummary[];
  uiPrefs: UiPreferences;
  recentFiles: RecentFileEntry[];
  statusMessage: string;
  openWindows: WindowInfo[];
  activeTab: DataEditorTab;
  previewPage: DatasetPage | null;
  variableList: VariableMetadata[];
  toasts: ToastItem[];
  aboutOpen: boolean;
  pendingImport: PendingImportState | null;

  // Stage 4 Data Editor state
  canUndo: boolean;
  canRedo: boolean;
  undoLabel: string | null;
  redoLabel: string | null;
  dataVersion: number;
  focusedCell: FocusedCellCoord;
  selectedCaseRows: number[];
  scrollRequest: ScrollRequest | null;
  goToModal: GoToModalState;
  findReplaceModal: FindReplaceModalState;
  variableModal: VariableModalTarget | null;
  activeDialog: ActiveDialogId | null;
  recentDialogs: ActiveDialogId[];

  // Stage 6 Syntax, Output Log & Tools Modals
  syntaxDoc: SyntaxDocument | null;
  lastSyntaxPaste: { seq: number; payload: SyntaxPastedPayload } | null;
  outputLog: ProcedureOutput[];
  productionModalOpen: boolean;
  scriptBridgeModalOpen: boolean;

  // Stage 7 Output Viewer, Export & OMS state
  outputSnapshot: OutputDocumentSnapshot | null;
  exportOutputModalOpen: boolean;
  omsModalOpen: boolean;

  initialize: (route?: "data" | "output" | "syntax") => Promise<() => void>;
  refreshPreview: () => Promise<void>;
  applySnapshot: (snap: ActiveSessionSnapshot) => Promise<void>;
  setActiveTab: (tab: DataEditorTab) => void;
  toggleDataVariableTab: () => void;
  setAboutOpen: (open: boolean) => void;
  setPendingImport: (pending: PendingImportState | null) => void;
  pushToast: (message: string, level?: "info" | "warning" | "error") => void;
  dismissToast: (id: number) => void;

  setFocusedCell: (cell: FocusedCellCoord) => void;
  setSelectedCaseRows: (rows: number[]) => void;
  requestScrollToCell: (rowIndex: number, colIndex: number, varName?: string) => void;
  openGoToModal: (tab: "case" | "variable") => void;
  closeGoToModal: () => void;
  openFindReplaceModal: (tab: "find" | "replace") => void;
  closeFindReplaceModal: () => void;
  openVariableModal: (kind: "type" | "values" | "missing", varName: string) => void;
  closeVariableModal: () => void;
  openDialog: (dialog: ActiveDialogId) => void;
  closeDialog: () => void;
  clearRecentDialogs: () => void;

  // Stage 6 actions
  refreshSyntaxState: () => Promise<void>;
  newSyntaxDocument: () => Promise<void>;
  openSyntaxFileFlow: () => Promise<void>;
  saveSyntaxFileFlow: (
    forceSaveAs?: boolean,
    contentOverride?: string,
    rethrowOnError?: boolean,
  ) => Promise<boolean>;
  pasteSyntaxToEditor: (snippet: string) => Promise<boolean>;
  refreshOutputLog: () => Promise<void>;
  clearOutputLog: () => Promise<void>;
  setProductionModalOpen: (open: boolean) => void;
  setScriptBridgeModalOpen: (open: boolean) => void;

  // Stage 7 Output Viewer actions
  refreshOutputDocument: () => Promise<void>;
  newOutputDocument: () => Promise<void>;
  openOutputFileFlow: () => Promise<void>;
  saveOutputFileFlow: (forceSaveAs?: boolean, rethrowOnError?: boolean) => Promise<boolean>;
  loadSampleOutputDocument: () => Promise<void>;
  undoOutputEdit: () => Promise<void>;
  redoOutputEdit: () => Promise<void>;
  setExportOutputModalOpen: (open: boolean) => void;
  setOmsModalOpen: (open: boolean) => void;

  newDataset: () => Promise<void>;
  setActiveDataset: (datasetId: string) => Promise<void>;
  closeDataset: (datasetId: string) => Promise<void>;
  loadSampleDataset: () => Promise<void>;

  openFileFlow: (presetPath?: string, forceMode?: "excel" | "csv" | "auto") => Promise<void>;
  confirmPendingImport: (options: OpenFileRequest) => Promise<void>;
  saveActiveFlow: (
    forceSaveAs?: boolean,
    presetFormat?: FileFormat,
    rethrowOnError?: boolean,
  ) => Promise<boolean>;

  updatePrefs: (patch: UiPreferencesPatch) => Promise<void>;
  toggleValueLabels: () => Promise<void>;
  openWindow: (kind: WindowKind) => Promise<void>;
  focusWindow: (label: string) => Promise<void>;

  // Stage 4 editor actions
  setCellValue: (rowIndex: number, varName: string, rawValue: string | null) => Promise<boolean>;
  setCellByColIndex: (
    rowIndex: number,
    colIndex: number,
    rawValue: string | null,
  ) => Promise<boolean>;
  bulkPasteCells: (
    startRow: number,
    startCol: number,
    matrix: string[][],
  ) => Promise<BulkPasteResponse | null>;
  clearFocusedOrSelectedCells: () => Promise<void>;
  copyFocusedCellToClipboard: () => Promise<boolean>;
  cutFocusedCellToClipboard: () => Promise<void>;
  pasteFromClipboardAtFocused: () => Promise<void>;
  insertCaseAtFocused: () => Promise<void>;
  deleteCases: (rowIndices: number[]) => Promise<void>;
  insertVariableAtFocused: (name?: string | null) => Promise<void>;
  deleteVariable: (varName: string) => Promise<void>;
  renameVariable: (oldName: string, newName: string) => Promise<boolean>;
  updateVariableMetadata: (varName: string, metadata: VariableMetadata) => Promise<boolean>;
  changeVariableType: (
    varName: string,
    varType: VariableType,
    width: number,
    decimals: number,
  ) => Promise<boolean>;
  reorderVariables: (orderedNames: string[]) => Promise<boolean>;
  findNextInDataset: (options: FindOptions) => Promise<FindMatch | null>;
  replaceInDataset: (
    options: FindOptions,
    replacement: string,
    replaceAll: boolean,
  ) => Promise<number>;
  undoEdit: () => Promise<void>;
  redoEdit: () => Promise<void>;
  jumpToVariableInView: (varName: string, targetTab: DataEditorTab) => void;
}

const DEFAULT_PREFS: UiPreferences = {
  show_value_labels: false,
  show_gridlines: true,
  theme: "classic_light",
  output_mode: "classic_viewer",
  show_toolbar: true,
  show_status_bar: true,
};

let toastSeq = 1;
let scrollSeq = 1;

function syncDocumentTheme(theme: UiPreferences["theme"]) {
  if (typeof document !== "undefined") {
    const isDark = theme === "modern_dark";
    document.documentElement.setAttribute("data-theme", theme);
    document.documentElement.classList.toggle("dark", isDark);
    document.documentElement.style.colorScheme = isDark ? "dark" : "light";
  }
}

export function cellDisplayRawText(cell: CellDisplayValue | undefined): string {
  if (!cell || cell.kind === "system_missing") return "";
  if (cell.kind === "numeric") return String(cell.raw);
  if (cell.kind === "string") return cell.raw;
  return String(cell.raw.value);
}

export function cellDisplayFormattedText(cell: CellDisplayValue | undefined): string {
  if (!cell || cell.kind === "system_missing") return ".";
  if (cell.kind === "labeled") return cell.label;
  return cell.formatted;
}

export function parseClipboardMatrix(text: string): string[][] {
  const normalized = text.replace(/\r\n/g, "\n").replace(/\r/g, "\n");
  const lines = normalized.split("\n");
  // Drop a single trailing empty line common when copying from Excel/Calc.
  if (lines.length > 1 && lines[lines.length - 1] === "") {
    lines.pop();
  }
  return lines.map((line) => line.split("\t"));
}

function defaultExtensionForFormat(fmt: FileFormat): string {
  switch (fmt) {
    case "sav":
      return "sav";
    case "zsav":
      return "zsav";
    case "por":
      return "por";
    case "xlsx":
      return "xlsx";
    case "csv":
      return "csv";
    case "tsv":
      return "tsv";
    case "dta":
      return "dta";
    case "parquet":
      return "parquet";
    case "json":
      return "json";
    case "nd_json":
      return "ndjson";
    case "stat_nova_project":
      return "snv";
    default:
      return "sav";
  }
}

function filtersForFormat(fmt?: FileFormat): { name: string; extensions: string[] }[] | undefined {
  switch (fmt) {
    case "xlsx":
      return [{ name: "Excel Workbook (*.xlsx)", extensions: ["xlsx"] }];
    case "csv":
      return [{ name: "CSV (*.csv)", extensions: ["csv"] }];
    case "sav":
      return [
        { name: "IBM SPSS Statistics (*.sav)", extensions: ["sav"] },
        { name: "Compressed SPSS (*.zsav)", extensions: ["zsav"] },
      ];
    case "stat_nova_project":
      return [{ name: "StatNova Project (*.snv)", extensions: ["snv"] }];
    case "dta":
      return [{ name: "Stata (*.dta)", extensions: ["dta"] }];
    default:
      return undefined;
  }
}

export const useAppStore = create<AppStoreState>((set, get) => ({
  initialized: false,
  loading: false,
  activeDataset: null,
  openDatasets: [],
  uiPrefs: DEFAULT_PREFS,
  recentFiles: [],
  statusMessage: "StatNova Processor is ready",
  openWindows: [],
  activeTab: "data",
  previewPage: null,
  variableList: [],
  toasts: [],
  aboutOpen: false,
  pendingImport: null,

  canUndo: false,
  canRedo: false,
  undoLabel: null,
  redoLabel: null,
  dataVersion: 1,
  focusedCell: {
    rowIndex: 0,
    colIndex: 0,
    varName: null,
    rawText: "",
    displayText: "",
  },
  selectedCaseRows: [],
  scrollRequest: null,
  goToModal: { open: false, tab: "case" },
  findReplaceModal: { open: false, tab: "find" },
  variableModal: null,
  activeDialog: null,
  recentDialogs: loadRecentDialogs(),

  syntaxDoc: null,
  lastSyntaxPaste: null,
  outputLog: [],
  productionModalOpen: false,
  scriptBridgeModalOpen: false,

  outputSnapshot: null,
  exportOutputModalOpen: false,
  omsModalOpen: false,

  pushToast: (message, level = "info") => {
    const id = toastSeq++;
    set((s) => ({ toasts: [...s.toasts.slice(-4), { id, message, level }] }));
    setTimeout(() => {
      get().dismissToast(id);
    }, 4500);
  },

  dismissToast: (id) => {
    set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) }));
  },

  setActiveTab: (tab) => set({ activeTab: tab }),
  toggleDataVariableTab: () =>
    set((s) => ({ activeTab: s.activeTab === "data" ? "variable" : "data" })),
  setAboutOpen: (open) => set({ aboutOpen: open }),
  setPendingImport: (pending) => set({ pendingImport: pending }),

  setFocusedCell: (cell) => set({ focusedCell: cell }),
  setSelectedCaseRows: (rows) => set({ selectedCaseRows: rows }),
  requestScrollToCell: (rowIndex, colIndex, varName) =>
    set({ scrollRequest: { seq: scrollSeq++, rowIndex, colIndex, varName } }),
  openGoToModal: (tab) => set({ goToModal: { open: true, tab } }),
  closeGoToModal: () => set((s) => ({ goToModal: { ...s.goToModal, open: false } })),
  openFindReplaceModal: (tab) => set({ findReplaceModal: { open: true, tab } }),
  closeFindReplaceModal: () =>
    set((s) => ({ findReplaceModal: { ...s.findReplaceModal, open: false } })),
  openVariableModal: (kind, varName) => set({ variableModal: { kind, varName } }),
  closeVariableModal: () => set({ variableModal: null }),
  openDialog: (dialog) => {
    set((s) => {
      const nextRecent = [dialog, ...s.recentDialogs.filter((d) => d !== dialog)].slice(0, 12);
      saveRecentDialogs(nextRecent);
      return { activeDialog: dialog, recentDialogs: nextRecent };
    });
  },
  closeDialog: () => set({ activeDialog: null }),
  clearRecentDialogs: () => {
    saveRecentDialogs([]);
    set({ recentDialogs: [] });
  },

  refreshPreview: async () => {
    const ds = get().activeDataset;
    if (!ds || ds.var_count === 0) {
      if (get().variableList.length > 0 || get().previewPage !== null) {
        set({ previewPage: null, variableList: [] });
      }
      return;
    }
    try {
      const vars = await tauriApi.getVariableDefinitions();
      const prev = get().variableList;
      // Avoid replacing variableList reference when definitions are identical
      // so AG Grid columnDefs and dialogs do not rebuild unnecessarily.
      if (prev.length === vars.length && JSON.stringify(prev) === JSON.stringify(vars)) {
        return;
      }
      set({ variableList: vars });
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }
  },

  applySnapshot: async (snap) => {
    const prev = get();
    const sameActive =
      prev.initialized &&
      prev.activeDataset?.id === snap.active_dataset?.id &&
      prev.dataVersion === snap.data_version &&
      prev.activeDataset?.row_count === snap.active_dataset?.row_count &&
      prev.activeDataset?.var_count === snap.active_dataset?.var_count &&
      prev.activeDataset?.is_modified === snap.active_dataset?.is_modified &&
      prev.activeDataset?.file_path === snap.active_dataset?.file_path &&
      prev.activeDataset?.weight_variable === snap.active_dataset?.weight_variable &&
      prev.activeDataset?.filter_variable === snap.active_dataset?.filter_variable &&
      prev.canUndo === snap.can_undo &&
      prev.canRedo === snap.can_redo &&
      prev.openDatasets.length === snap.open_datasets.length &&
      prev.uiPrefs.theme === snap.ui_prefs.theme &&
      prev.uiPrefs.show_value_labels === snap.ui_prefs.show_value_labels &&
      prev.uiPrefs.show_gridlines === snap.ui_prefs.show_gridlines &&
      prev.uiPrefs.output_mode === snap.ui_prefs.output_mode;

    if (sameActive) {
      // Duplicate snapshot from both command return and broadcast event — skip redundant work.
      return;
    }

    syncDocumentTheme(snap.ui_prefs.theme);
    set({
      activeDataset: snap.active_dataset,
      openDatasets: snap.open_datasets,
      uiPrefs: snap.ui_prefs,
      recentFiles: snap.recent_files,
      statusMessage: snap.status_message,
      openWindows: snap.open_windows,
      canUndo: snap.can_undo,
      canRedo: snap.can_redo,
      undoLabel: snap.undo_label,
      redoLabel: snap.redo_label,
      dataVersion: snap.data_version,
      initialized: true,
    });
    await get().refreshPreview();
  },

  initialize: async (route = "data") => {
    try {
      const snap = await tauriApi.getSessionSnapshot();
      await get().applySnapshot(snap);
      if (route === "syntax") {
        const syntaxDoc = await tauriApi.getSyntaxState();
        set({ syntaxDoc });
      } else if (route === "output") {
        const outputSnapshot = await tauriApi.getOutputDocument();
        set({ outputSnapshot });
      }
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }

    const unlisteners = await tauriApi.subscribeEvents({
      onDatasetChanged: (snap) => {
        void get().applySnapshot(snap);
      },
      onPrefsChanged: (prefs) => {
        syncDocumentTheme(prefs.theme);
        set({ uiPrefs: prefs });
      },
      onWindowsChanged: (windows) => {
        set({ openWindows: windows });
      },
      onStatusMessage: (payload) => {
        set({ statusMessage: payload.message });
        get().pushToast(payload.message, payload.level);
      },
      onDataMutated: (payload) => {
        set((s) => ({
          dataVersion: Math.max(s.dataVersion, payload.version),
        }));
      },
      ...(route === "syntax"
        ? {
            onSyntaxChanged: (doc: SyntaxDocument) => {
              set({ syntaxDoc: doc });
            },
            onSyntaxPasted: (payload: SyntaxPastedPayload) => {
              set((s) => ({
                syntaxDoc: payload.document,
                lastSyntaxPaste: {
                  seq: (s.lastSyntaxPaste?.seq ?? 0) + 1,
                  payload,
                },
              }));
            },
          }
        : {}),
      ...(route === "output"
        ? {
            onOutputAppended: (outputs: ProcedureOutput[]) => {
              if (outputs.length === 0) {
                set({ outputLog: [] });
              } else {
                set((s) => ({ outputLog: [...s.outputLog, ...outputs] }));
              }
            },
            onOutputChanged: (outputSnapshot: OutputDocumentSnapshot) => {
              set({ outputSnapshot });
            },
          }
        : {}),
    });

    return () => {
      for (const unlisten of unlisteners) {
        unlisten();
      }
    };
  },

  newDataset: async () => {
    try {
      await tauriApi.newDataset();
      const snap = await tauriApi.getSessionSnapshot();
      await get().applySnapshot(snap);
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }
  },

  setActiveDataset: async (datasetId) => {
    try {
      await tauriApi.setActiveDataset(datasetId);
      const snap = await tauriApi.getSessionSnapshot();
      await get().applySnapshot(snap);
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }
  },

  closeDataset: async (datasetId) => {
    try {
      await tauriApi.closeDataset(datasetId);
      const snap = await tauriApi.getSessionSnapshot();
      await get().applySnapshot(snap);
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }
  },

  loadSampleDataset: async () => {
    try {
      set({ loading: true });
      const snap = await tauriApi.loadSampleDataset();
      await get().applySnapshot(snap);
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    } finally {
      set({ loading: false });
    }
  },

  openFileFlow: async (presetPath, forceMode = "auto") => {
    try {
      const path = presetPath ?? (await tauriApi.pickOpenDataFile());
      if (!path) return;

      set({ loading: true });
      const info = await tauriApi.inspectFile(path);

      if (
        info.format === "xlsx" ||
        info.format === "xls" ||
        info.format === "ods"
      ) {
        const sheets = info.sheets ?? [];
        if (forceMode === "excel" || sheets.length > 1) {
          set({
            loading: false,
            pendingImport: { path, format: info.format, mode: "excel", sheets },
          });
          return;
        }
      }

      if ((info.format === "csv" || info.format === "tsv") && forceMode === "csv") {
        set({
          loading: false,
          pendingImport: { path, format: info.format, mode: "csv", sheets: [] },
        });
        return;
      }

      await tauriApi.openDatasetFile(path);
      const snap = await tauriApi.getSessionSnapshot();
      await get().applySnapshot(snap);
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    } finally {
      set({ loading: false });
    }
  },

  confirmPendingImport: async (options) => {
    const pending = get().pendingImport;
    if (!pending) return;
    try {
      set({ loading: true, pendingImport: null });
      await tauriApi.openDatasetFile(pending.path, {
        ...options,
        format: pending.format,
      });
      const snap = await tauriApi.getSessionSnapshot();
      await get().applySnapshot(snap);
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    } finally {
      set({ loading: false });
    }
  },

  saveActiveFlow: async (forceSaveAs = false, presetFormat, rethrowOnError = false) => {
    const ds = get().activeDataset;
    if (!ds) return false;
    try {
      let targetPath: string | null = ds.file_path;
      const fallbackExt = presetFormat ? defaultExtensionForFormat(presetFormat) : "sav";
      if (forceSaveAs || !targetPath || presetFormat) {
        const defaultName = `${ds.name}.${fallbackExt}`;
        targetPath = await tauriApi.pickSaveDataFile(
          defaultName,
          filtersForFormat(presetFormat),
        );
        if (!targetPath) return false;
        const baseName = targetPath.split(/[\\/]/).pop() ?? targetPath;
        if (!baseName.includes(".")) {
          targetPath = `${targetPath}.${fallbackExt}`;
        }
      }

      const opts: SaveFileRequest = {};
      if (presetFormat === "sav" && targetPath.toLowerCase().endsWith(".zsav")) {
        opts.format = "zsav";
        opts.sav_compression = "zlib";
      } else if (presetFormat) {
        opts.format = presetFormat;
      }

      set({ loading: true });
      await tauriApi.saveDatasetFile(targetPath, opts);
      const snap = await tauriApi.getSessionSnapshot();
      await get().applySnapshot(snap);
      return true;
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
      if (rethrowOnError) throw err;
      return false;
    } finally {
      set({ loading: false });
    }
  },

  updatePrefs: async (patch) => {
    try {
      const updated = await tauriApi.updateUiPrefs(patch);
      syncDocumentTheme(updated.theme);
      set({ uiPrefs: updated });
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }
  },

  toggleValueLabels: async () => {
    try {
      const updated = await tauriApi.toggleValueLabels();
      set((s) => ({ uiPrefs: updated, dataVersion: s.dataVersion + 1 }));
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }
  },

  openWindow: async (kind) => {
    try {
      await tauriApi.openWindow(kind);
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }
  },

  focusWindow: async (label) => {
    try {
      await tauriApi.focusWindow(label);
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }
  },

  // -------------------------------------------------------------------------
  // Stage 4 Data Editor Actions
  // -------------------------------------------------------------------------

  setCellValue: async (rowIndex, varName, rawValue) => {
    try {
      const snap = await tauriApi.setCellValue(rowIndex, varName, rawValue);
      await get().applySnapshot(snap);
      return true;
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
      return false;
    }
  },

  setCellByColIndex: async (rowIndex, colIndex, rawValue) => {
    try {
      const snap = await tauriApi.setCellByColIndex(rowIndex, colIndex, rawValue);
      await get().applySnapshot(snap);
      return true;
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
      return false;
    }
  },

  bulkPasteCells: async (startRow, startCol, matrix) => {
    try {
      const resp = await tauriApi.bulkPasteCells(startRow, startCol, matrix);
      await get().applySnapshot(resp.snapshot);
      if (resp.result.errors.length > 0) {
        get().pushToast(
          `Paste selesai dengan ${resp.result.errors.length} peringatan: ${resp.result.errors[0]}`,
          "warning",
        );
      }
      return resp;
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
      return null;
    }
  },

  clearFocusedOrSelectedCells: async () => {
    const { focusedCell, activeDataset } = get();
    if (!focusedCell.varName || !activeDataset) return;
    if (focusedCell.rowIndex >= activeDataset.row_count) return;
    try {
      const snap = await tauriApi.clearSelectedCells([
        [focusedCell.rowIndex, focusedCell.varName],
      ]);
      set((s) => ({
        focusedCell: { ...s.focusedCell, rawText: "", displayText: "." },
      }));
      await get().applySnapshot(snap);
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }
  },

  copyFocusedCellToClipboard: async () => {
    const { focusedCell, selectedCaseRows, variableList } = get();
    try {
      let text = "";
      if (selectedCaseRows.length > 0 && variableList.length > 0) {
        const minRow = Math.min(...selectedCaseRows);
        const maxRow = Math.max(...selectedCaseRows);
        const page = await tauriApi.getDataPage(minRow, maxRow - minRow + 1);
        const rowSet = new Set(selectedCaseRows);
        const lines: string[] = [];
        for (let i = 0; i < page.rows.length; i++) {
          if (rowSet.has(minRow + i)) {
            lines.push(
              page.rows[i]
                .map((cell) => (cell.kind === "system_missing" ? "" : cellDisplayRawText(cell)))
                .join("\t"),
            );
          }
        }
        text = lines.join("\n");
      } else {
        text = focusedCell.rawText;
      }
      if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(text);
        return true;
      }
      get().pushToast("Clipboard API tidak tersedia di lingkungan ini", "warning");
      return false;
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
      return false;
    }
  },

  cutFocusedCellToClipboard: async () => {
    const copied = await get().copyFocusedCellToClipboard();
    if (copied) {
      await get().clearFocusedOrSelectedCells();
    }
  },

  pasteFromClipboardAtFocused: async () => {
    if (!navigator.clipboard?.readText) {
      get().pushToast("Gunakan Ctrl+V langsung pada grid untuk menempelkan data", "info");
      return;
    }
    try {
      const text = await navigator.clipboard.readText();
      if (!text) return;
      const matrix = parseClipboardMatrix(text);
      const { focusedCell } = get();
      await get().bulkPasteCells(focusedCell.rowIndex, focusedCell.colIndex, matrix);
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }
  },

  insertCaseAtFocused: async () => {
    const { focusedCell, activeDataset } = get();
    const rowCount = activeDataset?.row_count ?? 0;
    const atRow = Math.min(focusedCell.rowIndex, rowCount);
    try {
      const snap = await tauriApi.insertCases(atRow, 1);
      await get().applySnapshot(snap);
      get().requestScrollToCell(atRow, focusedCell.colIndex, focusedCell.varName ?? undefined);
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }
  },

  deleteCases: async (rowIndices) => {
    if (rowIndices.length === 0) return;
    try {
      const snap = await tauriApi.deleteCases(rowIndices);
      set({ selectedCaseRows: [] });
      await get().applySnapshot(snap);
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }
  },

  insertVariableAtFocused: async (name) => {
    const { focusedCell, activeTab, variableList } = get();
    const atIndex =
      activeTab === "variable"
        ? Math.min(focusedCell.rowIndex, variableList.length)
        : Math.min(focusedCell.colIndex, variableList.length);
    try {
      const snap = await tauriApi.insertVariable(atIndex, name ?? null);
      await get().applySnapshot(snap);
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }
  },

  deleteVariable: async (varName) => {
    try {
      const snap = await tauriApi.deleteVariable(varName);
      await get().applySnapshot(snap);
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }
  },

  renameVariable: async (oldName, newName) => {
    try {
      const snap = await tauriApi.renameVariable(oldName, newName);
      await get().applySnapshot(snap);
      return true;
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
      return false;
    }
  },

  updateVariableMetadata: async (varName, metadata) => {
    try {
      const snap = await tauriApi.updateVariableMetadata(varName, metadata);
      await get().applySnapshot(snap);
      return true;
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
      return false;
    }
  },

  changeVariableType: async (varName, varType, width, decimals) => {
    try {
      const snap = await tauriApi.changeVariableType(varName, varType, width, decimals);
      await get().applySnapshot(snap);
      return true;
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
      return false;
    }
  },

  reorderVariables: async (orderedNames) => {
    try {
      const snap = await tauriApi.reorderVariables(orderedNames);
      await get().applySnapshot(snap);
      return true;
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
      return false;
    }
  },

  findNextInDataset: async (options) => {
    const { focusedCell } = get();
    try {
      const hit = await tauriApi.findInDataset(
        options,
        focusedCell.rowIndex,
        focusedCell.colIndex,
      );
      if (hit) {
        set({
          activeTab: "data",
          focusedCell: {
            rowIndex: hit.row_index,
            colIndex: hit.col_index,
            varName: hit.var_name,
            rawText: hit.matched_text,
            displayText: hit.matched_text,
          },
        });
        get().requestScrollToCell(hit.row_index, hit.col_index, hit.var_name);
      } else {
        get().pushToast(`Tidak ditemukan kecocokan untuk '${options.query}'`, "info");
      }
      return hit;
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
      return null;
    }
  },

  replaceInDataset: async (options, replacement, replaceAll) => {
    const { focusedCell } = get();
    try {
      const resp = await tauriApi.replaceInDataset(
        options,
        replacement,
        replaceAll,
        focusedCell.rowIndex,
        focusedCell.colIndex,
      );
      await get().applySnapshot(resp.snapshot);
      if (resp.next_match) {
        get().requestScrollToCell(
          resp.next_match.row_index,
          resp.next_match.col_index,
          resp.next_match.var_name,
        );
      }
      if (replaceAll) {
        get().pushToast(`${resp.replaced_count} sel berhasil diganti`, "info");
      } else if (resp.replaced_count === 0) {
        get().pushToast(`Tidak ada kecocokan untuk '${options.query}'`, "info");
      }
      return resp.replaced_count;
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
      return 0;
    }
  },

  undoEdit: async () => {
    if (!get().canUndo) return;
    try {
      const snap = await tauriApi.undoEdit();
      await get().applySnapshot(snap);
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }
  },

  redoEdit: async () => {
    if (!get().canRedo) return;
    try {
      const snap = await tauriApi.redoEdit();
      await get().applySnapshot(snap);
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }
  },

  jumpToVariableInView: (varName, targetTab) => {
    const idx = get().variableList.findIndex((v) => v.name === varName);
    if (idx < 0) return;
    if (targetTab === "variable") {
      set({
        activeTab: "variable",
        focusedCell: {
          rowIndex: idx,
          colIndex: 1,
          varName,
          rawText: varName,
          displayText: varName,
        },
      });
      get().requestScrollToCell(idx, 1, varName);
    } else {
      const prevRow = get().focusedCell.rowIndex;
      set({
        activeTab: "data",
        focusedCell: {
          rowIndex: prevRow,
          colIndex: idx,
          varName,
          rawText: "",
          displayText: "",
        },
      });
      get().requestScrollToCell(prevRow, idx, varName);
    }
  },

  refreshSyntaxState: async () => {
    try {
      const doc = await tauriApi.getSyntaxState();
      set({ syntaxDoc: doc });
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }
  },

  newSyntaxDocument: async () => {
    try {
      const doc = await tauriApi.newSyntaxDocument();
      set({ syntaxDoc: doc });
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }
  },

  openSyntaxFileFlow: async () => {
    try {
      const picked = await tauriApi.pickOpenSyntaxFile();
      if (!picked) return;
      const doc = await tauriApi.openSyntaxFile(picked);
      set({ syntaxDoc: doc });
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }
  },

  saveSyntaxFileFlow: async (forceSaveAs = false, contentOverride, rethrowOnError = false) => {
    try {
      const current = get().syntaxDoc ?? (await tauriApi.getSyntaxState());
      let targetPath = !forceSaveAs ? current?.file_path ?? null : null;
      if (!targetPath) {
        const defaultName = current?.title?.endsWith(".sps")
          ? current.title
          : `${current?.title ?? "Syntax1"}.sps`;
        targetPath = await tauriApi.pickSaveSyntaxFile(defaultName);
        if (!targetPath) return false;
        const baseName = targetPath.split(/[\\/]/).pop() ?? targetPath;
        if (!baseName.includes(".")) {
          targetPath = `${targetPath}.sps`;
        }
      }
      const doc = await tauriApi.saveSyntaxFile(targetPath, contentOverride);
      set({ syntaxDoc: doc });
      return true;
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
      if (rethrowOnError) throw err;
      return false;
    }
  },

  pasteSyntaxToEditor: async (snippet) => {
    try {
      const res = await tauriApi.pasteSyntaxToEditor(snippet);
      set((s) => ({
        syntaxDoc: res.document,
        lastSyntaxPaste: {
          seq: (s.lastSyntaxPaste?.seq ?? 0) + 1,
          payload: {
            document: res.document,
            inserted_from_line: res.inserted_from_line,
            inserted_to_line: res.inserted_to_line,
          },
        },
      }));
      return true;
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
      return false;
    }
  },

  refreshOutputLog: async () => {
    try {
      const outputLog = await tauriApi.getOutputLog();
      set({ outputLog });
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }
  },

  clearOutputLog: async () => {
    try {
      await tauriApi.clearOutputLog();
      set({ outputLog: [] });
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }
  },

  setProductionModalOpen: (open) => set({ productionModalOpen: open }),
  setScriptBridgeModalOpen: (open) => set({ scriptBridgeModalOpen: open }),

  refreshOutputDocument: async () => {
    try {
      const outputSnapshot = await tauriApi.getOutputDocument();
      set({ outputSnapshot });
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }
  },

  newOutputDocument: async () => {
    try {
      const outputSnapshot = await tauriApi.newOutputDocument();
      set({ outputSnapshot });
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }
  },

  openOutputFileFlow: async () => {
    try {
      const picked = await tauriApi.pickOpenOutputFile();
      if (!picked) return;
      const outputSnapshot = await tauriApi.openOutputFile(picked);
      set({ outputSnapshot });
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }
  },

  saveOutputFileFlow: async (forceSaveAs = false, rethrowOnError = false) => {
    try {
      const snap = await tauriApi.getOutputDocument();
      const current = snap?.active_document;
      let targetPath = !forceSaveAs ? current?.file_path ?? null : null;
      if (!targetPath) {
        const defaultName = current?.title?.endsWith(".snvo")
          ? current.title
          : `${current?.title ?? "Output1"}.snvo`;
        targetPath = await tauriApi.pickSaveOutputFile(defaultName);
        if (!targetPath) return false;
        const baseName = targetPath.split(/[\\/]/).pop() ?? targetPath;
        if (!baseName.includes(".")) {
          targetPath = `${targetPath}.snvo`;
        }
      }
      const outputSnapshot = await tauriApi.saveOutputFile(targetPath);
      set({ outputSnapshot });
      return true;
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
      if (rethrowOnError) throw err;
      return false;
    }
  },

  loadSampleOutputDocument: async () => {
    try {
      const outputSnapshot = await tauriApi.loadSampleOutputDocument();
      set({ outputSnapshot });
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }
  },

  undoOutputEdit: async () => {
    try {
      const outputSnapshot = await tauriApi.undoOutputEdit();
      set({ outputSnapshot });
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }
  },

  redoOutputEdit: async () => {
    try {
      const outputSnapshot = await tauriApi.redoOutputEdit();
      set({ outputSnapshot });
    } catch (err) {
      get().pushToast(extractErrorMessage(err), "error");
    }
  },

  setExportOutputModalOpen: (open) => set({ exportOutputModalOpen: open }),
  setOmsModalOpen: (open) => set({ omsModalOpen: open }),
}));
