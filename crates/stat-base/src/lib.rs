//! # stat-base
//!
//! Pure-Rust implementation of the **IBM SPSS Base** statistical procedures,
//! **Multiple Response Analysis**, and **Quality Control (SPC)** for StatNova.
//!
//! Call [`register_all`] to register all 21 canonical statistical procedures into
//! a [`stat_core::procedure::ProcedureRegistry`].

#![deny(clippy::all)]

pub mod common;
pub mod compare_means;
pub mod correlate;
pub mod descriptives;
pub mod multiple_response;
pub mod nonparametric;
pub mod quality_control;
pub mod scale;

use std::sync::Arc;

use stat_core::error::StatResult;
use stat_core::procedure::ProcedureRegistry;

pub use compare_means::{
    IndependentTProcedure, MeansProcedure, OneSampleTProcedure, OneWayAnovaProcedure,
    PairedTProcedure, POST_HOC_METHODS,
};
pub use correlate::{BivariateCorrProcedure, DistancesProcedure, PartialCorrProcedure};
pub use descriptives::{
    CrosstabsProcedure, DescriptivesProcedure, ExploreProcedure, FrequenciesProcedure,
    QqPpProcedure, RatioProcedure,
};
pub use multiple_response::{MrCrosstabsProcedure, MrFrequenciesProcedure};
pub use nonparametric::{NparIndependentProcedure, NparOneSampleProcedure, NparRelatedProcedure};
pub use quality_control::{ControlChartProcedure, ParetoProcedure};
pub use scale::{MdsProcedure, ReliabilityProcedure};

/// Human-readable roadmap stage in which this crate was implemented.
pub const TARGET_STAGE: &str = "Tahap 8";

/// All 23 canonical procedure IDs registered by [`register_all`].
pub const CANONICAL_PROCEDURE_IDS: [&str; 23] = [
    "base.frequencies",
    "base.descriptives",
    "base.explore",
    "base.crosstabs",
    "base.ratio",
    "base.qq_pp",
    "base.means",
    "base.one_sample_t",
    "base.independent_t",
    "base.paired_t",
    "base.oneway_anova",
    "base.bivariate_corr",
    "base.partial_corr",
    "base.distances",
    "base.reliability",
    "base.mds",
    "base.npar_one_sample",
    "base.npar_independent",
    "base.npar_related",
    "base.mr_frequencies",
    "base.mr_crosstabs",
    "base.control_chart",
    "base.pareto",
];

/// Registers all `stat-base` statistical procedures into `registry`.
pub fn register_all(registry: &mut ProcedureRegistry) -> StatResult<()> {
    // Descriptive Statistics (6)
    registry.register(Arc::new(FrequenciesProcedure))?;
    registry.register(Arc::new(DescriptivesProcedure))?;
    registry.register(Arc::new(ExploreProcedure))?;
    registry.register(Arc::new(CrosstabsProcedure))?;
    registry.register(Arc::new(RatioProcedure))?;
    registry.register(Arc::new(QqPpProcedure))?;

    // Compare Means and Proportions (5)
    registry.register(Arc::new(MeansProcedure))?;
    registry.register(Arc::new(OneSampleTProcedure))?;
    registry.register(Arc::new(IndependentTProcedure))?;
    registry.register(Arc::new(PairedTProcedure))?;
    registry.register(Arc::new(OneWayAnovaProcedure))?;

    // Correlate (3)
    registry.register(Arc::new(BivariateCorrProcedure))?;
    registry.register(Arc::new(PartialCorrProcedure))?;
    registry.register(Arc::new(DistancesProcedure))?;

    // Scale (2)
    registry.register(Arc::new(ReliabilityProcedure))?;
    registry.register(Arc::new(MdsProcedure))?;

    // Nonparametric Tests (3)
    registry.register(Arc::new(NparOneSampleProcedure))?;
    registry.register(Arc::new(NparIndependentProcedure))?;
    registry.register(Arc::new(NparRelatedProcedure))?;

    // Multiple Response (2)
    registry.register(Arc::new(MrFrequenciesProcedure))?;
    registry.register(Arc::new(MrCrosstabsProcedure))?;

    // Quality Control (2)
    registry.register(Arc::new(ControlChartProcedure))?;
    registry.register(Arc::new(ParetoProcedure))?;

    Ok(())
}

/// Short description of this module and the stat-core version it is built against.
pub fn module_info() -> &'static str {
    concat!(
        "stat-base (Tahap 8, 23 procedures) built against stat-core ",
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
    fn register_all_registers_23_procedures() {
        let mut reg = ProcedureRegistry::new();
        register_all(&mut reg).unwrap();
        assert_eq!(reg.len(), 23);
        assert!(reg.get("base.frequencies").is_some());
        assert!(reg.get("base.oneway_anova").is_some());
        assert!(reg.get("base.reliability").is_some());
        assert!(reg.get("base.control_chart").is_some());
        assert!(reg.get("base.pareto").is_some());
    }

    #[test]
    fn module_info_is_not_empty() {
        assert!(module_info().starts_with("stat-base"));
        assert!(!core_version().is_empty());
        assert_eq!(TARGET_STAGE, "Tahap 8");
    }
}
