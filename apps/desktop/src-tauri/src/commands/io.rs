//! File inspection, import, open, save, and export IPC commands backed by `stat-io`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use stat_core::prelude::{DatasetSummary, SerializedStatError};
use stat_io::{
    list_excel_sheets as io_list_excel_sheets, CsvReadOptions, CsvWriteOptions, DatabaseConnector,
    ExcelReadOptions, ExcelSheetInfo, ExcelWriteOptions, FileFormat, FileInspection, ReadOptions,
    SavCompression, SavWriteOptions, SqliteConnector, TableInfo, WriteOptions,
};
use tauri::{AppHandle, Manager};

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
pub async fn inspect_file(path: String) -> Result<FileInspection, SerializedStatError> {
    tauri::async_runtime::spawn_blocking(move || {
        stat_io::inspect_file(PathBuf::from(path)).map_err(to_ipc_io_error)
    })
    .await
    .map_err(|e| {
        SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
            "Worker task failed: {e}"
        )))
    })?
}

/// Lists worksheets in an `.xlsx` / `.xls` / `.ods` workbook.
#[tauri::command]
pub async fn list_excel_sheets(path: String) -> Result<Vec<ExcelSheetInfo>, SerializedStatError> {
    tauri::async_runtime::spawn_blocking(move || {
        io_list_excel_sheets(PathBuf::from(path)).map_err(to_ipc_io_error)
    })
    .await
    .map_err(|e| {
        SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
            "Worker task failed: {e}"
        )))
    })?
}

/// Reads any supported data/project file via `stat-io` into the multi-dataset session.
#[tauri::command]
pub async fn open_dataset_file(
    app: AppHandle,
    path: String,
    options: Option<OpenFileRequest>,
) -> Result<DatasetSummary, SerializedStatError> {
    let app_clone = app.clone();
    let path_for_task = path.clone();
    let summary = tauri::async_runtime::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        let t0 = std::time::Instant::now();
        let path_buf = PathBuf::from(&path_for_task);
        let read_opts = build_read_options(options);
        let format_label = read_opts
            .format
            .map(|f| format!("{f:?}"))
            .unwrap_or_else(|| "Auto".to_string());
        let summary = match state.open_file(&path_buf, read_opts) {
            Ok(s) => s,
            Err(e) => {
                tracing::error!(path = %path_for_task, format = %format_label, error = %e.message, "Failed to open dataset file");
                return Err(e);
            }
        };
        tracing::info!(
            path = %path_for_task,
            format = %format_label,
            rows = summary.row_count,
            vars = summary.var_count,
            duration_ms = t0.elapsed().as_millis(),
            "Opened dataset file"
        );
        Ok(summary)
    })
    .await
    .map_err(|e| {
        SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
            "Worker task failed: {e}"
        )))
    })??;

    let state = app.state::<AppState>();
    let path_buf = PathBuf::from(&path);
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
pub async fn save_dataset_file(
    app: AppHandle,
    path: Option<String>,
    options: Option<SaveFileRequest>,
) -> Result<DatasetSummary, SerializedStatError> {
    let app_clone = app.clone();
    let summary = tauri::async_runtime::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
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
        let saved_path = summary
            .file_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| summary.name.clone());
        tracing::info!(
            path = %saved_path,
            format = %format_label,
            duration_ms = t0.elapsed().as_millis(),
            "Saved dataset file"
        );
        Ok(summary)
    })
    .await
    .map_err(|e| {
        SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
            "Worker task failed: {e}"
        )))
    })??;

    let state = app.state::<AppState>();
    let saved_path = summary
        .file_path
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| summary.name.clone());
    emit_dataset_changed(&app, &state)?;
    emit_status_message(&app, format!("Saved '{saved_path}'"), StatusLevel::Info)?;
    Ok(summary)
}

/// Lists tables and views in a local SQLite database file for the Database Import Wizard.
#[tauri::command]
pub async fn list_sqlite_tables(path: String) -> Result<Vec<TableInfo>, SerializedStatError> {
    tauri::async_runtime::spawn_blocking(move || {
        let conn = SqliteConnector::open(&path).map_err(to_ipc_io_error)?;
        conn.list_tables().map_err(to_ipc_io_error)
    })
    .await
    .map_err(|e| {
        SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
            "Worker task failed: {e}"
        )))
    })?
}

/// Executes a SQL query against a local SQLite database and loads the result as a new dataset.
#[tauri::command]
pub async fn import_sqlite_query(
    app: AppHandle,
    path: String,
    sql: String,
    dataset_name: Option<String>,
) -> Result<DatasetSummary, SerializedStatError> {
    let app_clone = app.clone();
    let summary = tauri::async_runtime::spawn_blocking(move || {
        let conn = SqliteConnector::open(&path).map_err(to_ipc_io_error)?;
        let name = dataset_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("SQLiteQuery");
        let ds = conn.import_query(&sql, name).map_err(to_ipc_io_error)?;
        let state = app_clone.state::<AppState>();
        state.insert_loaded_dataset(ds)
    })
    .await
    .map_err(|e| {
        SerializedStatError::from(stat_core::prelude::StatError::ComputationError(format!(
            "Worker task failed: {e}"
        )))
    })??;

    let state = app.state::<AppState>();
    emit_dataset_changed(&app, &state)?;
    emit_status_message(
        &app,
        format!(
            "Imported SQLite query '{}' ({} cases, {} vars)",
            summary.name, summary.row_count, summary.var_count
        ),
        StatusLevel::Info,
    )?;
    Ok(summary)
}
