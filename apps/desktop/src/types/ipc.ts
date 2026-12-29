export interface SerializedStatError {
  code: string;
  message: string;
  details: unknown | null;
}

export type SplitFileConfig =
  | { mode: "off" }
  | { mode: "compare_groups"; variables: string[] }
  | { mode: "organize_output_by_groups"; variables: string[] };

export interface DatasetSummary {
  id: string;
  name: string;
  file_path: string | null;
  row_count: number;
  var_count: number;
  weight_variable: string | null;
  filter_variable: string | null;
  split_file: SplitFileConfig;
  is_modified: boolean;
}

export type ValueKey =
  | { type: "numeric"; value: number }
  | { type: "string"; value: string };

export type CellDisplayValue =
  | {
      kind: "numeric";
      raw: number;
      formatted: string;
      is_user_missing: boolean;
    }
  | {
      kind: "string";
      raw: string;
      formatted: string;
      is_user_missing: boolean;
    }
  | {
      kind: "labeled";
      raw: ValueKey;
      label: string;
      is_user_missing: boolean;
    }
  | { kind: "system_missing" };

export interface DatasetPage {
  total_rows: number;
  total_cols: number;
  offset: number;
  limit: number;
  columns: string[];
  rows: CellDisplayValue[][];
}

export interface ValueLabelEntry {
  key: ValueKey;
  label: string;
}

export type VariableType =
  | { kind: "numeric" }
  | { kind: "comma" }
  | { kind: "dot" }
  | { kind: "scientific" }
  | { kind: "date"; format: string }
  | { kind: "dollar" }
  | { kind: "custom_currency"; id: number }
  | { kind: "string"; max_bytes: number }
  | { kind: "restricted_numeric" };

export type MissingValues =
  | { kind: "none" }
  | { kind: "discrete_numeric"; value: number[] }
  | { kind: "discrete_string"; value: string[] }
  | {
      kind: "range_numeric";
      value: { low: number | null; high: number | null; discrete: number | null };
    };

export type Alignment = "left" | "right" | "center";
export type MeasureLevel = "nominal" | "ordinal" | "scale" | "unknown";
export type VariableRole = "input" | "target" | "both" | "none" | "partition" | "split";

export interface VariableMetadata {
  name: string;
  var_type: VariableType;
  width: number;
  decimals: number;
  label: string | null;
  value_labels: ValueLabelEntry[];
  missing_values: MissingValues;
  columns: number;
  align: Alignment;
  measure: MeasureLevel;
  role: VariableRole;
  custom_attributes: Record<string, string>;
}

export type FileFormat =
  | "sav"
  | "zsav"
  | "por"
  | "csv"
  | "tsv"
  | "xlsx"
  | "xls"
  | "ods"
  | "parquet"
  | "json"
  | "nd_json"
  | "dta"
  | "sas7bdat"
  | "stat_nova_project";

export type SavCompression = "none" | "bytecode" | "zlib";

export interface ExcelSheetInfo {
  name: string;
  row_count: number;
  col_count: number;
}

export interface FileInspection {
  format: FileFormat;
  size_bytes: number;
  sheets: ExcelSheetInfo[] | null;
  summary: string | null;
}

export interface TableInfo {
  schema: string | null;
  name: string;
  table_type: string;
}

export type AppTheme = "classic_light" | "modern_dark";
export type OutputViewMode = "classic_viewer" | "workbook_mode";

export interface UiPreferences {
  show_value_labels: boolean;
  show_gridlines: boolean;
  theme: AppTheme;
  output_mode: OutputViewMode;
  show_toolbar: boolean;
  show_status_bar: boolean;
}

export interface UiPreferencesPatch {
  show_value_labels?: boolean;
  show_gridlines?: boolean;
  theme?: AppTheme;
  output_mode?: OutputViewMode;
  show_toolbar?: boolean;
  show_status_bar?: boolean;
}

export interface RecentFileEntry {
  path: string;
  file_name: string;
  format: FileFormat;
  opened_at: string;
}

export type WindowKind = "data_editor" | "output_viewer" | "syntax_editor";

export interface WindowInfo {
  label: string;
  kind: WindowKind;
  title: string;
  focused: boolean;
}

export interface ActiveSessionSnapshot {
  active_dataset: DatasetSummary | null;
  open_datasets: DatasetSummary[];
  ui_prefs: UiPreferences;
  recent_files: RecentFileEntry[];
  status_message: string;
  open_windows: WindowInfo[];
  can_undo: boolean;
  can_redo: boolean;
  undo_label: string | null;
  redo_label: string | null;
  data_version: number;
}

export interface OpenFileRequest {
  format?: FileFormat;
  sheet?: string;
  cell_range?: string;
  has_header?: boolean;
  delimiter?: string;
  decimal_comma?: boolean;
  encoding?: string;
}

export interface SaveFileRequest {
  format?: FileFormat;
  sav_compression?: SavCompression;
  write_value_labels?: boolean;
  include_variable_view_sheet?: boolean;
  decimal_comma?: boolean;
  apply_filter?: boolean;
}

export interface StatusMessagePayload {
  message: string;
  level: "info" | "warning" | "error";
}

export interface DataMutatedPayload {
  dataset_id: string;
  version: number;
}

export interface FindOptions {
  query: string;
  column: string | null;
  match_case: boolean;
  match_entire_cell: boolean;
  search_value_labels: boolean;
  search_backwards: boolean;
}

export interface FindMatch {
  row_index: number;
  col_index: number;
  var_name: string;
  matched_text: string;
}

export interface BulkPasteResult {
  rows_affected: number;
  cols_affected: number;
  new_rows_added: number;
  new_vars_added: string[];
  errors: string[];
}

export interface BulkPasteResponse {
  result: BulkPasteResult;
  snapshot: ActiveSessionSnapshot;
}

export interface ReplaceResponse {
  replaced_count: number;
  next_match: FindMatch | null;
  snapshot: ActiveSessionSnapshot;
}

// ---------------------------------------------------------------------------
// Stage 5: Data & Transform DTOs
// ---------------------------------------------------------------------------

export interface TransformReport {
  operation: string;
  summary: string;
  created_variables: string[];
  modified_variables: string[];
  cases_affected: number;
  warnings: string[];
  details: unknown | null;
}

export interface TransformCommandResponse {
  snapshot: ActiveSessionSnapshot;
  report: TransformReport;
}

export interface ExpressionValidationResponse {
  valid: boolean;
  referenced_variables: string[];
  error: string | null;
}

export interface ComputeConfig {
  target_variable: string;
  target_label: string | null;
  target_type: VariableType | null;
  expression: string;
  if_condition: string | null;
  random_seed: number | null;
}

export type CountCriterion =
  | { kind: "exact"; value: ValueKey }
  | { kind: "range"; low: number; high: number }
  | { kind: "lo_thru"; high: number }
  | { kind: "thru_hi"; low: number }
  | { kind: "sys_mis" }
  | { kind: "missing" };

export interface CountValuesConfig {
  target_variable: string;
  target_label: string | null;
  source_variables: string[];
  criteria: CountCriterion[];
  if_condition: string | null;
}

export type ShiftDirection =
  | { kind: "lag"; steps: number }
  | { kind: "lead"; steps: number };

export interface ShiftValuesConfig {
  source_variable: string;
  target_variable: string;
  direction: ShiftDirection;
  target_label: string | null;
}

export type ReplaceMissingMethod =
  | { kind: "series_mean" }
  | { kind: "mean_of_nearby_points"; span: number | null }
  | { kind: "median_of_nearby_points"; span: number | null }
  | { kind: "linear_interpolation" }
  | { kind: "linear_trend_at_point" };

export interface ReplaceMissingEntry {
  source_variable: string;
  target_variable: string | null;
  method: ReplaceMissingMethod;
}

export interface ReplaceMissingConfig {
  entries: ReplaceMissingEntry[];
}

export type OldValueSpec =
  | { kind: "value"; value: ValueKey }
  | { kind: "system_missing" }
  | { kind: "system_or_user_missing" }
  | { kind: "range"; low: number; high: number }
  | { kind: "lowest_thru"; high: number }
  | { kind: "thru_highest"; low: number }
  | { kind: "else" };

export type NewValueSpec =
  | { kind: "value"; value: ValueKey }
  | { kind: "system_missing" }
  | { kind: "copy_old_value" };

export interface RecodeRule {
  old: OldValueSpec;
  new: NewValueSpec;
}

export interface RecodeSameConfig {
  variables: string[];
  rules: RecodeRule[];
  if_condition: string | null;
}

export interface RecodeDiffMapping {
  source_variable: string;
  target_variable: string;
  target_label: string | null;
}

export interface RecodeDifferentConfig {
  mappings: RecodeDiffMapping[];
  rules: RecodeRule[];
  output_type: VariableType | null;
  if_condition: string | null;
}

export type AutoRecodeOrder = "ascending" | "descending";

export interface AutoRecodeMapping {
  source_variable: string;
  target_variable: string;
}

export interface AutoRecodeConfig {
  mappings: AutoRecodeMapping[];
  order: AutoRecodeOrder;
  treat_blank_string_as_missing: boolean;
  same_scheme_for_all_vars: boolean;
}

export interface DummyVarsConfig {
  variables: string[];
  root_names: string[];
  drop_first_reference: boolean;
}

export type BinningMethod =
  | { kind: "custom_cutpoints"; cutpoints: number[] }
  | { kind: "equal_width"; num_bins: number }
  | { kind: "equal_percentiles"; num_bins: number }
  | { kind: "mean_and_std_dev"; sd_multiples: number[] };

export type UpperEndpointMode = "upper_included" | "upper_excluded";

export interface VisualBinningConfig {
  source_variable: string;
  target_variable: string;
  target_label: string | null;
  method: BinningMethod;
  upper_endpoint: UpperEndpointMode;
  reverse_order: boolean;
}

export interface OptimalBinningConfig {
  source_variable: string;
  guide_variable: string;
  target_variable: string;
  target_label: string | null;
  min_bin_size: number;
  max_bins: number;
}

export type RankDirection = "smallest_to_largest" | "largest_to_smallest";
export type TieMethod = "mean" | "low" | "high" | "sequential";
export type ProportionFormula = "blom" | "tukey" | "rankit" | "van_der_waerden";

export type RankScoreType =
  | { kind: "rank" }
  | { kind: "savage" }
  | { kind: "fractional_rank" }
  | { kind: "fractional_rank_percent" }
  | { kind: "sum_of_case_weights" }
  | { kind: "ntiles"; groups: number }
  | { kind: "proportion_estimate"; formula: ProportionFormula }
  | { kind: "normal_scores"; formula: ProportionFormula };

export interface RankCasesConfig {
  variables: string[];
  by_variables: string[];
  direction: RankDirection;
  ties: TieMethod;
  score_types: RankScoreType[];
}

export interface SortKey {
  variable: string;
  descending: boolean;
}

export type SortVariableBy =
  | "name"
  | "type"
  | "width"
  | "decimals"
  | "label"
  | "values"
  | "missing"
  | "columns"
  | "align"
  | "measure"
  | "role";

export interface TransposeConfig {
  variables: string[];
  name_variable: string | null;
  new_dataset_name: string | null;
}

export type SecondaryDatasetSource =
  | { kind: "open_dataset"; dataset_id: string }
  | { kind: "external_file"; path: string };

export interface AddCasesConfig {
  include_unpaired: boolean;
  source_indicator_var: string | null;
  new_dataset_name: string | null;
}

export type MergeJoinMode =
  | "non_keyed"
  | "one_to_one"
  | "one_to_many_primary_table"
  | "many_to_one_secondary_table";

export interface AddVariablesConfig {
  mode: MergeJoinMode;
  key_variables: string[];
  keep_primary_on_conflict: boolean;
  conflict_suffix: string | null;
  new_dataset_name: string | null;
}

export interface WideToLongGroup {
  target_variable: string;
  source_variables: string[];
}

export interface WideToLongConfig {
  id_variable: string | null;
  fixed_variables: string[];
  groups: WideToLongGroup[];
  index_variable: string;
  use_source_var_names_as_index: boolean;
  drop_empty_rows: boolean;
  new_dataset_name: string | null;
}

export interface LongToWideConfig {
  id_variables: string[];
  index_variable: string;
  value_variables: string[];
  new_dataset_name: string | null;
}

export type AggregateFunc =
  | { kind: "mean" }
  | { kind: "median" }
  | { kind: "sum" }
  | { kind: "std_dev" }
  | { kind: "min" }
  | { kind: "max" }
  | { kind: "first" }
  | { kind: "last" }
  | { kind: "valid_n" }
  | { kind: "missing_n" }
  | { kind: "total_n" }
  | { kind: "pct_above"; value: number }
  | { kind: "pct_below"; value: number }
  | { kind: "pct_inside"; low: number; high: number };

export interface AggregateSpec {
  source_variable: string;
  target_variable: string;
  func: AggregateFunc;
  target_label: string | null;
}

export type AggregateOutputMode =
  | { mode: "add_to_active_dataset" }
  | { mode: "create_new_dataset"; name: string };

export interface AggregateConfig {
  break_variables: string[];
  aggregations: AggregateSpec[];
  output_mode: AggregateOutputMode;
}

export type SelectionMethod =
  | { kind: "all_cases" }
  | { kind: "if_condition"; expression: string }
  | { kind: "random_percent"; percent: number; seed: number | null }
  | { kind: "random_exact"; count: number; from_first: number; seed: number | null }
  | { kind: "case_range"; start_1based: number; end_1based: number }
  | { kind: "use_filter_variable"; variable: string };

export type UnselectedBehavior =
  | { mode: "filter_out" }
  | { mode: "delete_unselected" }
  | { mode: "copy_to_new_dataset"; name: string };

export interface SelectCasesConfig {
  method: SelectionMethod;
  output: UnselectedBehavior;
}

export interface DuplicateCasesConfig {
  match_variables: string[];
  sort_within_groups: SortKey[];
  primary_indicator_var: string;
  primary_is_last: boolean;
  match_sequence_var: string | null;
  move_duplicates_to_top: boolean;
}

export interface UnusualCasesConfig {
  variables: string[];
  max_peer_groups: number;
  anomaly_cutoff: number;
  top_percent: number | null;
  seed: number | null;
}

export type SingleVarRuleKind =
  | { kind: "numeric_range"; min: number | null; max: number | null }
  | { kind: "allowed_values"; values: ValueKey[] }
  | { kind: "disallow_missing" }
  | { kind: "max_decimals"; max_decimals: number };

export interface SingleVarRule {
  name: string;
  variable: string;
  kind: SingleVarRuleKind;
}

export interface CrossVarRule {
  name: string;
  expression: string;
}

export interface DataValidationConfig {
  id_variable: string | null;
  max_missing_pct_per_case: number | null;
  check_constant_vars: boolean;
  single_rules: SingleVarRule[];
  cross_rules: CrossVarRule[];
  add_violation_count_var: string | null;
}

export interface ValidationViolation {
  case_number: number;
  rule_name: string;
  variable: string | null;
  detail: string;
}

export interface RuleSummary {
  rule_name: string;
  violation_count: number;
}

export interface ValidationReport {
  total_cases: number;
  total_violations: number;
  cases_with_violations: number;
  rule_summaries: RuleSummary[];
  constant_variables: string[];
  violations: ValidationViolation[];
  added_indicator_variable: string | null;
}

export interface ValidationCommandResponse {
  snapshot: ActiveSessionSnapshot;
  report: ValidationReport;
}

export type OutlierAction = "trim_to_cutoff" | "set_missing" | "none";
export type ImputeNumericMethod = "mean" | "median" | "none";
export type RescaleMethod =
  | { kind: "z_score" }
  | { kind: "min_max"; min: number; max: number }
  | { kind: "none" };

export interface AdpConfig {
  variables: string[];
  max_missing_pct: number;
  drop_constant_vars: boolean;
  outlier_z_cutoff: number;
  outlier_action: OutlierAction;
  impute_numeric: ImputeNumericMethod;
  impute_nominal_mode: boolean;
  rescale: RescaleMethod;
  create_new_dataset: boolean;
  new_dataset_name: string | null;
}

export interface AdpActionEntry {
  variable: string;
  output_variable: string | null;
  role_action: string;
  missing_pct: number;
  outliers_handled: number;
  imputed_count: number;
  rescaled: string;
}

export interface AdpReport {
  summary: string;
  actions: AdpActionEntry[];
  excluded_variables: string[];
  created_variables: string[];
  new_dataset_name: string | null;
}

export interface AdpCommandResponse {
  snapshot: ActiveSessionSnapshot;
  report: AdpReport;
}

// ===========================================================================
// Stage 6: SPSS Syntax Engine, Paste, Output Log, Python/R Bridge & Production
// ===========================================================================

export interface SourceSpan {
  start_byte: number;
  end_byte: number;
  start_line: number;
  start_col: number;
  end_line: number;
  end_col: number;
}

export type DiagnosticSeverity = "error" | "warning";

export interface SyntaxDiagnostic {
  severity: DiagnosticSeverity;
  span: SourceSpan;
  code: string;
  message: string;
  hint: string | null;
}

export interface CommandOutlineEntry {
  command_name: string;
  line: number;
  preview: string;
  span: SourceSpan;
}

export interface SyntaxValidationResponse {
  diagnostics: SyntaxDiagnostic[];
  outline: CommandOutlineEntry[];
}

export interface SyntaxDocument {
  id: string;
  title: string;
  file_path: string | null;
  content: string;
  is_modified: boolean;
}

export interface SyntaxPastedPayload {
  document: SyntaxDocument;
  inserted_from_line: number;
  inserted_to_line: number;
}

export interface PasteSyntaxResponse {
  document: SyntaxDocument;
  snippet: string;
  inserted_from_line: number;
  inserted_to_line: number;
}

export interface ExtractedCommandResponse {
  span: SourceSpan;
  snippet: string;
}

export type SyntaxLogStatus = "info" | "success" | "warning" | "error";

export interface SyntaxLogEntry {
  command_name: string;
  line: number;
  status: SyntaxLogStatus;
  message: string;
  duration_ms: number;
  stdout: string | null;
  stderr: string | null;
}

export type OutputCellValue =
  | { kind: "number"; value: { value: number; decimals: number } }
  | { kind: "integer"; value: number }
  | { kind: "percent"; value: { value: number; decimals: number } }
  | { kind: "p_value"; value: number }
  | { kind: "text"; value: string }
  | { kind: "missing" }
  | { kind: "empty" };

export interface DimensionCategory {
  label: string;
  children: DimensionCategory[];
}

export interface PivotDimension {
  name: string;
  categories: DimensionCategory[];
}

export interface PivotCell {
  coords: number[];
  value: OutputCellValue;
  footnote_refs: string[];
}

export interface PivotTable {
  id: string;
  title: string;
  caption: string | null;
  style: string;
  row_dimensions: PivotDimension[];
  col_dimensions: PivotDimension[];
  layer_dimensions: PivotDimension[];
  cells: PivotCell[];
  footnotes: Record<string, string>;
}

export type ChartType =
  | "bar"
  | "line"
  | "area"
  | "pie"
  | "histogram"
  | "boxplot"
  | "scatter"
  | "scatter3_d"
  | "qq_plot"
  | "pp_plot"
  | "roc"
  | "dendrogram"
  | "scree_plot"
  | "control_chart"
  | "pareto"
  | "forest_plot"
  | "funnel_plot"
  | "kaplan_meier"
  | "acf_pacf"
  | "geo_map"
  | "custom";

export interface ChartSpec {
  id: string;
  chart_type: ChartType | string;
  title: string;
  subtitle: string | null;
  spec_json: Record<string, unknown>;
}

export type OutputItem =
  | { type: "title"; data: string }
  | { type: "notes"; data: [string, string][] }
  | { type: "pivot_table"; data: PivotTable }
  | { type: "text_block"; data: string }
  | { type: "chart"; data: ChartSpec }
  | { type: "warning"; data: string };

export interface ProcedureOutput {
  id: string;
  procedure_id: string;
  title: string;
  syntax: string | null;
  timestamp: string;
  execution_time_ms: number;
  items: OutputItem[];
  warnings: string[];
}

export interface ExecutionResult {
  statements_executed: number;
  succeeded: number;
  failed: number;
  total_duration_ms: number;
  logs: SyntaxLogEntry[];
  outputs: ProcedureOutput[];
  modified_datasets: string[];
}

export interface ScriptBridgeConfig {
  enabled: boolean;
  python_path: string | null;
  rscript_path: string | null;
  timeout_secs: number;
}

export interface RuntimeStatus {
  available: boolean;
  resolved_path: string | null;
  version: string | null;
  detail: string | null;
}

export interface RuntimeStatusReport {
  enabled: boolean;
  python3: RuntimeStatus;
  r: RuntimeStatus;
}

export type BatchOutputFormat = "json" | "text" | "html";

export interface ProductionJobSpec {
  name: string;
  description: string | null;
  script_paths: string[];
  inline_script: string | null;
  parameters: Record<string, string>;
  output_path: string | null;
  output_format: BatchOutputFormat;
  stop_on_error: boolean;
  working_dir: string | null;
}

export interface ProductionJobReport {
  job_name: string;
  scripts_run: number;
  total_statements: number;
  succeeded: number;
  failed: number;
  duration_ms: number;
  logs: SyntaxLogEntry[];
  outputs: ProcedureOutput[];
  output_file_written: string | null;
  errors: string[];
}

// ===========================================================================
// Stage 7: Output Viewer, Pivot Table Editor, Workbook Mode, Export & OMS
// ===========================================================================

export type TableStylePreset = "apa_style" | "spss_classic" | "compact" | "academic";

export type MoveDirection = "up" | "down";

export type OutputNodeKind =
  | {
      kind: "procedure_group";
      procedure_id: string;
      syntax: string | null;
      execution_time_ms: number;
      timestamp: string;
      children: OutputNode[];
    }
  | {
      kind: "item";
      item: OutputItem;
    }
  | {
      kind: "workbook_note";
      markdown: string;
    }
  | {
      kind: "workbook_syntax";
      code: string;
      last_run_status: string | null;
      linked_output_group_id: string | null;
    };

export interface OutputNode {
  id: string;
  kind: OutputNodeKind;
  label: string;
  visible: boolean;
  collapsed: boolean;
  selected?: boolean;
}

export interface OutputDocument {
  id: string;
  title: string;
  file_path: string | null;
  created_at: string;
  modified_at: string;
  is_modified: boolean;
  default_table_style: TableStylePreset;
  nodes: OutputNode[];
}

export interface OutputDocumentSummary {
  id: string;
  title: string;
  file_path: string | null;
  is_modified: boolean;
  node_count: number;
  pivot_table_count: number;
}

export interface OutputDocumentSnapshot {
  active_document: OutputDocument;
  open_documents: OutputDocumentSummary[];
  can_undo: boolean;
  can_redo: boolean;
  undo_label: string | null;
  redo_label: string | null;
  oms_rule_count: number;
}

export type DimensionTray = "layer" | "row" | "column";

export type PivotAction =
  | { action: "transpose_rows_and_columns" }
  | {
      action: "move_dimension";
      from_tray: DimensionTray;
      from_index: number;
      to_tray: DimensionTray;
      to_index: number;
    }
  | {
      action: "swap_dimensions";
      tray_a: DimensionTray;
      index_a: number;
      tray_b: DimensionTray;
      index_b: number;
    }
  | {
      action: "set_cell_value";
      coords: number[];
      value: OutputCellValue;
    }
  | {
      action: "set_column_decimals";
      col_leaf_index: number;
      decimals: number;
    }
  | {
      action: "set_table_decimals";
      decimals: number;
    }
  | {
      action: "update_title";
      title: string;
      caption: string | null;
    }
  | {
      action: "set_style_preset";
      preset: TableStylePreset;
    }
  | {
      action: "upsert_footnote";
      key: string;
      text: string;
    }
  | {
      action: "remove_footnote";
      key: string;
    }
  | {
      action: "toggle_hide_empty_rows";
      hide: boolean;
    };

export type CellAlign = "left" | "right" | "center";

export interface LayerSelectorInfo {
  dimension_name: string;
  options: string[];
  active_index: number;
}

export interface RenderedHeaderCell {
  label: string;
  col_span: number;
  row_span: number;
  is_vmerge_continuation: boolean;
}

export interface RenderedDataCell {
  coords: number[];
  raw_value: OutputCellValue;
  formatted_text: string;
  align: CellAlign;
  footnote_refs: string[];
}

export interface RenderedBodyRow {
  row_headers: RenderedHeaderCell[];
  data_cells: RenderedDataCell[];
}

export interface RenderedPivotGrid {
  title: string;
  caption: string | null;
  style: TableStylePreset;
  layer_selectors: LayerSelectorInfo[];
  layer_dim_names: string[];
  row_dim_titles: string[];
  col_dim_names: string[];
  col_header_rows: RenderedHeaderCell[][];
  row_header_col_count: number;
  data_col_count: number;
  body_rows: RenderedBodyRow[];
  footnotes: [string, string][];
}

export interface ClipboardPayload {
  html: string;
  plain_text: string;
  latex: string;
}

export type ExportFormat =
  | "html"
  | "docx"
  | "xlsx"
  | "pdf"
  | "latex"
  | "markdown"
  | "text"
  | "json"
  | "snvo";

export type ExportScope =
  | { kind: "all_visible" }
  | { kind: "all_including_hidden" }
  | { kind: "selected_nodes"; ids: string[] };

export interface ExportOptions {
  scope: ExportScope;
  style_override: TableStylePreset | null;
  include_notes: boolean;
  include_syntax_cells: boolean;
  one_sheet_per_table: boolean;
  document_title: string | null;
}

export interface ExportSummary {
  path: string;
  format: ExportFormat;
  bytes_written: number;
  tables_exported: number;
  nodes_exported: number;
}

export interface OmsRule {
  id: string;
  name: string;
  enabled: boolean;
  command_filter: string[];
  subtype_filter: string[];
  destination_format: ExportFormat;
  destination_path: string;
  exclude_from_viewer: boolean;
}

export interface OmsRuleView {
  rule: OmsRule;
  buffered_count: number;
}

export interface OmsFlushReport {
  rule_id: string;
  rule_name: string;
  destination_path: string;
  format: ExportFormat;
  outputs_flushed: number;
  bytes_written: number;
}

export interface WorkbookRunResponse {
  output_snapshot: OutputDocumentSnapshot;
  execution: ExecutionResult;
}

// ---------------------------------------------------------------------------
// Stage 8: Statistical Procedures (`stat-base`) & Multiple Response Sets
// ---------------------------------------------------------------------------

export type ParamValue =
  | { type: "bool"; value: boolean }
  | { type: "int"; value: number }
  | { type: "float"; value: number }
  | { type: "string"; value: string }
  | { type: "string_list"; value: string[] }
  | { type: "map"; value: Record<string, ParamValue> }
  | { type: "null"; value?: null };

export interface ProcedureParams {
  params: Record<string, ParamValue>;
}

export type MissingValueHandling = "listwise" | "pairwise" | "include_user_missing";

export interface ProcedureMetadata {
  id: string;
  name: string;
  category: string;
  description: string;
  version: string;
  supports_split_file: boolean;
  supports_weights: boolean;
}

export interface ProcedureExecutionResponse {
  output: ProcedureOutput;
  output_snapshot: OutputDocumentSnapshot;
  dataset_mutated: boolean;
}

export type MultipleResponseType =
  | { kind: "dichotomy"; counted_value: ValueKey }
  | { kind: "category"; min: number | null; max: number | null };

export interface MultipleResponseSet {
  name: string;
  label: string | null;
  variables: string[];
  set_type: MultipleResponseType;
}

// ---------------------------------------------------------------------------
// Stage 12: Charts, Custom Dialog Builder, Extension Hub & Engine Health
// ---------------------------------------------------------------------------

export interface BuildChartRequest {
  chart_type: ChartType;
  title: string;
  subtitle: string | null;
  x_var: string | null;
  y_var: string | null;
  group_var: string | null;
  panel_var: string | null;
  weight_var: string | null;
  aggregation: "mean" | "count" | "sum" | "median" | "percent";
  stacked?: boolean;
  pyramid?: boolean;
  normal_curve?: boolean;
}

export type CustomControlKind =
  | "var_single"
  | "var_multi"
  | "numeric"
  | "text"
  | "select"
  | "checkbox";

export interface CustomControlSpec {
  key: string;
  label: string;
  kind: CustomControlKind;
  required?: boolean;
  default_value?: string | null;
  options?: string[];
}

export type CustomDialogExecutionMode = "spss_syntax" | "python3" | "r";

export interface CustomDialogSpec {
  id: string;
  title: string;
  category: string;
  description: string;
  controls: CustomControlSpec[];
  execution_mode: CustomDialogExecutionMode;
  template: string;
  enabled: boolean;
}

export interface EngineHealthReport {
  app_version: string;
  total_procedures: number;
  base_procedures: number;
  glm_procedures: number;
  ml_procedures: number;
  addons_procedures: number;
  open_datasets: number;
  runtimes: RuntimeStatusReport;
}

// ---------------------------------------------------------------------------
// Stage 13: Unsaved Changes Guard, Persistent Logs & Startup File Arguments
// ---------------------------------------------------------------------------

export interface UnsavedItem {
  kind: "dataset" | "output" | "syntax" | string;
  id: string;
  title: string;
  file_path: string | null;
}

export interface UnsavedSummary {
  datasets: UnsavedItem[];
  outputs: UnsavedItem[];
  syntax: UnsavedItem[];
  total_count: number;
}

export interface LogInfo {
  log_dir: string;
  latest_log_file: string | null;
}

export interface StartupConsumeReport {
  opened_paths: string[];
  production_job_path: string | null;
  errors: string[];
}
