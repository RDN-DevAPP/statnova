//! # stat-syntax
//!
//! Full IBM SPSS Statistics command syntax (`.sps`) lexer, recursive-descent parser
//! with error recovery, multi-dataset executor, **Paste** syntax generator, isolated
//! Python 3 / R subprocess bridge, and Production Facility (`.spj`) batch runner.

#![deny(clippy::all)]

pub mod ast;
pub mod bridge;
pub mod error;
pub mod executor;
pub mod generator;
pub mod lexer;
pub mod parser;
pub mod production;
pub mod session;
pub mod span;

/// Crate version from `Cargo.toml`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Human-readable roadmap stage in which this crate is implemented.
pub const TARGET_STAGE: &str = "Tahap 6";

/// Short description of this module and the `stat-core` version it links against.
pub fn module_info() -> &'static str {
    concat!(
        "stat-syntax (Tahap 6) built against stat-core ",
        env!("CARGO_PKG_VERSION")
    )
}

/// Version of `stat-core` linked by this crate.
pub fn core_version() -> &'static str {
    stat_core::VERSION
}

// Ergonomic facade re-exports.
pub use ast::{CommandNode, Script, Statement};
pub use bridge::{
    detect_script_runtimes, execute_external_script, BridgeExecutionOutput, RuntimeStatus,
    RuntimeStatusReport, ScriptBridgeConfig,
};
pub use error::{DiagnosticSeverity, SyntaxDiagnostic, SyntaxError, SyntaxResult};
pub use executor::{execute_ast, execute_script};
pub use generator::{
    generate_add_files, generate_aggregate, generate_autorecode, generate_compute,
    generate_count_values, generate_get_file, generate_long_to_wide, generate_match_files,
    generate_procedure_syntax, generate_rank_cases, generate_recode_different,
    generate_recode_same, generate_replace_missing, generate_save_outfile, generate_select_cases,
    generate_shift_values, generate_sort_cases, generate_sort_variables, generate_split_file,
    generate_transpose, generate_weight_cases, generate_wide_to_long, quote_spss_string,
    PasteSyntaxRequest,
};
pub use lexer::{tokenize, ScriptRuntime, Token, TokenKind};
pub use parser::{
    extract_command_at_line, extract_command_outline, parse_script, parse_script_tolerant,
    validate_script, CommandOutlineEntry,
};
pub use production::{
    load_production_job, render_report, run_production_job, save_production_job,
    substitute_parameters, BatchOutputFormat, ProductionJobReport, ProductionJobSpec,
};
pub use session::{ExecutionResult, SyntaxLogEntry, SyntaxLogStatus, SyntaxSession};
pub use span::{LineIndex, SourceSpan};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_info_is_not_empty() {
        assert!(module_info().starts_with("stat-syntax"));
        assert!(!core_version().is_empty());
        assert_eq!(TARGET_STAGE, "Tahap 6");
    }
}
