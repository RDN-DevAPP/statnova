//! File inspection, import, open, save, and export IPC commands backed by `stat-io`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use stat_core::prelude::{DatasetSummary, SerializedStatError};
use stat_io::{
    list_excel_sheets as io_list_excel_sheets, CsvReadOptions, CsvWriteOptions, ExcelReadOptions,
    ExcelSheetInfo, ExcelWriteOptions, FileFormat, FileInspection, ReadOptions, SavCompression,
    SavWriteOptions, WriteOptions,
};
use tauri::{AppHandle, State};

use crate::events::{emit_dataset_changed, emit_status_message, StatusLevel};
use crate::state::{to_ipc_io_error, AppState};

/// Optional import configuration sent from the Open / Import dialog.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OpenFileRequest {
    /// Explicit format override (`None` = detect automatically).
    pub format: Option<FileFormat>,
    /// Excel worksheet name.
    pub sheet: Option<String>,
    /// Excel A1 cell range (e.g. `"B2:F100"`).
    pub cell_range: Option<String>,
    /// Whether the first row holds variable names.
    pub has_header: Option<bool>,
    /// Single-byte CSV delimiter character (`","`, `";"`, `"\t"`, `"|"`).
    pub delimiter: Option<String>,
    /// Treat comma as decimal separator in CSV.
    pub decimal_comma: Option<bool>,
    /// Optional character encoding label (e.g. `"windows-1252"`).
    pub encoding: Option<String>,
}

/// Optional export configuration sent from Save As / Export commands.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SaveFileRequest {
    /// Explicit output format override.
    pub format: Option<FileFormat>,
    /// Compression mode for `.sav` / `.zsav`.
    pub sav_compression: Option<SavCompression>,
    /// Export value labels instead of numeric codes (CSV / Excel).
    pub write_value_labels: Option<bool>,
    /// Include `Variable_View` sheet when writing `.xlsx`.
    pub include_variable_view_sheet: Option<bool>,
    /// Use comma as decimal separator when writing CSV.
    pub decimal_comma: Option<bool>,
    /// Apply active `Filter` (`SELECT IF`) during export.
    pub apply_filter: Option<bool>,
}

fn build_read_options(req: Option<OpenFileRequest>) -> ReadOptions {
    let Some(r) = req else {
        return ReadOptions::default();
    };
    let mut csv = CsvReadOptions::default();
    if let Some(delim) = r.delimiter.as_deref() {
        if let Some(b) = delim.as_bytes().first().copied() {
            csv.delimiter = Some(b);
        }
    }
    if let Some(hdr) = r.has_header {
        csv.has_header = hdr;
    }
    if let Some(dc) = r.decimal_comma {
        csv.decimal_comma = dc;
    }
    if r.encoding.is_some() {
        csv.encoding = r.encoding;
    }

    let mut excel = ExcelReadOptions {
        sheet: r.sheet,
        cell_range: r.cell_range,
        ..Default::default()
    };
    if let Some(hdr) = r.has_header {
        excel.read_variable_names = hdr;
    }

    ReadOptions {
        format: r.format,
        dataset_name: None,
        csv,
        excel,
        cancel: None,
    }
}

fn build_write_options(req: Option<SaveFileRequest>) -> WriteOptions {
    let Some(r) = req else {
        return WriteOptions::default();
    };
    let mut csv = CsvWriteOptions::default();
    if let Some(v) = r.write_value_labels {
        csv.write_value_labels = v;
    }
    if let Some(dc) = r.decimal_comma {
        csv.decimal_comma = dc;
    }

    let mut excel = ExcelWriteOptions::default();
    if let Some(v) = r.write_value_labels {
        excel.write_value_labels = v;
    }
    if let Some(vv) = r.include_variable_view_sheet {
        excel.include_variable_view_sheet = vv;
    }

    let mut sav = SavWriteOptions::default();
    if let Some(comp) = r.sav_compression {
        sav.compression = comp;
    }

    WriteOptions {
        format: r.format,
        csv,
        excel,
        sav,
        apply_filter: r.apply_filter.unwrap_or(false),
        cancel: None,
    }
}

/// Inspects a file's format, byte size, and Excel sheets without loading all data.
#[tauri::command]
pub fn inspect_file(path: String) -> Result<FileInspection, SerializedStatError> {
    stat_io::inspect_file(PathBuf::from(path)).map_err(to_ipc_io_error)
}

/// Lists worksheets in an `.xlsx` / `.xls` / `.ods` workbook.
#[tauri::command]
pub fn list_excel_sheets(path: String) -> Result<Vec<ExcelSheetInfo>, SerializedStatError> {
    io_list_excel_sheets(PathBuf::from(path)).map_err(to_ipc_io_error)
}

/// Reads any supported data/project file via `stat-io` into the multi-dataset session.
#[tauri::command]
pub fn open_dataset_file(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    options: Option<OpenFileRequest>,
) -> Result<DatasetSummary, SerializedStatError> {
    let t0 = std::time::Instant::now();
    let path_buf = PathBuf::from(&path);
    let read_opts = build_read_options(options);
    let format_label = read_opts
        .format
        .map(|f| format!("{f:?}"))
        .unwrap_or_else(|| "Auto".to_string());
    let summary = match state.open_file(&path_buf, read_opts) {
        Ok(s) => s,
        Err(e) => {
            tracing::error!(path = %path, format = %format_label, error = %e.message, "Failed to open dataset file");
            return Err(e);
        }
    };
    let elapsed_ms = t0.elapsed().as_millis();
    tracing::info!(
        path = %path,
        format = %format_label,
        rows = summary.row_count,
        vars = summary.var_count,
        duration_ms = elapsed_ms,
        "Opened dataset file"
    );
    emit_dataset_changed(&app, &state)?;
    emit_status_message(
        &app,
        format!(
            "Opened '{}' ({} cases, {} vars)",
            path_buf
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or(path),
            summary.row_count,
            summary.var_count
        ),
        StatusLevel::Info,
    )?;
    Ok(summary)
}

/// Saves or exports the active dataset to `path` (or its current `file_path` when `path` is `None`).
#[tauri::command]
pub fn save_dataset_file(
    app: AppHandle,
    state: State<'_, AppState>,
    path: Option<String>,
    options: Option<SaveFileRequest>,
) -> Result<DatasetSummary, SerializedStatError> {
    let t0 = std::time::Instant::now();
    let path_buf = path.as_deref().map(PathBuf::from);
    let write_opts = build_write_options(options);
    let format_label = write_opts
        .format
        .map(|f| format!("{f:?}"))
        .unwrap_or_else(|| "Auto".to_string());
    let summary = match state.save_active_file(path_buf.as_deref(), write_opts) {
        Ok(s) => s,
        Err(e) => {
            tracing::error!(path = ?path, format = %format_label, error = %e.message, "Failed to save dataset file");
            return Err(e);
        }
    };
    let elapsed_ms = t0.elapsed().as_millis();
    let saved_path = summary
        .file_path
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| summary.name.clone());
    tracing::info!(
        path = %saved_path,
        format = %format_label,
        duration_ms = elapsed_ms,
        "Saved dataset file"
    );
    emit_dataset_changed(&app, &state)?;
    emit_status_message(&app, format!("Saved '{saved_path}'"), StatusLevel::Info)?;
    Ok(summary)
}
