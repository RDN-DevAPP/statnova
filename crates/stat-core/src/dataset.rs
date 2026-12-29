//! The in-memory active dataset: a Polars [`DataFrame`] kept in lock-step with
//! SPSS-style variable metadata.
//!
//! All mutations go through methods that preserve the invariant
//! *"the DataFrame columns and the metadata map have identical names in
//! identical order"*, and automatically clean up dangling references
//! (weight, filter, split file, multiple response sets).
//!
//! ## Numeric value semantics
//! Numeric variables are read as `f64`. Temporal Polars columns are converted
//! to SPSS conventions: `Date`/`Datetime` become **seconds since 14 Oct 1582**
//! (the SPSS epoch), `Time`/`Duration` become seconds. `NaN` and `null` are
//! *system-missing*.

use std::path::PathBuf;

use chrono::{Datelike, NaiveDate, NaiveDateTime, TimeDelta};
use indexmap::IndexMap;
use polars::prelude::{
    BooleanChunked, Column, DataFrame, DataType, IdxCa, IdxSize, PlSmallStr, Series, TimeUnit,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{StatError, StatResult};
use crate::metadata::{
    validate_variable_name, DateFormat, MeasureLevel, MultipleResponseSet, MultipleResponseType,
    SplitFileConfig, ValueKey, VariableMetadata, VariableType, MAX_STRING_BYTES,
};

pub use crate::editor::{BulkPasteResult, CellInput, FindMatch, FindOptions};

/// Seconds between the SPSS epoch (1582-10-14 00:00:00) and the Unix epoch.
pub const SPSS_EPOCH_OFFSET_SECS: f64 = 12_219_379_200.0;
/// Maximum number of split-file variables (SPSS rule).
pub const MAX_SPLIT_VARIABLES: usize = 8;

// ---------------------------------------------------------------------------
// DTOs
// ---------------------------------------------------------------------------

/// Display value of one Data View cell, ready for a virtualized grid.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CellDisplayValue {
    /// Numeric value formatted according to the variable's type and decimals.
    Numeric {
        /// Raw value.
        raw: f64,
        /// Formatted text.
        formatted: String,
        /// `true` if the value is user-missing.
        is_user_missing: bool,
    },
    /// String value.
    String {
        /// Raw value.
        raw: String,
        /// Formatted text (trailing blanks removed).
        formatted: String,
        /// `true` if the value is user-missing.
        is_user_missing: bool,
    },
    /// Value replaced by its value label (when value labels are shown).
    Labeled {
        /// Raw value.
        raw: ValueKey,
        /// Value label.
        label: String,
        /// `true` if the value is user-missing.
        is_user_missing: bool,
    },
    /// System-missing (`null` / `NaN`).
    SystemMissing,
}

/// A window of rows for virtual scrolling in the Data View.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DatasetPage {
    /// Total number of rows in the dataset.
    pub total_rows: usize,
    /// Total number of variables.
    pub total_cols: usize,
    /// First row of this page.
    pub offset: usize,
    /// Requested page size.
    pub limit: usize,
    /// Variable names in column order.
    pub columns: Vec<String>,
    /// Row-major cells.
    pub rows: Vec<Vec<CellDisplayValue>>,
}

/// Lightweight dataset summary for the status bar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DatasetSummary {
    /// Dataset id.
    pub id: Uuid,
    /// Dataset name.
    pub name: String,
    /// Backing file, if any.
    pub file_path: Option<PathBuf>,
    /// Number of cases.
    pub row_count: usize,
    /// Number of variables.
    pub var_count: usize,
    /// Active weight variable.
    pub weight_variable: Option<String>,
    /// Active filter variable.
    pub filter_variable: Option<String>,
    /// Split-file configuration.
    pub split_file: SplitFileConfig,
    /// Unsaved changes flag.
    pub is_modified: bool,
}

// ---------------------------------------------------------------------------
// Dataset
// ---------------------------------------------------------------------------

/// The active dataset: data plus SPSS dictionary.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(try_from = "RawDataset")]
pub struct Dataset {
    /// Unique id.
    pub id: Uuid,
    /// Display name (e.g. `DataSet1`).
    pub name: String,
    /// Backing file, if any.
    pub file_path: Option<PathBuf>,
    pub(crate) df: DataFrame,
    pub(crate) variables: IndexMap<String, VariableMetadata>,
    multiple_response_sets: IndexMap<String, MultipleResponseSet>,
    pub(crate) weight_variable: Option<String>,
    pub(crate) filter_variable: Option<String>,
    split_file: SplitFileConfig,
    /// Custom data file attributes.
    pub custom_attributes: IndexMap<String, String>,
    /// Unsaved changes flag.
    pub is_modified: bool,
}

/// Unvalidated deserialization mirror of [`Dataset`].
#[derive(Deserialize)]
struct RawDataset {
    id: Uuid,
    name: String,
    file_path: Option<PathBuf>,
    pub(crate) df: DataFrame,
    pub(crate) variables: IndexMap<String, VariableMetadata>,
    multiple_response_sets: IndexMap<String, MultipleResponseSet>,
    pub(crate) weight_variable: Option<String>,
    pub(crate) filter_variable: Option<String>,
    split_file: SplitFileConfig,
    custom_attributes: IndexMap<String, String>,
    is_modified: bool,
}

impl TryFrom<RawDataset> for Dataset {
    type Error = StatError;

    fn try_from(raw: RawDataset) -> StatResult<Self> {
        let ds = Dataset {
            id: raw.id,
            name: raw.name,
            file_path: raw.file_path,
            df: raw.df,
            variables: raw.variables,
            multiple_response_sets: raw.multiple_response_sets,
            weight_variable: raw.weight_variable,
            filter_variable: raw.filter_variable,
            split_file: raw.split_file,
            custom_attributes: raw.custom_attributes,
            is_modified: raw.is_modified,
        };
        ds.validate_integrity()?;
        Ok(ds)
    }
}

pub(crate) fn integrity(msg: impl Into<String>) -> StatError {
    StatError::DatasetIntegrityError(msg.into())
}

fn dtype_is_numeric_storage(dtype: &DataType) -> bool {
    dtype.is_primitive_numeric()
        || dtype.is_bool()
        || dtype.is_temporal()
        || matches!(dtype, DataType::Null)
}

fn dtype_is_string_storage(dtype: &DataType) -> bool {
    dtype.is_string()
        || dtype.is_categorical()
        || dtype.is_enum()
        || matches!(dtype, DataType::Null)
}

pub(crate) fn dtype_compatible(dtype: &DataType, var_type: &VariableType) -> bool {
    if var_type.is_string() {
        dtype_is_string_storage(dtype)
    } else {
        dtype_is_numeric_storage(dtype)
    }
}

/// Reads a column as `f64` following SPSS conventions (see module docs).
/// `null` and `NaN` become `None`.
pub(crate) fn column_to_f64(col: &Column) -> StatResult<Vec<Option<f64>>> {
    let (scale, offset) = match col.dtype() {
        DataType::Date => (86_400.0, SPSS_EPOCH_OFFSET_SECS),
        DataType::Datetime(unit, _) => (time_unit_seconds(*unit), SPSS_EPOCH_OFFSET_SECS),
        DataType::Duration(unit) => (time_unit_seconds(*unit), 0.0),
        DataType::Time => (1e-9, 0.0),
        _ => (1.0, 0.0),
    };
    let physical = if col.dtype().is_temporal() {
        col.to_physical_repr()
    } else {
        col.clone()
    };
    let casted = physical.cast(&DataType::Float64)?;
    let ca = casted.f64()?;
    Ok(ca
        .iter()
        .map(|v| v.filter(|x| !x.is_nan()).map(|x| x * scale + offset))
        .collect())
}

fn time_unit_seconds(unit: TimeUnit) -> f64 {
    match unit {
        TimeUnit::Nanoseconds => 1e-9,
        TimeUnit::Microseconds => 1e-6,
        TimeUnit::Milliseconds => 1e-3,
    }
}

/// Reads a column as strings. `null` becomes `None`.
pub(crate) fn column_to_string(col: &Column) -> StatResult<Vec<Option<String>>> {
    let casted = col.cast(&DataType::String)?;
    let ca = casted.str()?;
    Ok(ca.iter().map(|v| v.map(str::to_string)).collect())
}

fn infer_metadata(col: &Column) -> StatResult<VariableMetadata> {
    let name = col.name().as_str();
    let dtype = col.dtype();
    let meta = if dtype.is_bool() {
        let mut m = VariableMetadata::new_numeric(name)?;
        m.width = 1;
        m.decimals = 0;
        m.measure = MeasureLevel::Nominal;
        m
    } else if dtype.is_primitive_numeric() || matches!(dtype, DataType::Null) {
        let mut m = VariableMetadata::new_numeric(name)?;
        if dtype.is_integer() {
            m.decimals = 0;
        }
        m
    } else if dtype_is_string_storage(dtype) {
        let max_len = column_to_string(col)?
            .iter()
            .flatten()
            .map(String::len)
            .max()
            .unwrap_or(0)
            .max(1);
        if max_len > MAX_STRING_BYTES {
            return Err(StatError::InvalidMetadataSpec {
                variable: name.to_string(),
                reason: format!(
                    "string values of {max_len} bytes exceed the SPSS limit of {MAX_STRING_BYTES}"
                ),
            });
        }
        VariableMetadata::new_string(name, max_len)?
    } else {
        match dtype {
            DataType::Date => VariableMetadata::new_date(name, DateFormat::IsoDate)?,
            DataType::Datetime(_, _) => VariableMetadata::new_date(name, DateFormat::IsoDateTime)?,
            DataType::Time | DataType::Duration(_) => {
                VariableMetadata::new_date(name, DateFormat::TimeHhMmSs)?
            }
            other => {
                return Err(StatError::TypeMismatch {
                    variable: name.to_string(),
                    expected: "numeric, string, boolean or temporal column".into(),
                    found: other.to_string(),
                })
            }
        }
    };
    Ok(meta)
}

/// Components for constructing a validated [`Dataset`] with full SPSS dictionary state.
#[derive(Debug, Clone)]
pub struct DatasetParts {
    /// Display name.
    pub name: String,
    /// Backing file path, if any.
    pub file_path: Option<PathBuf>,
    /// Underlying Polars data frame.
    pub df: DataFrame,
    /// Ordered variable metadata keyed by variable name.
    pub variables: IndexMap<String, VariableMetadata>,
    /// Multiple response sets keyed by set name.
    pub multiple_response_sets: IndexMap<String, MultipleResponseSet>,
    /// Optional weight variable name.
    pub weight_variable: Option<String>,
    /// Optional filter variable name.
    pub filter_variable: Option<String>,
    /// Split-file configuration.
    pub split_file: SplitFileConfig,
    /// Custom file attributes.
    pub custom_attributes: IndexMap<String, String>,
}

impl Dataset {
    /// Creates an empty dataset.
    pub fn new(name: impl Into<String>) -> Self {
        Dataset {
            id: Uuid::new_v4(),
            name: name.into(),
            file_path: None,
            df: DataFrame::empty(),
            variables: IndexMap::new(),
            multiple_response_sets: IndexMap::new(),
            weight_variable: None,
            filter_variable: None,
            split_file: SplitFileConfig::Off,
            custom_attributes: IndexMap::new(),
            is_modified: false,
        }
    }

    /// Wraps an existing DataFrame, inferring initial metadata from column dtypes.
    pub fn from_dataframe(name: impl Into<String>, df: DataFrame) -> StatResult<Self> {
        let mut variables = IndexMap::with_capacity(df.width());
        for col in df.columns() {
            let col_name = col.name().as_str();
            validate_variable_name(col_name)?;
            if variables.contains_key(col_name) {
                return Err(StatError::DuplicateVariableName(col_name.to_string()));
            }
            variables.insert(col_name.to_string(), infer_metadata(col)?);
        }
        let df = if df.width() == 0 {
            DataFrame::empty()
        } else {
            df
        };
        let ds = Dataset {
            df,
            variables,
            ..Dataset::new(name)
        };
        ds.validate_integrity()?;
        tracing::debug!(
            rows = ds.row_count(),
            vars = ds.var_count(),
            "dataset created"
        );
        Ok(ds)
    }

    /// Builds a [`Dataset`] from explicit data and metadata parts and validates integrity.
    pub fn from_parts(parts: DatasetParts) -> StatResult<Self> {
        let df = if parts.df.width() == 0 {
            DataFrame::empty()
        } else {
            parts.df
        };
        let ds = Dataset {
            id: Uuid::new_v4(),
            name: parts.name,
            file_path: parts.file_path,
            df,
            variables: parts.variables,
            multiple_response_sets: parts.multiple_response_sets,
            weight_variable: parts.weight_variable,
            filter_variable: parts.filter_variable,
            split_file: parts.split_file,
            custom_attributes: parts.custom_attributes,
            is_modified: false,
        };
        ds.validate_integrity()?;
        Ok(ds)
    }

    /// Returns a [`DataFrame`] containing only rows matching [`Dataset::active_row_mask`].
    pub fn filtered_dataframe(&self) -> StatResult<DataFrame> {
        if self.filter_variable.is_none() {
            return Ok(self.df.clone());
        }
        let mask = self.active_row_mask()?;
        let ca = BooleanChunked::from_iter(mask);
        Ok(self.df.filter(&ca)?)
    }

    // ----- getters -----------------------------------------------------------

    /// Underlying DataFrame (read-only).
    pub fn dataframe(&self) -> &DataFrame {
        &self.df
    }

    /// Number of cases (0 when there are no variables).
    pub fn row_count(&self) -> usize {
        if self.df.width() == 0 {
            0
        } else {
            self.df.height()
        }
    }

    /// Number of variables.
    pub fn var_count(&self) -> usize {
        self.variables.len()
    }

    /// Variable names in file order.
    pub fn variable_names(&self) -> Vec<&str> {
        self.variables.keys().map(String::as_str).collect()
    }

    /// All variable metadata in file order.
    pub fn variables(&self) -> &IndexMap<String, VariableMetadata> {
        &self.variables
    }

    /// Metadata of one variable.
    pub fn get_variable(&self, name: &str) -> Option<&VariableMetadata> {
        self.variables.get(name)
    }

    /// Active weight variable.
    pub fn weight_variable(&self) -> Option<&str> {
        self.weight_variable.as_deref()
    }

    /// Active filter variable.
    pub fn filter_variable(&self) -> Option<&str> {
        self.filter_variable.as_deref()
    }

    /// Split-file configuration.
    pub fn split_file(&self) -> &SplitFileConfig {
        &self.split_file
    }

    /// Multiple response sets.
    pub fn multiple_response_sets(&self) -> &IndexMap<String, MultipleResponseSet> {
        &self.multiple_response_sets
    }

    /// Status-bar summary.
    pub fn summary(&self) -> DatasetSummary {
        DatasetSummary {
            id: self.id,
            name: self.name.clone(),
            file_path: self.file_path.clone(),
            row_count: self.row_count(),
            var_count: self.var_count(),
            weight_variable: self.weight_variable.clone(),
            filter_variable: self.filter_variable.clone(),
            split_file: self.split_file.clone(),
            is_modified: self.is_modified,
        }
    }

    /// Looks up variable metadata by name, returning [`StatError::VariableNotFound`] if absent.
    pub fn require_variable(&self, name: &str) -> StatResult<&VariableMetadata> {
        self.variables
            .get(name)
            .ok_or_else(|| StatError::VariableNotFound(name.to_string()))
    }

    /// Looks up variable metadata and verifies that it is numeric.
    pub fn require_numeric(&self, name: &str) -> StatResult<&VariableMetadata> {
        let meta = self.require_variable(name)?;
        if meta.var_type.is_numeric() {
            Ok(meta)
        } else {
            Err(StatError::TypeMismatch {
                variable: name.to_string(),
                expected: "numeric".into(),
                found: "string".into(),
            })
        }
    }

    /// Looks up variable metadata and verifies that it is a string variable.
    pub fn require_string(&self, name: &str) -> StatResult<&VariableMetadata> {
        let meta = self.require_variable(name)?;
        if meta.var_type.is_string() {
            Ok(meta)
        } else {
            Err(StatError::TypeMismatch {
                variable: name.to_string(),
                expected: "string".into(),
                found: "numeric".into(),
            })
        }
    }

    // ----- validation --------------------------------------------------------

    /// Checks that data and metadata are fully consistent.
    pub fn validate_integrity(&self) -> StatResult<()> {
        if self.df.width() != self.variables.len() {
            return Err(integrity(format!(
                "dataframe has {} columns but {} variables are defined",
                self.df.width(),
                self.variables.len()
            )));
        }
        for (i, (col, (key, meta))) in self.df.columns().iter().zip(&self.variables).enumerate() {
            if col.name().as_str() != key {
                return Err(integrity(format!(
                    "column {i} is '{}' but variable {i} is '{key}'",
                    col.name()
                )));
            }
            if &meta.name != key {
                return Err(integrity(format!(
                    "variable key '{key}' does not match metadata name '{}'",
                    meta.name
                )));
            }
            meta.validate()?;
            if !dtype_compatible(col.dtype(), &meta.var_type) {
                return Err(StatError::TypeMismatch {
                    variable: key.clone(),
                    expected: meta.var_type.describe().into(),
                    found: col.dtype().to_string(),
                });
            }
        }
        if let Some(w) = &self.weight_variable {
            self.require_numeric(w)
                .map_err(|e| integrity(format!("weight variable: {e}")))?;
        }
        if let Some(f) = &self.filter_variable {
            self.require_numeric(f)
                .map_err(|e| integrity(format!("filter variable: {e}")))?;
        }
        self.check_split_config(&self.split_file)
            .map_err(|e| integrity(format!("split file: {e}")))?;
        for (key, set) in &self.multiple_response_sets {
            if &set.name != key {
                return Err(integrity(format!(
                    "multiple response set key '{key}' does not match its name '{}'",
                    set.name
                )));
            }
            self.check_mr_set(set)?;
        }
        Ok(())
    }

    fn check_split_config(&self, config: &SplitFileConfig) -> StatResult<()> {
        if !config.is_active() {
            return Ok(());
        }
        let vars = config.variables();
        if vars.is_empty() {
            return Err(StatError::InvalidParameter {
                name: "split_file".into(),
                reason: "an active split file needs at least one variable".into(),
            });
        }
        if vars.len() > MAX_SPLIT_VARIABLES {
            return Err(StatError::InvalidParameter {
                name: "split_file".into(),
                reason: format!("at most {MAX_SPLIT_VARIABLES} split variables are allowed"),
            });
        }
        for (i, v) in vars.iter().enumerate() {
            self.require_variable(v)?;
            if vars[..i].contains(v) {
                return Err(StatError::InvalidParameter {
                    name: "split_file".into(),
                    reason: format!("variable '{v}' is listed more than once"),
                });
            }
        }
        Ok(())
    }

    fn check_mr_set(&self, set: &MultipleResponseSet) -> StatResult<()> {
        set.validate()?;
        let invalid = |reason: String| StatError::InvalidMultipleResponseSet {
            name: set.name.clone(),
            reason,
        };
        for v in &set.variables {
            let meta = self.require_variable(v)?;
            let ok = match &set.set_type {
                MultipleResponseType::Dichotomy { counted_value } => {
                    counted_value.is_numeric() == meta.var_type.is_numeric()
                }
                MultipleResponseType::Category { min, max } => {
                    meta.var_type.is_numeric() || (min.is_none() && max.is_none())
                }
            };
            if !ok {
                return Err(invalid(format!(
                    "variable '{v}' ({}) is incompatible with the set definition",
                    meta.var_type.describe()
                )));
            }
        }
        Ok(())
    }

    // ----- structural mutations ----------------------------------------------

    /// Appends a new variable (column + metadata).
    pub fn add_variable(&mut self, series: Series, metadata: VariableMetadata) -> StatResult<()> {
        metadata.validate()?;
        if series.name().as_str() != metadata.name {
            return Err(StatError::InvalidMetadataSpec {
                variable: metadata.name.clone(),
                reason: format!(
                    "series name '{}' does not match metadata name",
                    series.name()
                ),
            });
        }
        if self.variables.contains_key(&metadata.name) {
            return Err(StatError::DuplicateVariableName(metadata.name));
        }
        if self.df.width() > 0 && series.len() != self.row_count() {
            return Err(integrity(format!(
                "variable '{}' has {} values but the dataset has {} cases",
                metadata.name,
                series.len(),
                self.row_count()
            )));
        }
        if !dtype_compatible(series.dtype(), &metadata.var_type) {
            return Err(StatError::TypeMismatch {
                variable: metadata.name.clone(),
                expected: metadata.var_type.describe().into(),
                found: series.dtype().to_string(),
            });
        }
        let column = Column::from(series);
        if self.df.width() == 0 {
            self.df = DataFrame::new(column.len(), vec![column])?;
        } else {
            self.df.with_column(column)?;
        }
        tracing::debug!(variable = %metadata.name, "variable added");
        self.variables.insert(metadata.name.clone(), metadata);
        self.is_modified = true;
        Ok(())
    }

    /// Removes a variable and cleans up every reference to it.
    pub fn remove_variable(&mut self, name: &str) -> StatResult<()> {
        self.require_variable(name)?;
        self.df.drop_in_place(name)?;
        if self.df.width() == 0 {
            self.df = DataFrame::empty();
        }
        self.variables.shift_remove(name);

        if self.weight_variable.as_deref() == Some(name) {
            self.weight_variable = None;
        }
        if self.filter_variable.as_deref() == Some(name) {
            self.filter_variable = None;
        }
        if let Some(vars) = self.split_file.variables_mut() {
            vars.retain(|v| v != name);
            if vars.is_empty() {
                self.split_file = SplitFileConfig::Off;
            }
        }
        for set in self.multiple_response_sets.values_mut() {
            set.variables.retain(|v| v != name);
        }
        self.multiple_response_sets
            .retain(|_, set| set.variables.len() >= 2);

        tracing::debug!(variable = name, "variable removed");
        self.is_modified = true;
        Ok(())
    }

    /// Renames a variable in place (column order is preserved) and cascades the
    /// change to weight, filter, split file and multiple response sets.
    pub fn rename_variable(&mut self, old_name: &str, new_name: &str) -> StatResult<()> {
        self.require_variable(old_name)?;
        validate_variable_name(new_name)?;
        if old_name == new_name {
            return Ok(());
        }
        if self.variables.contains_key(new_name) {
            return Err(StatError::DuplicateVariableName(new_name.to_string()));
        }
        self.df.rename(old_name, PlSmallStr::from(new_name))?;

        let rename = |v: &mut String| {
            if v == old_name {
                *v = new_name.to_string();
            }
        };
        self.variables = std::mem::take(&mut self.variables)
            .into_iter()
            .map(|(key, mut meta)| {
                if key == old_name {
                    meta.name = new_name.to_string();
                    (new_name.to_string(), meta)
                } else {
                    (key, meta)
                }
            })
            .collect();
        if let Some(w) = self.weight_variable.as_mut() {
            rename(w);
        }
        if let Some(f) = self.filter_variable.as_mut() {
            rename(f);
        }
        if let Some(vars) = self.split_file.variables_mut() {
            vars.iter_mut().for_each(rename);
        }
        for set in self.multiple_response_sets.values_mut() {
            set.variables.iter_mut().for_each(rename);
        }
        tracing::debug!(from = old_name, to = new_name, "variable renamed");
        self.is_modified = true;
        Ok(())
    }

    /// Reorders variables; `ordered_names` must be an exact permutation.
    pub fn reorder_variables(&mut self, ordered_names: &[String]) -> StatResult<()> {
        let invalid = |reason: String| StatError::InvalidParameter {
            name: "ordered_names".into(),
            reason,
        };
        if ordered_names.len() != self.variables.len() {
            return Err(invalid(format!(
                "expected {} names, got {}",
                self.variables.len(),
                ordered_names.len()
            )));
        }
        let mut reordered = IndexMap::with_capacity(ordered_names.len());
        for n in ordered_names {
            let meta = self.require_variable(n)?.clone();
            if reordered.insert(n.clone(), meta).is_some() {
                return Err(invalid(format!("variable '{n}' is listed more than once")));
            }
        }
        if self.df.width() > 0 {
            self.df = self.df.select(ordered_names)?;
        }
        self.variables = reordered;
        self.is_modified = true;
        Ok(())
    }

    /// Replaces the data of an existing variable with `series`, validating length
    /// and dtype compatibility against its metadata.
    pub fn replace_column_series(&mut self, series: Series) -> StatResult<()> {
        let name = series.name().as_str().to_string();
        let meta = self.require_variable(&name)?.clone();
        if series.len() != self.row_count() {
            return Err(integrity(format!(
                "variable '{name}' has {} values but the dataset has {} cases",
                series.len(),
                self.row_count()
            )));
        }
        if !dtype_compatible(series.dtype(), &meta.var_type) {
            return Err(StatError::TypeMismatch {
                variable: name,
                expected: meta.var_type.describe().into(),
                found: series.dtype().to_string(),
            });
        }
        self.df.replace(&name, Column::from(series))?;
        self.is_modified = true;
        Ok(())
    }

    /// Replaces the entire underlying [`DataFrame`] while keeping variable metadata
    /// intact. Rolls back automatically if integrity validation fails.
    pub fn replace_dataframe(&mut self, df: DataFrame) -> StatResult<()> {
        let old_df = std::mem::replace(&mut self.df, df);
        if let Err(err) = self.validate_integrity() {
            self.df = old_df;
            return Err(err);
        }
        self.is_modified = true;
        Ok(())
    }

    /// Reorders or subsets rows by zero-based row indices, preserving all metadata.
    pub fn take_rows(&mut self, row_indices: &[usize]) -> StatResult<()> {
        if self.df.width() == 0 {
            return Ok(());
        }
        let n = self.row_count();
        let mut idx_vec = Vec::with_capacity(row_indices.len());
        for &r in row_indices {
            if r >= n {
                return Err(StatError::InvalidParameter {
                    name: "row_indices".into(),
                    reason: format!("row index {r} out of bounds for {n} rows"),
                });
            }
            let idx = IdxSize::try_from(r).map_err(|_| StatError::InvalidParameter {
                name: "row_indices".into(),
                reason: format!("row index {r} exceeds Polars IdxSize"),
            })?;
            idx_vec.push(idx);
        }
        let ca = IdxCa::from_vec(PlSmallStr::from_static("idx"), idx_vec);
        self.df = self.df.take(&ca)?;
        self.is_modified = true;
        Ok(())
    }

    /// Updates metadata of one variable through a validated, transactional closure.
    ///
    /// The variable name cannot be changed here — use [`Dataset::rename_variable`].
    pub fn update_metadata<F>(&mut self, name: &str, updater: F) -> StatResult<()>
    where
        F: FnOnce(&mut VariableMetadata) -> StatResult<()>,
    {
        let mut cloned = self.require_variable(name)?.clone();
        updater(&mut cloned)?;
        if cloned.name != name {
            return Err(StatError::InvalidMetadataSpec {
                variable: name.to_string(),
                reason: "variable names cannot be changed via update_metadata; use rename_variable"
                    .into(),
            });
        }
        cloned.validate()?;
        let col = self.df.column(name)?;
        if !dtype_compatible(col.dtype(), &cloned.var_type) {
            return Err(StatError::TypeMismatch {
                variable: name.to_string(),
                expected: cloned.var_type.describe().into(),
                found: col.dtype().to_string(),
            });
        }
        let became_string = cloned.var_type.is_string();
        if became_string
            && (self.weight_variable.as_deref() == Some(name)
                || self.filter_variable.as_deref() == Some(name))
        {
            return Err(StatError::InvalidMetadataSpec {
                variable: name.to_string(),
                reason: "weight/filter variables must remain numeric".into(),
            });
        }
        if let Some(slot) = self.variables.get_mut(name) {
            *slot = cloned;
        }
        self.is_modified = true;
        Ok(())
    }

    // ----- case selection settings -------------------------------------------

    /// Sets or clears the weight variable (must be numeric).
    pub fn set_weight(&mut self, var_name: Option<String>) -> StatResult<()> {
        if let Some(n) = &var_name {
            self.require_numeric(n)?;
        }
        self.weight_variable = var_name;
        self.is_modified = true;
        Ok(())
    }

    /// Sets or clears the filter variable (must be numeric).
    pub fn set_filter(&mut self, var_name: Option<String>) -> StatResult<()> {
        if let Some(n) = &var_name {
            self.require_numeric(n)?;
        }
        self.filter_variable = var_name;
        self.is_modified = true;
        Ok(())
    }

    /// Sets the split-file configuration.
    pub fn set_split_file(&mut self, config: SplitFileConfig) -> StatResult<()> {
        self.check_split_config(&config)?;
        self.split_file = config;
        self.is_modified = true;
        Ok(())
    }

    /// Defines a new multiple response set.
    pub fn add_multiple_response_set(&mut self, set: MultipleResponseSet) -> StatResult<()> {
        self.check_mr_set(&set)?;
        if self.multiple_response_sets.contains_key(&set.name) {
            return Err(StatError::InvalidMultipleResponseSet {
                name: set.name,
                reason: "a set with this name already exists".into(),
            });
        }
        self.multiple_response_sets.insert(set.name.clone(), set);
        self.is_modified = true;
        Ok(())
    }

    /// Deletes a multiple response set.
    pub fn remove_multiple_response_set(&mut self, name: &str) -> StatResult<()> {
        if self.multiple_response_sets.shift_remove(name).is_none() {
            return Err(StatError::InvalidMultipleResponseSet {
                name: name.to_string(),
                reason: "set does not exist".into(),
            });
        }
        self.is_modified = true;
        Ok(())
    }

    // ----- data extraction -----------------------------------------------------

    /// Row mask of cases selected by the filter variable (SPSS rule: a case is
    /// selected only if the filter value is valid, not user-missing and non-zero).
    pub fn active_row_mask(&self) -> StatResult<Vec<bool>> {
        let Some(filter) = self.filter_variable.as_deref() else {
            return Ok(vec![true; self.row_count()]);
        };
        let meta = self.require_numeric(filter)?;
        let values = column_to_f64(self.df.column(filter)?)?;
        Ok(values
            .into_iter()
            .map(|v| v.is_some_and(|x| x != 0.0 && !meta.missing_values.is_user_missing_f64(x)))
            .collect())
    }

    fn apply_mask<T>(
        &self,
        mut values: Vec<Option<T>>,
        apply_filter: bool,
    ) -> StatResult<Vec<Option<T>>> {
        if apply_filter && self.filter_variable.is_some() {
            let mask = self.active_row_mask()?;
            for (v, keep) in values.iter_mut().zip(mask) {
                if !keep {
                    *v = None;
                }
            }
        }
        Ok(values)
    }

    /// Numeric values of a variable; invalid entries become `None`.
    pub fn extract_valid_f64(
        &self,
        var_name: &str,
        include_user_missing: bool,
        apply_filter: bool,
    ) -> StatResult<Vec<Option<f64>>> {
        let meta = self.require_numeric(var_name)?;
        let mut values = column_to_f64(self.df.column(var_name)?)?;
        if !include_user_missing {
            for v in values.iter_mut() {
                if v.is_some_and(|x| meta.missing_values.is_user_missing_f64(x)) {
                    *v = None;
                }
            }
        }
        self.apply_mask(values, apply_filter)
    }

    /// String values of a variable; invalid entries become `None`.
    pub fn extract_valid_str(
        &self,
        var_name: &str,
        include_user_missing: bool,
        apply_filter: bool,
    ) -> StatResult<Vec<Option<String>>> {
        let meta = self.require_string(var_name)?;
        let mut values = column_to_string(self.df.column(var_name)?)?;
        if !include_user_missing {
            for v in values.iter_mut() {
                if v.as_deref()
                    .is_some_and(|s| meta.missing_values.is_user_missing_str(s))
                {
                    *v = None;
                }
            }
        }
        self.apply_mask(values, apply_filter)
    }

    /// Case weights (`None` when no weight is active). Following SPSS, weights
    /// that are `<= 0`, system-missing or user-missing become `None`.
    pub fn extract_weights(&self, apply_filter: bool) -> StatResult<Option<Vec<Option<f64>>>> {
        let Some(weight) = self.weight_variable.as_deref() else {
            return Ok(None);
        };
        let values = self.extract_valid_f64(weight, false, apply_filter)?;
        Ok(Some(
            values
                .into_iter()
                .map(|v| v.filter(|w| *w > 0.0 && w.is_finite()))
                .collect(),
        ))
    }

    /// Returns a formatted window of rows for the Data View grid.
    pub fn slice_page(
        &self,
        offset: usize,
        limit: usize,
        show_value_labels: bool,
    ) -> StatResult<DatasetPage> {
        let total_rows = self.row_count();
        let columns: Vec<String> = self.variables.keys().cloned().collect();
        let end = offset.saturating_add(limit).min(total_rows);
        let len = end.saturating_sub(offset);
        let mut page = DatasetPage {
            total_rows,
            total_cols: self.var_count(),
            offset,
            limit,
            columns,
            rows: Vec::new(),
        };
        if len == 0 {
            return Ok(page);
        }
        let start = i64::try_from(offset).map_err(|_| StatError::InvalidParameter {
            name: "offset".into(),
            reason: "offset is too large".into(),
        })?;

        let mut rows: Vec<Vec<CellDisplayValue>> = (0..len)
            .map(|_| Vec::with_capacity(self.var_count()))
            .collect();
        for (meta, col) in self.variables.values().zip(self.df.columns()) {
            let sliced = col.slice(start, len);
            if meta.var_type.is_string() {
                for (row, v) in rows.iter_mut().zip(column_to_string(&sliced)?) {
                    row.push(display_string(meta, v, show_value_labels));
                }
            } else {
                for (row, v) in rows.iter_mut().zip(column_to_f64(&sliced)?) {
                    row.push(display_numeric(meta, v, show_value_labels));
                }
            }
        }
        page.rows = rows;
        Ok(page)
    }
}

// ---------------------------------------------------------------------------
// Cell formatting
// ---------------------------------------------------------------------------

fn display_numeric(meta: &VariableMetadata, v: Option<f64>, labels: bool) -> CellDisplayValue {
    let Some(raw) = v.filter(|x| x.is_finite()) else {
        return CellDisplayValue::SystemMissing;
    };
    let is_user_missing = meta.missing_values.is_user_missing_f64(raw);
    if labels {
        if let Some(label) = meta.value_labels.get_f64(raw) {
            return CellDisplayValue::Labeled {
                raw: ValueKey::num(raw),
                label: label.to_string(),
                is_user_missing,
            };
        }
    }
    CellDisplayValue::Numeric {
        raw,
        formatted: format_numeric(raw, meta),
        is_user_missing,
    }
}

fn display_string(meta: &VariableMetadata, v: Option<String>, labels: bool) -> CellDisplayValue {
    let Some(raw) = v else {
        return CellDisplayValue::SystemMissing;
    };
    let is_user_missing = meta.missing_values.is_user_missing_str(&raw);
    if labels {
        if let Some(label) = meta.value_labels.get_str(&raw) {
            return CellDisplayValue::Labeled {
                raw: ValueKey::String(raw),
                label: label.to_string(),
                is_user_missing,
            };
        }
    }
    CellDisplayValue::String {
        formatted: raw.trim_end_matches(' ').to_string(),
        raw,
        is_user_missing,
    }
}

/// Formats a numeric value according to the variable's SPSS display type.
pub fn format_numeric(value: f64, meta: &VariableMetadata) -> String {
    let d = usize::from(meta.decimals);
    match &meta.var_type {
        VariableType::Comma => group_thousands(value, d, ',', '.'),
        VariableType::Dot => group_thousands(value, d, '.', ','),
        VariableType::Dollar => {
            let body = group_thousands(value.abs(), d, ',', '.');
            if value < 0.0 {
                format!("-${body}")
            } else {
                format!("${body}")
            }
        }
        VariableType::Scientific => format_scientific(value, d),
        VariableType::RestrictedNumeric => {
            let digits = format!("{:.0}", value.abs());
            let width = meta.width as usize;
            if value < 0.0 {
                format!("-{digits:0>width$}")
            } else {
                format!("{digits:0>width$}")
            }
        }
        VariableType::Date { format } => format_spss_date(value, *format),
        VariableType::Numeric
        | VariableType::CustomCurrency { .. }
        | VariableType::String { .. } => {
            format!("{value:.d$}")
        }
    }
}

fn group_thousands(value: f64, decimals: usize, group: char, point: char) -> String {
    let plain = format!("{:.decimals$}", value.abs());
    let (int_part, frac_part) = match plain.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (plain.as_str(), None),
    };
    let mut grouped = String::with_capacity(plain.len() + int_part.len() / 3);
    for (i, ch) in int_part.chars().enumerate() {
        if i > 0 && (int_part.len() - i) % 3 == 0 {
            grouped.push(group);
        }
        grouped.push(ch);
    }
    if let Some(f) = frac_part {
        grouped.push(point);
        grouped.push_str(f);
    }
    if value < 0.0 && plain.chars().any(|c| c.is_ascii_digit() && c != '0') {
        format!("-{grouped}")
    } else {
        grouped
    }
}

fn format_scientific(value: f64, decimals: usize) -> String {
    let s = format!("{value:.decimals$E}");
    match s.split_once('E') {
        Some((mantissa, exp)) => {
            let (sign, digits) = match exp.strip_prefix('-') {
                Some(rest) => ('-', rest),
                None => ('+', exp),
            };
            format!("{mantissa}E{sign}{digits:0>2}")
        }
        None => s,
    }
}

pub(crate) fn spss_epoch() -> Option<NaiveDateTime> {
    NaiveDate::from_ymd_opt(1582, 10, 14).and_then(|d| d.and_hms_opt(0, 0, 0))
}

/// Formats a value stored in SPSS date convention (seconds since 1582-10-14;
/// plain seconds for time formats). Falls back to the raw number if out of range.
pub fn format_spss_date(seconds: f64, format: DateFormat) -> String {
    if format == DateFormat::TimeHhMmSs {
        let total = seconds.round() as i64;
        let sign = if total < 0 { "-" } else { "" };
        let t = total.unsigned_abs();
        return format!("{sign}{:02}:{:02}:{:02}", t / 3600, (t / 60) % 60, t % 60);
    }
    let millis = (seconds * 1000.0).round();
    let dt = TimeDelta::try_milliseconds(millis as i64)
        .and_then(|delta| spss_epoch().and_then(|e| e.checked_add_signed(delta)));
    let Some(dt) = dt else {
        return format!("{seconds}");
    };
    match format {
        DateFormat::DdMmmYyyy => dt.format("%d-%b-%Y").to_string().to_uppercase(),
        DateFormat::MmDdYyyy => dt.format("%m/%d/%Y").to_string(),
        DateFormat::YyyyMmDd => dt.format("%Y/%m/%d").to_string(),
        DateFormat::DdMmYyyy => dt.format("%d.%m.%Y").to_string(),
        DateFormat::IsoDate => dt.format("%Y-%m-%d").to_string(),
        DateFormat::IsoDateTime => dt.format("%Y-%m-%dT%H:%M:%S").to_string(),
        DateFormat::DateTimeDdMmmYyyyHhMmSs => {
            dt.format("%d-%b-%Y %H:%M:%S").to_string().to_uppercase()
        }
        DateFormat::QuarterYear => format!("{} Q {}", (dt.month() - 1) / 3 + 1, dt.year()),
        DateFormat::MonthYear => dt.format("%b %Y").to_string().to_uppercase(),
        DateFormat::WeekYear => format!("{:02} WK {}", (dt.ordinal() - 1) / 7 + 1, dt.year()),
        DateFormat::TimeHhMmSs => dt.format("%H:%M:%S").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use polars::prelude::{NamedFrom, PlSmallStr};

    fn sample() -> Dataset {
        let df = DataFrame::new_infer_height(vec![
            Column::new(PlSmallStr::from("id"), &[1i64, 2, 3]),
            Column::new(
                PlSmallStr::from("score"),
                &[Some(1.5), None, Some(f64::NAN)],
            ),
            Column::new(PlSmallStr::from("city"), &["Jakarta", "Bandung", "Medan"]),
            Column::new(PlSmallStr::from("flag"), &[true, false, true]),
        ])
        .unwrap();
        Dataset::from_dataframe("DataSet1", df).unwrap()
    }

    #[test]
    fn spss_epoch_offset_matches_chrono() {
        let unix = NaiveDate::from_ymd_opt(1970, 1, 1)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap();
        let secs = (unix - spss_epoch().unwrap()).num_seconds() as f64;
        assert_eq!(secs, SPSS_EPOCH_OFFSET_SECS);
    }

    #[test]
    fn inference() {
        let ds = sample();
        assert_eq!(ds.variable_names(), vec!["id", "score", "city", "flag"]);
        let id = ds.get_variable("id").unwrap();
        assert_eq!(id.var_type, VariableType::Numeric);
        assert_eq!(id.decimals, 0);
        assert_eq!(id.measure, MeasureLevel::Scale);
        let city = ds.get_variable("city").unwrap();
        assert_eq!(city.var_type, VariableType::String { max_bytes: 7 });
        assert_eq!(city.measure, MeasureLevel::Nominal);
        let flag = ds.get_variable("flag").unwrap();
        assert_eq!((flag.width, flag.decimals), (1, 0));
        assert_eq!(flag.measure, MeasureLevel::Nominal);
        assert_eq!(ds.row_count(), 3);
        assert!(!ds.is_modified);
    }

    #[test]
    fn number_formatting() {
        let mut m = VariableMetadata::new_numeric("x").unwrap();
        assert_eq!(format_numeric(1234.5, &m), "1234.50");
        m.var_type = VariableType::Comma;
        assert_eq!(format_numeric(1_234_567.891, &m), "1,234,567.89");
        assert_eq!(format_numeric(-1234.0, &m), "-1,234.00");
        m.var_type = VariableType::Dot;
        assert_eq!(format_numeric(1234.5, &m), "1.234,50");
        m.var_type = VariableType::Dollar;
        assert_eq!(format_numeric(-1234.5, &m), "-$1,234.50");
        m.var_type = VariableType::Scientific;
        assert_eq!(format_numeric(12345.0, &m), "1.23E+04");
        m.var_type = VariableType::RestrictedNumeric;
        m.decimals = 0;
        m.width = 5;
        assert_eq!(format_numeric(42.0, &m), "00042");
    }

    #[test]
    fn date_formatting() {
        // 2024-03-15 00:00:00 in SPSS seconds.
        let days = NaiveDate::from_ymd_opt(2024, 3, 15)
            .unwrap()
            .signed_duration_since(NaiveDate::from_ymd_opt(1582, 10, 14).unwrap())
            .num_days() as f64;
        let s = days * 86_400.0;
        assert_eq!(format_spss_date(s, DateFormat::DdMmmYyyy), "15-MAR-2024");
        assert_eq!(format_spss_date(s, DateFormat::IsoDate), "2024-03-15");
        assert_eq!(format_spss_date(s, DateFormat::MmDdYyyy), "03/15/2024");
        assert_eq!(format_spss_date(s, DateFormat::QuarterYear), "1 Q 2024");
        assert_eq!(format_spss_date(s, DateFormat::MonthYear), "MAR 2024");
        assert_eq!(format_spss_date(s, DateFormat::WeekYear), "11 WK 2024");
        assert_eq!(
            format_spss_date(3_725.0, DateFormat::TimeHhMmSs),
            "01:02:05"
        );
        assert_eq!(
            format_spss_date(f64::MAX, DateFormat::IsoDate),
            format!("{}", f64::MAX)
        );
    }

    #[test]
    fn temporal_columns_use_spss_epoch() {
        let date = NaiveDate::from_ymd_opt(1970, 1, 2).unwrap();
        let col = Column::new(PlSmallStr::from("d"), &[date]);
        let df = DataFrame::new_infer_height(vec![col]).unwrap();
        let ds = Dataset::from_dataframe("t", df).unwrap();
        let v = ds.extract_valid_f64("d", true, false).unwrap();
        assert_eq!(v, vec![Some(SPSS_EPOCH_OFFSET_SECS + 86_400.0)]);
        let page = ds.slice_page(0, 1, false).unwrap();
        match &page.rows[0][0] {
            CellDisplayValue::Numeric { formatted, .. } => assert_eq!(formatted, "1970-01-02"),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn dataset_json_roundtrip() {
        let mut ds = sample();
        ds.set_weight(Some("id".into())).unwrap();
        let json = serde_json::to_string(&ds).unwrap();
        let back: Dataset = serde_json::from_str(&json).unwrap();
        assert_eq!(back.variables(), ds.variables());
        assert_eq!(back.weight_variable(), Some("id"));
        assert!(back.dataframe().equals_missing(ds.dataframe()));
    }

    #[test]
    fn removing_last_variable_resets_rows() {
        let mut ds = sample();
        for n in ["id", "score", "city", "flag"] {
            ds.remove_variable(n).unwrap();
        }
        assert_eq!(ds.row_count(), 0);
        assert_eq!(ds.var_count(), 0);
        ds.validate_integrity().unwrap();
        let s = Series::new(PlSmallStr::from("x"), &[1.0, 2.0]);
        ds.add_variable(s, VariableMetadata::new_numeric("x").unwrap())
            .unwrap();
        assert_eq!(ds.row_count(), 2);
    }
}
