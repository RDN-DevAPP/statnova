//! File format definitions, magic-byte + extension detection, unified I/O options,
//! and cooperative cancellation tokens.

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use zip::ZipArchive;

use crate::csv_io::{CsvReadOptions, CsvWriteOptions};
use crate::error::{IoError, IoResult};
use crate::excel_io::{ExcelReadOptions, ExcelSheetInfo, ExcelWriteOptions};
use crate::external_stats::SAS7BDAT_MAGIC;
use crate::parquet_json::SNV_MANIFEST_ENTRY;
use crate::spss_sav::SavWriteOptions;

/// Supported data and statistical project file formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileFormat {
    /// IBM SPSS System File (`.sav`, `$FL2`).
    Sav,
    /// Compressed IBM SPSS System File (`.zsav`, `$FL3`).
    Zsav,
    /// IBM SPSS Portable File (`.por`).
    Por,
    /// Comma-separated values (`.csv`).
    Csv,
    /// Tab-separated values (`.tsv`, `.txt`).
    Tsv,
    /// Microsoft Excel OpenXML workbook (`.xlsx`).
    Xlsx,
    /// Legacy Microsoft Excel workbook (`.xls`).
    Xls,
    /// OpenDocument spreadsheet (`.ods`).
    Ods,
    /// Apache Parquet (`.parquet`).
    Parquet,
    /// JSON array of records (`.json`).
    Json,
    /// Newline-delimited JSON (`.ndjson`, `.jsonl`).
    NdJson,
    /// Stata data file (`.dta`).
    Dta,
    /// SAS binary data file (`.sas7bdat`).
    Sas7bdat,
    /// StatNova lossless project archive (`.snv`).
    StatNovaProject,
}

/// Cooperative cancellation token for long-running imports and exports.
#[derive(Debug, Clone, Default)]
pub struct IoCancelToken(Arc<AtomicBool>);

impl IoCancelToken {
    /// Creates a new uncancelled token.
    pub fn new() -> Self {
        Self::default()
    }

    /// Requests cancellation.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// `true` if cancellation was requested.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    /// Returns `Err(IoError::Cancelled)` when cancelled.
    pub fn check(&self) -> IoResult<()> {
        if self.is_cancelled() {
            Err(IoError::Cancelled)
        } else {
            Ok(())
        }
    }
}

/// Options passed to [`crate::read_dataset`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReadOptions {
    /// Explicit format override (`None` = auto-detect via magic bytes & extension).
    pub format: Option<FileFormat>,
    /// Optional dataset name override.
    pub dataset_name: Option<String>,
    /// CSV / TSV options.
    pub csv: CsvReadOptions,
    /// Excel / ODS options.
    pub excel: ExcelReadOptions,
    /// Optional cancellation token.
    #[serde(skip)]
    pub cancel: Option<IoCancelToken>,
}

/// Options passed to [`crate::write_dataset`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WriteOptions {
    /// Explicit format override (`None` = detect from path extension).
    pub format: Option<FileFormat>,
    /// CSV / TSV options.
    pub csv: CsvWriteOptions,
    /// Excel options.
    pub excel: ExcelWriteOptions,
    /// SPSS `.sav` / `.zsav` options.
    pub sav: SavWriteOptions,
    /// Apply `Dataset::filter_variable` on export (for formats without option-level flag).
    pub apply_filter: bool,
    /// Optional cancellation token.
    #[serde(skip)]
    pub cancel: Option<IoCancelToken>,
}

/// Quick inspection summary returned by [`crate::inspect_file`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileInspection {
    /// Detected file format.
    pub format: FileFormat,
    /// File size in bytes.
    pub size_bytes: u64,
    /// Worksheet list when inspecting Excel / ODS files.
    pub sheets: Option<Vec<ExcelSheetInfo>>,
    /// Brief human-readable summary.
    pub summary: Option<String>,
}

/// Detects format from file magic bytes first, falling back to extension.
pub fn detect_format(path: impl AsRef<Path>) -> IoResult<FileFormat> {
    let path = path.as_ref();
    if path.is_file() {
        let mut file = File::open(path)?;
        let mut buf = [0u8; 512];
        let n = file.read(&mut buf)?;
        let head = &buf[..n];

        if head.starts_with(b"$FL2") {
            return Ok(FileFormat::Sav);
        }
        if head.starts_with(b"$FL3") {
            return Ok(FileFormat::Zsav);
        }
        if head.starts_with(b"PAR1") {
            return Ok(FileFormat::Parquet);
        }
        if head.starts_with(b"<stata_dta>") {
            return Ok(FileFormat::Dta);
        }
        if head.len() >= 32 && head[..32] == SAS7BDAT_MAGIC {
            return Ok(FileFormat::Sas7bdat);
        }
        if head.starts_with(b"PK\x03\x04") {
            if let Ok(f) = File::open(path) {
                if let Ok(mut archive) = ZipArchive::new(f) {
                    if archive.by_name(SNV_MANIFEST_ENTRY).is_ok() {
                        return Ok(FileFormat::StatNovaProject);
                    }
                }
            }
            return match extension_format(path) {
                Some(FileFormat::Ods) => Ok(FileFormat::Ods),
                Some(FileFormat::StatNovaProject) => Ok(FileFormat::StatNovaProject),
                _ => Ok(FileFormat::Xlsx),
            };
        }
        // SPSS Portable contains "SPSSPORT" or "SPSS PORT FILE" in its 512-byte header.
        if head.windows(8).any(|w| w == b"SPSSPORT")
            || head.windows(14).any(|w| w == b"SPSS PORT FILE")
        {
            return Ok(FileFormat::Por);
        }
    }

    extension_format(path).ok_or_else(|| {
        IoError::UnsupportedFormat(format!(
            "cannot determine file format for '{}'",
            path.display()
        ))
    })
}

/// Maps a file extension (case-insensitive) to [`FileFormat`].
pub fn extension_format(path: &Path) -> Option<FileFormat> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "sav" => Some(FileFormat::Sav),
        "zsav" => Some(FileFormat::Zsav),
        "por" => Some(FileFormat::Por),
        "csv" => Some(FileFormat::Csv),
        "tsv" | "txt" => Some(FileFormat::Tsv),
        "xlsx" | "xlsm" => Some(FileFormat::Xlsx),
        "xls" => Some(FileFormat::Xls),
        "ods" => Some(FileFormat::Ods),
        "parquet" | "pq" => Some(FileFormat::Parquet),
        "json" => Some(FileFormat::Json),
        "ndjson" | "jsonl" => Some(FileFormat::NdJson),
        "dta" => Some(FileFormat::Dta),
        "sas7bdat" => Some(FileFormat::Sas7bdat),
        "snv" => Some(FileFormat::StatNovaProject),
        _ => None,
    }
}
