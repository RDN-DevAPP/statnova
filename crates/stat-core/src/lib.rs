//! # stat-core
//!
//! Core data model, SPSS-compatible variable metadata, UI-agnostic output
//! documents and the [`procedure::StatisticalProcedure`] plugin contract for
//! **StatNova**.

#![deny(clippy::all)]

pub mod dataset;
pub mod editor;
pub mod error;
pub mod metadata;
pub mod output;
pub mod procedure;

/// Crate version from `Cargo.toml`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Convenient re-exports of the most commonly used `stat-core` types.
pub mod prelude {
    pub use crate::dataset::{
        BulkPasteResult, CellDisplayValue, CellInput, Dataset, DatasetPage, DatasetParts,
        DatasetSummary, FindMatch, FindOptions,
    };
    pub use crate::error::{SerializedStatError, StatError, StatResult};
    pub use crate::metadata::{
        validate_mr_set_name, validate_variable_name, Alignment, DateFormat, MeasureLevel,
        MissingValues, MultipleResponseSet, MultipleResponseType, SplitFileConfig, ValueKey,
        ValueLabelEntry, ValueLabels, VariableMetadata, VariableRole, VariableType,
        SPSS_RESERVED_KEYWORDS,
    };
    pub use crate::output::{
        format_p_value_apa, CellValue, ChartSpec, ChartType, DimensionCategory, OutputItem,
        PivotCell, PivotDimension, PivotTable, ProcedureOutput, TableStylePreset,
    };
    pub use crate::procedure::{
        ExecutionContext, MissingValueHandling, ParamValue, ProcedureCategory, ProcedureMetadata,
        ProcedureParams, ProcedureRegistry, ProgressCallback, StatisticalProcedure,
    };
}
