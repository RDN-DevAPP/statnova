import React from "react";
import { ChartBuilderModal } from "../../charts/ChartBuilderModal";
import { LegacyChartDialog } from "../../charts/LegacyChartDialog";
import { CustomDialogBuilderModal } from "../extensions/CustomDialogBuilderModal";
import { ExtensionHubModal } from "../extensions/ExtensionHubModal";
import { UtilitiesHelpModals } from "../extensions/UtilitiesHelpModals";
import { AutomaticLinearDialog } from "./AutomaticLinearDialog";
import { BayesianDialog } from "./BayesianDialog";
import { BinaryLogisticDialog } from "./BinaryLogisticDialog";
import { BootstrapExactDialog } from "./BootstrapExactDialog";
import { ClusterAnalysisDialog } from "./ClusterAnalysisDialog";
import { ComplexSamplesDialog } from "./ComplexSamplesDialog";
import { CorrelateDialog } from "./CorrelateDialog";
import { CorrespondenceOptimalDialog } from "./CorrespondenceOptimalDialog";
import { CrosstabsDialog } from "./CrosstabsDialog";
import { CurveEstimationDialog } from "./CurveEstimationDialog";
import { CustomTablesDialog } from "./CustomTablesDialog";
import { DecisionTreeDialog } from "./DecisionTreeDialog";
import { DescriptivesDialog } from "./DescriptivesDialog";
import { DirectMarketingConjointDialog } from "./DirectMarketingConjointDialog";
import { DiscriminantDialog } from "./DiscriminantDialog";
import { ExploreDialog } from "./ExploreDialog";
import { FactorAnalysisDialog } from "./FactorAnalysisDialog";
import { ForecastingDialog } from "./ForecastingDialog";
import { FrequenciesDialog } from "./FrequenciesDialog";
import { GeospatialDialog } from "./GeospatialDialog";
import { GlmMultivariateDialog } from "./GlmMultivariateDialog";
import { GlmRepeatedMeasuresDialog } from "./GlmRepeatedMeasuresDialog";
import { GlmUnivariateDialog } from "./GlmUnivariateDialog";
import { GzlmGeeDialog } from "./GzlmGeeDialog";
import { LinearRegressionDialog } from "./LinearRegressionDialog";
import { LoglinearDialog } from "./LoglinearDialog";
import { MeansDialog } from "./MeansDialog";
import { MetaAnalysisDialog } from "./MetaAnalysisDialog";
import { MissingImputationDialog } from "./MissingImputationDialog";
import { MixedModelsDialog } from "./MixedModelsDialog";
import { MultinomialOrdinalDialog } from "./MultinomialOrdinalDialog";
import { MultipleResponseDialog } from "./MultipleResponseDialog";
import { NearestNeighborDialog } from "./NearestNeighborDialog";
import { NeuralNetworkDialog } from "./NeuralNetworkDialog";
import { NonparametricDialog } from "./NonparametricDialog";
import { OneWayAnovaDialog } from "./OneWayAnovaDialog";
import { PlsRegressionDialog } from "./PlsRegressionDialog";
import { PowerAnalysisDialog } from "./PowerAnalysisDialog";
import { QualityControlDialog } from "./QualityControlDialog";
import { RatioAndPlotsDialog } from "./RatioAndPlotsDialog";
import { ReliabilityDialog } from "./ReliabilityDialog";
import { RocAnalysisDialog } from "./RocAnalysisDialog";
import { SimulationDialog } from "./SimulationDialog";
import { SpecializedRegressionDialog } from "./SpecializedRegressionDialog";
import { SurvivalDialog } from "./SurvivalDialog";
import { TTestDialog } from "./TTestDialog";
import { VarianceComponentsDialog } from "./VarianceComponentsDialog";

/**
 * Mounts all Stage 8 & Stage 9 Analyze dialogs so users can invoke any
 * `Analyze` menu procedure seamlessly from Data Editor, Output Viewer, or Syntax Editor.
 */
export const AnalyzeDialogsHost: React.FC = () => (
  <>
    <FrequenciesDialog />
    <DescriptivesDialog />
    <ExploreDialog />
    <CrosstabsDialog />
    <RatioAndPlotsDialog />
    <MeansDialog />
    <TTestDialog />
    <OneWayAnovaDialog />
    <CorrelateDialog />
    <ReliabilityDialog />
    <NonparametricDialog />
    <MultipleResponseDialog />
    <QualityControlDialog />
    {/* Stage 9: stat-glm */}
    <LinearRegressionDialog />
    <AutomaticLinearDialog />
    <CurveEstimationDialog />
    <PlsRegressionDialog />
    <BinaryLogisticDialog />
    <MultinomialOrdinalDialog />
    <SpecializedRegressionDialog />
    <GlmUnivariateDialog />
    <GlmMultivariateDialog />
    <GlmRepeatedMeasuresDialog />
    <VarianceComponentsDialog />
    <GzlmGeeDialog />
    <MixedModelsDialog />
    {/* Stage 10: stat-ml */}
    <FactorAnalysisDialog />
    <CorrespondenceOptimalDialog />
    <ClusterAnalysisDialog />
    <DiscriminantDialog />
    <NearestNeighborDialog />
    <RocAnalysisDialog />
    <DecisionTreeDialog />
    <NeuralNetworkDialog />
    {/* Stage 11: stat-addons */}
    <SurvivalDialog />
    <ForecastingDialog />
    <BayesianDialog />
    <BootstrapExactDialog />
    <MissingImputationDialog />
    <ComplexSamplesDialog />
    <CustomTablesDialog />
    <MetaAnalysisDialog />
    <LoglinearDialog />
    <SimulationDialog />
    <DirectMarketingConjointDialog />
    <PowerAnalysisDialog />
    <GeospatialDialog />
    {/* Stage 12: Graphs, Extensions, Utilities & Help */}
    <ChartBuilderModal />
    <LegacyChartDialog />
    <CustomDialogBuilderModal />
    <ExtensionHubModal />
    <UtilitiesHelpModals />
  </>
);
