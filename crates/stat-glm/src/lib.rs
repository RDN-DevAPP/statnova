//! # stat-glm
//!
//! Pure-Rust implementation of **IBM SPSS Statistics** Advanced Regression,
//! General Linear Model (`GLM`), Generalized Linear Models (`GZLM` / `GEE`),
//! and Mixed Models (`LMM` / `GLMM`).
//!
//! Call [`register_all`] to register all 20 canonical statistical procedures into
//! a [`stat_core::procedure::ProcedureRegistry`].

#![deny(clippy::all)]

pub mod curve_pls;
pub mod glm_models;
pub mod gzlm_gee;
pub mod linalg;
pub mod linear_regression;
pub mod logistic;
pub mod mixed_models;
pub mod specialized_reg;

use std::sync::Arc;

use stat_core::error::StatResult;
use stat_core::procedure::ProcedureRegistry;

pub use curve_pls::{CurveEstimationProcedure, PlsProcedure, CURVE_MODELS};
pub use glm_models::{
    GlmMultivariateProcedure, GlmRepeatedMeasuresProcedure, GlmUnivariateProcedure,
    VarianceComponentsProcedure,
};
pub use gzlm_gee::{GeeProcedure, GzlmProcedure};
pub use linear_regression::{AutomaticLinearProcedure, LinearRegressionProcedure};
pub use logistic::{
    BinaryLogisticProcedure, MultinomialLogisticProcedure, OrdinalRegressionProcedure,
    ProbitProcedure,
};
pub use mixed_models::{GlmmProcedure, LmmProcedure};
pub use specialized_reg::{
    NonlinearProcedure, QuantileRegressionProcedure, TwoStageLsProcedure, WeightEstimationProcedure,
};

/// Human-readable roadmap stage in which this crate was implemented.
pub const TARGET_STAGE: &str = "Tahap 9";

/// All 20 canonical procedure IDs registered by [`register_all`].
pub const CANONICAL_PROCEDURE_IDS: [&str; 20] = [
    "glm.linear_regression",
    "glm.automatic_linear",
    "glm.curve_estimation",
    "glm.pls",
    "glm.binary_logistic",
    "glm.multinomial_logistic",
    "glm.ordinal_regression",
    "glm.probit",
    "glm.nonlinear",
    "glm.weight_estimation",
    "glm.two_stage_ls",
    "glm.quantile_regression",
    "glm.univariate",
    "glm.multivariate",
    "glm.repeated_measures",
    "glm.variance_components",
    "glm.gzlm",
    "glm.gee",
    "glm.lmm",
    "glm.glmm",
];

/// Registers all 20 `stat-glm` statistical procedures into `registry`.
pub fn register_all(registry: &mut ProcedureRegistry) -> StatResult<()> {
    // Regression (12)
    registry.register(Arc::new(LinearRegressionProcedure))?;
    registry.register(Arc::new(AutomaticLinearProcedure))?;
    registry.register(Arc::new(CurveEstimationProcedure))?;
    registry.register(Arc::new(PlsProcedure))?;
    registry.register(Arc::new(BinaryLogisticProcedure))?;
    registry.register(Arc::new(MultinomialLogisticProcedure))?;
    registry.register(Arc::new(OrdinalRegressionProcedure))?;
    registry.register(Arc::new(ProbitProcedure))?;
    registry.register(Arc::new(NonlinearProcedure))?;
    registry.register(Arc::new(WeightEstimationProcedure))?;
    registry.register(Arc::new(TwoStageLsProcedure))?;
    registry.register(Arc::new(QuantileRegressionProcedure))?;

    // General Linear Model (4)
    registry.register(Arc::new(GlmUnivariateProcedure))?;
    registry.register(Arc::new(GlmMultivariateProcedure))?;
    registry.register(Arc::new(GlmRepeatedMeasuresProcedure))?;
    registry.register(Arc::new(VarianceComponentsProcedure))?;

    // Generalized Linear Models & GEE (2)
    registry.register(Arc::new(GzlmProcedure))?;
    registry.register(Arc::new(GeeProcedure))?;

    // Mixed Models (2)
    registry.register(Arc::new(LmmProcedure))?;
    registry.register(Arc::new(GlmmProcedure))?;

    Ok(())
}

/// Short description of this module and the stat-core version it is built against.
pub fn module_info() -> &'static str {
    concat!(
        "stat-glm (Tahap 9, 20 procedures) built against stat-core ",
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
    fn register_all_registers_20_procedures() {
        let mut reg = ProcedureRegistry::new();
        register_all(&mut reg).unwrap();
        assert_eq!(reg.len(), CANONICAL_PROCEDURE_IDS.len());
        for id in CANONICAL_PROCEDURE_IDS {
            assert!(reg.get(id).is_some(), "missing {id}");
        }
    }

    #[test]
    fn module_info_is_not_empty() {
        assert!(module_info().starts_with("stat-glm"));
        assert!(!core_version().is_empty());
        assert_eq!(TARGET_STAGE, "Tahap 9");
    }
}
