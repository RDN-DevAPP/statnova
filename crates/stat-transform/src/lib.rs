//! # stat-transform
//!
//! Full IBM SPSS Statistics v28–v30 compatible data manipulation, expression
//! evaluation, transformation, restructuring, validation, and Automated Data
//! Preparation (ADP) engine for StatNova.

#![deny(clippy::all)]

pub mod cases;
pub mod compute;
pub mod error;
pub mod expr;
pub mod rank;
pub mod recode;
pub mod reshape;
pub mod validation;

use serde::{Deserialize, Serialize};

/// Crate version from `Cargo.toml`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Human-readable roadmap stage in which this crate is implemented.
pub const TARGET_STAGE: &str = "Tahap 5";

/// Short description of this module and the `stat-core` version it links against.
pub fn module_info() -> &'static str {
    concat!(
        "stat-transform (Tahap 5) built against stat-core ",
        env!("CARGO_PKG_VERSION")
    )
}

/// Version of `stat-core` linked by this crate.
pub fn core_version() -> &'static str {
    stat_core::VERSION
}

/// Structured execution summary returned by data & transformation operations.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransformReport {
    /// Human-readable operation title (e.g. `"Compute Variable"`).
    pub operation: String,
    /// Concise summary suitable for the status bar / toast notification.
    pub summary: String,
    /// Names of newly created variables.
    pub created_variables: Vec<String>,
    /// Names of existing variables whose values were modified in place.
    pub modified_variables: Vec<String>,
    /// Number of cases or cells affected.
    pub cases_affected: usize,
    /// Non-fatal warnings generated during execution.
    pub warnings: Vec<String>,
    /// Optional structured metadata (cutpoints, entropy gain, duplicate counts, etc.).
    pub details: Option<serde_json::Value>,
}

// Re-exports for ergonomic consumption by Tauri backend and downstream crates.
pub use cases::{
    apply_select_cases, apply_split_file, apply_weight_cases, identify_duplicate_cases,
    identify_unusual_cases, DuplicateCasesConfig, SelectCasesConfig, SelectCasesOutput,
    SelectionMethod, UnselectedBehavior, UnusualCasesConfig,
};
pub use compute::{
    compute_variable, count_values_within_cases, replace_missing_values, shift_values,
    ComputeConfig, CountCriterion, CountValuesConfig, ReplaceMissingConfig, ReplaceMissingEntry,
    ReplaceMissingMethod, ShiftDirection, ShiftValuesConfig,
};
pub use error::{TransformError, TransformResult};
pub use expr::{
    evaluate_expression, evaluate_if_mask, parse_expression, validate_expression, EvalValue, Expr,
};
pub use rank::{
    norm_inv, rank_cases, ProportionFormula, RankCasesConfig, RankDirection, RankScoreType,
    TieMethod,
};
pub use recode::{
    automatic_recode, create_dummy_variables, optimal_binning, recode_into_different,
    recode_into_same, visual_binning, AutoRecodeConfig, AutoRecodeMapping, AutoRecodeOrder,
    BinningMethod, DummyVarsConfig, NewValueSpec, OldValueSpec, OptimalBinningConfig,
    RecodeDiffMapping, RecodeDifferentConfig, RecodeRule, RecodeSameConfig, UpperEndpointMode,
    VisualBinningConfig,
};
pub use reshape::{
    aggregate_dataset, merge_add_cases, merge_add_variables, restructure_long_to_wide,
    restructure_wide_to_long, sort_cases, sort_variables, transpose_dataset, AddCasesConfig,
    AddVariablesConfig, AggregateConfig, AggregateFunc, AggregateOutput, AggregateOutputMode,
    AggregateSpec, LongToWideConfig, MergeJoinMode, SortKey, SortVariableBy, TransposeConfig,
    WideToLongConfig, WideToLongGroup,
};
pub use validation::{
    automated_data_preparation, validate_data, AdpActionEntry, AdpConfig, AdpOutput, AdpReport,
    CrossVarRule, DataValidationConfig, ImputeNumericMethod, OutlierAction, RescaleMethod,
    RuleSummary, SingleVarRule, SingleVarRuleKind, ValidationReport, ValidationViolation,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_info_is_not_empty() {
        assert!(module_info().starts_with("stat-transform"));
        assert!(!core_version().is_empty());
        assert_eq!(TARGET_STAGE, "Tahap 5");
    }
}
