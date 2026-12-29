//! CSV, TSV, and delimited text reader/writer with SPSS Text Import Wizard options.

use std::fs::File;
use std::io::{Cursor, Read};
use std::path::Path;

use encoding_rs::Encoding;
use indexmap::IndexMap;
use polars::prelude::{
    Column, CsvEncoding, CsvParseOptions, CsvReadOptions as PolarsCsvReadOptions, CsvWriter,
    DataFrame, DataType, NamedFrom, NullValues, PlSmallStr, SerReader, SerWriter, Series,
};
use serde::{Deserialize, Serialize};
use stat_core::dataset::{format_numeric, Dataset, DatasetParts};
use stat_core::metadata::{SplitFileConfig, VariableMetadata};

use crate::error::{IoError, IoResult};
use crate::sanitize::sanitize_column_names;

/// Options for reading CSV / TSV / delimited text files.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CsvReadOptions {
    /// Column separator (`None` = auto-detect from `,`, `;`, `\t`, `|`).
    pub delimiter: Option<u8>,
    /// Quote character (default `b'"'`).
    pub quote_char: u8,
    /// Whether the first row after `skip_rows` contains column names.
    pub has_header: bool,
    /// Number of leading rows to skip before reading.
    pub skip_rows: usize,
    /// Tokens treated as system-missing (`null`).
    pub null_values: Vec<String>,
    /// Treat `,` as the decimal separator (European / Indonesian format).
    pub decimal_comma: bool,
    /// Optional encoding label (e.g. `"windows-1252"`). `None` tries UTF-8 then Windows-1252.
    pub encoding: Option<String>,
    /// Number of rows scanned to infer column types (`None` = all rows).
    pub infer_schema_rows: Option<usize>,
    /// Optional dataset name override.
    pub dataset_name: Option<String>,
}

impl Default for CsvReadOptions {
    fn default() -> Self {
        Self {
            delimiter: None,
            quote_char: b'"',
            has_header: true,
            skip_rows: 0,
            null_values: vec![
                "".into(),
                "NA".into(),
                "N/A".into(),
                "NULL".into(),
                "null".into(),
                ".".into(),
            ],
            decimal_comma: false,
            encoding: None,
            infer_schema_rows: Some(1000),
            dataset_name: None,
        }
    }
}

/// Options for writing CSV / TSV files.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CsvWriteOptions {
    /// Column separator (default `b','`).
    pub delimiter: u8,
    /// Write column names as the first row.
    pub include_header: bool,
    /// Write SPSS value labels instead of raw codes where labels exist.
    pub write_value_labels: bool,
    /// Format floating-point numbers using `,` as decimal separator.
    pub decimal_comma: bool,
    /// Export only cases selected by `Dataset::filter_variable`.
    pub apply_filter: bool,
}

impl Default for CsvWriteOptions {
    fn default() -> Self {
        Self {
            delimiter: b',',
            include_header: true,
            write_value_labels: false,
            decimal_comma: false,
            apply_filter: false,
        }
    }
}

/// Decodes raw bytes into UTF-8 using an explicit label or UTF-8 → Windows-1252 fallback.
fn decode_to_utf8_bytes(raw: &[u8], encoding_label: Option<&str>) -> IoResult<Vec<u8>> {
    if let Some(label) = encoding_label {
        let enc = Encoding::for_label(label.as_bytes()).ok_or_else(|| {
            IoError::EncodingError(format!("unknown character encoding '{label}'"))
        })?;
        let (cow, _, had_errors) = enc.decode(raw);
        if had_errors {
            return Err(IoError::EncodingError(format!(
                "failed to decode input as {}",
                enc.name()
            )));
        }
        return Ok(cow.into_owned().into_bytes());
    }

    // Handle UTF-16 BOM if present.
    if let Some((enc, bom_len)) = Encoding::for_bom(raw) {
        let rest = &raw[bom_len..];
        if enc != encoding_rs::UTF_8 {
            let (cow, _, _) = enc.decode(rest);
            return Ok(cow.into_owned().into_bytes());
        }
        return Ok(rest.to_vec());
    }

    if std::str::from_utf8(raw).is_ok() {
        return Ok(raw.to_vec());
    }

    let (cow, _, _) = encoding_rs::WINDOWS_1252.decode(raw);
    Ok(cow.into_owned().into_bytes())
}

/// Counts candidate delimiter occurrences outside quotes on a single line.
fn count_unquoted(line: &str, delim: u8, quote: u8) -> usize {
    let mut in_quotes = false;
    let mut count = 0usize;
    for &b in line.as_bytes() {
        if b == quote {
            in_quotes = !in_quotes;
        } else if !in_quotes && b == delim {
            count += 1;
        }
    }
    count
}

/// Auto-detects the delimiter among `,`, `;`, `\t`, `|` from sample lines.
pub fn detect_delimiter(text: &str, skip_rows: usize, quote_char: u8, decimal_comma: bool) -> u8 {
    let candidates: &[u8] = if decimal_comma { b";\t|," } else { b",;\t|" };

    let sample_lines: Vec<&str> = text
        .lines()
        .skip(skip_rows)
        .filter(|l| !l.trim().is_empty())
        .take(10)
        .collect();

    if sample_lines.is_empty() {
        return b',';
    }

    let mut best_delim = b',';
    let mut best_score = 0usize;

    for &delim in candidates {
        let counts: Vec<usize> = sample_lines
            .iter()
            .map(|l| count_unquoted(l, delim, quote_char))
            .collect();
        let first = counts[0];
        if first == 0 {
            continue;
        }
        let consistent = counts.iter().filter(|&&c| c == first).count();
        // Prefer delimiters that appear consistently across lines and yield more columns.
        let score = consistent * 100 + first;
        if score > best_score {
            best_score = score;
            best_delim = delim;
        }
    }

    best_delim
}

/// Parses the first logical CSV record (respecting quotes) and returns `(fields, consumed_bytes)`.
fn parse_first_csv_record(bytes: &[u8], delim: u8, quote: u8) -> Option<(Vec<String>, usize)> {
    if bytes.is_empty() {
        return None;
    }
    let mut fields = Vec::new();
    let mut cur = Vec::new();
    let mut in_quotes = false;
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if in_quotes {
            if b == quote {
                if i + 1 < bytes.len() && bytes[i + 1] == quote {
                    cur.push(quote);
                    i += 2;
                    continue;
                }
                in_quotes = false;
            } else {
                cur.push(b);
            }
        } else if b == quote && cur.is_empty() {
            in_quotes = true;
        } else if b == delim {
            fields.push(String::from_utf8_lossy(&cur).into_owned());
            cur.clear();
        } else if b == b'\n' {
            i += 1;
            break;
        } else if b == b'\r' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                i += 2;
            } else {
                i += 1;
            }
            break;
        } else {
            cur.push(b);
        }
        i += 1;
    }
    fields.push(String::from_utf8_lossy(&cur).into_owned());
    Some((fields, i))
}

fn skip_n_lines(bytes: &[u8], n: usize) -> usize {
    let mut pos = 0usize;
    let mut skipped = 0usize;
    while skipped < n && pos < bytes.len() {
        if bytes[pos] == b'\n' {
            skipped += 1;
        }
        pos += 1;
    }
    pos
}

/// Reads a CSV/TSV/delimited file into a validated [`Dataset`].
pub fn read_csv(path: impl AsRef<Path>, options: &CsvReadOptions) -> IoResult<Dataset> {
    let path = path.as_ref();
    let mut file = File::open(path)?;
    let mut raw_bytes = Vec::new();
    file.read_to_end(&mut raw_bytes)?;

    let utf8_bytes = decode_to_utf8_bytes(&raw_bytes, options.encoding.as_deref())?;
    let text_preview = String::from_utf8_lossy(&utf8_bytes[..utf8_bytes.len().min(32 * 1024)]);

    let delimiter = options.delimiter.unwrap_or_else(|| {
        detect_delimiter(
            &text_preview,
            options.skip_rows,
            options.quote_char,
            options.decimal_comma,
        )
    });

    let null_values = if options.null_values.is_empty() {
        None
    } else {
        Some(NullValues::AllColumns(
            options
                .null_values
                .iter()
                .map(|s| PlSmallStr::from(s.as_str()))
                .collect(),
        ))
    };

    let parse_options = CsvParseOptions::default()
        .with_separator(delimiter)
        .with_quote_char(Some(options.quote_char))
        .with_decimal_comma(options.decimal_comma)
        .with_encoding(CsvEncoding::Utf8)
        .with_null_values(null_values);

    let after_skip = skip_n_lines(&utf8_bytes, options.skip_rows);
    let (raw_headers, data_slice) = if options.has_header {
        match parse_first_csv_record(&utf8_bytes[after_skip..], delimiter, options.quote_char) {
            Some((hdrs, consumed)) => (Some(hdrs), &utf8_bytes[after_skip + consumed..]),
            None => (None, &utf8_bytes[after_skip..]),
        }
    } else {
        (None, &utf8_bytes[after_skip..])
    };

    let mut df = if data_slice.iter().all(|b| b.is_ascii_whitespace()) {
        if let Some(hdrs) = &raw_headers {
            let cols: Vec<Column> = hdrs
                .iter()
                .enumerate()
                .map(|(i, _)| {
                    Column::from(Series::new_empty(
                        PlSmallStr::from(format!("column_{}", i + 1).as_str()),
                        &DataType::String,
                    ))
                })
                .collect();
            DataFrame::new(0, cols)?
        } else {
            DataFrame::empty()
        }
    } else {
        let read_opts = PolarsCsvReadOptions::default()
            .with_has_header(false)
            .with_skip_rows(0)
            .with_infer_schema_length(options.infer_schema_rows)
            .with_parse_options(parse_options);

        read_opts
            .into_reader_with_file_handle(Cursor::new(data_slice))
            .finish()?
    };

    let final_raw_headers: Vec<String> = match raw_headers {
        Some(mut hdrs) => {
            while hdrs.len() < df.width() {
                hdrs.push(format!("VAR{:05}", hdrs.len() + 1));
            }
            hdrs.truncate(df.width());
            hdrs
        }
        None => (1..=df.width()).map(|i| format!("VAR{i:05}")).collect(),
    };

    let sanitized = sanitize_column_names(&final_raw_headers);
    let new_names: Vec<String> = sanitized.iter().map(|c| c.name.clone()).collect();
    if !new_names.is_empty() {
        df.set_column_names(&new_names)?;
    }

    let ds_name = options
        .dataset_name
        .clone()
        .or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "DataSet1".to_string());

    let mut ds = Dataset::from_dataframe(ds_name, df)?;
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

/// Replaces coded values with their SPSS value labels in a cloned DataFrame when requested.
pub(crate) fn materialize_value_labels_df(
    dataset: &Dataset,
    apply_filter: bool,
) -> IoResult<DataFrame> {
    let base_df = if apply_filter {
        dataset.filtered_dataframe()?
    } else {
        dataset.dataframe().clone()
    };

    // Build a temporary Dataset over the filtered DataFrame if needed so extract_valid_* works uniformly.
    let working_ds;
    let ds_ref = if apply_filter && dataset.filter_variable().is_some() {
        let mut vars: IndexMap<String, VariableMetadata> = dataset.variables().clone();
        for (col, (k, m)) in base_df.columns().iter().zip(vars.iter_mut()) {
            let _ = (col, k, m);
        }
        working_ds = Dataset::from_parts(DatasetParts {
            name: dataset.name.clone(),
            file_path: dataset.file_path.clone(),
            df: base_df.clone(),
            variables: vars,
            multiple_response_sets: dataset.multiple_response_sets().clone(),
            weight_variable: dataset.weight_variable().map(str::to_string),
            filter_variable: None,
            split_file: SplitFileConfig::Off,
            custom_attributes: dataset.custom_attributes.clone(),
        })?;
        &working_ds
    } else {
        dataset
    };

    let mut cols: Vec<Column> = Vec::with_capacity(ds_ref.var_count());
    for (name, meta) in ds_ref.variables() {
        if meta.value_labels.is_empty() {
            cols.push(ds_ref.dataframe().column(name)?.clone());
            continue;
        }
        if meta.var_type.is_string() {
            let vals = ds_ref.extract_valid_str(name, true, false)?;
            let mapped: Vec<Option<String>> = vals
                .into_iter()
                .map(|opt| {
                    opt.map(|s| {
                        meta.value_labels
                            .get_str(&s)
                            .map(str::to_string)
                            .unwrap_or(s)
                    })
                })
                .collect();
            cols.push(Column::from(Series::new(
                PlSmallStr::from(name.as_str()),
                mapped,
            )));
        } else {
            let vals = ds_ref.extract_valid_f64(name, true, false)?;
            let mapped: Vec<Option<String>> = vals
                .into_iter()
                .map(|opt| {
                    opt.map(|v| {
                        meta.value_labels
                            .get_f64(v)
                            .map(str::to_string)
                            .unwrap_or_else(|| format_numeric(v, meta))
                    })
                })
                .collect();
            cols.push(Column::from(Series::new(
                PlSmallStr::from(name.as_str()),
                mapped,
            )));
        }
    }

    Ok(DataFrame::new(base_df.height(), cols)?)
}

/// Writes a [`Dataset`] to a CSV / TSV file.
pub fn write_csv(
    dataset: &Dataset,
    path: impl AsRef<Path>,
    options: &CsvWriteOptions,
) -> IoResult<()> {
    let mut df = if options.write_value_labels {
        materialize_value_labels_df(dataset, options.apply_filter)?
    } else if options.apply_filter {
        dataset.filtered_dataframe()?
    } else {
        dataset.dataframe().clone()
    };

    // Polars CsvWriter cannot write Null-typed columns directly in all cases; cast Null -> String.
    let null_cols: Vec<String> = df
        .columns()
        .iter()
        .filter(|c| matches!(c.dtype(), DataType::Null))
        .map(|c| c.name().to_string())
        .collect();
    for col_name in null_cols {
        let casted = df.column(&col_name)?.cast(&DataType::String)?;
        df.with_column(casted)?;
    }

    let mut file = File::create(path)?;
    CsvWriter::new(&mut file)
        .include_header(options.include_header)
        .with_separator(options.delimiter)
        .with_decimal_comma(options.decimal_comma)
        .finish(&mut df)?;
    Ok(())
}
