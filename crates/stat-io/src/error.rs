//! Error types for `stat-io` and conversion into [`stat_core::StatError`].

use stat_core::error::StatError;

/// Convenience result type used throughout `stat-io`.
pub type IoResult<T> = Result<T, IoError>;

/// Errors produced by file readers, writers, and database connectors.
#[derive(Debug, thiserror::Error)]
pub enum IoError {
    /// Underlying OS I/O failure.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// Error propagated from `stat-core` (validation, type mismatch, integrity).
    #[error("{0}")]
    Core(#[from] StatError),

    /// Unsupported file format, extension, or compression variant.
    #[error("unsupported format: {0}")]
    UnsupportedFormat(String),

    /// Malformed or truncated binary/text file.
    #[error("corrupted {format} file: {detail}")]
    CorruptedFile {
        /// Format name (e.g. `"SAV"`, `"DTA"`, `"SAS7BDAT"`).
        format: String,
        /// Diagnostic detail.
        detail: String,
    },

    /// Character encoding decoding/encoding failure.
    #[error("encoding error: {0}")]
    EncodingError(String),

    /// Requested worksheet does not exist in the workbook.
    #[error("sheet not found: '{0}'")]
    SheetNotFound(String),

    /// Invalid A1-notation cell range specification.
    #[error("invalid cell range: '{0}'")]
    InvalidCellRange(String),

    /// Error from Excel / OpenDocument reader or writer.
    #[error("excel error: {0}")]
    ExcelError(String),

    /// Error reading or writing a ZIP archive (e.g. `.snv`).
    #[error("zip archive error: {0}")]
    ZipError(String),

    /// JSON serialization or deserialization failure.
    #[error("JSON error: {0}")]
    JsonError(#[from] serde_json::Error),

    /// Database connection, query, or export failure.
    #[error("database error: {0}")]
    DatabaseError(String),

    /// Optional Cargo feature (such as `odbc`) is not enabled in this build.
    #[error("feature '{feature}' is not enabled: {detail}")]
    FeatureNotEnabled {
        /// Cargo feature name.
        feature: String,
        /// Helpful explanation for the caller/user.
        detail: String,
    },

    /// Operation cancelled via [`crate::format::IoCancelToken`].
    #[error("I/O operation cancelled")]
    Cancelled,
}

impl From<polars::error::PolarsError> for IoError {
    fn from(err: polars::error::PolarsError) -> Self {
        IoError::Core(StatError::Polars(err))
    }
}

impl From<IoError> for StatError {
    fn from(err: IoError) -> Self {
        match err {
            IoError::Core(core_err) => core_err,
            IoError::Cancelled => StatError::Cancelled,
            other => StatError::ComputationError(other.to_string()),
        }
    }
}
