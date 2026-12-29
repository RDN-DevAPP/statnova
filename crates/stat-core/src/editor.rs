//! Interactive Data Editor mutation, search, paste, and type-conversion
//! operations on [`Dataset`].

use std::collections::{BTreeSet, HashMap};

use chrono::{NaiveDate, NaiveDateTime};
use polars::prelude::{BooleanChunked, Column, DataFrame, DataType, NamedFrom, PlSmallStr, Series};
use serde::{Deserialize, Serialize};

use crate::dataset::{
    column_to_f64, column_to_string, format_numeric, spss_epoch, Dataset, SPSS_EPOCH_OFFSET_SECS,
};
use crate::error::{StatError, StatResult};
use crate::metadata::{
    Alignment, DateFormat, MeasureLevel, MissingValues, ValueKey, ValueLabels, VariableMetadata,
    VariableType, MAX_STRING_BYTES,
};

// ---------------------------------------------------------------------------
// DTOs
// ---------------------------------------------------------------------------

/// Input value for updating a single cell in the Data View.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum CellInput {
    /// Clears the cell to system-missing (`null`).
    Empty,
    /// Raw text entered by the user; parsed according to the variable type.
    RawText(String),
    /// Explicit numeric value.
    Numeric(f64),
    /// Explicit string value.
    String(String),
}

/// Options for finding / replacing values across the dataset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct FindOptions {
    /// Text to search for.
    pub query: String,
    /// Restrict search to a single variable name (`None` = all variables).
    pub column: Option<String>,
    /// Case-sensitive comparison.
    pub match_case: bool,
    /// Require the entire cell text to match `query`.
    pub match_entire_cell: bool,
    /// Search displayed value labels instead of raw values when present.
    pub search_value_labels: bool,
    /// Search backwards from the starting position.
    pub search_backwards: bool,
}

/// Coordinates and matched text of a search hit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindMatch {
    /// Zero-based row index.
    pub row_index: usize,
    /// Zero-based variable column index.
    pub col_index: usize,
    /// Variable name at `col_index`.
    pub var_name: String,
    /// Matched display/raw text.
    pub matched_text: String,
}

/// Summary returned by [`Dataset::bulk_paste`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct BulkPasteResult {
    /// Number of rows touched in the pasted block.
    pub rows_affected: usize,
    /// Number of columns touched in the pasted block.
    pub cols_affected: usize,
    /// Number of new trailing cases added automatically.
    pub new_rows_added: usize,
    /// Names of any new variables created automatically.
    pub new_vars_added: Vec<String>,
    /// Per-cell parse warnings/errors (row/col coordinates & reason).
    pub errors: Vec<String>,
}

// ---------------------------------------------------------------------------
// Parsing & formatting helpers
// ---------------------------------------------------------------------------

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

fn parse_numeric_str(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "." {
        return None;
    }
    if let Ok(v) = trimmed.parse::<f64>() {
        return v.is_finite().then_some(v);
    }
    if !trimmed.contains('.') && trimmed.matches(',').count() == 1 {
        let normalized = trimmed.replace(',', ".");
        if let Ok(v) = normalized.parse::<f64>() {
            return v.is_finite().then_some(v);
        }
    }
    None
}

fn parse_date_text_to_spss_secs(raw: &str, format: DateFormat) -> Option<f64> {
    let trimmed = raw.trim();
    if let Some(v) = parse_numeric_str(trimmed) {
        return Some(v);
    }
    if format == DateFormat::TimeHhMmSs {
        let parts: Vec<&str> = trimmed.split(':').collect();
        if parts.len() == 3 {
            let h: i64 = parts[0].parse().ok()?;
            let m: i64 = parts[1].parse().ok()?;
            let s: i64 = parts[2].parse().ok()?;
            if (0..60).contains(&m) && (0..60).contains(&s) {
                return Some((h * 3600 + m * 60 + s) as f64);
            }
        }
        return None;
    }
    let epoch = spss_epoch()?;
    let dt_formats = [
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
        "%d-%b-%Y %H:%M:%S",
        "%m/%d/%Y %H:%M:%S",
    ];
    for fmt in dt_formats {
        if let Ok(dt) = NaiveDateTime::parse_from_str(trimmed, fmt) {
            return Some((dt - epoch).num_milliseconds() as f64 / 1000.0);
        }
    }
    let date_formats = ["%Y-%m-%d", "%d-%b-%Y", "%m/%d/%Y", "%Y/%m/%d", "%d.%m.%Y"];
    for fmt in date_formats {
        if let Ok(d) = NaiveDate::parse_from_str(trimmed, fmt) {
            if let Some(dt) = d.and_hms_opt(0, 0, 0) {
                return Some((dt - epoch).num_milliseconds() as f64 / 1000.0);
            }
        }
    }
    None
}

enum ParsedCellValue {
    Numeric(Option<f64>),
    String(Option<String>),
}

fn parse_cell_input(meta: &VariableMetadata, input: CellInput) -> StatResult<ParsedCellValue> {
    match &meta.var_type {
        VariableType::String { max_bytes } => match input {
            CellInput::Empty => Ok(ParsedCellValue::String(None)),
            CellInput::RawText(s) => {
                if s.is_empty() {
                    Ok(ParsedCellValue::String(None))
                } else {
                    Ok(ParsedCellValue::String(Some(truncate_utf8_bytes(
                        &s, *max_bytes,
                    ))))
                }
            }
            CellInput::String(s) => Ok(ParsedCellValue::String(Some(truncate_utf8_bytes(
                &s, *max_bytes,
            )))),
            CellInput::Numeric(v) => Err(StatError::TypeMismatch {
                variable: meta.name.clone(),
                expected: "string".into(),
                found: format!("{v}"),
            }),
        },
        VariableType::Date { format } => match input {
            CellInput::Empty => Ok(ParsedCellValue::Numeric(None)),
            CellInput::Numeric(v) => Ok(ParsedCellValue::Numeric(v.is_finite().then_some(v))),
            CellInput::RawText(s) => {
                let trimmed = s.trim();
                if trimmed.is_empty() || trimmed == "." {
                    return Ok(ParsedCellValue::Numeric(None));
                }
                match parse_date_text_to_spss_secs(trimmed, *format) {
                    Some(v) => Ok(ParsedCellValue::Numeric(Some(v))),
                    None => Err(StatError::TypeMismatch {
                        variable: meta.name.clone(),
                        expected: "date/numeric".into(),
                        found: s,
                    }),
                }
            }
            CellInput::String(s) => Err(StatError::TypeMismatch {
                variable: meta.name.clone(),
                expected: "date/numeric".into(),
                found: s,
            }),
        },
        _ => match input {
            CellInput::Empty => Ok(ParsedCellValue::Numeric(None)),
            CellInput::Numeric(v) => Ok(ParsedCellValue::Numeric(v.is_finite().then_some(v))),
            CellInput::RawText(s) => {
                let trimmed = s.trim();
                if trimmed.is_empty() || trimmed == "." {
                    return Ok(ParsedCellValue::Numeric(None));
                }
                match parse_numeric_str(trimmed) {
                    Some(v) => Ok(ParsedCellValue::Numeric(Some(v))),
                    None => Err(StatError::TypeMismatch {
                        variable: meta.name.clone(),
                        expected: "numeric".into(),
                        found: s,
                    }),
                }
            }
            CellInput::String(s) => Err(StatError::TypeMismatch {
                variable: meta.name.clone(),
                expected: "numeric".into(),
                found: s,
            }),
        },
    }
}

fn format_cell_for_search(
    meta: &VariableMetadata,
    raw_num: Option<f64>,
    raw_str: Option<&str>,
    search_value_labels: bool,
) -> Option<String> {
    if meta.var_type.is_string() {
        let s = raw_str?;
        if search_value_labels {
            if let Some(label) = meta.value_labels.get_str(s) {
                return Some(label.to_string());
            }
        }
        Some(s.trim_end_matches(' ').to_string())
    } else {
        let v = raw_num.filter(|x| x.is_finite())?;
        if search_value_labels {
            if let Some(label) = meta.value_labels.get_f64(v) {
                return Some(label.to_string());
            }
        }
        Some(format_numeric(v, meta))
    }
}

fn matches_query(haystack: &str, options: &FindOptions) -> bool {
    if options.query.is_empty() {
        return false;
    }
    if options.match_case {
        if options.match_entire_cell {
            haystack == options.query
        } else {
            haystack.contains(&options.query)
        }
    } else {
        let h = haystack.to_lowercase();
        let q = options.query.to_lowercase();
        if options.match_entire_cell {
            h == q
        } else {
            h.contains(&q)
        }
    }
}

fn replace_text_preserving_case(
    haystack: &str,
    options: &FindOptions,
    replacement: &str,
) -> String {
    if options.match_entire_cell {
        return replacement.to_string();
    }
    if options.match_case {
        return haystack.replace(&options.query, replacement);
    }
    let q_lower = options.query.to_lowercase();
    if q_lower.is_empty() {
        return haystack.to_string();
    }
    let h_lower = haystack.to_lowercase();
    let mut result = String::with_capacity(haystack.len());
    let mut search_from = 0usize;
    while let Some(rel_idx) = h_lower[search_from..].find(&q_lower) {
        let start = search_from + rel_idx;
        let end = start + q_lower.len();
        if haystack.is_char_boundary(start) && haystack.is_char_boundary(end) {
            result.push_str(&haystack[search_from..start]);
            result.push_str(replacement);
            search_from = end;
        } else {
            // Fall back safely when case folding alters UTF-8 byte lengths.
            return replacement.to_string();
        }
    }
    result.push_str(&haystack[search_from..]);
    result
}

// ---------------------------------------------------------------------------
// Dataset Editor Methods
// ---------------------------------------------------------------------------

impl Dataset {
    /// Generates the next unused default SPSS variable name (`VAR00001`, `VAR00002`, ...).
    pub fn next_auto_variable_name(&self) -> String {
        let mut idx = 1usize;
        loop {
            let candidate = format!("VAR{idx:05}");
            let taken = self
                .variables
                .keys()
                .any(|existing| existing.eq_ignore_ascii_case(&candidate));
            if !taken {
                return candidate;
            }
            idx += 1;
        }
    }

    /// Appends `count` system-missing (`null`) rows to the end of the dataset.
    fn append_empty_rows(&mut self, count: usize) -> StatResult<()> {
        if count == 0 || self.df.width() == 0 {
            return Ok(());
        }
        let cols: Vec<Column> = self
            .df
            .columns()
            .iter()
            .map(|c| Column::full_null(c.name().clone(), count, c.dtype()))
            .collect();
        let tail = DataFrame::new(count, cols)?;
        self.df.vstack_mut(&tail)?;
        Ok(())
    }

    /// Updates a single cell at `(row_index, var_name)`.
    ///
    /// If `row_index >= self.row_count()`, trailing system-missing cases are
    /// appended automatically to match IBM SPSS Data View behavior.
    pub fn set_cell(
        &mut self,
        row_index: usize,
        var_name: &str,
        input: CellInput,
    ) -> StatResult<()> {
        let meta = self.require_variable(var_name)?.clone();
        let parsed = parse_cell_input(&meta, input)?;

        let current_rows = self.row_count();
        if row_index >= current_rows {
            self.append_empty_rows(row_index + 1 - current_rows)?;
        }

        let new_col = match parsed {
            ParsedCellValue::Numeric(val) => {
                let mut vals = column_to_f64(self.df.column(var_name)?)?;
                // If column was stored as Date/Datetime, `column_to_f64` returned SPSS epoch
                // seconds, matching `Float64` storage used across `stat-core`.
                let _ = SPSS_EPOCH_OFFSET_SECS;
                if let Some(slot) = vals.get_mut(row_index) {
                    *slot = val;
                }
                Column::from(Series::new(PlSmallStr::from(var_name), vals))
            }
            ParsedCellValue::String(val) => {
                let mut vals = column_to_string(self.df.column(var_name)?)?;
                if let Some(slot) = vals.get_mut(row_index) {
                    *slot = val;
                }
                Column::from(Series::new(PlSmallStr::from(var_name), vals))
            }
        };

        self.df.replace(var_name, new_col)?;
        self.is_modified = true;
        Ok(())
    }

    /// Inserts `count` system-missing (`null`) cases starting at `at_row`.
    pub fn insert_cases(&mut self, at_row: usize, count: usize) -> StatResult<()> {
        if count == 0 || self.df.width() == 0 {
            return Ok(());
        }
        let total = self.row_count();
        let clamped = at_row.min(total);
        let null_cols: Vec<Column> = self
            .df
            .columns()
            .iter()
            .map(|c| Column::full_null(c.name().clone(), count, c.dtype()))
            .collect();
        let middle = DataFrame::new(count, null_cols)?;

        let updated = if clamped == 0 {
            let mut combined = middle;
            combined.vstack_mut(&self.df)?;
            combined
        } else if clamped == total {
            let mut combined = self.df.clone();
            combined.vstack_mut(&middle)?;
            combined
        } else {
            let top = self.df.slice(0, clamped);
            let bottom = self.df.slice(clamped as i64, total - clamped);
            let mut combined = top;
            combined.vstack_mut(&middle)?;
            combined.vstack_mut(&bottom)?;
            combined
        };

        self.df = updated;
        self.is_modified = true;
        Ok(())
    }

    /// Deletes the cases at `row_indices` (duplicates and out-of-range indices
    /// are ignored safely). Returns the number of deleted rows.
    pub fn delete_cases(&mut self, row_indices: &[usize]) -> StatResult<usize> {
        let total = self.row_count();
        if total == 0 || row_indices.is_empty() {
            return Ok(0);
        }
        let mut keep = vec![true; total];
        let mut deleted = 0usize;
        for &idx in row_indices {
            if let Some(flag) = keep.get_mut(idx) {
                if *flag {
                    *flag = false;
                    deleted += 1;
                }
            }
        }
        if deleted == 0 {
            return Ok(0);
        }
        let mask = BooleanChunked::from_iter(keep);
        self.df = self.df.filter(&mask)?;
        self.is_modified = true;
        Ok(deleted)
    }

    /// Inserts an empty (all-null) variable at `col_index`, clamped to the end.
    pub fn insert_empty_variable_at(
        &mut self,
        col_index: usize,
        metadata: VariableMetadata,
    ) -> StatResult<()> {
        metadata.validate()?;
        if self.variables.contains_key(&metadata.name) {
            return Err(StatError::DuplicateVariableName(metadata.name));
        }
        let idx = col_index.min(self.variables.len());
        let dtype = if metadata.var_type.is_string() {
            DataType::String
        } else {
            DataType::Float64
        };
        let col = Column::full_null(
            PlSmallStr::from(metadata.name.as_str()),
            self.row_count(),
            &dtype,
        );
        if self.df.width() == 0 {
            self.df = DataFrame::new(0, vec![col])?;
        } else {
            self.df.insert_column(idx, col)?;
        }
        self.variables
            .shift_insert(idx, metadata.name.clone(), metadata);
        self.is_modified = true;
        Ok(())
    }

    /// Converts a variable's display/storage type (`Numeric`, `String`, `Date`,
    /// `Dollar`, `Comma`, etc.) safely while preserving compatible data.
    pub fn change_variable_type(
        &mut self,
        var_name: &str,
        new_type: VariableType,
        width: u32,
        decimals: u8,
    ) -> StatResult<()> {
        let old_meta = self.require_variable(var_name)?.clone();
        if new_type.is_string()
            && (self.weight_variable.as_deref() == Some(var_name)
                || self.filter_variable.as_deref() == Some(var_name))
        {
            return Err(StatError::InvalidMetadataSpec {
                variable: var_name.to_string(),
                reason: "weight/filter variables must remain numeric".into(),
            });
        }

        let mut new_meta = old_meta.clone();
        new_meta.var_type = new_type.clone();
        new_meta.width = width;
        new_meta.decimals = if new_type.is_string() { 0 } else { decimals };

        let was_string = old_meta.var_type.is_string();
        let now_string = new_type.is_string();

        if !was_string && now_string {
            new_meta.align = Alignment::Left;
            new_meta.measure = MeasureLevel::Nominal;
            if !matches!(new_meta.missing_values, MissingValues::None) {
                new_meta.missing_values = MissingValues::None;
            }
            new_meta.value_labels = ValueLabels::new();
        } else if was_string && !now_string {
            new_meta.align = Alignment::Right;
            if !matches!(new_meta.missing_values, MissingValues::None) {
                new_meta.missing_values = MissingValues::None;
            }
            new_meta.value_labels = ValueLabels::new();
        } else if let VariableType::String { max_bytes } = new_type {
            let mut filtered = ValueLabels::new();
            for (k, v) in new_meta.value_labels.iter() {
                if let ValueKey::String(s) = k {
                    if s.len() <= max_bytes {
                        filtered.insert(ValueKey::String(s.clone()), v);
                    }
                }
            }
            new_meta.value_labels = filtered;
        }

        new_meta.validate()?;

        let new_col = if !was_string && now_string {
            let max_bytes = match new_type {
                VariableType::String { max_bytes } => max_bytes,
                _ => MAX_STRING_BYTES,
            };
            let vals = column_to_f64(self.df.column(var_name)?)?;
            let converted: Vec<Option<String>> = vals
                .into_iter()
                .map(|opt| {
                    opt.map(|v| truncate_utf8_bytes(&format_numeric(v, &old_meta), max_bytes))
                })
                .collect();
            Some(Column::from(Series::new(
                PlSmallStr::from(var_name),
                converted,
            )))
        } else if was_string && !now_string {
            let vals = column_to_string(self.df.column(var_name)?)?;
            let converted: Vec<Option<f64>> = vals
                .into_iter()
                .map(|opt| match (opt, &new_type) {
                    (Some(s), VariableType::Date { format }) => {
                        parse_date_text_to_spss_secs(&s, *format)
                    }
                    (Some(s), _) => parse_numeric_str(&s),
                    (None, _) => None,
                })
                .collect();
            Some(Column::from(Series::new(
                PlSmallStr::from(var_name),
                converted,
            )))
        } else {
            None
        };

        let old_col = self.df.column(var_name)?.clone();
        if let Some(col) = new_col {
            self.df.replace(var_name, col)?;
        }
        if let Some(slot) = self.variables.get_mut(var_name) {
            *slot = new_meta;
        }
        if let Err(err) = self.validate_integrity() {
            // Roll back on integrity violation (e.g., multiple response set incompatibility).
            let _ = self.df.replace(var_name, old_col);
            if let Some(slot) = self.variables.get_mut(var_name) {
                *slot = old_meta;
            }
            return Err(err);
        }

        self.is_modified = true;
        Ok(())
    }

    /// Pastes a rectangular text matrix starting at `(start_row, start_col)`.
    ///
    /// Automatically appends missing rows and creates new variables (`VAR00001`,
    /// ...) with inferred types when the pasted block extends past current bounds.
    pub fn bulk_paste(
        &mut self,
        start_row: usize,
        start_col: usize,
        matrix: Vec<Vec<String>>,
    ) -> StatResult<BulkPasteResult> {
        let max_cols = matrix.iter().map(Vec::len).max().unwrap_or(0);
        if matrix.is_empty() || max_cols == 0 {
            return Ok(BulkPasteResult::default());
        }

        let initial_rows = self.row_count();
        let initial_vars = self.var_count();
        let target_cols = start_col + max_cols;
        let mut new_vars_added = Vec::new();

        // Create any gap columns before `start_col`, then pasted extension columns.
        for col_idx in initial_vars..target_cols {
            let name = self.next_auto_variable_name();
            let rel_col = col_idx.saturating_sub(start_col);
            let meta = if col_idx < start_col {
                VariableMetadata::new_numeric(&name)?
            } else {
                infer_pasted_column_metadata(&name, &matrix, rel_col)?
            };
            self.insert_empty_variable_at(self.var_count(), meta)?;
            new_vars_added.push(name);
        }

        let required_rows = start_row + matrix.len();
        let new_rows_added = required_rows.saturating_sub(initial_rows);
        if new_rows_added > 0 {
            self.append_empty_rows(new_rows_added)?;
        }

        let var_names: Vec<String> = self.variables.keys().cloned().collect();
        let mut errors = Vec::new();

        for rel_col in 0..max_cols {
            let abs_col = start_col + rel_col;
            let var_name = &var_names[abs_col];
            let meta = self.require_variable(var_name)?.clone();

            if meta.var_type.is_string() {
                let mut col_vals = column_to_string(self.df.column(var_name)?)?;
                for (rel_row, row) in matrix.iter().enumerate() {
                    if let Some(cell_text) = row.get(rel_col) {
                        let abs_row = start_row + rel_row;
                        match parse_cell_input(&meta, CellInput::RawText(cell_text.clone())) {
                            Ok(ParsedCellValue::String(v)) => {
                                if let Some(slot) = col_vals.get_mut(abs_row) {
                                    *slot = v;
                                }
                            }
                            Ok(ParsedCellValue::Numeric(_)) => {}
                            Err(e) => {
                                errors.push(format!("R{} C{}: {e}", abs_row + 1, abs_col + 1))
                            }
                        }
                    }
                }
                let updated =
                    Column::from(Series::new(PlSmallStr::from(var_name.as_str()), col_vals));
                self.df.replace(var_name, updated)?;
            } else {
                let mut col_vals = column_to_f64(self.df.column(var_name)?)?;
                for (rel_row, row) in matrix.iter().enumerate() {
                    if let Some(cell_text) = row.get(rel_col) {
                        let abs_row = start_row + rel_row;
                        match parse_cell_input(&meta, CellInput::RawText(cell_text.clone())) {
                            Ok(ParsedCellValue::Numeric(v)) => {
                                if let Some(slot) = col_vals.get_mut(abs_row) {
                                    *slot = v;
                                }
                            }
                            Ok(ParsedCellValue::String(_)) => {}
                            Err(e) => {
                                errors.push(format!("R{} C{}: {e}", abs_row + 1, abs_col + 1))
                            }
                        }
                    }
                }
                let updated =
                    Column::from(Series::new(PlSmallStr::from(var_name.as_str()), col_vals));
                self.df.replace(var_name, updated)?;
            }
        }

        self.is_modified = true;
        Ok(BulkPasteResult {
            rows_affected: matrix.len(),
            cols_affected: max_cols,
            new_rows_added,
            new_vars_added,
            errors,
        })
    }

    /// Clears all listed `(row_index, var_name)` cells to system-missing (`null`).
    pub fn clear_cells(&mut self, cells: &[(usize, String)]) -> StatResult<usize> {
        if cells.is_empty() {
            return Ok(0);
        }
        let mut by_col: HashMap<&str, BTreeSet<usize>> = HashMap::new();
        for (row_idx, var_name) in cells {
            self.require_variable(var_name)?;
            by_col
                .entry(var_name.as_str())
                .or_default()
                .insert(*row_idx);
        }

        let total_rows = self.row_count();
        let mut cleared = 0usize;
        let targets: Vec<(String, BTreeSet<usize>)> = by_col
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();

        for (var_name, rows) in targets {
            let is_string = self.require_variable(&var_name)?.var_type.is_string();
            if is_string {
                let mut vals = column_to_string(self.df.column(&var_name)?)?;
                for r in rows {
                    if r < total_rows {
                        vals[r] = None;
                        cleared += 1;
                    }
                }
                let col = Column::from(Series::new(PlSmallStr::from(var_name.as_str()), vals));
                self.df.replace(&var_name, col)?;
            } else {
                let mut vals = column_to_f64(self.df.column(&var_name)?)?;
                for r in rows {
                    if r < total_rows {
                        vals[r] = None;
                        cleared += 1;
                    }
                }
                let col = Column::from(Series::new(PlSmallStr::from(var_name.as_str()), vals));
                self.df.replace(&var_name, col)?;
            }
        }

        if cleared > 0 {
            self.is_modified = true;
        }
        Ok(cleared)
    }

    /// Finds the next cell matching `options` after `(from_row, from_col)` (with wrap-around).
    pub fn find_next(
        &self,
        options: &FindOptions,
        from_row: usize,
        from_col: usize,
    ) -> StatResult<Option<FindMatch>> {
        let total_rows = self.row_count();
        let total_cols = self.var_count();
        if total_rows == 0 || total_cols == 0 || options.query.is_empty() {
            return Ok(None);
        }

        let col_indices: Vec<usize> = if let Some(col_name) = &options.column {
            self.require_variable(col_name)?;
            match self.variables.get_index_of(col_name) {
                Some(idx) => vec![idx],
                None => return Ok(None),
            }
        } else {
            (0..total_cols).collect()
        };

        // Pre-extract columns to avoid per-cell DataFrame overhead.
        enum ColCache {
            Num(VariableMetadata, Vec<Option<f64>>),
            Str(VariableMetadata, Vec<Option<String>>),
        }
        let mut caches = Vec::with_capacity(col_indices.len());
        let names: Vec<String> = self.variables.keys().cloned().collect();
        for &c in &col_indices {
            let var_name = &names[c];
            let meta = self.require_variable(var_name)?.clone();
            if meta.var_type.is_string() {
                caches.push((
                    c,
                    ColCache::Str(meta, column_to_string(self.df.column(var_name)?)?),
                ));
            } else {
                caches.push((
                    c,
                    ColCache::Num(meta, column_to_f64(self.df.column(var_name)?)?),
                ));
            }
        }

        let total_cells = total_rows * col_indices.len();
        let clamped_row = from_row.min(total_rows - 1);
        let start_slot = if let Some(pos) = col_indices.iter().position(|&c| c == from_col) {
            clamped_row * col_indices.len() + pos
        } else if options.search_backwards {
            0
        } else {
            clamped_row * col_indices.len()
        };

        for step in 1..=total_cells {
            let linear = if options.search_backwards {
                (start_slot + total_cells - (step % total_cells)) % total_cells
            } else {
                (start_slot + step) % total_cells
            };
            let row_idx = linear / col_indices.len();
            let slot_col = linear % col_indices.len();
            let (abs_col, cache) = &caches[slot_col];
            let text = match cache {
                ColCache::Num(meta, vals) => {
                    format_cell_for_search(meta, vals[row_idx], None, options.search_value_labels)
                }
                ColCache::Str(meta, vals) => format_cell_for_search(
                    meta,
                    None,
                    vals[row_idx].as_deref(),
                    options.search_value_labels,
                ),
            };
            if let Some(matched_text) = text {
                if matches_query(&matched_text, options) {
                    return Ok(Some(FindMatch {
                        row_index: row_idx,
                        col_index: *abs_col,
                        var_name: names[*abs_col].clone(),
                        matched_text,
                    }));
                }
            }
        }

        Ok(None)
    }

    /// Replaces all matches of `options` with `replacement`. Returns the number
    /// of modified cells.
    pub fn replace_all(&mut self, options: &FindOptions, replacement: &str) -> StatResult<usize> {
        let total_rows = self.row_count();
        let total_cols = self.var_count();
        if total_rows == 0 || total_cols == 0 || options.query.is_empty() {
            return Ok(0);
        }

        let target_names: Vec<String> = if let Some(col_name) = &options.column {
            self.require_variable(col_name)?;
            vec![col_name.clone()]
        } else {
            self.variables.keys().cloned().collect()
        };

        let mut pending_cols: Vec<(String, Column)> = Vec::new();
        let mut total_replaced = 0usize;

        for var_name in target_names {
            let meta = self.require_variable(&var_name)?.clone();
            if meta.var_type.is_string() {
                let mut vals = column_to_string(self.df.column(&var_name)?)?;
                let mut changed = false;
                for slot in &mut vals {
                    if let Some(display) = format_cell_for_search(
                        &meta,
                        None,
                        slot.as_deref(),
                        options.search_value_labels,
                    ) {
                        if matches_query(&display, options) {
                            let new_text =
                                replace_text_preserving_case(&display, options, replacement);
                            match parse_cell_input(&meta, CellInput::RawText(new_text))? {
                                ParsedCellValue::String(parsed) => *slot = parsed,
                                ParsedCellValue::Numeric(_) => {}
                            }
                            changed = true;
                            total_replaced += 1;
                        }
                    }
                }
                if changed {
                    pending_cols.push((
                        var_name.clone(),
                        Column::from(Series::new(PlSmallStr::from(var_name.as_str()), vals)),
                    ));
                }
            } else {
                let mut vals = column_to_f64(self.df.column(&var_name)?)?;
                let mut changed = false;
                for slot in &mut vals {
                    if let Some(display) =
                        format_cell_for_search(&meta, *slot, None, options.search_value_labels)
                    {
                        if matches_query(&display, options) {
                            let new_text =
                                replace_text_preserving_case(&display, options, replacement);
                            match parse_cell_input(&meta, CellInput::RawText(new_text))? {
                                ParsedCellValue::Numeric(parsed) => *slot = parsed,
                                ParsedCellValue::String(_) => {}
                            }
                            changed = true;
                            total_replaced += 1;
                        }
                    }
                }
                if changed {
                    pending_cols.push((
                        var_name.clone(),
                        Column::from(Series::new(PlSmallStr::from(var_name.as_str()), vals)),
                    ));
                }
            }
        }

        if total_replaced > 0 {
            for (var_name, col) in pending_cols {
                self.df.replace(&var_name, col)?;
            }
            self.is_modified = true;
        }
        Ok(total_replaced)
    }
}

fn infer_pasted_column_metadata(
    name: &str,
    matrix: &[Vec<String>],
    rel_col: usize,
) -> StatResult<VariableMetadata> {
    let mut all_numeric = true;
    let mut has_value = false;
    let mut max_bytes = 1usize;

    for row in matrix {
        if let Some(raw) = row.get(rel_col) {
            let trimmed = raw.trim();
            if !trimmed.is_empty() && trimmed != "." {
                has_value = true;
                max_bytes = max_bytes.max(raw.len());
                if parse_numeric_str(trimmed).is_none() {
                    all_numeric = false;
                }
            }
        }
    }

    if !has_value || all_numeric {
        VariableMetadata::new_numeric(name)
    } else {
        VariableMetadata::new_string(name, max_bytes.clamp(8, MAX_STRING_BYTES))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dataset::CellDisplayValue;
    use std::time::Instant;

    fn sample_editor_dataset() -> Dataset {
        let df = DataFrame::new_infer_height(vec![
            Column::new(PlSmallStr::from("id"), &[1.0f64, 2.0, 3.0]),
            Column::new(PlSmallStr::from("score"), &[Some(85.5), None, Some(92.0)]),
            Column::new(PlSmallStr::from("city"), &["Jakarta", "Bandung", "Medan"]),
        ])
        .unwrap();
        let mut ds = Dataset::from_dataframe("EditorTest", df).unwrap();
        ds.update_metadata("id", |m| {
            m.value_labels.insert(ValueKey::num(1.0), "Pertama");
            m.value_labels.insert(ValueKey::num(2.0), "Kedua");
            Ok(())
        })
        .unwrap();
        ds
    }

    #[test]
    fn auto_variable_name_skips_existing() {
        let mut ds = Dataset::new("Empty");
        assert_eq!(ds.next_auto_variable_name(), "VAR00001");
        ds.insert_empty_variable_at(0, VariableMetadata::new_numeric("var00001").unwrap())
            .unwrap();
        assert_eq!(ds.next_auto_variable_name(), "VAR00002");
    }

    #[test]
    fn set_cell_extends_phantom_rows_and_validates_types() {
        let mut ds = sample_editor_dataset();
        ds.set_cell(5, "score", CellInput::RawText("77,25".into()))
            .unwrap();
        assert_eq!(ds.row_count(), 6);
        let vals = ds.extract_valid_f64("score", true, false).unwrap();
        assert_eq!(
            vals,
            vec![Some(85.5), None, Some(92.0), None, None, Some(77.25)]
        );

        let err = ds
            .set_cell(0, "score", CellInput::RawText("not_a_number".into()))
            .unwrap_err();
        assert!(matches!(err, StatError::TypeMismatch { .. }));
        assert_eq!(ds.row_count(), 6);
    }

    #[test]
    fn insert_and_delete_cases() {
        let mut ds = sample_editor_dataset();
        ds.insert_cases(1, 2).unwrap();
        assert_eq!(ds.row_count(), 5);
        assert_eq!(
            ds.extract_valid_f64("id", true, false).unwrap(),
            vec![Some(1.0), None, None, Some(2.0), Some(3.0)]
        );

        let deleted = ds.delete_cases(&[1, 2, 2, 999]).unwrap();
        assert_eq!(deleted, 2);
        assert_eq!(ds.row_count(), 3);
        assert_eq!(
            ds.extract_valid_f64("id", true, false).unwrap(),
            vec![Some(1.0), Some(2.0), Some(3.0)]
        );
    }

    #[test]
    fn change_variable_type_roundtrip_and_missing_cleanup() {
        let mut ds = sample_editor_dataset();
        ds.update_metadata("score", |m| {
            m.missing_values =
                MissingValues::DiscreteNumeric(vec![ordered_float::OrderedFloat(99.0)]);
            Ok(())
        })
        .unwrap();

        ds.change_variable_type("score", VariableType::String { max_bytes: 16 }, 16, 0)
            .unwrap();
        let meta = ds.get_variable("score").unwrap();
        assert_eq!(meta.var_type, VariableType::String { max_bytes: 16 });
        assert_eq!(meta.missing_values, MissingValues::None);
        assert_eq!(meta.align, Alignment::Left);
        assert_eq!(meta.measure, MeasureLevel::Nominal);
        let strs = ds.extract_valid_str("score", true, false).unwrap();
        assert_eq!(strs, vec![Some("85.50".into()), None, Some("92.00".into())]);

        // Put a non-numeric string and convert back to Numeric -> becomes None safely.
        ds.set_cell(1, "score", CellInput::RawText("invalid".into()))
            .unwrap();
        ds.change_variable_type("score", VariableType::Numeric, 8, 2)
            .unwrap();
        let nums = ds.extract_valid_f64("score", true, false).unwrap();
        assert_eq!(nums, vec![Some(85.5), None, Some(92.0)]);
    }

    #[test]
    fn bulk_paste_creates_rows_and_inferred_columns() {
        let mut ds = sample_editor_dataset();
        let matrix = vec![
            vec!["10.5".into(), "Alpha".into()],
            vec!["20.0".into(), "Beta".into()],
        ];
        let res = ds.bulk_paste(2, 3, matrix).unwrap();
        assert_eq!(res.rows_affected, 2);
        assert_eq!(res.cols_affected, 2);
        assert_eq!(res.new_rows_added, 1);
        assert_eq!(res.new_vars_added, vec!["VAR00001", "VAR00002"]);
        assert!(res.errors.is_empty());
        assert_eq!(ds.row_count(), 4);
        assert!(ds.get_variable("VAR00001").unwrap().var_type.is_numeric());
        assert!(ds.get_variable("VAR00002").unwrap().var_type.is_string());
    }

    #[test]
    fn clear_find_and_replace() {
        let mut ds = sample_editor_dataset();
        let found = ds
            .find_next(
                &FindOptions {
                    query: "bandung".into(),
                    ..Default::default()
                },
                0,
                0,
            )
            .unwrap()
            .unwrap();
        assert_eq!((found.row_index, found.col_index), (1, 2));

        let label_hit = ds
            .find_next(
                &FindOptions {
                    query: "Kedua".into(),
                    search_value_labels: true,
                    ..Default::default()
                },
                0,
                0,
            )
            .unwrap()
            .unwrap();
        assert_eq!((label_hit.row_index, label_hit.col_index), (1, 0));

        let replaced = ds
            .replace_all(
                &FindOptions {
                    query: "Bandung".into(),
                    column: Some("city".into()),
                    match_entire_cell: true,
                    ..Default::default()
                },
                "Malang",
            )
            .unwrap();
        assert_eq!(replaced, 1);
        assert_eq!(
            ds.extract_valid_str("city", true, false).unwrap()[1].as_deref(),
            Some("Malang")
        );

        let cleared = ds
            .clear_cells(&[(0, "city".into()), (1, "score".into())])
            .unwrap();
        assert_eq!(cleared, 2);
        assert_eq!(ds.extract_valid_str("city", true, false).unwrap()[0], None);
    }

    #[test]
    fn slice_page_100k_rows_is_fast_and_accurate() {
        let n = 100_000usize;
        let ids: Vec<f64> = (0..n).map(|i| i as f64).collect();
        let cols: Vec<Column> = (0..10)
            .map(|c| {
                let name = format!("v{c}");
                Column::new(PlSmallStr::from(name.as_str()), ids.as_slice())
            })
            .collect();
        let df = DataFrame::new(n, cols).unwrap();
        let ds = Dataset::from_dataframe("Big100k", df).unwrap();

        let started = Instant::now();
        let page = ds.slice_page(99_800, 200, false).unwrap();
        let elapsed = started.elapsed();

        assert_eq!(page.total_rows, 100_000);
        assert_eq!(page.total_cols, 10);
        assert_eq!(page.rows.len(), 200);
        assert!(matches!(
            page.rows[0][0],
            CellDisplayValue::Numeric { raw, .. } if raw == 99_800.0
        ));
        assert!(matches!(
            page.rows[199][9],
            CellDisplayValue::Numeric { raw, .. } if raw == 99_999.0
        ));
        assert!(
            elapsed.as_millis() < 250,
            "slice_page(200) on 100k x 10 took too long: {elapsed:?}"
        );
    }
}
