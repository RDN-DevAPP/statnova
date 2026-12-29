//! # stat-output
//!
//! Output Viewer document model (`.snvo`), multidimensional 3D Pivot Table Engine
//! (Pivoting Trays, Transpose, exact coordinate permutation, APA Style TableLooks),
//! Output Management System (OMS), and 100% Pure-Rust multi-format exporters
//! (`.html`, `.docx`, `.xlsx`, `.pdf`, `.tex`, `.md`, `.txt`, `.json`).

#![deny(clippy::all)]

pub mod document;
pub mod error;
pub mod export;
pub mod oms;
pub mod pivot_engine;
pub mod sample;

/// Crate version from `Cargo.toml`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Human-readable roadmap stage in which this crate is implemented.
pub const TARGET_STAGE: &str = "Tahap 7";

/// Short description of this module and the `stat-core` version it links against.
pub fn module_info() -> &'static str {
    concat!(
        "stat-output (Tahap 7) built against stat-core ",
        env!("CARGO_PKG_VERSION")
    )
}

/// Version of `stat-core` linked by this crate.
pub fn core_version() -> &'static str {
    stat_core::VERSION
}

// Re-exports for ergonomic consumption by `stat-syntax` and Tauri backend.
pub use document::{MoveDirection, OutputDocument, OutputNode, OutputNodeKind, SnvoManifest};
pub use error::{OutputError, OutputResult};
pub use export::docx::export_document_docx_bytes;
pub use export::excel::export_document_xlsx;
pub use export::html::{export_document_html, render_grid_html, render_single_pivot_html};
pub use export::latex::{export_document_latex, render_grid_latex, render_single_pivot_latex};
pub use export::pdf::export_document_pdf_bytes;
pub use export::text::{
    export_document_json, export_document_markdown, export_document_plain_text,
    render_single_pivot_plain_text,
};
pub use export::{export_document, ExportFormat, ExportOptions, ExportScope, ExportSummary};
pub use oms::{CaptureOutcome, OmsFlushReport, OmsManager, OmsRule};
pub use pivot_engine::{
    apply_pivot_action, format_cell_for_style, format_p_value_for_style, render_pivot_grid,
    render_pivot_grid_with_style, CellAlign, DimensionTray, LayerSelectorInfo, PivotAction,
    PivotRenderOptions, RenderedBodyRow, RenderedDataCell, RenderedHeaderCell, RenderedPivotGrid,
};
pub use sample::{build_sample_3d_crosstab, create_sample_output_document};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_info_is_not_empty() {
        assert!(module_info().starts_with("stat-output"));
        assert!(!core_version().is_empty());
        assert_eq!(TARGET_STAGE, "Tahap 7");
    }
}
