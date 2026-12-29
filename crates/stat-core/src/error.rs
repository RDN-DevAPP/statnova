//! Error types for the StatNova core engine.
//!
//! [`StatError`] is the rich, in-process error type used across every crate.
//! [`SerializedStatError`] is its IPC-friendly mirror: a flat, `Clone`-able,
//! JSON-serializable structure with a stable machine-readable `code`, suitable
//! for returning directly from a Tauri command.

use serde::{Deserialize, Serialize};
use serde_json::json;

/// Convenience alias used by every fallible StatNova API.
pub type StatResult<T> = Result<T, StatError>;

/// All errors that can be produced by the StatNova core engine.
#[derive(Debug, thiserror::Error)]
pub enum StatError {
    /// A referenced variable does not exist in the active dataset.
    #[error("variable not found: '{0}'")]
    VariableNotFound(String),

    /// A variable with the same name already exists.
    #[error("duplicate variable name: '{0}'")]
    DuplicateVariableName(String),

    /// The variable name violates SPSS naming rules.
    #[error("invalid variable name '{name}': {reason}")]
    InvalidVariableName {
        /// Offending name.
        name: String,
        /// Human-readable explanation.
        reason: String,
    },

    /// A multiple response set definition is invalid.
    #[error("invalid multiple response set '{name}': {reason}")]
    InvalidMultipleResponseSet {
        /// Name of the set.
        name: String,
        /// Human-readable explanation.
        reason: String,
    },

    /// A variable has a different storage type than the operation requires.
    #[error("type mismatch for variable '{variable}': expected {expected}, found {found}")]
    TypeMismatch {
        /// Variable name.
        variable: String,
        /// Expected type description.
        expected: String,
        /// Actual type description.
        found: String,
    },

    /// A user-missing value specification is invalid.
    #[error("invalid missing value specification: {0}")]
    InvalidMissingValueSpec(String),

    /// A variable metadata property is invalid.
    #[error("invalid metadata for variable '{variable}': {reason}")]
    InvalidMetadataSpec {
        /// Variable name.
        variable: String,
        /// Human-readable explanation.
        reason: String,
    },

    /// The dataset's data and metadata are out of sync or otherwise inconsistent.
    #[error("dataset integrity error: {0}")]
    DatasetIntegrityError(String),

    /// A procedure or API parameter is missing or invalid.
    #[error("invalid parameter '{name}': {reason}")]
    InvalidParameter {
        /// Parameter name.
        name: String,
        /// Human-readable explanation.
        reason: String,
    },

    /// No procedure with the given id is registered.
    #[error("procedure not found: '{0}'")]
    ProcedureNotFound(String),

    /// A procedure with the same id is already registered.
    #[error("duplicate procedure id: '{0}'")]
    DuplicateProcedureId(String),

    /// The operation requires a non-empty dataset.
    #[error("dataset is empty")]
    EmptyDataset,

    /// The operation was cancelled by the user.
    #[error("operation cancelled")]
    Cancelled,

    /// A numerical computation failed.
    #[error("computation error: {0}")]
    ComputationError(String),

    /// An error raised by the Polars engine.
    #[error("polars error: {0}")]
    Polars(#[from] polars::error::PolarsError),
}

impl StatError {
    /// Stable, machine-readable error code (SCREAMING_SNAKE_CASE).
    pub fn code(&self) -> &'static str {
        match self {
            StatError::VariableNotFound(_) => "VARIABLE_NOT_FOUND",
            StatError::DuplicateVariableName(_) => "DUPLICATE_VARIABLE_NAME",
            StatError::InvalidVariableName { .. } => "INVALID_VARIABLE_NAME",
            StatError::InvalidMultipleResponseSet { .. } => "INVALID_MULTIPLE_RESPONSE_SET",
            StatError::TypeMismatch { .. } => "TYPE_MISMATCH",
            StatError::InvalidMissingValueSpec(_) => "INVALID_MISSING_VALUE_SPEC",
            StatError::InvalidMetadataSpec { .. } => "INVALID_METADATA_SPEC",
            StatError::DatasetIntegrityError(_) => "DATASET_INTEGRITY_ERROR",
            StatError::InvalidParameter { .. } => "INVALID_PARAMETER",
            StatError::ProcedureNotFound(_) => "PROCEDURE_NOT_FOUND",
            StatError::DuplicateProcedureId(_) => "DUPLICATE_PROCEDURE_ID",
            StatError::EmptyDataset => "EMPTY_DATASET",
            StatError::Cancelled => "CANCELLED",
            StatError::ComputationError(_) => "COMPUTATION_ERROR",
            StatError::Polars(_) => "POLARS_ERROR",
        }
    }

    /// Structured details for the error, if any.
    fn details(&self) -> Option<serde_json::Value> {
        match self {
            StatError::VariableNotFound(v) | StatError::DuplicateVariableName(v) => {
                Some(json!({ "variable": v }))
            }
            StatError::InvalidVariableName { name, reason }
            | StatError::InvalidMultipleResponseSet { name, reason } => {
                Some(json!({ "name": name, "reason": reason }))
            }
            StatError::TypeMismatch {
                variable,
                expected,
                found,
            } => Some(json!({ "variable": variable, "expected": expected, "found": found })),
            StatError::InvalidMetadataSpec { variable, reason } => {
                Some(json!({ "variable": variable, "reason": reason }))
            }
            StatError::InvalidParameter { name, reason } => {
                Some(json!({ "parameter": name, "reason": reason }))
            }
            StatError::ProcedureNotFound(id) | StatError::DuplicateProcedureId(id) => {
                Some(json!({ "procedure_id": id }))
            }
            StatError::InvalidMissingValueSpec(_)
            | StatError::DatasetIntegrityError(_)
            | StatError::EmptyDataset
            | StatError::Cancelled
            | StatError::ComputationError(_)
            | StatError::Polars(_) => None,
        }
    }
}

/// IPC-friendly, JSON-serializable representation of a [`StatError`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SerializedStatError {
    /// Stable machine-readable code, e.g. `"VARIABLE_NOT_FOUND"`.
    pub code: String,
    /// Human-readable message.
    pub message: String,
    /// Optional structured details (variable names, reasons, ...).
    pub details: Option<serde_json::Value>,
}

impl From<&StatError> for SerializedStatError {
    fn from(err: &StatError) -> Self {
        SerializedStatError {
            code: err.code().to_string(),
            message: err.to_string(),
            details: err.details(),
        }
    }
}

impl From<StatError> for SerializedStatError {
    fn from(err: StatError) -> Self {
        SerializedStatError::from(&err)
    }
}

impl std::fmt::Display for SerializedStatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}", self.code, self.message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serialized_error_has_code_message_and_details() {
        let err = StatError::VariableNotFound("age".into());
        let s: SerializedStatError = (&err).into();
        assert_eq!(s.code, "VARIABLE_NOT_FOUND");
        assert!(s.message.contains("age"));
        assert_eq!(s.details, Some(json!({ "variable": "age" })));

        let json = serde_json::to_string(&s).unwrap();
        let back: SerializedStatError = serde_json::from_str(&json).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn unit_variants_have_no_details() {
        let s = SerializedStatError::from(StatError::Cancelled);
        assert_eq!(s.code, "CANCELLED");
        assert!(s.details.is_none());
        assert_eq!(s.to_string(), "[CANCELLED] operation cancelled");
    }

    #[test]
    fn polars_error_converts() {
        let perr = polars::error::PolarsError::ComputeError("boom".into());
        let err: StatError = perr.into();
        assert_eq!(err.code(), "POLARS_ERROR");
    }
}
