//! Excel (`.xlsx`, `.xls`, `.ods`) reader and writer, including sheet listing,
//! A1 cell range parsing, and SPSS-style `Variable_View` sheet export.

use std::path::Path;

use calamine::{open_workbook_auto, Data, Reader};
use chrono::NaiveDate;
use polars::prelude::{Column, DataFrame, DataType, NamedFrom, PlSmallStr, Series};
use rust_xlsxwriter::{Format, Workbook};
use serde::{Deserialize, Serialize};
use stat_core::dataset::{format_numeric, Dataset};
use stat_core::metadata::{MissingValues, ValueKey, VariableMetadata, VariableType};

use crate::error::{IoError, IoResult};
use crate::sanitize::sanitize_column_names;

/// Metadata about a single worksheet in an Excel / OpenDocument workbook.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExcelSheetInfo {
    /// Worksheet name.
    pub name: String,
    /// Number of rows in the used range.
    pub row_count: usize,
    /// Number of columns in the used range.
    pub col_count: usize,
}

/// Options for reading Excel / ODS workbooks.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExcelReadOptions {
    /// Worksheet name (`None` = first worksheet).
    pub sheet: Option<String>,
    /// Optional A1 cell range, e.g. `"B2:H500"`.
    pub cell_range: Option<String>,
    /// Treat the first row in the range as variable names.
    pub read_variable_names: bool,
    /// Optional dataset name override.
    pub dataset_name: Option<String>,
}

impl Default for ExcelReadOptions {
    fn default() -> Self {
        Self {
            sheet: None,
            cell_range: None,
            read_variable_names: true,
            dataset_name: None,
        }
    }
}

/// Options for writing Excel (`.xlsx`) workbooks.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExcelWriteOptions {
    /// Name of the data worksheet (default `"Data"`).
    pub sheet_name: String,
    /// Append a second `"Variable_View"` sheet documenting all SPSS metadata.
    pub include_variable_view_sheet: bool,
    /// Write SPSS value labels instead of raw codes where labels exist.
    pub write_value_labels: bool,
    /// Export only cases selected by `Dataset::filter_variable`.
    pub apply_filter: bool,
}

impl Default for ExcelWriteOptions {
    fn default() -> Self {
        Self {
            sheet_name: "Data".into(),
            include_variable_view_sheet: true,
            write_value_labels: false,
            apply_filter: false,
        }
    }
}

/// Lists all worksheets and their dimensions in an `.xlsx`/`.xls`/`.ods` file.
pub fn list_excel_sheets(path: impl AsRef<Path>) -> IoResult<Vec<ExcelSheetInfo>> {
    let mut wb =
        open_workbook_auto(path.as_ref()).map_err(|e| IoError::ExcelError(e.to_string()))?;
    let names = wb.sheet_names();
    let mut infos = Vec::with_capacity(names.len());
    for name in names {
        let (row_count, col_count) = match wb.worksheet_range(&name) {
            Ok(range) => range.get_size(),
            Err(_) => (0, 0),
        };
        infos.push(ExcelSheetInfo {
            name,
            row_count,
            col_count,
        });
    }
    Ok(infos)
}

/// Parses an A1 cell reference like `"B2"` into 0-based `(row, col)`.
fn parse_a1_cell(token: &str) -> IoResult<(usize, usize)> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return Err(IoError::InvalidCellRange(token.to_string()));
    }
    let split = trimmed
        .find(|c: char| c.is_ascii_digit())
        .ok_or_else(|| IoError::InvalidCellRange(token.to_string()))?;
    let (col_str, row_str) = trimmed.split_at(split);
    if col_str.is_empty() || !col_str.chars().all(|c| c.is_ascii_alphabetic()) {
        return Err(IoError::InvalidCellRange(token.to_string()));
    }
    let row_1based: usize = row_str
        .parse()
        .map_err(|_| IoError::InvalidCellRange(token.to_string()))?;
    if row_1based == 0 {
        return Err(IoError::InvalidCellRange(token.to_string()));
    }
    let mut col = 0usize;
    for b in col_str.bytes() {
        let upper = b.to_ascii_uppercase();
        col = col
            .checked_mul(26)
            .and_then(|v| v.checked_add(usize::from(upper - b'A') + 1))
            .ok_or_else(|| IoError::InvalidCellRange(token.to_string()))?;
    }
    Ok((row_1based - 1, col - 1))
}

/// Parses `"A1:C4"` into 0-based inclusive bounds `((start_row, start_col), (end_row, end_col))`.
pub fn parse_cell_range(range_str: &str) -> IoResult<((usize, usize), (usize, usize))> {
    let (left, right) = range_str
        .split_once(':')
        .ok_or_else(|| IoError::InvalidCellRange(range_str.to_string()))?;
    let start = parse_a1_cell(left)?;
    let end = parse_a1_cell(right)?;
    if start.0 > end.0 || start.1 > end.1 {
        return Err(IoError::InvalidCellRange(range_str.to_string()));
    }
    Ok((start, end))
}

fn cell_to_display_string(cell: &Data) -> Option<String> {
    match cell {
        Data::Empty | Data::Error(_) => None,
        Data::Int(v) => Some(v.to_string()),
        Data::Float(v) => Some(v.to_string()),
        Data::String(s) => Some(s.clone()),
        Data::Bool(b) => Some(b.to_string()),
        Data::DateTime(dt) => dt
            .as_datetime()
            .map(|d| d.format("%Y-%m-%d %H:%M:%S").to_string())
            .or_else(|| Some(dt.as_f64().to_string())),
        Data::DateTimeIso(s) | Data::DurationIso(s) => Some(s.clone()),
    }
}

enum InferredColKind {
    Empty,
    Int,
    Float,
    Bool,
    Date,
    Datetime,
    String,
}

fn infer_column_kind(cells: &[&Data]) -> InferredColKind {
    let mut has_int = false;
    let mut has_float = false;
    let mut has_bool = false;
    let mut has_date = false;
    let mut has_datetime = false;
    let mut has_string = false;

    for cell in cells {
        match cell {
            Data::Empty | Data::Error(_) => {}
            Data::Int(_) => has_int = true,
            Data::Float(_) => has_float = true,
            Data::Bool(_) => has_bool = true,
            Data::DateTime(dt) => {
                if let Some(ndt) = dt.as_datetime() {
                    if ndt.time() == chrono::NaiveTime::MIN {
                        has_date = true;
                    } else {
                        has_datetime = true;
                    }
                } else {
                    has_float = true;
                }
            }
            Data::DateTimeIso(s) => {
                if NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok() {
                    has_date = true;
                } else {
                    has_datetime = true;
                }
            }
            Data::String(_) | Data::DurationIso(_) => has_string = true,
        }
    }

    if has_string {
        return InferredColKind::String;
    }
    if (has_date || has_datetime) && !has_int && !has_float && !has_bool {
        return if has_datetime {
            InferredColKind::Datetime
        } else {
            InferredColKind::Date
        };
    }
    if has_bool && !has_int && !has_float && !has_date && !has_datetime {
        return InferredColKind::Bool;
    }
    if (has_int || has_float) && !has_bool && !has_date && !has_datetime {
        return if has_float {
            InferredColKind::Float
        } else {
            InferredColKind::Int
        };
    }
    if !has_int && !has_float && !has_bool && !has_date && !has_datetime {
        return InferredColKind::Empty;
    }
    InferredColKind::String
}

fn build_column_from_cells(name: &str, cells: &[&Data]) -> IoResult<Column> {
    let kind = infer_column_kind(cells);
    let series = match kind {
        InferredColKind::Int => {
            let vals: Vec<Option<i64>> = cells
                .iter()
                .map(|c| match c {
                    Data::Int(v) => Some(*v),
                    _ => None,
                })
                .collect();
            Series::new(PlSmallStr::from(name), vals)
        }
        InferredColKind::Float => {
            let vals: Vec<Option<f64>> = cells
                .iter()
                .map(|c| match c {
                    Data::Float(v) => Some(*v),
                    Data::Int(v) => Some(*v as f64),
                    _ => None,
                })
                .collect();
            Series::new(PlSmallStr::from(name), vals)
        }
        InferredColKind::Bool => {
            let vals: Vec<Option<bool>> = cells
                .iter()
                .map(|c| match c {
                    Data::Bool(b) => Some(*b),
                    _ => None,
                })
                .collect();
            Series::new(PlSmallStr::from(name), vals)
        }
        InferredColKind::Date => {
            let epoch = NaiveDate::from_ymd_opt(1970, 1, 1)
                .ok_or_else(|| IoError::ExcelError("invalid unix epoch".into()))?;
            let vals: Vec<Option<i32>> = cells
                .iter()
                .map(|c| match c {
                    Data::DateTime(dt) => dt
                        .as_datetime()
                        .map(|d| (d.date() - epoch).num_days() as i32),
                    Data::DateTimeIso(s) => NaiveDate::parse_from_str(s, "%Y-%m-%d")
                        .ok()
                        .map(|d| (d - epoch).num_days() as i32),
                    _ => None,
                })
                .collect();
            Series::new(PlSmallStr::from(name), vals).cast(&DataType::Date)?
        }
        InferredColKind::Datetime => {
            let vals: Vec<Option<i64>> = cells
                .iter()
                .map(|c| match c {
                    Data::DateTime(dt) => dt.as_datetime().map(|d| d.and_utc().timestamp_millis()),
                    Data::DateTimeIso(s) => {
                        chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S")
                            .or_else(|_| {
                                chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S")
                            })
                            .ok()
                            .map(|d| d.and_utc().timestamp_millis())
                    }
                    _ => None,
                })
                .collect();
            Series::new(PlSmallStr::from(name), vals).cast(&DataType::Datetime(
                polars::prelude::TimeUnit::Milliseconds,
                None,
            ))?
        }
        InferredColKind::Empty => {
            let vals: Vec<Option<f64>> = vec![None; cells.len()];
            Series::new(PlSmallStr::from(name), vals)
        }
        InferredColKind::String => {
            let vals: Vec<Option<String>> =
                cells.iter().map(|c| cell_to_display_string(c)).collect();
            Series::new(PlSmallStr::from(name), vals)
        }
    };
    Ok(Column::from(series))
}

/// Reads an Excel (`.xlsx`, `.xls`, `.ods`) worksheet into a [`Dataset`].
pub fn read_excel(path: impl AsRef<Path>, options: &ExcelReadOptions) -> IoResult<Dataset> {
    let path = path.as_ref();
    let mut wb = open_workbook_auto(path).map_err(|e| IoError::ExcelError(e.to_string()))?;
    let sheet_names = wb.sheet_names();
    let sheet_name = match &options.sheet {
        Some(name) => {
            if !sheet_names.contains(name) {
                return Err(IoError::SheetNotFound(name.clone()));
            }
            name.clone()
        }
        None => sheet_names
            .into_iter()
            .next()
            .ok_or_else(|| IoError::ExcelError("workbook contains no worksheets".into()))?,
    };

    let range = wb
        .worksheet_range(&sheet_name)
        .map_err(|e| IoError::ExcelError(e.to_string()))?;

    let ds_name = options
        .dataset_name
        .clone()
        .or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_else(|| sheet_name.clone());

    let Some((top_left_r, top_left_c)) = range.start().map(|(r, c)| (r as usize, c as usize))
    else {
        return Ok(Dataset::new(ds_name));
    };
    let Some((bot_right_r, bot_right_c)) = range.end().map(|(r, c)| (r as usize, c as usize))
    else {
        return Ok(Dataset::new(ds_name));
    };

    let (r0, c0, r1, c1) = if let Some(spec) = &options.cell_range {
        let ((sr, sc), (er, ec)) = parse_cell_range(spec)?;
        (sr, sc, er, ec)
    } else {
        (top_left_r, top_left_c, bot_right_r, bot_right_c)
    };

    let n_cols = c1.saturating_sub(c0) + 1;
    let total_rows = r1.saturating_sub(r0) + 1;
    if total_rows == 0 || n_cols == 0 {
        return Ok(Dataset::new(ds_name));
    }

    let get_cell = |abs_r: usize, abs_c: usize| -> &Data {
        if abs_r < top_left_r || abs_c < top_left_c || abs_r > bot_right_r || abs_c > bot_right_c {
            &Data::Empty
        } else {
            range
                .get((abs_r - top_left_r, abs_c - top_left_c))
                .unwrap_or(&Data::Empty)
        }
    };

    let (raw_headers, data_start_r) = if options.read_variable_names {
        let hdrs: Vec<String> = (c0..=c1)
            .enumerate()
            .map(|(idx, col_abs)| {
                cell_to_display_string(get_cell(r0, col_abs))
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| format!("VAR{:05}", idx + 1))
            })
            .collect();
        (hdrs, r0 + 1)
    } else {
        let hdrs: Vec<String> = (1..=n_cols).map(|i| format!("VAR{i:05}")).collect();
        (hdrs, r0)
    };

    let sanitized = sanitize_column_names(&raw_headers);
    let data_rows: Vec<usize> = if data_start_r <= r1 {
        (data_start_r..=r1).collect()
    } else {
        Vec::new()
    };

    let mut columns = Vec::with_capacity(n_cols);
    for (col_idx, col_info) in sanitized.iter().enumerate() {
        let abs_c = c0 + col_idx;
        let col_cells: Vec<&Data> = data_rows.iter().map(|&r| get_cell(r, abs_c)).collect();
        columns.push(build_column_from_cells(&col_info.name, &col_cells)?);
    }

    let df = DataFrame::new(data_rows.len(), columns)?;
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

fn format_missing_summary(mv: &MissingValues) -> String {
    match mv {
        MissingValues::None => "None".into(),
        MissingValues::DiscreteNumeric(vals) => vals
            .iter()
            .map(|v| v.0.to_string())
            .collect::<Vec<_>>()
            .join(", "),
        MissingValues::DiscreteString(vals) => vals.join(", "),
        MissingValues::RangeNumeric {
            low,
            high,
            discrete,
        } => {
            let lo = low.map_or_else(|| "LO".into(), |v| v.0.to_string());
            let hi = high.map_or_else(|| "HI".into(), |v| v.0.to_string());
            match discrete {
                Some(d) => format!("{lo} THRU {hi}, {}", d.0),
                None => format!("{lo} THRU {hi}"),
            }
        }
    }
}

fn format_value_labels_summary(meta: &VariableMetadata) -> String {
    if meta.value_labels.is_empty() {
        return "None".into();
    }
    meta.value_labels
        .iter()
        .map(|(k, lbl)| match k {
            ValueKey::Numeric(v) => format!("{} = {lbl}", v.0),
            ValueKey::String(s) => format!("\"{s}\" = {lbl}"),
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn variable_type_label(vt: &VariableType) -> String {
    match vt {
        VariableType::Numeric => "Numeric".into(),
        VariableType::Comma => "Comma".into(),
        VariableType::Dot => "Dot".into(),
        VariableType::Scientific => "Scientific".into(),
        VariableType::Date { format } => format!("Date ({format:?})"),
        VariableType::Dollar => "Dollar".into(),
        VariableType::CustomCurrency { id } => format!("CCA..CCE ({id})"),
        VariableType::String { .. } => "String".into(),
        VariableType::RestrictedNumeric => "RestrictedNumeric".into(),
    }
}

fn excel_number_format(meta: &VariableMetadata) -> String {
    if meta.decimals == 0 {
        "0".into()
    } else {
        format!("0.{}", "0".repeat(usize::from(meta.decimals)))
    }
}

/// Writes a [`Dataset`] to an `.xlsx` workbook with optional `Variable_View` sheet.
pub fn write_excel(
    dataset: &Dataset,
    path: impl AsRef<Path>,
    options: &ExcelWriteOptions,
) -> IoResult<()> {
    let mut wb = Workbook::new();
    let bold = Format::new().set_bold();

    let ws = wb.add_worksheet();
    ws.set_name(&options.sheet_name)
        .map_err(|e| IoError::ExcelError(e.to_string()))?;
    ws.set_freeze_panes(1, 0)
        .map_err(|e| IoError::ExcelError(e.to_string()))?;

    let filtered_df = if options.apply_filter {
        Some(dataset.filtered_dataframe()?)
    } else {
        None
    };
    let row_count = filtered_df
        .as_ref()
        .map_or_else(|| dataset.row_count(), DataFrame::height);

    // Build active mask indices if apply_filter is enabled.
    let active_indices: Vec<usize> = if options.apply_filter && dataset.filter_variable().is_some()
    {
        dataset
            .active_row_mask()?
            .into_iter()
            .enumerate()
            .filter_map(|(i, keep)| if keep { Some(i) } else { None })
            .collect()
    } else {
        (0..row_count).collect()
    };

    for (col_idx, (name, meta)) in dataset.variables().iter().enumerate() {
        let col_u16 = u16::try_from(col_idx)
            .map_err(|_| IoError::ExcelError("too many columns for Excel (.xlsx)".into()))?;
        ws.write_with_format(0, col_u16, name, &bold)
            .map_err(|e| IoError::ExcelError(e.to_string()))?;

        let num_fmt = Format::new().set_num_format(excel_number_format(meta));

        if meta.var_type.is_string() {
            let values = dataset.extract_valid_str(name, true, false)?;
            for (out_r, &src_r) in active_indices.iter().enumerate() {
                let row_u32 = u32::try_from(out_r + 1)
                    .map_err(|_| IoError::ExcelError("too many rows for Excel (.xlsx)".into()))?;
                if let Some(Some(s)) = values.get(src_r) {
                    let text = if options.write_value_labels {
                        meta.value_labels
                            .get_str(s)
                            .map(str::to_string)
                            .unwrap_or_else(|| s.clone())
                    } else {
                        s.clone()
                    };
                    ws.write_string(row_u32, col_u16, &text)
                        .map_err(|e| IoError::ExcelError(e.to_string()))?;
                }
            }
        } else {
            let values = dataset.extract_valid_f64(name, true, false)?;
            for (out_r, &src_r) in active_indices.iter().enumerate() {
                let row_u32 = u32::try_from(out_r + 1)
                    .map_err(|_| IoError::ExcelError("too many rows for Excel (.xlsx)".into()))?;
                if let Some(Some(v)) = values.get(src_r) {
                    if options.write_value_labels {
                        if let Some(lbl) = meta.value_labels.get_f64(*v) {
                            ws.write_string(row_u32, col_u16, lbl)
                                .map_err(|e| IoError::ExcelError(e.to_string()))?;
                            continue;
                        }
                    }
                    if matches!(meta.var_type, VariableType::Date { .. }) {
                        let formatted = format_numeric(*v, meta);
                        ws.write_string(row_u32, col_u16, &formatted)
                            .map_err(|e| IoError::ExcelError(e.to_string()))?;
                    } else {
                        ws.write_with_format(row_u32, col_u16, *v, &num_fmt)
                            .map_err(|e| IoError::ExcelError(e.to_string()))?;
                    }
                }
            }
        }
    }

    if options.include_variable_view_sheet {
        let vv = wb.add_worksheet();
        vv.set_name("Variable_View")
            .map_err(|e| IoError::ExcelError(e.to_string()))?;
        vv.set_freeze_panes(1, 0)
            .map_err(|e| IoError::ExcelError(e.to_string()))?;

        let headers = [
            "Name", "Type", "Width", "Decimals", "Label", "Values", "Missing", "Columns", "Align",
            "Measure", "Role",
        ];
        for (c, h) in headers.iter().enumerate() {
            vv.write_with_format(0, c as u16, *h, &bold)
                .map_err(|e| IoError::ExcelError(e.to_string()))?;
        }

        for (i, meta) in dataset.variables().values().enumerate() {
            let r = (i + 1) as u32;
            let vals_str = format_value_labels_summary(meta);
            let miss_str = format_missing_summary(&meta.missing_values);
            let type_str = variable_type_label(&meta.var_type);
            let label_str = meta.label.as_deref().unwrap_or("");
            let align_str = format!("{:?}", meta.align);
            let measure_str = format!("{:?}", meta.measure);
            let role_str = format!("{:?}", meta.role);

            vv.write_string(r, 0, &meta.name)
                .map_err(|e| IoError::ExcelError(e.to_string()))?;
            vv.write_string(r, 1, &type_str)
                .map_err(|e| IoError::ExcelError(e.to_string()))?;
            vv.write_number(r, 2, f64::from(meta.width))
                .map_err(|e| IoError::ExcelError(e.to_string()))?;
            vv.write_number(r, 3, f64::from(meta.decimals))
                .map_err(|e| IoError::ExcelError(e.to_string()))?;
            vv.write_string(r, 4, label_str)
                .map_err(|e| IoError::ExcelError(e.to_string()))?;
            vv.write_string(r, 5, &vals_str)
                .map_err(|e| IoError::ExcelError(e.to_string()))?;
            vv.write_string(r, 6, &miss_str)
                .map_err(|e| IoError::ExcelError(e.to_string()))?;
            vv.write_number(r, 7, f64::from(meta.columns))
                .map_err(|e| IoError::ExcelError(e.to_string()))?;
            vv.write_string(r, 8, &align_str)
                .map_err(|e| IoError::ExcelError(e.to_string()))?;
            vv.write_string(r, 9, &measure_str)
                .map_err(|e| IoError::ExcelError(e.to_string()))?;
            vv.write_string(r, 10, &role_str)
                .map_err(|e| IoError::ExcelError(e.to_string()))?;
        }
    }

    wb.save(path.as_ref())
        .map_err(|e| IoError::ExcelError(e.to_string()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a1_ranges() {
        assert_eq!(parse_cell_range("A1:C4").unwrap(), ((0, 0), (3, 2)));
        assert_eq!(parse_cell_range("B2:AA10").unwrap(), ((1, 1), (9, 26)));
        assert!(parse_cell_range("C4:A1").is_err());
        assert!(parse_cell_range("A0:B2").is_err());
        assert!(parse_cell_range("invalid").is_err());
    }
}
