//! Error types for `stat-transform` and conversions to [`stat_core::StatError`].

use stat_core::error::StatError;

/// Result alias used throughout `stat-transform`.
pub type TransformResult<T> = Result<T, TransformError>;

/// Errors produced by data manipulation, expression evaluation, validation, and ADP.
#[derive(Debug, thiserror::Error)]
pub enum TransformError {
    /// Underlying error from `stat-core`.
    #[error(transparent)]
    Core(#[from] StatError),

    /// Syntax error while tokenizing or parsing an SPSS expression.
    #[error("expression syntax error at position {position}: {message}")]
    ExpressionSyntax {
        /// Byte offset in the expression string.
        position: usize,
        /// Human-readable error description.
        message: String,
    },

    /// Runtime error while evaluating an expression.
    #[error("expression evaluation error: {0}")]
    ExpressionEval(String),

    /// Unknown function name inside an expression.
    #[error("unknown function '{0}'")]
    UnknownFunction(String),

    /// Wrong number of arguments passed to an expression function.
    #[error("function '{function}' expects {expected} argument(s), found {found}")]
    InvalidArity {
        /// Function name.
        function: String,
        /// Expected argument count description.
        expected: String,
        /// Actual argument count provided.
        found: usize,
    },

    /// Invalid configuration or option supplied to a transform operation.
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),

    /// Two datasets cannot be merged due to incompatible types or keys.
    #[error("incompatible datasets: {0}")]
    IncompatibleDatasets(String),

    /// Duplicate key encountered in a keyed merge or restructure operation.
    #[error("duplicate key encountered: {0}")]
    DuplicateKey(String),

    /// Operation produced an empty result where non-empty output was required.
    #[error("empty result: {0}")]
    EmptyResult(String),
}

impl From<polars::error::PolarsError> for TransformError {
    fn from(err: polars::error::PolarsError) -> Self {
        TransformError::Core(StatError::Polars(err))
    }
}

impl From<TransformError> for StatError {
    fn from(err: TransformError) -> Self {
        match err {
            TransformError::Core(e) => e,
            TransformError::InvalidConfig(msg) => StatError::InvalidParameter {
                name: "config".into(),
                reason: msg,
            },
            other => StatError::ComputationError(other.to_string()),
        }
    }
}
