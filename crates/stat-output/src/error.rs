//! Error types for `stat-output`.

use stat_core::error::StatError;
use thiserror::Error;
use uuid::Uuid;

/// Result alias for `stat-output` operations.
pub type OutputResult<T> = Result<T, OutputError>;

/// Errors produced by Output Document management, Pivot Table manipulation, OMS, and exporters.
#[derive(Debug, Error)]
pub enum OutputError {
    /// Underlying `stat-core` error.
    #[error(transparent)]
    Core(#[from] StatError),

    /// Filesystem I/O error.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// JSON serialization or deserialization error.
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    /// ZIP archive read/write error (`.snvo` or `.docx`).
    #[error("ZIP archive error: {0}")]
    ZipError(String),

    /// Requested output node UUID does not exist in the document.
    #[error("Output node not found: {0}")]
    NodeNotFound(Uuid),

    /// Invalid multidimensional pivot table operation.
    #[error("Invalid pivot operation: {0}")]
    InvalidPivotOperation(String),

    /// Exporter failure for a specific format.
    #[error("Export failed ({format}): {detail}")]
    ExportError { format: String, detail: String },

    /// Output Management System (OMS) error.
    #[error("OMS error: {0}")]
    OmsError(String),

    /// Corrupted or incompatible `.snvo` output document file.
    #[error("Invalid output document format: {0}")]
    InvalidDocumentFormat(String),
}

impl From<zip::result::ZipError> for OutputError {
    fn from(err: zip::result::ZipError) -> Self {
        OutputError::ZipError(err.to_string())
    }
}

impl From<OutputError> for StatError {
    fn from(err: OutputError) -> Self {
        match err {
            OutputError::Core(e) => e,
            other => StatError::ComputationError(other.to_string()),
        }
    }
}
