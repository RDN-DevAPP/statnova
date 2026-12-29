//! # stat-addons
//!
//! Stage 11 specialist and enterprise statistical procedures (39 procedures) for StatNova.
//! 100% Pure Rust (`nalgebra`, `statrs`, `rand`, `rand_distr`, `serde_json`).

#![deny(clippy::all)]

pub mod bayesian;
pub mod common;
pub mod complex_samples;
pub mod custom_tables;
pub mod forecasting;
pub mod geospatial;
pub mod loglinear;
pub mod marketing_conjoint;
pub mod meta_analysis;
pub mod missing_values;
pub mod power_analysis;
pub mod resampling;
pub mod simulation;
pub mod survival;

use std::sync::Arc;

use stat_core::prelude::{ProcedureRegistry, StatResult};

use crate::bayesian::{
    BayesAnovaProcedure, BayesCorrProcedure, BayesCountsProcedure, BayesRegressionProcedure,
    BayesTTestProcedure,
};
use crate::complex_samples::{
    CsCrosstabsProcedure, CsDescriptivesProcedure, CsFrequenciesProcedure, CsGlmProcedure,
    CsLogisticProcedure,
};
use crate::custom_tables::CustomTablesProcedure;
use crate::forecasting::{
    TsAcfPacfProcedure, TsDecomposeProcedure, TsModelerProcedure, TsSpectralProcedure,
    TsTcmProcedure,
};
use crate::geospatial::{SpatialGwrProcedure, SpatialMoranProcedure, SpatioTemporalProcedure};
use crate::loglinear::{
    LoglinearGeneralProcedure, LoglinearLogitProcedure, LoglinearModelSelectionProcedure,
};
use crate::marketing_conjoint::{
    ConjointProcedure, DirectMarketingProcedure, OrthogonalDesignProcedure, RfmProcedure,
};
use crate::meta_analysis::{
    MetaBinaryProcedure, MetaContinuousProcedure, MetaPrecalculatedProcedure,
    MetaRegressionProcedure,
};
use crate::missing_values::{MultipleImputationProcedure, MvaProcedure};
use crate::power_analysis::PowerAnalysisProcedure;
use crate::resampling::{BootstrapRunnerProcedure, ExactTestsProcedure};
use crate::simulation::MonteCarloSimProcedure;
use crate::survival::{CoxRegressionProcedure, KaplanMeierProcedure, LifeTablesProcedure};

/// Registers all 39 `stat-addons` procedures into `registry`.
pub fn register_all(registry: &mut ProcedureRegistry) -> StatResult<()> {
    // Survival (3)
    registry.register(Arc::new(LifeTablesProcedure))?;
    registry.register(Arc::new(KaplanMeierProcedure))?;
    registry.register(Arc::new(CoxRegressionProcedure))?;

    // Forecasting & Time Series (5)
    registry.register(Arc::new(TsModelerProcedure))?;
    registry.register(Arc::new(TsDecomposeProcedure))?;
    registry.register(Arc::new(TsAcfPacfProcedure))?;
    registry.register(Arc::new(TsSpectralProcedure))?;
    registry.register(Arc::new(TsTcmProcedure))?;

    // Bayesian Statistics (5)
    registry.register(Arc::new(BayesTTestProcedure))?;
    registry.register(Arc::new(BayesAnovaProcedure))?;
    registry.register(Arc::new(BayesRegressionProcedure))?;
    registry.register(Arc::new(BayesCorrProcedure))?;
    registry.register(Arc::new(BayesCountsProcedure))?;

    // Resampling & Exact Tests (2)
    registry.register(Arc::new(BootstrapRunnerProcedure))?;
    registry.register(Arc::new(ExactTestsProcedure))?;

    // Missing Value Analysis & Multiple Imputation (2)
    registry.register(Arc::new(MvaProcedure))?;
    registry.register(Arc::new(MultipleImputationProcedure))?;

    // Complex Samples (5)
    registry.register(Arc::new(CsDescriptivesProcedure))?;
    registry.register(Arc::new(CsFrequenciesProcedure))?;
    registry.register(Arc::new(CsCrosstabsProcedure))?;
    registry.register(Arc::new(CsGlmProcedure))?;
    registry.register(Arc::new(CsLogisticProcedure))?;

    // Custom Tables (1)
    registry.register(Arc::new(CustomTablesProcedure))?;

    // Meta-Analysis (4)
    registry.register(Arc::new(MetaContinuousProcedure))?;
    registry.register(Arc::new(MetaBinaryProcedure))?;
    registry.register(Arc::new(MetaPrecalculatedProcedure))?;
    registry.register(Arc::new(MetaRegressionProcedure))?;

    // Loglinear (3)
    registry.register(Arc::new(LoglinearGeneralProcedure))?;
    registry.register(Arc::new(LoglinearLogitProcedure))?;
    registry.register(Arc::new(LoglinearModelSelectionProcedure))?;

    // Simulation (1)
    registry.register(Arc::new(MonteCarloSimProcedure))?;

    // Direct Marketing & Conjoint (4)
    registry.register(Arc::new(RfmProcedure))?;
    registry.register(Arc::new(DirectMarketingProcedure))?;
    registry.register(Arc::new(OrthogonalDesignProcedure))?;
    registry.register(Arc::new(ConjointProcedure))?;

    // Power Analysis (1)
    registry.register(Arc::new(PowerAnalysisProcedure))?;

    // Geospatial & Spatiotemporal (3)
    registry.register(Arc::new(SpatialMoranProcedure))?;
    registry.register(Arc::new(SpatialGwrProcedure))?;
    registry.register(Arc::new(SpatioTemporalProcedure))?;

    Ok(())
}

/// Human-readable roadmap stage in which this crate was implemented.
pub const TARGET_STAGE: &str = "Tahap 11";

/// Short description of this crate and the stat-core version it is built against.
pub fn module_info() -> &'static str {
    concat!(
        "stat-addons (39 procedures, Tahap 11) built against stat-core ",
        env!("CARGO_PKG_VERSION")
    )
}

/// Version of the stat-core crate this module links against.
pub fn core_version() -> &'static str {
    stat_core::VERSION
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_all_39_procedures() {
        let mut reg = ProcedureRegistry::new();
        register_all(&mut reg).expect("register_all should succeed");
        assert_eq!(reg.len(), 39);
        assert!(module_info().starts_with("stat-addons"));
    }
}
