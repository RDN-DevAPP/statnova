//! Parquet, JSON / NDJSON, and the native StatNova Project (`.snv`) format.
//!
//! A `.snv` file is a standard ZIP archive containing:
//! * `statnova_manifest.json` — format version and provenance
//! * `data.parquet` — compressed columnar data
//! * `metadata.json` — full SPSS dictionary, MR sets, split file, weights, filter, attributes

use std::fs::File;
use std::io::{Cursor, Read, Write};
use std::path::Path;

use chrono::{DateTime, Utc};
use indexmap::IndexMap;
use polars::prelude::{
    JsonFormat, JsonReader, JsonWriter, ParquetReader, ParquetWriter, SerReader, SerWriter,
};
use serde::{Deserialize, Serialize};
use stat_core::dataset::{Dataset, DatasetParts};
use stat_core::metadata::{MultipleResponseSet, SplitFileConfig, VariableMetadata};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::error::{IoError, IoResult};
use crate::sanitize::sanitize_column_names;

/// Entry name for the `.snv` manifest inside the ZIP archive.
pub const SNV_MANIFEST_ENTRY: &str = "statnova_manifest.json";
const SNV_DATA_ENTRY: &str = "data.parquet";
const SNV_METADATA_ENTRY: &str = "metadata.json";
const SNV_FORMAT_VERSION: u32 = 1;

/// JSON serialization style.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonStyle {
    /// Standard JSON array of objects (`[{...}, {...}]`).
    Array,
    /// Newline-delimited JSON (`{...}\n{...}`).
    NdJson,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SnvManifest {
    format_version: u32,
    app: String,
    created_at: DateTime<Utc>,
    dataset_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SnvMetadata {
    variables: IndexMap<String, VariableMetadata>,
    multiple_response_sets: IndexMap<String, MultipleResponseSet>,
    weight_variable: Option<String>,
    filter_variable: Option<String>,
    split_file: SplitFileConfig,
    custom_attributes: IndexMap<String, String>,
}

fn sanitize_and_wrap_df(
    mut df: polars::prelude::DataFrame,
    path: &Path,
    dataset_name: Option<&str>,
) -> IoResult<Dataset> {
    let raw_headers: Vec<String> = df
        .get_column_names()
        .into_iter()
        .map(|s| s.to_string())
        .collect();
    let sanitized = sanitize_column_names(&raw_headers);
    let new_names: Vec<String> = sanitized.iter().map(|c| c.name.clone()).collect();
    df.set_column_names(&new_names)?;

    let name = dataset_name
        .map(str::to_string)
        .or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "DataSet1".into());

    let mut ds = Dataset::from_dataframe(name, df)?;
    ds.file_path = Some(path.to_path_buf());
    for col in &sanitized {
        if let Some(label) = &col.original_label {
            ds.update_metadata(&col.name, |m| {
                m.label = Some(label.clone());
                Ok(())
            })?;
        }
    }
    ds.is_modified = false;
    Ok(ds)
}

// ---------------------------------------------------------------------------
// Parquet
// ---------------------------------------------------------------------------

/// Reads an Apache Parquet file into a [`Dataset`].
pub fn read_parquet(path: impl AsRef<Path>, dataset_name: Option<&str>) -> IoResult<Dataset> {
    let path = path.as_ref();
    let file = File::open(path)?;
    let df = ParquetReader::new(file).finish()?;
    sanitize_and_wrap_df(df, path, dataset_name)
}

/// Writes a [`Dataset`] to an Apache Parquet file.
pub fn write_parquet(
    dataset: &Dataset,
    path: impl AsRef<Path>,
    apply_filter: bool,
) -> IoResult<()> {
    let mut df = if apply_filter {
        dataset.filtered_dataframe()?
    } else {
        dataset.dataframe().clone()
    };
    let file = File::create(path)?;
    ParquetWriter::new(file).finish(&mut df)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// JSON & NDJSON
// ---------------------------------------------------------------------------

/// Reads a JSON array or NDJSON file into a [`Dataset`].
pub fn read_json(
    path: impl AsRef<Path>,
    style: JsonStyle,
    dataset_name: Option<&str>,
) -> IoResult<Dataset> {
    let path = path.as_ref();
    let file = File::open(path)?;
    let fmt = match style {
        JsonStyle::Array => JsonFormat::Json,
        JsonStyle::NdJson => JsonFormat::JsonLines,
    };
    let df = JsonReader::new(file).with_json_format(fmt).finish()?;
    sanitize_and_wrap_df(df, path, dataset_name)
}

/// Writes a [`Dataset`] as a JSON array or NDJSON file.
pub fn write_json(
    dataset: &Dataset,
    path: impl AsRef<Path>,
    style: JsonStyle,
    apply_filter: bool,
) -> IoResult<()> {
    let mut df = if apply_filter {
        dataset.filtered_dataframe()?
    } else {
        dataset.dataframe().clone()
    };
    let fmt = match style {
        JsonStyle::Array => JsonFormat::Json,
        JsonStyle::NdJson => JsonFormat::JsonLines,
    };
    let file = File::create(path)?;
    JsonWriter::new(file)
        .with_json_format(fmt)
        .finish(&mut df)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// StatNova Native Project (.snv)
// ---------------------------------------------------------------------------

/// Writes a [`Dataset`] losslessly to a `.snv` ZIP archive.
pub fn write_snv(dataset: &Dataset, path: impl AsRef<Path>) -> IoResult<()> {
    let file = File::create(path.as_ref())?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    let manifest = SnvManifest {
        format_version: SNV_FORMAT_VERSION,
        app: "StatNova".into(),
        created_at: Utc::now(),
        dataset_name: dataset.name.clone(),
    };
    zip.start_file(SNV_MANIFEST_ENTRY, opts)
        .map_err(|e| IoError::ZipError(e.to_string()))?;
    zip.write_all(&serde_json::to_vec_pretty(&manifest)?)?;

    let mut parquet_buf = Vec::new();
    let mut df = dataset.dataframe().clone();
    ParquetWriter::new(&mut parquet_buf).finish(&mut df)?;
    zip.start_file(SNV_DATA_ENTRY, opts)
        .map_err(|e| IoError::ZipError(e.to_string()))?;
    zip.write_all(&parquet_buf)?;

    let meta = SnvMetadata {
        variables: dataset.variables().clone(),
        multiple_response_sets: dataset.multiple_response_sets().clone(),
        weight_variable: dataset.weight_variable().map(str::to_string),
        filter_variable: dataset.filter_variable().map(str::to_string),
        split_file: dataset.split_file().clone(),
        custom_attributes: dataset.custom_attributes.clone(),
    };
    zip.start_file(SNV_METADATA_ENTRY, opts)
        .map_err(|e| IoError::ZipError(e.to_string()))?;
    zip.write_all(&serde_json::to_vec_pretty(&meta)?)?;

    zip.finish().map_err(|e| IoError::ZipError(e.to_string()))?;
    Ok(())
}

/// Reads a `.snv` ZIP archive losslessly back into a [`Dataset`].
pub fn read_snv(path: impl AsRef<Path>) -> IoResult<Dataset> {
    let path = path.as_ref();
    let file = File::open(path)?;
    let mut archive = ZipArchive::new(file).map_err(|e| IoError::ZipError(e.to_string()))?;

    let manifest: SnvManifest = {
        let mut entry =
            archive
                .by_name(SNV_MANIFEST_ENTRY)
                .map_err(|e| IoError::CorruptedFile {
                    format: "SNV".into(),
                    detail: format!("missing {SNV_MANIFEST_ENTRY}: {e}"),
                })?;
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf)?;
        serde_json::from_slice(&buf)?
    };
    if manifest.format_version != SNV_FORMAT_VERSION {
        return Err(IoError::UnsupportedFormat(format!(
            "unsupported .snv version {}",
            manifest.format_version
        )));
    }

    let df = {
        let mut entry = archive
            .by_name(SNV_DATA_ENTRY)
            .map_err(|e| IoError::CorruptedFile {
                format: "SNV".into(),
                detail: format!("missing {SNV_DATA_ENTRY}: {e}"),
            })?;
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf)?;
        ParquetReader::new(Cursor::new(buf)).finish()?
    };

    let meta: SnvMetadata = {
        let mut entry =
            archive
                .by_name(SNV_METADATA_ENTRY)
                .map_err(|e| IoError::CorruptedFile {
                    format: "SNV".into(),
                    detail: format!("missing {SNV_METADATA_ENTRY}: {e}"),
                })?;
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf)?;
        serde_json::from_slice(&buf)?
    };

    let ds = Dataset::from_parts(DatasetParts {
        name: manifest.dataset_name,
        file_path: Some(path.to_path_buf()),
        df,
        variables: meta.variables,
        multiple_response_sets: meta.multiple_response_sets,
        weight_variable: meta.weight_variable,
        filter_variable: meta.filter_variable,
        split_file: meta.split_file,
        custom_attributes: meta.custom_attributes,
    })?;
    Ok(ds)
}
