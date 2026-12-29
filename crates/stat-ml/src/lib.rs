//! # stat-ml
//!
//! Stage 10 statistical machine learning, dimension reduction, classification,
//! clustering, ROC analysis, decision trees, and neural networks for StatNova.
//!
//! 100% Pure Rust (`nalgebra`, `statrs`, `rand`, `rand_distr`).

#![deny(clippy::all)]

pub mod clustering;
pub mod common;
pub mod decision_trees;
pub mod dimension_reduction;
pub mod discriminant_knn;
pub mod neural_networks;
pub mod roc_analysis;

use std::sync::Arc;

use stat_core::prelude::{ProcedureRegistry, StatResult};

use crate::clustering::{HierarchicalClusterProcedure, KMeansProcedure, TwoStepClusterProcedure};
use crate::decision_trees::DecisionTreeProcedure;
use crate::dimension_reduction::{
    CatpcaProcedure, CatregProcedure, CorrespondenceProcedure, FactorAnalysisProcedure,
};
use crate::discriminant_knn::{DiscriminantProcedure, KnnProcedure};
use crate::neural_networks::{MlpProcedure, RbfProcedure};
use crate::roc_analysis::RocCurveProcedure;

/// Registers all 13 `stat-ml` procedures into `registry`.
pub fn register_all(registry: &mut ProcedureRegistry) -> StatResult<()> {
    // Dimension Reduction (4)
    registry.register(Arc::new(FactorAnalysisProcedure))?;
    registry.register(Arc::new(CorrespondenceProcedure))?;
    registry.register(Arc::new(CatpcaProcedure))?;
    registry.register(Arc::new(CatregProcedure))?;

    // Clustering (3)
    registry.register(Arc::new(TwoStepClusterProcedure))?;
    registry.register(Arc::new(KMeansProcedure))?;
    registry.register(Arc::new(HierarchicalClusterProcedure))?;

    // Discriminant & KNN (2)
    registry.register(Arc::new(DiscriminantProcedure))?;
    registry.register(Arc::new(KnnProcedure))?;

    // ROC Analysis (1)
    registry.register(Arc::new(RocCurveProcedure))?;

    // Decision Trees (1)
    registry.register(Arc::new(DecisionTreeProcedure))?;

    // Neural Networks (2)
    registry.register(Arc::new(MlpProcedure))?;
    registry.register(Arc::new(RbfProcedure))?;

    Ok(())
}

/// Human-readable roadmap stage in which this crate was implemented.
pub const TARGET_STAGE: &str = "Tahap 10";

/// Short description of this crate and the stat-core version it is built against.
pub fn module_info() -> &'static str {
    concat!(
        "stat-ml (13 procedures, Tahap 10) built against stat-core ",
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
    fn registers_all_13_procedures() {
        let mut reg = ProcedureRegistry::new();
        register_all(&mut reg).expect("register_all should succeed");
        assert_eq!(reg.len(), 13);
        let expected = [
            "ml.factor_analysis",
            "ml.correspondence",
            "ml.catpca",
            "ml.catreg",
            "ml.twostep_cluster",
            "ml.kmeans",
            "ml.hierarchical_cluster",
            "ml.discriminant",
            "ml.knn",
            "ml.roc_curve",
            "ml.decision_tree",
            "ml.mlp",
            "ml.rbf",
        ];
        for id in expected {
            assert!(reg.get(id).is_some(), "missing procedure {id}");
        }
    }
}
