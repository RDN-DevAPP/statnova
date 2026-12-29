//! Structured syntax diagnostics and error types for `stat-syntax`.

use serde::{Deserialize, Serialize};
use stat_core::error::StatError;
use thiserror::Error;

use crate::span::SourceSpan;

/// Severity level of a syntax diagnostic reported by the lexer, parser, or validator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticSeverity {
    /// Fatal syntax error preventing execution.
    Error,
    /// Non-fatal advisory warning.
    Warning,
}

/// One diagnostic entry with exact source location, code, message, and optional hint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyntaxDiagnostic {
    /// Error or warning.
    pub severity: DiagnosticSeverity,
    /// Span inside the SPSS syntax script.
    pub span: SourceSpan,
    /// Machine-readable diagnostic code (e.g. `"SYNTAX_UNEXPECTED_TOKEN"`).
    pub code: String,
    /// Human-readable description.
    pub message: String,
    /// Optional suggestion to fix the issue.
    pub hint: Option<String>,
}

impl SyntaxDiagnostic {
    /// Creates an error diagnostic.
    pub fn error(
        span: SourceSpan,
        code: impl Into<String>,
        message: impl Into<String>,
        hint: Option<String>,
    ) -> Self {
        Self {
            severity: DiagnosticSeverity::Error,
            span,
            code: code.into(),
            message: message.into(),
            hint,
        }
    }

    /// Creates a warning diagnostic.
    pub fn warning(
        span: SourceSpan,
        code: impl Into<String>,
        message: impl Into<String>,
        hint: Option<String>,
    ) -> Self {
        Self {
            severity: DiagnosticSeverity::Warning,
            span,
            code: code.into(),
            message: message.into(),
            hint,
        }
    }
}

/// Result alias for `stat-syntax` operations.
pub type SyntaxResult<T> = Result<T, SyntaxError>;

/// Error type for SPSS syntax lexing, parsing, execution, scripting bridge, and production jobs.
#[derive(Debug, Error)]
pub enum SyntaxError {
    /// Lexical tokenization error.
    #[error("Lex error at line {}, col {}: {message}", span.start_line, span.start_col)]
    LexError { span: SourceSpan, message: String },

    /// Grammatical parse error.
    #[error(
        "Parse error at line {}, col {}: {message} (expected {expected})",
        span.start_line,
        span.start_col
    )]
    ParseError {
        span: SourceSpan,
        message: String,
        expected: String,
    },

    /// One or more diagnostics collected during script parsing with error recovery.
    #[error("Syntax script contains {} error(s)", .0.len())]
    MultipleDiagnostics(Vec<SyntaxDiagnostic>),

    /// Runtime failure while executing a specific SPSS command.
    #[error(
        "Runtime error in {command} (line {}): {message}",
        span.start_line
    )]
    RuntimeError {
        command: String,
        span: SourceSpan,
        message: String,
    },

    /// Statistical procedure command was parsed cleanly but is not yet registered in `ProcedureRegistry`.
    #[error("Procedure '{command}' (id '{procedure_id}') is not registered in ProcedureRegistry")]
    ProcedureNotRegistered {
        command: String,
        procedure_id: String,
    },

    /// Named or active dataset could not be found in the session.
    #[error("Dataset not found: {0}")]
    DatasetNotFound(String),

    /// External Python3 or R runtime is disabled or missing on the host.
    #[error("{runtime} scripting bridge unavailable: {detail}")]
    BridgeUnavailable { runtime: String, detail: String },

    /// External Python3 or R script exited with non-zero status.
    #[error("{runtime} script failed (exit={exit_code:?}): {stderr}")]
    BridgeExecutionFailed {
        runtime: String,
        exit_code: Option<i32>,
        stderr: String,
    },

    /// External Python3 or R script exceeded the configured timeout.
    #[error("{runtime} script timed out after {timeout_secs}s")]
    BridgeTimeout { runtime: String, timeout_secs: u64 },

    /// Execution was cancelled by the caller or user.
    #[error("Syntax execution cancelled")]
    Cancelled,

    /// Underlying `stat-core` error.
    #[error(transparent)]
    Core(#[from] StatError),

    /// Underlying `stat-io` error.
    #[error(transparent)]
    Io(#[from] stat_io::IoError),

    /// Underlying `stat-transform` error.
    #[error(transparent)]
    Transform(#[from] stat_transform::TransformError),

    /// Filesystem I/O error.
    #[error("I/O error: {0}")]
    StdIo(#[from] std::io::Error),

    /// JSON serialization/deserialization error.
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
}

impl From<SyntaxError> for StatError {
    fn from(err: SyntaxError) -> Self {
        match err {
            SyntaxError::Cancelled => StatError::Cancelled,
            SyntaxError::Core(e) => e,
            SyntaxError::Io(e) => StatError::from(e),
            SyntaxError::Transform(e) => StatError::from(e),
            SyntaxError::ProcedureNotRegistered { procedure_id, .. } => {
                StatError::ProcedureNotFound(procedure_id)
            }
            other => StatError::ComputationError(other.to_string()),
        }
    }
}
