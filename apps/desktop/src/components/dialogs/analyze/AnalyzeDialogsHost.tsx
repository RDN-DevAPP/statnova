import React, { Suspense, lazy } from "react";
import { useAppStore, type ActiveDialogId } from "../../../store/useAppStore";

type LazyComponent = React.LazyExoticComponent<React.ComponentType>;

function lazyNamed<K extends string>(
  loader: () => Promise<{ [P in K]: React.ComponentType }>,
  exportName: K,
): LazyComponent {
  return lazy(() => loader().then((m) => ({ default: m[exportName] })));
}

// Transform dialogs (lazy-loaded on first open)
const ComputeVariableDialog = lazyNamed(() => import("../transform/ComputeVariableDialog"), "ComputeVariableDialog");
const RecodeDialog = lazyNamed(() => import("../transform/RecodeDialog"), "RecodeDialog");
const AutomaticRecodeDialog = lazyNamed(() => import("../transform/AutomaticRecodeDialog"), "AutomaticRecodeDialog");
const DummyVariablesDialog = lazyNamed(() => import("../transform/DummyVariablesDialog"), "DummyVariablesDialog");
const BinningDialog = lazyNamed(() => import("../transform/BinningDialog"), "BinningDialog");
const RankCasesDialog = lazyNamed(() => import("../transform/RankCasesDialog"), "RankCasesDialog");
const CountValuesDialog = lazyNamed(() => import("../transform/CountValuesDialog"), "CountValuesDialog");
const ShiftValuesDialog = lazyNamed(() => import("../transform/ShiftValuesDialog"), "ShiftValuesDialog");
const ReplaceMissingDialog = lazyNamed(() => import("../transform/ReplaceMissingDialog"), "ReplaceMissingDialog");

// Data dialogs (lazy-loaded on first open)
const SplitFileDialog = lazyNamed(() => import("../data/SplitFileDialog"), "SplitFileDialog");
const SelectCasesDialog = lazyNamed(() => import("../data/SelectCasesDialog"), "SelectCasesDialog");
const WeightCasesDialog = lazyNamed(() => import("../data/WeightCasesDialog"), "WeightCasesDialog");
const SortCasesDialog = lazyNamed(() => import("../data/SortCasesDialog"), "SortCasesDialog");
const SortVariablesDialog = lazyNamed(() => import("../data/SortVariablesDialog"), "SortVariablesDialog");
const TransposeDialog = lazyNamed(() => import("../data/TransposeDialog"), "TransposeDialog");
const MergeFilesDialog = lazyNamed(() => import("../data/MergeFilesDialog"), "MergeFilesDialog");
const RestructureDialog = lazyNamed(() => import("../data/RestructureDialog"), "RestructureDialog");
const AggregateDialog = lazyNamed(() => import("../data/AggregateDialog"), "AggregateDialog");
const DuplicateUnusualDialog = lazyNamed(() => import("../data/DuplicateUnusualDialog"), "DuplicateUnusualDialog");
const DataValidationDialog = lazyNamed(() => import("../data/DataValidationDialog"), "DataValidationDialog");
const AutoDataPrepDialog = lazyNamed(() => import("../data/AutoDataPrepDialog"), "AutoDataPrepDialog");

// Stage 8 Analyze dialogs
const FrequenciesDialog = lazyNamed(() => import("./FrequenciesDialog"), "FrequenciesDialog");
const DescriptivesDialog = lazyNamed(() => import("./DescriptivesDialog"), "DescriptivesDialog");
const ExploreDialog = lazyNamed(() => import("./ExploreDialog"), "ExploreDialog");
const CrosstabsDialog = lazyNamed(() => import("./CrosstabsDialog"), "CrosstabsDialog");
const RatioAndPlotsDialog = lazyNamed(() => import("./RatioAndPlotsDialog"), "RatioAndPlotsDialog");
const MeansDialog = lazyNamed(() => import("./MeansDialog"), "MeansDialog");
const TTestDialog = lazyNamed(() => import("./TTestDialog"), "TTestDialog");
const OneWayAnovaDialog = lazyNamed(() => import("./OneWayAnovaDialog"), "OneWayAnovaDialog");
const CorrelateDialog = lazyNamed(() => import("./CorrelateDialog"), "CorrelateDialog");
const ReliabilityDialog = lazyNamed(() => import("./ReliabilityDialog"), "ReliabilityDialog");
const NonparametricDialog = lazyNamed(() => import("./NonparametricDialog"), "NonparametricDialog");
const MultipleResponseDialog = lazyNamed(() => import("./MultipleResponseDialog"), "MultipleResponseDialog");
const QualityControlDialog = lazyNamed(() => import("./QualityControlDialog"), "QualityControlDialog");

// Stage 9 Regression & GLM dialogs
const LinearRegressionDialog = lazyNamed(() => import("./LinearRegressionDialog"), "LinearRegressionDialog");
const AutomaticLinearDialog = lazyNamed(() => import("./AutomaticLinearDialog"), "AutomaticLinearDialog");
const CurveEstimationDialog = lazyNamed(() => import("./CurveEstimationDialog"), "CurveEstimationDialog");
const PlsRegressionDialog = lazyNamed(() => import("./PlsRegressionDialog"), "PlsRegressionDialog");
const BinaryLogisticDialog = lazyNamed(() => import("./BinaryLogisticDialog"), "BinaryLogisticDialog");
const MultinomialOrdinalDialog = lazyNamed(() => import("./MultinomialOrdinalDialog"), "MultinomialOrdinalDialog");
const SpecializedRegressionDialog = lazyNamed(() => import("./SpecializedRegressionDialog"), "SpecializedRegressionDialog");
const GlmUnivariateDialog = lazyNamed(() => import("./GlmUnivariateDialog"), "GlmUnivariateDialog");
const GlmMultivariateDialog = lazyNamed(() => import("./GlmMultivariateDialog"), "GlmMultivariateDialog");
const GlmRepeatedMeasuresDialog = lazyNamed(() => import("./GlmRepeatedMeasuresDialog"), "GlmRepeatedMeasuresDialog");
const VarianceComponentsDialog = lazyNamed(() => import("./VarianceComponentsDialog"), "VarianceComponentsDialog");
const GzlmGeeDialog = lazyNamed(() => import("./GzlmGeeDialog"), "GzlmGeeDialog");
const MixedModelsDialog = lazyNamed(() => import("./MixedModelsDialog"), "MixedModelsDialog");

// Stage 10 ML dialogs
const FactorAnalysisDialog = lazyNamed(() => import("./FactorAnalysisDialog"), "FactorAnalysisDialog");
const CorrespondenceOptimalDialog = lazyNamed(() => import("./CorrespondenceOptimalDialog"), "CorrespondenceOptimalDialog");
const ClusterAnalysisDialog = lazyNamed(() => import("./ClusterAnalysisDialog"), "ClusterAnalysisDialog");
const DiscriminantDialog = lazyNamed(() => import("./DiscriminantDialog"), "DiscriminantDialog");
const NearestNeighborDialog = lazyNamed(() => import("./NearestNeighborDialog"), "NearestNeighborDialog");
const RocAnalysisDialog = lazyNamed(() => import("./RocAnalysisDialog"), "RocAnalysisDialog");
const DecisionTreeDialog = lazyNamed(() => import("./DecisionTreeDialog"), "DecisionTreeDialog");
const NeuralNetworkDialog = lazyNamed(() => import("./NeuralNetworkDialog"), "NeuralNetworkDialog");

// Stage 11 Add-ons dialogs
const SurvivalDialog = lazyNamed(() => import("./SurvivalDialog"), "SurvivalDialog");
const ForecastingDialog = lazyNamed(() => import("./ForecastingDialog"), "ForecastingDialog");
const BayesianDialog = lazyNamed(() => import("./BayesianDialog"), "BayesianDialog");
const BootstrapExactDialog = lazyNamed(() => import("./BootstrapExactDialog"), "BootstrapExactDialog");
const MissingImputationDialog = lazyNamed(() => import("./MissingImputationDialog"), "MissingImputationDialog");
const ComplexSamplesDialog = lazyNamed(() => import("./ComplexSamplesDialog"), "ComplexSamplesDialog");
const CustomTablesDialog = lazyNamed(() => import("./CustomTablesDialog"), "CustomTablesDialog");
const MetaAnalysisDialog = lazyNamed(() => import("./MetaAnalysisDialog"), "MetaAnalysisDialog");
const LoglinearDialog = lazyNamed(() => import("./LoglinearDialog"), "LoglinearDialog");
const SimulationDialog = lazyNamed(() => import("./SimulationDialog"), "SimulationDialog");
const DirectMarketingConjointDialog = lazyNamed(() => import("./DirectMarketingConjointDialog"), "DirectMarketingConjointDialog");
const PowerAnalysisDialog = lazyNamed(() => import("./PowerAnalysisDialog"), "PowerAnalysisDialog");
const GeospatialDialog = lazyNamed(() => import("./GeospatialDialog"), "GeospatialDialog");

// Stage 12 Graphs, Extensions, Utilities & Help dialogs
const ChartBuilderModal = lazyNamed(() => import("../../charts/ChartBuilderModal"), "ChartBuilderModal");
const LegacyChartDialog = lazyNamed(() => import("../../charts/LegacyChartDialog"), "LegacyChartDialog");
const CustomDialogBuilderModal = lazyNamed(() => import("../extensions/CustomDialogBuilderModal"), "CustomDialogBuilderModal");
const ExtensionHubModal = lazyNamed(() => import("../extensions/ExtensionHubModal"), "ExtensionHubModal");
const UtilitiesHelpModals = lazyNamed(() => import("../extensions/UtilitiesHelpModals"), "UtilitiesHelpModals");
const OptionsModal = lazyNamed(() => import("../OptionsModal"), "OptionsModal");
const RngModal = lazyNamed(() => import("../transform/RngModal"), "RngModal");
const DatabaseImportModal = lazyNamed(() => import("../data/DatabaseImportModal"), "DatabaseImportModal");

const DIALOG_REGISTRY: Record<ActiveDialogId, LazyComponent> = {
  // Transform
  compute: ComputeVariableDialog,
  count_values: CountValuesDialog,
  shift_values: ShiftValuesDialog,
  replace_missing: ReplaceMissingDialog,
  recode_same: RecodeDialog,
  recode_diff: RecodeDialog,
  auto_recode: AutomaticRecodeDialog,
  dummy_vars: DummyVariablesDialog,
  visual_binning: BinningDialog,
  optimal_binning: BinningDialog,
  rank_cases: RankCasesDialog,
  // Data
  split_file: SplitFileDialog,
  select_cases: SelectCasesDialog,
  weight_cases: WeightCasesDialog,
  sort_cases: SortCasesDialog,
  sort_vars: SortVariablesDialog,
  transpose: TransposeDialog,
  merge_add_cases: MergeFilesDialog,
  merge_add_vars: MergeFilesDialog,
  restructure: RestructureDialog,
  aggregate: AggregateDialog,
  duplicates: DuplicateUnusualDialog,
  unusual: DuplicateUnusualDialog,
  data_validation: DataValidationDialog,
  auto_data_prep: AutoDataPrepDialog,
  // Stage 8 Analyze
  analyze_frequencies: FrequenciesDialog,
  analyze_descriptives: DescriptivesDialog,
  analyze_explore: ExploreDialog,
  analyze_crosstabs: CrosstabsDialog,
  analyze_ratio: RatioAndPlotsDialog,
  analyze_qq: RatioAndPlotsDialog,
  analyze_pp: RatioAndPlotsDialog,
  analyze_means: MeansDialog,
  analyze_one_sample_t: TTestDialog,
  analyze_independent_t: TTestDialog,
  analyze_paired_t: TTestDialog,
  analyze_oneway_anova: OneWayAnovaDialog,
  analyze_bivariate_corr: CorrelateDialog,
  analyze_partial_corr: CorrelateDialog,
  analyze_distances: CorrelateDialog,
  analyze_reliability: ReliabilityDialog,
  analyze_mds: ReliabilityDialog,
  analyze_npar_one_sample: NonparametricDialog,
  analyze_npar_independent: NonparametricDialog,
  analyze_npar_related: NonparametricDialog,
  analyze_mr_define: MultipleResponseDialog,
  analyze_mr_frequencies: MultipleResponseDialog,
  analyze_mr_crosstabs: MultipleResponseDialog,
  analyze_control_chart: QualityControlDialog,
  analyze_pareto: QualityControlDialog,
  // Stage 9 Regression & GLM
  analyze_linear_regression: LinearRegressionDialog,
  analyze_auto_linear: AutomaticLinearDialog,
  analyze_curve_estimation: CurveEstimationDialog,
  analyze_pls: PlsRegressionDialog,
  analyze_binary_logistic: BinaryLogisticDialog,
  analyze_multinomial_logistic: MultinomialOrdinalDialog,
  analyze_ordinal_regression: MultinomialOrdinalDialog,
  analyze_probit: MultinomialOrdinalDialog,
  analyze_nonlinear: SpecializedRegressionDialog,
  analyze_weight_estimation: SpecializedRegressionDialog,
  analyze_2sls: SpecializedRegressionDialog,
  analyze_quantile_regression: SpecializedRegressionDialog,
  analyze_glm_univariate: GlmUnivariateDialog,
  analyze_glm_multivariate: GlmMultivariateDialog,
  analyze_glm_repeated: GlmRepeatedMeasuresDialog,
  analyze_varcomp: VarianceComponentsDialog,
  analyze_gzlm: GzlmGeeDialog,
  analyze_gee: GzlmGeeDialog,
  analyze_mixed_linear: MixedModelsDialog,
  analyze_mixed_glmm: MixedModelsDialog,
  // Stage 10 ML
  analyze_factor: FactorAnalysisDialog,
  analyze_correspondence: CorrespondenceOptimalDialog,
  analyze_optimal_scaling: CorrespondenceOptimalDialog,
  analyze_twostep_cluster: ClusterAnalysisDialog,
  analyze_kmeans_cluster: ClusterAnalysisDialog,
  analyze_hierarchical_cluster: ClusterAnalysisDialog,
  analyze_discriminant: DiscriminantDialog,
  analyze_knn: NearestNeighborDialog,
  analyze_roc: RocAnalysisDialog,
  analyze_decision_tree: DecisionTreeDialog,
  analyze_mlp: NeuralNetworkDialog,
  analyze_rbf: NeuralNetworkDialog,
  // Stage 11 Add-ons
  analyze_life_tables: SurvivalDialog,
  analyze_kaplan_meier: SurvivalDialog,
  analyze_cox_regression: SurvivalDialog,
  analyze_ts_modeler: ForecastingDialog,
  analyze_ts_decompose: ForecastingDialog,
  analyze_ts_acf: ForecastingDialog,
  analyze_ts_ccf: ForecastingDialog,
  analyze_ts_spectral: ForecastingDialog,
  analyze_ts_tcm: ForecastingDialog,
  analyze_bayesian: BayesianDialog,
  analyze_bootstrap_exact: BootstrapExactDialog,
  analyze_mva: MissingImputationDialog,
  analyze_mi: MissingImputationDialog,
  analyze_complex_samples: ComplexSamplesDialog,
  analyze_custom_tables: CustomTablesDialog,
  analyze_meta_continuous: MetaAnalysisDialog,
  analyze_meta_binary: MetaAnalysisDialog,
  analyze_meta_precalculated: MetaAnalysisDialog,
  analyze_meta_regression: MetaAnalysisDialog,
  analyze_loglinear: LoglinearDialog,
  analyze_simulation: SimulationDialog,
  analyze_direct_marketing: DirectMarketingConjointDialog,
  analyze_orthogonal_design: DirectMarketingConjointDialog,
  analyze_power_analysis: PowerAnalysisDialog,
  analyze_geospatial: GeospatialDialog,
  // Stage 12 Graphs, Extensions, Utilities & Help
  graphs_chart_builder: ChartBuilderModal,
  graphs_graphboard: LegacyChartDialog,
  graphs_compare_subgroups: LegacyChartDialog,
  graphs_reg_plots: LegacyChartDialog,
  graphs_legacy_bar: LegacyChartDialog,
  graphs_legacy_line: LegacyChartDialog,
  graphs_legacy_area: LegacyChartDialog,
  graphs_legacy_pie: LegacyChartDialog,
  graphs_legacy_highlow: LegacyChartDialog,
  graphs_legacy_boxplot: LegacyChartDialog,
  graphs_legacy_errorbar: LegacyChartDialog,
  graphs_legacy_pyramid: LegacyChartDialog,
  graphs_legacy_scatter: LegacyChartDialog,
  graphs_legacy_hist: LegacyChartDialog,
  extensions_hub: ExtensionHubModal,
  extensions_dialog_builder: CustomDialogBuilderModal,
  utilities_variables: UtilitiesHelpModals,
  utilities_var_sets: UtilitiesHelpModals,
  utilities_scoring: UtilitiesHelpModals,
  help_docs: UtilitiesHelpModals,
  help_shortcuts: UtilitiesHelpModals,
  help_engine_health: UtilitiesHelpModals,
  help_check_updates: UtilitiesHelpModals,
  help_licenses: UtilitiesHelpModals,
  edit_options: OptionsModal,
  transform_rng: RngModal,
  import_database: DatabaseImportModal,
};

/**
 * Lazily mounts ONLY the single currently open dialog (Transform, Data, Analyze,
 * Graphs, Extensions, Utilities & Help). When no dialog is open, renders `null`
 * with zero mounted dialog hooks, subscriptions, or eager JS imports.
 */
export const AnalyzeDialogsHost: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  if (!activeDialog) return null;

  const ActiveComponent = DIALOG_REGISTRY[activeDialog];
  if (!ActiveComponent) return null;

  return (
    <Suspense fallback={null}>
      <ActiveComponent />
    </Suspense>
  );
};
