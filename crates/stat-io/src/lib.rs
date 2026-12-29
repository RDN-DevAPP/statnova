//! # stat-io
//!
//! File I/O and database connectivity for **StatNova**.
//!
//! Supported formats (100% Pure Rust):
//! * IBM SPSS System Files (`.sav` `$FL2`, `.zsav` `$FL3`) — reader & writer
//! * IBM SPSS Portable Files (`.por`) — reader & writer
//! * Stata (`.dta` formats 117–119) — reader & writer
//! * SAS (`.sas7bdat`, uncompressed & RLE `SASYZCRL`) — reader
//! * Excel & OpenDocument (`.xlsx`, `.xls`, `.ods`) — reader & `.xlsx` writer with `Variable_View`
//! * Delimited text (`.csv`, `.tsv`) — reader & writer
//! * Apache Parquet, JSON, NDJSON
//! * StatNova native project archive (`.snv`) — lossless ZIP roundtrip
//! * Database Wizard: [`database::SqliteConnector`] (default) and feature-gated [`database::OdbcConnector`]

#![deny(clippy::all)]

pub mod csv_io;
pub mod database;
pub mod error;
pub mod excel_io;
pub mod external_stats;
pub mod format;
pub mod parquet_json;
pub mod sanitize;
pub mod spss_por;
pub mod spss_sav;

use std::fs;
use std::path::Path;

use stat_core::dataset::Dataset;

pub use crate::csv_io::{read_csv, write_csv, CsvReadOptions, CsvWriteOptions};
pub use crate::database::{
    connect_database, validate_sql_identifier, ColumnInfo, DatabaseConfig, DatabaseConnector,
    ExportTableMode, OdbcConnector, SqliteConnector, TableInfo,
};
pub use crate::error::{IoError, IoResult};
pub use crate::excel_io::{
    list_excel_sheets, parse_cell_range, read_excel, write_excel, ExcelReadOptions, ExcelSheetInfo,
    ExcelWriteOptions,
};
pub use crate::external_stats::{read_dta, read_sas7bdat, write_dta};
pub use crate::format::{
    detect_format, FileFormat, FileInspection, IoCancelToken, ReadOptions, WriteOptions,
};
pub use crate::parquet_json::{
    read_json, read_parquet, read_snv, write_json, write_parquet, write_snv, JsonStyle,
};
pub use crate::sanitize::{sanitize_column_names, SanitizedColumn};
pub use crate::spss_por::{read_por, write_por};
pub use crate::spss_sav::{read_sav, write_sav, SavCompression, SavWriteOptions};

/// Crate version from `Cargo.toml`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Short module summary for diagnostics.
pub fn module_info() -> &'static str {
    concat!("stat-io v", env!("CARGO_PKG_VERSION"))
}

/// Reads any supported data or project file into a validated [`Dataset`].
pub fn read_dataset(path: impl AsRef<Path>, options: ReadOptions) -> IoResult<Dataset> {
    if let Some(cancel) = &options.cancel {
        cancel.check()?;
    }
    let path = path.as_ref();
    let format = match options.format {
        Some(f) => f,
        None => detect_format(path)?,
    };
    let name = options.dataset_name.as_deref();

    let ds = match format {
        FileFormat::Sav | FileFormat::Zsav => read_sav(path, name)?,
        FileFormat::Por => read_por(path, name)?,
        FileFormat::Csv => {
            let mut opts = options.csv;
            if opts.dataset_name.is_none() {
                opts.dataset_name = options.dataset_name;
            }
            read_csv(path, &opts)?
        }
        FileFormat::Tsv => {
            let mut opts = options.csv;
            if opts.delimiter.is_none() {
                opts.delimiter = Some(b'\t');
            }
            if opts.dataset_name.is_none() {
                opts.dataset_name = options.dataset_name;
            }
            read_csv(path, &opts)?
        }
        FileFormat::Xlsx | FileFormat::Xls | FileFormat::Ods => {
            let mut opts = options.excel;
            if opts.dataset_name.is_none() {
                opts.dataset_name = options.dataset_name;
            }
            read_excel(path, &opts)?
        }
        FileFormat::Parquet => read_parquet(path, name)?,
        FileFormat::Json => read_json(path, JsonStyle::Array, name)?,
        FileFormat::NdJson => read_json(path, JsonStyle::NdJson, name)?,
        FileFormat::Dta => read_dta(path, name)?,
        FileFormat::Sas7bdat => read_sas7bdat(path, name)?,
        FileFormat::StatNovaProject => read_snv(path)?,
    };

    if let Some(cancel) = &options.cancel {
        cancel.check()?;
    }
    Ok(ds)
}

/// Writes a [`Dataset`] to any supported writable file format.
pub fn write_dataset(
    dataset: &Dataset,
    path: impl AsRef<Path>,
    options: WriteOptions,
) -> IoResult<()> {
    if let Some(cancel) = &options.cancel {
        cancel.check()?;
    }
    let path = path.as_ref();
    let format = match options.format {
        Some(f) => f,
        None => crate::format::extension_format(path).ok_or_else(|| {
            IoError::UnsupportedFormat(format!(
                "cannot infer output format from '{}'",
                path.display()
            ))
        })?,
    };

    match format {
        FileFormat::Sav => {
            let mut opts = options.sav;
            opts.apply_filter = opts.apply_filter || options.apply_filter;
            write_sav(dataset, path, &opts)
        }
        FileFormat::Zsav => {
            let mut opts = options.sav;
            opts.compression = SavCompression::Zlib;
            opts.apply_filter = opts.apply_filter || options.apply_filter;
            write_sav(dataset, path, &opts)
        }
        FileFormat::Por => write_por(dataset, path, options.apply_filter),
        FileFormat::Csv => {
            let mut opts = options.csv;
            opts.apply_filter = opts.apply_filter || options.apply_filter;
            write_csv(dataset, path, &opts)
        }
        FileFormat::Tsv => {
            let mut opts = options.csv;
            opts.delimiter = b'\t';
            opts.apply_filter = opts.apply_filter || options.apply_filter;
            write_csv(dataset, path, &opts)
        }
        FileFormat::Xlsx => {
            let mut opts = options.excel;
            opts.apply_filter = opts.apply_filter || options.apply_filter;
            write_excel(dataset, path, &opts)
        }
        FileFormat::Xls | FileFormat::Ods => Err(IoError::UnsupportedFormat(format!(
            "writing {format:?} is not supported; export as .xlsx instead"
        ))),
        FileFormat::Parquet => write_parquet(dataset, path, options.apply_filter),
        FileFormat::Json => write_json(dataset, path, JsonStyle::Array, options.apply_filter),
        FileFormat::NdJson => write_json(dataset, path, JsonStyle::NdJson, options.apply_filter),
        FileFormat::Dta => write_dta(dataset, path, options.apply_filter),
        FileFormat::Sas7bdat => Err(IoError::UnsupportedFormat(
            "writing .sas7bdat is not supported (read-only format)".into(),
        )),
        FileFormat::StatNovaProject => write_snv(dataset, path),
    }
}

/// Inspects a file without loading all rows (format, byte size, Excel sheets).
pub fn inspect_file(path: impl AsRef<Path>) -> IoResult<FileInspection> {
    let path = path.as_ref();
    let meta = fs::metadata(path)?;
    let format = detect_format(path)?;
    let sheets = if matches!(format, FileFormat::Xlsx | FileFormat::Xls | FileFormat::Ods) {
        Some(list_excel_sheets(path)?)
    } else {
        None
    };
    let summary = sheets.as_ref().map(|s| {
        format!(
            "{} worksheet(s): {}",
            s.len(),
            s.iter()
                .map(|sh| sh.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )
    });
    Ok(FileInspection {
        format,
        size_bytes: meta.len(),
        sheets,
        summary,
    })
}
