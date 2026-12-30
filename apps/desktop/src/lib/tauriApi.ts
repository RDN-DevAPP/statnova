import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open as dialogOpen, save as dialogSave } from "@tauri-apps/plugin-dialog";
import type {
  ActiveSessionSnapshot,
  AddCasesConfig,
  AddVariablesConfig,
  AdpCommandResponse,
  AdpConfig,
  AggregateConfig,
  AutoRecodeConfig,
  BuildChartRequest,
  BulkPasteResponse,
  ChartSpec,
  ClipboardPayload,
  ComputeConfig,
  CountValuesConfig,
  CustomDialogSpec,
  DataMutatedPayload,
  DatasetPage,
  DatasetSummary,
  DataValidationConfig,
  DummyVarsConfig,
  DuplicateCasesConfig,
  EngineHealthReport,
  ExcelSheetInfo,
  ExecutionResult,
  ExportFormat,
  ExportOptions,
  ExportSummary,
  ExpressionValidationResponse,
  ExtractedCommandResponse,
  FileInspection,
  FindMatch,
  FindOptions,
  LogInfo,
  LongToWideConfig,
  MissingValueHandling,
  MoveDirection,
  MultipleResponseSet,
  OmsFlushReport,
  OmsRule,
  OmsRuleView,
  OpenFileRequest,
  OptimalBinningConfig,
  OutputDocumentSnapshot,
  PasteSyntaxResponse,
  PivotAction,
  ProcedureExecutionResponse,
  ProcedureMetadata,
  ProcedureOutput,
  ProcedureParams,
  ProductionJobReport,
  ProductionJobSpec,
  RankCasesConfig,
  RecentFileEntry,
  RecodeDifferentConfig,
  RecodeSameConfig,
  RenderedPivotGrid,
  ReplaceMissingConfig,
  ReplaceResponse,
  RuntimeStatusReport,
  SaveFileRequest,
  ScriptBridgeConfig,
  SecondaryDatasetSource,
  SelectCasesConfig,
  SerializedStatError,
  ShiftValuesConfig,
  SortKey,
  SortVariableBy,
  SplitFileConfig,
  StartupConsumeReport,
  StatusMessagePayload,
  SyntaxDocument,
  SyntaxPastedPayload,
  SyntaxValidationResponse,
  TableInfo,
  TransformCommandResponse,
  TransposeConfig,
  UiPreferences,
  UiPreferencesPatch,
  UnsavedSummary,
  UnusualCasesConfig,
  ValidationCommandResponse,
  VariableMetadata,
  VariableType,
  VisualBinningConfig,
  WideToLongConfig,
  WindowInfo,
  WindowKind,
  WorkbookRunResponse,
} from "../types/ipc";

export const EVENT_DATASET_CHANGED = "statnova://dataset-changed";
export const EVENT_PREFS_CHANGED = "statnova://prefs-changed";
export const EVENT_WINDOWS_CHANGED = "statnova://windows-changed";
export const EVENT_STATUS_MESSAGE = "statnova://status-message";
export const EVENT_DATA_MUTATED = "statnova://data-mutated";
export const EVENT_SYNTAX_CHANGED = "statnova://syntax-changed";
export const EVENT_SYNTAX_PASTED = "statnova://syntax-pasted";
export const EVENT_OUTPUT_APPENDED = "statnova://output-appended";
export const EVENT_OUTPUT_CHANGED = "statnova://output-changed";
export const EVENT_CLOSE_CONFIRM_REQUESTED = "statnova://close-confirm-requested";

declare global {
  interface Window {
    __TAURI_INTERNALS__?: unknown;
  }
}

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && Boolean(window.__TAURI_INTERNALS__);
}

export function extractErrorMessage(err: unknown): string {
  if (typeof err === "string") return err;
  if (err && typeof err === "object") {
    const maybe = err as Partial<SerializedStatError>;
    if (maybe.message) {
      return maybe.code ? `[${maybe.code}] ${maybe.message}` : maybe.message;
    }
    if (err instanceof Error) return err.message;
  }
  return "Unexpected application error";
}

// ---------------------------------------------------------------------------
// Browser-only dev mock fallback (never used inside Tauri runtime)
// ---------------------------------------------------------------------------

const mockState: ActiveSessionSnapshot = {
  active_dataset: {
    id: "00000000-0000-0000-0000-000000000001",
    name: "DataSet1",
    file_path: null,
    row_count: 0,
    var_count: 0,
    weight_variable: null,
    filter_variable: null,
    split_file: { mode: "off" },
    is_modified: false,
  },
  open_datasets: [],
  ui_prefs: {
    show_value_labels: false,
    show_gridlines: true,
    theme: "classic_light",
    output_mode: "classic_viewer",
    show_toolbar: true,
    show_status_bar: true,
  },
  recent_files: [],
  status_message: "StatNova Processor is ready (Browser Preview)",
  open_windows: [
    {
      label: "data-editor",
      kind: "data_editor",
      title: "Untitled1 [DataSet1] - StatNova Data Editor",
      focused: true,
    },
  ],
  can_undo: false,
  can_redo: false,
  undo_label: null,
  redo_label: null,
  data_version: 1,
};
mockState.open_datasets = mockState.active_dataset ? [mockState.active_dataset] : [];

async function callCommand<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (!isTauriRuntime()) {
    throw new Error(`Tauri command '${cmd}' unavailable in browser-only preview`);
  }
  return invoke<T>(cmd, args);
}

// ---------------------------------------------------------------------------
// Typed API
// ---------------------------------------------------------------------------

export const tauriApi = {
  async getSessionSnapshot(): Promise<ActiveSessionSnapshot> {
    if (!isTauriRuntime()) return structuredClone(mockState);
    return callCommand<ActiveSessionSnapshot>("get_session_snapshot");
  },

  async newDataset(): Promise<DatasetSummary> {
    if (!isTauriRuntime()) {
      const n = mockState.open_datasets.length + 1;
      const ds: DatasetSummary = {
        id: `00000000-0000-0000-0000-00000000000${n}`,
        name: `DataSet${n}`,
        file_path: null,
        row_count: 0,
        var_count: 0,
        weight_variable: null,
        filter_variable: null,
        split_file: { mode: "off" },
        is_modified: false,
      };
      mockState.open_datasets.push(ds);
      mockState.active_dataset = ds;
      return structuredClone(ds);
    }
    return callCommand<DatasetSummary>("new_dataset");
  },

  async setActiveDataset(datasetId: string): Promise<DatasetSummary> {
    if (!isTauriRuntime()) {
      const found = mockState.open_datasets.find((d) => d.id === datasetId);
      if (!found) throw new Error("Dataset not found");
      mockState.active_dataset = found;
      return structuredClone(found);
    }
    return callCommand<DatasetSummary>("set_active_dataset", { datasetId });
  },

  async closeDataset(datasetId: string): Promise<DatasetSummary | null> {
    if (!isTauriRuntime()) {
      mockState.open_datasets = mockState.open_datasets.filter((d) => d.id !== datasetId);
      mockState.active_dataset = mockState.open_datasets[0] ?? null;
      return mockState.active_dataset;
    }
    return callCommand<DatasetSummary | null>("close_dataset", { datasetId });
  },

  async getDatasetPreviewPage(offset: number, limit: number): Promise<DatasetPage> {
    if (!isTauriRuntime()) {
      return {
        total_rows: 0,
        total_cols: 0,
        offset,
        limit,
        columns: [],
        rows: [],
      };
    }
    return callCommand<DatasetPage>("get_dataset_preview_page", { offset, limit });
  },

  async getVariableMetadataList(): Promise<VariableMetadata[]> {
    if (!isTauriRuntime()) return [];
    return callCommand<VariableMetadata[]>("get_variable_definitions");
  },

  async getVariableDefinitions(): Promise<VariableMetadata[]> {
    if (!isTauriRuntime()) return [];
    return callCommand<VariableMetadata[]>("get_variable_definitions");
  },

  async getDataPage(offset: number, limit: number): Promise<DatasetPage> {
    if (!isTauriRuntime()) {
      return {
        total_rows: 0,
        total_cols: 0,
        offset,
        limit,
        columns: [],
        rows: [],
      };
    }
    return callCommand<DatasetPage>("get_data_page", { offset, limit });
  },

  async loadSampleDataset(): Promise<ActiveSessionSnapshot> {
    return callCommand<ActiveSessionSnapshot>("load_sample_dataset");
  },

  async setCellValue(
    rowIndex: number,
    varName: string,
    rawValue: string | null,
  ): Promise<ActiveSessionSnapshot> {
    return callCommand<ActiveSessionSnapshot>("set_cell_value", {
      rowIndex,
      varName,
      rawValue,
    });
  },

  async setCellByColIndex(
    rowIndex: number,
    colIndex: number,
    rawValue: string | null,
  ): Promise<ActiveSessionSnapshot> {
    return callCommand<ActiveSessionSnapshot>("set_cell_by_col_index", {
      rowIndex,
      colIndex,
      rawValue,
    });
  },

  async bulkPasteCells(
    startRow: number,
    startCol: number,
    matrix: string[][],
  ): Promise<BulkPasteResponse> {
    return callCommand<BulkPasteResponse>("bulk_paste_cells", {
      startRow,
      startCol,
      matrix,
    });
  },

  async clearSelectedCells(cells: [number, string][]): Promise<ActiveSessionSnapshot> {
    return callCommand<ActiveSessionSnapshot>("clear_selected_cells", { cells });
  },

  async insertCases(atRow: number, count: number): Promise<ActiveSessionSnapshot> {
    return callCommand<ActiveSessionSnapshot>("insert_cases", { atRow, count });
  },

  async deleteCases(rowIndices: number[]): Promise<ActiveSessionSnapshot> {
    return callCommand<ActiveSessionSnapshot>("delete_cases", { rowIndices });
  },

  async insertVariable(
    atIndex?: number | null,
    name?: string | null,
  ): Promise<ActiveSessionSnapshot> {
    return callCommand<ActiveSessionSnapshot>("insert_variable", {
      atIndex: atIndex ?? null,
      name: name ?? null,
    });
  },

  async deleteVariable(varName: string): Promise<ActiveSessionSnapshot> {
    return callCommand<ActiveSessionSnapshot>("delete_variable", { varName });
  },

  async renameVariable(oldName: string, newName: string): Promise<ActiveSessionSnapshot> {
    return callCommand<ActiveSessionSnapshot>("rename_variable", { oldName, newName });
  },

  async updateVariableMetadata(
    varName: string,
    metadata: VariableMetadata,
  ): Promise<ActiveSessionSnapshot> {
    return callCommand<ActiveSessionSnapshot>("update_variable_metadata", {
      varName,
      metadata,
    });
  },

  async changeVariableType(
    varName: string,
    varType: VariableType,
    width: number,
    decimals: number,
  ): Promise<ActiveSessionSnapshot> {
    return callCommand<ActiveSessionSnapshot>("change_variable_type", {
      varName,
      varType,
      width,
      decimals,
    });
  },

  async reorderVariables(orderedNames: string[]): Promise<ActiveSessionSnapshot> {
    return callCommand<ActiveSessionSnapshot>("reorder_variables", { orderedNames });
  },

  async findInDataset(
    options: FindOptions,
    fromRow: number,
    fromCol: number,
  ): Promise<FindMatch | null> {
    return callCommand<FindMatch | null>("find_in_dataset", {
      options,
      fromRow,
      fromCol,
    });
  },

  async replaceInDataset(
    options: FindOptions,
    replacement: string,
    replaceAll: boolean,
    currentRow: number,
    currentCol: number,
  ): Promise<ReplaceResponse> {
    return callCommand<ReplaceResponse>("replace_in_dataset", {
      options,
      replacement,
      replaceAll,
      currentRow,
      currentCol,
    });
  },

  async undoEdit(): Promise<ActiveSessionSnapshot> {
    return callCommand<ActiveSessionSnapshot>("undo_edit");
  },

  async redoEdit(): Promise<ActiveSessionSnapshot> {
    return callCommand<ActiveSessionSnapshot>("redo_edit");
  },

  // -------------------------------------------------------------------------
  // Stage 5: Transform & Data Operations
  // -------------------------------------------------------------------------

  async transformValidateExpression(expression: string): Promise<ExpressionValidationResponse> {
    return callCommand<ExpressionValidationResponse>("transform_validate_expression", {
      expression,
    });
  },

  async transformComputeVariable(config: ComputeConfig): Promise<TransformCommandResponse> {
    return callCommand<TransformCommandResponse>("transform_compute_variable", { config });
  },

  async transformCountValues(config: CountValuesConfig): Promise<TransformCommandResponse> {
    return callCommand<TransformCommandResponse>("transform_count_values", { config });
  },

  async transformShiftValues(config: ShiftValuesConfig): Promise<TransformCommandResponse> {
    return callCommand<TransformCommandResponse>("transform_shift_values", { config });
  },

  async transformReplaceMissing(config: ReplaceMissingConfig): Promise<TransformCommandResponse> {
    return callCommand<TransformCommandResponse>("transform_replace_missing", { config });
  },

  async transformRecodeSame(config: RecodeSameConfig): Promise<TransformCommandResponse> {
    return callCommand<TransformCommandResponse>("transform_recode_same", { config });
  },

  async transformRecodeDifferent(config: RecodeDifferentConfig): Promise<TransformCommandResponse> {
    return callCommand<TransformCommandResponse>("transform_recode_different", { config });
  },

  async transformAutoRecode(config: AutoRecodeConfig): Promise<TransformCommandResponse> {
    return callCommand<TransformCommandResponse>("transform_auto_recode", { config });
  },

  async transformDummyVariables(config: DummyVarsConfig): Promise<TransformCommandResponse> {
    return callCommand<TransformCommandResponse>("transform_dummy_variables", { config });
  },

  async transformVisualBinning(config: VisualBinningConfig): Promise<TransformCommandResponse> {
    return callCommand<TransformCommandResponse>("transform_visual_binning", { config });
  },

  async transformOptimalBinning(config: OptimalBinningConfig): Promise<TransformCommandResponse> {
    return callCommand<TransformCommandResponse>("transform_optimal_binning", { config });
  },

  async transformRankCases(config: RankCasesConfig): Promise<TransformCommandResponse> {
    return callCommand<TransformCommandResponse>("transform_rank_cases", { config });
  },

  async dataSortCases(keys: SortKey[]): Promise<TransformCommandResponse> {
    return callCommand<TransformCommandResponse>("data_sort_cases", { keys });
  },

  async dataSortVariables(by: SortVariableBy, descending: boolean): Promise<TransformCommandResponse> {
    return callCommand<TransformCommandResponse>("data_sort_variables", { by, descending });
  },

  async dataTranspose(config: TransposeConfig): Promise<TransformCommandResponse> {
    return callCommand<TransformCommandResponse>("data_transpose", { config });
  },

  async dataMergeAddCases(
    secondary: SecondaryDatasetSource,
    config: AddCasesConfig,
  ): Promise<TransformCommandResponse> {
    return callCommand<TransformCommandResponse>("data_merge_add_cases", { secondary, config });
  },

  async dataMergeAddVariables(
    secondary: SecondaryDatasetSource,
    config: AddVariablesConfig,
  ): Promise<TransformCommandResponse> {
    return callCommand<TransformCommandResponse>("data_merge_add_variables", { secondary, config });
  },

  async dataRestructureWideToLong(config: WideToLongConfig): Promise<TransformCommandResponse> {
    return callCommand<TransformCommandResponse>("data_restructure_wide_to_long", { config });
  },

  async dataRestructureLongToWide(config: LongToWideConfig): Promise<TransformCommandResponse> {
    return callCommand<TransformCommandResponse>("data_restructure_long_to_wide", { config });
  },

  async dataAggregate(config: AggregateConfig): Promise<TransformCommandResponse> {
    return callCommand<TransformCommandResponse>("data_aggregate", { config });
  },

  async dataSplitFile(
    config: SplitFileConfig,
    sortByGroupingVars: boolean,
  ): Promise<TransformCommandResponse> {
    return callCommand<TransformCommandResponse>("data_split_file", {
      config,
      sortByGroupingVars,
    });
  },

  async dataSelectCases(config: SelectCasesConfig): Promise<TransformCommandResponse> {
    return callCommand<TransformCommandResponse>("data_select_cases", { config });
  },

  async dataWeightCases(weightVar: string | null): Promise<TransformCommandResponse> {
    return callCommand<TransformCommandResponse>("data_weight_cases", { weightVar });
  },

  async dataIdentifyDuplicates(config: DuplicateCasesConfig): Promise<TransformCommandResponse> {
    return callCommand<TransformCommandResponse>("data_identify_duplicates", { config });
  },

  async dataIdentifyUnusual(config: UnusualCasesConfig): Promise<TransformCommandResponse> {
    return callCommand<TransformCommandResponse>("data_identify_unusual", { config });
  },

  async dataValidate(config: DataValidationConfig): Promise<ValidationCommandResponse> {
    return callCommand<ValidationCommandResponse>("data_validate", { config });
  },

  async dataAutomatedPrep(config: AdpConfig): Promise<AdpCommandResponse> {
    return callCommand<AdpCommandResponse>("data_automated_prep", { config });
  },

  async inspectFile(path: string): Promise<FileInspection> {
    return callCommand<FileInspection>("inspect_file", { path });
  },

  async listExcelSheets(path: string): Promise<ExcelSheetInfo[]> {
    return callCommand<ExcelSheetInfo[]>("list_excel_sheets", { path });
  },

  async openDatasetFile(path: string, options?: OpenFileRequest): Promise<DatasetSummary> {
    return callCommand<DatasetSummary>("open_dataset_file", { path, options: options ?? null });
  },

  async saveDatasetFile(path?: string | null, options?: SaveFileRequest): Promise<DatasetSummary> {
    return callCommand<DatasetSummary>("save_dataset_file", {
      path: path ?? null,
      options: options ?? null,
    });
  },

  async openWindow(kind: WindowKind): Promise<WindowInfo> {
    if (!isTauriRuntime()) {
      const url =
        kind === "output_viewer"
          ? "?window=output"
          : kind === "syntax_editor"
            ? "?window=syntax"
            : "?window=data";
      window.open(url, `statnova-${kind}`, "width=1050,height=740");
      return { label: kind, kind, title: kind, focused: true };
    }
    return callCommand<WindowInfo>("open_window", { kind });
  },

  async focusWindow(label: string): Promise<WindowInfo> {
    if (!isTauriRuntime()) {
      return { label, kind: "data_editor", title: label, focused: true };
    }
    return callCommand<WindowInfo>("focus_window", { label });
  },

  async listWindows(): Promise<WindowInfo[]> {
    if (!isTauriRuntime()) return mockState.open_windows;
    return callCommand<WindowInfo[]>("list_windows");
  },

  async exitApp(): Promise<void> {
    if (isTauriRuntime()) {
      await callCommand<void>("exit_app");
    }
  },

  async getUiPrefs(): Promise<UiPreferences> {
    if (!isTauriRuntime()) return structuredClone(mockState.ui_prefs);
    return callCommand<UiPreferences>("get_ui_prefs");
  },

  async updateUiPrefs(patch: UiPreferencesPatch): Promise<UiPreferences> {
    if (!isTauriRuntime()) {
      mockState.ui_prefs = { ...mockState.ui_prefs, ...patch };
      return structuredClone(mockState.ui_prefs);
    }
    return callCommand<UiPreferences>("update_ui_prefs", { patch });
  },

  async toggleValueLabels(): Promise<UiPreferences> {
    if (!isTauriRuntime()) {
      mockState.ui_prefs.show_value_labels = !mockState.ui_prefs.show_value_labels;
      return structuredClone(mockState.ui_prefs);
    }
    return callCommand<UiPreferences>("toggle_value_labels");
  },

  async getRecentFiles(): Promise<RecentFileEntry[]> {
    if (!isTauriRuntime()) return mockState.recent_files;
    return callCommand<RecentFileEntry[]>("get_recent_files");
  },

  // Native File Dialogs
  async pickOpenDataFile(filters?: { name: string; extensions: string[] }[]): Promise<string | null> {
    if (!isTauriRuntime()) return null;
    const picked = await dialogOpen({
      multiple: false,
      directory: false,
      filters: filters ?? [
        {
          name: "All Supported Data Files",
          extensions: [
            "sav",
            "zsav",
            "por",
            "snv",
            "xlsx",
            "xls",
            "ods",
            "csv",
            "tsv",
            "txt",
            "dta",
            "sas7bdat",
            "parquet",
            "json",
            "ndjson",
            "jsonl",
          ],
        },
        { name: "IBM SPSS Statistics", extensions: ["sav", "zsav", "por"] },
        { name: "StatNova Project", extensions: ["snv"] },
        { name: "Excel / OpenDocument", extensions: ["xlsx", "xls", "ods"] },
        { name: "CSV / Delimited Text", extensions: ["csv", "tsv", "txt"] },
        { name: "Stata / SAS", extensions: ["dta", "sas7bdat"] },
        { name: "Parquet / JSON", extensions: ["parquet", "json", "ndjson", "jsonl"] },
      ],
    });
    return typeof picked === "string" ? picked : null;
  },

  async pickSaveDataFile(
    defaultPath?: string,
    filters?: { name: string; extensions: string[] }[],
  ): Promise<string | null> {
    if (!isTauriRuntime()) return null;
    const picked = await dialogSave({
      defaultPath,
      filters: filters ?? [
        { name: "IBM SPSS Statistics (*.sav)", extensions: ["sav"] },
        { name: "Compressed SPSS (*.zsav)", extensions: ["zsav"] },
        { name: "StatNova Project (*.snv)", extensions: ["snv"] },
        { name: "SPSS Portable (*.por)", extensions: ["por"] },
        { name: "Excel Workbook (*.xlsx)", extensions: ["xlsx"] },
        { name: "CSV (*.csv)", extensions: ["csv"] },
        { name: "Stata (*.dta)", extensions: ["dta"] },
        { name: "Apache Parquet (*.parquet)", extensions: ["parquet"] },
        { name: "JSON (*.json)", extensions: ["json"] },
      ],
    });
    return picked ?? null;
  },

  // Stage 6: Syntax Editor, Output Log, Python/R Bridge & Production Facility
  async getSyntaxState(): Promise<SyntaxDocument> {
    if (!isTauriRuntime()) {
      return {
        id: "mock-syntax-1",
        title: "Syntax1",
        file_path: null,
        content: "* StatNova Syntax Editor.\n\n",
        is_modified: false,
      };
    }
    return callCommand<SyntaxDocument>("get_syntax_state");
  },

  async updateSyntaxContent(content: string): Promise<SyntaxDocument> {
    if (!isTauriRuntime()) {
      return {
        id: "mock-syntax-1",
        title: "Syntax1",
        file_path: null,
        content,
        is_modified: true,
      };
    }
    return callCommand<SyntaxDocument>("update_syntax_content", { content });
  },

  async newSyntaxDocument(): Promise<SyntaxDocument> {
    if (!isTauriRuntime()) {
      return {
        id: "mock-syntax-new",
        title: "Syntax2",
        file_path: null,
        content: "* StatNova SPSS Syntax Editor.\n\n",
        is_modified: false,
      };
    }
    return callCommand<SyntaxDocument>("new_syntax_document");
  },

  async openSyntaxFile(path: string): Promise<SyntaxDocument> {
    return callCommand<SyntaxDocument>("open_syntax_file", { path });
  },

  async saveSyntaxFile(path: string, content?: string): Promise<SyntaxDocument> {
    return callCommand<SyntaxDocument>("save_syntax_file", {
      path,
      content: content ?? null,
    });
  },

  async validateSyntax(source: string): Promise<SyntaxValidationResponse> {
    if (!isTauriRuntime()) {
      return { diagnostics: [], outline: [] };
    }
    return callCommand<SyntaxValidationResponse>("validate_syntax", { source });
  },

  async extractCurrentCommand(
    source: string,
    line1Based: number,
  ): Promise<ExtractedCommandResponse | null> {
    if (!isTauriRuntime()) return null;
    return callCommand<ExtractedCommandResponse | null>("extract_current_command", {
      source,
      line1Based,
    });
  },

  async pasteSyntaxToEditor(snippet: string): Promise<PasteSyntaxResponse> {
    if (!isTauriRuntime()) {
      return {
        document: {
          id: "mock-syntax-1",
          title: "Syntax1",
          file_path: null,
          content: snippet,
          is_modified: true,
        },
        snippet,
        inserted_from_line: 1,
        inserted_to_line: snippet.split("\n").length,
      };
    }
    return callCommand<PasteSyntaxResponse>("paste_syntax_to_editor", { snippet });
  },

  async generateAndPasteSyntax(request: Record<string, unknown>): Promise<PasteSyntaxResponse> {
    return callCommand<PasteSyntaxResponse>("generate_and_paste_syntax", { request });
  },

  async runSyntax(source: string): Promise<ExecutionResult> {
    return callCommand<ExecutionResult>("run_syntax", { source });
  },

  async getOutputLog(): Promise<ProcedureOutput[]> {
    if (!isTauriRuntime()) return [];
    return callCommand<ProcedureOutput[]>("get_output_log");
  },

  async clearOutputLog(): Promise<void> {
    if (!isTauriRuntime()) return;
    return callCommand<void>("clear_output_log");
  },

  async detectScriptRuntimes(overrideConfig?: ScriptBridgeConfig): Promise<RuntimeStatusReport> {
    if (!isTauriRuntime()) {
      return {
        enabled: true,
        python3: { available: false, resolved_path: null, version: null, detail: "Browser dev mode" },
        r: { available: false, resolved_path: null, version: null, detail: "Browser dev mode" },
      };
    }
    return callCommand<RuntimeStatusReport>("detect_script_runtimes_cmd", {
      overrideConfig: overrideConfig ?? null,
    });
  },

  async getScriptBridgeConfig(): Promise<ScriptBridgeConfig> {
    if (!isTauriRuntime()) {
      return { enabled: true, python_path: null, rscript_path: null, timeout_secs: 60 };
    }
    return callCommand<ScriptBridgeConfig>("get_script_bridge_config");
  },

  async updateScriptBridgeConfig(config: ScriptBridgeConfig): Promise<ScriptBridgeConfig> {
    if (!isTauriRuntime()) return config;
    return callCommand<ScriptBridgeConfig>("update_script_bridge_config", { config });
  },

  async loadProductionJobFile(path: string): Promise<ProductionJobSpec> {
    return callCommand<ProductionJobSpec>("load_production_job_file", { path });
  },

  async saveProductionJobFile(spec: ProductionJobSpec, path: string): Promise<void> {
    return callCommand<void>("save_production_job_file", { spec, path });
  },

  async runProductionJobUi(spec: ProductionJobSpec): Promise<ProductionJobReport> {
    return callCommand<ProductionJobReport>("run_production_job_ui", { spec });
  },

  async pickOpenSyntaxFile(): Promise<string | null> {
    if (!isTauriRuntime()) return null;
    const picked = await dialogOpen({
      multiple: false,
      directory: false,
      filters: [{ name: "SPSS Syntax (*.sps)", extensions: ["sps", "txt"] }],
    });
    return typeof picked === "string" ? picked : null;
  },

  async pickSaveSyntaxFile(defaultPath?: string): Promise<string | null> {
    if (!isTauriRuntime()) return null;
    const picked = await dialogSave({
      defaultPath: defaultPath ?? "Syntax1.sps",
      filters: [{ name: "SPSS Syntax (*.sps)", extensions: ["sps"] }],
    });
    return picked ?? null;
  },

  async pickOpenProductionJobFile(): Promise<string | null> {
    if (!isTauriRuntime()) return null;
    const picked = await dialogOpen({
      multiple: false,
      directory: false,
      filters: [{ name: "StatNova Production Job (*.spj)", extensions: ["spj", "json"] }],
    });
    return typeof picked === "string" ? picked : null;
  },

  async pickSaveProductionJobFile(defaultPath?: string): Promise<string | null> {
    if (!isTauriRuntime()) return null;
    const picked = await dialogSave({
      defaultPath: defaultPath ?? "job.spj",
      filters: [{ name: "StatNova Production Job (*.spj)", extensions: ["spj"] }],
    });
    return picked ?? null;
  },

  async pickSaveReportFile(defaultPath?: string): Promise<string | null> {
    if (!isTauriRuntime()) return null;
    const picked = await dialogSave({
      defaultPath: defaultPath ?? "report.html",
      filters: [
        { name: "HTML Report (*.html)", extensions: ["html"] },
        { name: "JSON Report (*.json)", extensions: ["json"] },
        { name: "Plain Text Report (*.txt)", extensions: ["txt"] },
      ],
    });
    return picked ?? null;
  },

  // Stage 7: Output Viewer, Pivot Table Editor, Workbook Mode, Multi-Format Export & OMS
  async getOutputDocument(): Promise<OutputDocumentSnapshot> {
    if (!isTauriRuntime()) {
      const now = new Date().toISOString();
      return {
        active_document: {
          id: "mock-out-1",
          title: "Output1",
          file_path: null,
          created_at: now,
          modified_at: now,
          is_modified: false,
          default_table_style: "apa_style",
          nodes: [],
        },
        open_documents: [],
        can_undo: false,
        can_redo: false,
        undo_label: null,
        redo_label: null,
        oms_rule_count: 0,
      };
    }
    return callCommand<OutputDocumentSnapshot>("get_output_document");
  },

  async newOutputDocument(): Promise<OutputDocumentSnapshot> {
    return callCommand<OutputDocumentSnapshot>("new_output_document");
  },

  async setActiveOutputDocument(docId: string): Promise<OutputDocumentSnapshot> {
    return callCommand<OutputDocumentSnapshot>("set_active_output_document", { docId });
  },

  async openOutputFile(path: string): Promise<OutputDocumentSnapshot> {
    return callCommand<OutputDocumentSnapshot>("open_output_file", { path });
  },

  async saveOutputFile(path: string): Promise<OutputDocumentSnapshot> {
    return callCommand<OutputDocumentSnapshot>("save_output_file", { path });
  },

  async loadSampleOutputDocument(): Promise<OutputDocumentSnapshot> {
    return callCommand<OutputDocumentSnapshot>("load_sample_output_document");
  },

  async deleteOutputNodes(nodeIds: string[]): Promise<OutputDocumentSnapshot> {
    return callCommand<OutputDocumentSnapshot>("delete_output_nodes", { nodeIds });
  },

  async setOutputNodeVisibility(nodeId: string, visible: boolean): Promise<OutputDocumentSnapshot> {
    return callCommand<OutputDocumentSnapshot>("set_output_node_visibility", { nodeId, visible });
  },

  async renameOutputNode(nodeId: string, label: string): Promise<OutputDocumentSnapshot> {
    return callCommand<OutputDocumentSnapshot>("rename_output_node", { nodeId, label });
  },

  async moveOutputNode(nodeId: string, direction: MoveDirection): Promise<OutputDocumentSnapshot> {
    return callCommand<OutputDocumentSnapshot>("move_output_node", { nodeId, direction });
  },

  async undoOutputEdit(): Promise<OutputDocumentSnapshot> {
    return callCommand<OutputDocumentSnapshot>("undo_output_edit");
  },

  async redoOutputEdit(): Promise<OutputDocumentSnapshot> {
    return callCommand<OutputDocumentSnapshot>("redo_output_edit");
  },

  async renderPivotTable(
    nodeId: string,
    activeLayers: number[],
    showFootnotes = true,
    hideEmptyRows = false,
  ): Promise<RenderedPivotGrid> {
    return callCommand<RenderedPivotGrid>("render_pivot_table", {
      nodeId,
      activeLayers,
      showFootnotes,
      hideEmptyRows,
    });
  },

  async applyPivotAction(nodeId: string, action: PivotAction): Promise<OutputDocumentSnapshot> {
    return callCommand<OutputDocumentSnapshot>("apply_pivot_action", { nodeId, action });
  },

  async getPivotClipboardPayload(
    nodeId: string,
    activeLayers: number[],
  ): Promise<ClipboardPayload> {
    return callCommand<ClipboardPayload>("get_pivot_clipboard_payload", {
      nodeId,
      activeLayers,
    });
  },

  async addWorkbookCell(
    kind: "note" | "syntax",
    content: string,
    atIndex?: number | null,
  ): Promise<OutputDocumentSnapshot> {
    return callCommand<OutputDocumentSnapshot>("add_workbook_cell", {
      kind,
      content,
      atIndex: atIndex ?? null,
    });
  },

  async updateWorkbookCell(nodeId: string, content: string): Promise<OutputDocumentSnapshot> {
    return callCommand<OutputDocumentSnapshot>("update_workbook_cell", { nodeId, content });
  },

  async runWorkbookSyntaxCell(nodeId: string): Promise<WorkbookRunResponse> {
    return callCommand<WorkbookRunResponse>("run_workbook_syntax_cell", { nodeId });
  },

  async exportOutputDocument(
    path: string,
    format: ExportFormat,
    options: ExportOptions,
  ): Promise<ExportSummary> {
    return callCommand<ExportSummary>("export_output_document", { path, format, options });
  },

  async omsListRules(): Promise<OmsRuleView[]> {
    if (!isTauriRuntime()) return [];
    return callCommand<OmsRuleView[]>("oms_list_rules");
  },

  async omsUpsertRule(rule: OmsRule): Promise<OmsRuleView[]> {
    return callCommand<OmsRuleView[]>("oms_upsert_rule", { rule });
  },

  async omsDeleteRule(ruleId: string): Promise<OmsRuleView[]> {
    return callCommand<OmsRuleView[]>("oms_delete_rule", { ruleId });
  },

  async omsFlushAll(): Promise<OmsFlushReport[]> {
    return callCommand<OmsFlushReport[]>("oms_flush_all");
  },

  // -------------------------------------------------------------------------
  // Stage 8: Statistical Procedures (`stat-base`) & Multiple Response Sets
  // -------------------------------------------------------------------------

  async listRegisteredProcedures(): Promise<ProcedureMetadata[]> {
    if (!isTauriRuntime()) return [];
    return callCommand<ProcedureMetadata[]>("list_registered_procedures");
  },

  async runStatisticalProcedure(
    procedureId: string,
    params: ProcedureParams,
    missingHandling?: MissingValueHandling,
    confidenceLevel?: number,
  ): Promise<ProcedureExecutionResponse> {
    return callCommand<ProcedureExecutionResponse>("run_statistical_procedure", {
      procedureId,
      params,
      missingHandling: missingHandling ?? null,
      confidenceLevel: confidenceLevel ?? null,
    });
  },

  async pasteProcedureSyntax(
    procedureId: string,
    params: ProcedureParams,
  ): Promise<PasteSyntaxResponse> {
    return callCommand<PasteSyntaxResponse>("paste_procedure_syntax", {
      procedureId,
      params,
    });
  },

  async listMultipleResponseSets(): Promise<MultipleResponseSet[]> {
    if (!isTauriRuntime()) return [];
    return callCommand<MultipleResponseSet[]>("list_multiple_response_sets");
  },

  async defineMultipleResponseSet(set: MultipleResponseSet): Promise<MultipleResponseSet[]> {
    return callCommand<MultipleResponseSet[]>("define_multiple_response_set", { set });
  },

  async deleteMultipleResponseSet(name: string): Promise<MultipleResponseSet[]> {
    return callCommand<MultipleResponseSet[]>("delete_multiple_response_set", { name });
  },

  async pickOpenOutputFile(): Promise<string | null> {
    if (!isTauriRuntime()) return null;
    const picked = await dialogOpen({
      multiple: false,
      directory: false,
      filters: [{ name: "StatNova Output (*.snvo)", extensions: ["snvo"] }],
    });
    return typeof picked === "string" ? picked : null;
  },

  async pickSaveOutputFile(defaultPath?: string): Promise<string | null> {
    if (!isTauriRuntime()) return null;
    const picked = await dialogSave({
      defaultPath: defaultPath ?? "Output1.snvo",
      filters: [{ name: "StatNova Output (*.snvo)", extensions: ["snvo"] }],
    });
    return picked ?? null;
  },

  async pickExportOutputFile(format: ExportFormat, defaultStem = "StatNova_Output"): Promise<string | null> {
    if (!isTauriRuntime()) return null;
    const filterMap: Record<ExportFormat, { name: string; ext: string }> = {
      docx: { name: "Microsoft Word (*.docx)", ext: "docx" },
      xlsx: { name: "Microsoft Excel (*.xlsx)", ext: "xlsx" },
      pdf: { name: "PDF Document (*.pdf)", ext: "pdf" },
      html: { name: "Rich HTML (*.html)", ext: "html" },
      latex: { name: "LaTeX Document (*.tex)", ext: "tex" },
      markdown: { name: "Markdown (*.md)", ext: "md" },
      text: { name: "Plain Text (*.txt)", ext: "txt" },
      json: { name: "JSON (*.json)", ext: "json" },
      snvo: { name: "StatNova Output (*.snvo)", ext: "snvo" },
    };
    const meta = filterMap[format];
    const picked = await dialogSave({
      defaultPath: `${defaultStem}.${meta.ext}`,
      filters: [{ name: meta.name, extensions: [meta.ext] }],
    });
    return picked ?? null;
  },

  async listSqliteTables(path: string): Promise<TableInfo[]> {
    return callCommand<TableInfo[]>("list_sqlite_tables", { path });
  },

  async importSqliteQuery(
    path: string,
    sql: string,
    datasetName?: string,
  ): Promise<DatasetSummary> {
    return callCommand<DatasetSummary>("import_sqlite_query", {
      path,
      sql,
      datasetName: datasetName ?? null,
    });
  },

  async pickOpenSqliteFile(): Promise<string | null> {
    if (!isTauriRuntime()) return null;
    const picked = await dialogOpen({
      multiple: false,
      filters: [
        { name: "SQLite Database (*.db, *.sqlite, *.sqlite3)", extensions: ["db", "sqlite", "sqlite3"] },
        { name: "All Files", extensions: ["*"] },
      ],
    });
    return typeof picked === "string" ? picked : null;
  },

  // Stage 12: Charts, Custom Dialog Builder, Extension Hub & Engine Health
  async updateChartSpec(nodeId: string, spec: ChartSpec): Promise<OutputDocumentSnapshot> {
    return callCommand<OutputDocumentSnapshot>("update_chart_spec", { nodeId, spec });
  },

  async buildChartFromDataset(request: BuildChartRequest): Promise<OutputDocumentSnapshot> {
    return callCommand<OutputDocumentSnapshot>("build_chart_from_dataset", { request });
  },

  async listCustomDialogs(): Promise<CustomDialogSpec[]> {
    return callCommand<CustomDialogSpec[]>("list_custom_dialogs");
  },

  async saveCustomDialog(dialog: CustomDialogSpec): Promise<CustomDialogSpec[]> {
    return callCommand<CustomDialogSpec[]>("save_custom_dialog", { dialog });
  },

  async deleteCustomDialog(dialogId: string): Promise<CustomDialogSpec[]> {
    return callCommand<CustomDialogSpec[]>("delete_custom_dialog", { dialogId });
  },

  async toggleCustomDialog(dialogId: string, enabled: boolean): Promise<CustomDialogSpec[]> {
    return callCommand<CustomDialogSpec[]>("toggle_custom_dialog", { dialogId, enabled });
  },

  async importCustomDialogFile(path: string): Promise<CustomDialogSpec[]> {
    return callCommand<CustomDialogSpec[]>("import_custom_dialog_file", { path });
  },

  async exportCustomDialogFile(dialogId: string, path: string): Promise<void> {
    return callCommand<void>("export_custom_dialog_file", { dialogId, path });
  },

  async runCustomDialog(
    dialogId: string,
    values: Record<string, string>,
  ): Promise<ExecutionResult> {
    return callCommand<ExecutionResult>("run_custom_dialog", { dialogId, values });
  },

  async getEngineHealth(): Promise<EngineHealthReport> {
    return callCommand<EngineHealthReport>("get_engine_health");
  },

  // Stage 13: Unsaved Changes, Persistent Logs & Startup File Arguments
  async getUnsavedSummary(): Promise<UnsavedSummary> {
    return callCommand<UnsavedSummary>("get_unsaved_summary");
  },

  async registerCloseGuard(): Promise<void> {
    if (!isTauriRuntime()) return;
    return callCommand<void>("register_close_guard");
  },

  async unregisterCloseGuard(): Promise<void> {
    if (!isTauriRuntime()) return;
    return callCommand<void>("unregister_close_guard");
  },

  async cancelCloseWindow(): Promise<void> {
    if (!isTauriRuntime()) return;
    return callCommand<void>("cancel_close_window");
  },

  async confirmCloseWindow(fullExit: boolean, discardUnsaved = false): Promise<void> {
    if (!isTauriRuntime()) return;
    return callCommand<void>("confirm_close_window", { fullExit, discardUnsaved });
  },

  async forceProcessExit(code = 0): Promise<void> {
    if (!isTauriRuntime()) return;
    await invoke<void>("plugin:process|exit", { code });
  },

  async consumeStartupFiles(): Promise<StartupConsumeReport> {
    return callCommand<StartupConsumeReport>("consume_startup_files");
  },

  async getLogInfo(): Promise<LogInfo> {
    return callCommand<LogInfo>("get_log_info");
  },

  async openLogDirectory(): Promise<void> {
    return callCommand<void>("open_log_directory");
  },

  // Event listeners
  async subscribeEvents(handlers: {
    onDatasetChanged: (snap: ActiveSessionSnapshot) => void;
    onPrefsChanged: (prefs: UiPreferences) => void;
    onWindowsChanged: (windows: WindowInfo[]) => void;
    onStatusMessage: (payload: StatusMessagePayload) => void;
    onDataMutated?: (payload: DataMutatedPayload) => void;
    onSyntaxChanged?: (doc: SyntaxDocument) => void;
    onSyntaxPasted?: (payload: SyntaxPastedPayload) => void;
    onOutputAppended?: (outputs: ProcedureOutput[]) => void;
    onOutputChanged?: (snapshot: OutputDocumentSnapshot) => void;
  }): Promise<UnlistenFn[]> {
    if (!isTauriRuntime()) return [];
    const listeners: Promise<UnlistenFn>[] = [
      listen<ActiveSessionSnapshot>(EVENT_DATASET_CHANGED, (e) => handlers.onDatasetChanged(e.payload)),
      listen<UiPreferences>(EVENT_PREFS_CHANGED, (e) => handlers.onPrefsChanged(e.payload)),
      listen<WindowInfo[]>(EVENT_WINDOWS_CHANGED, (e) => handlers.onWindowsChanged(e.payload)),
      listen<StatusMessagePayload>(EVENT_STATUS_MESSAGE, (e) => handlers.onStatusMessage(e.payload)),
    ];
    if (handlers.onDataMutated) {
      const cb = handlers.onDataMutated;
      listeners.push(listen<DataMutatedPayload>(EVENT_DATA_MUTATED, (e) => cb(e.payload)));
    }
    if (handlers.onSyntaxChanged) {
      const cb = handlers.onSyntaxChanged;
      listeners.push(listen<SyntaxDocument>(EVENT_SYNTAX_CHANGED, (e) => cb(e.payload)));
    }
    if (handlers.onSyntaxPasted) {
      const cb = handlers.onSyntaxPasted;
      listeners.push(listen<SyntaxPastedPayload>(EVENT_SYNTAX_PASTED, (e) => cb(e.payload)));
    }
    if (handlers.onOutputAppended) {
      const cb = handlers.onOutputAppended;
      listeners.push(listen<ProcedureOutput[]>(EVENT_OUTPUT_APPENDED, (e) => cb(e.payload)));
    }
    if (handlers.onOutputChanged) {
      const cb = handlers.onOutputChanged;
      listeners.push(listen<OutputDocumentSnapshot>(EVENT_OUTPUT_CHANGED, (e) => cb(e.payload)));
    }
    return Promise.all(listeners);
  },
};
