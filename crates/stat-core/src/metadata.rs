//! Variable-level metadata mirroring the IBM SPSS Statistics *Variable View*.
//!
//! Every type in this module is `Send + Sync`, `Clone`, and round-trips losslessly
//! through `serde_json`. Maps keyed by non-string values (value labels) are
//! serialized as ordered arrays of entries so they never trigger
//! `key must be a string` errors.

use indexmap::IndexMap;
use ordered_float::OrderedFloat;
use serde::de::Deserializer;
use serde::ser::{SerializeSeq, Serializer};
use serde::{Deserialize, Serialize};

use crate::error::{StatError, StatResult};

/// Maximum length of a variable name in UTF-8 bytes (SPSS rule).
pub const MAX_VARIABLE_NAME_BYTES: usize = 64;
/// Maximum storage width of a string variable in bytes (SPSS rule).
pub const MAX_STRING_BYTES: usize = 32_767;
/// Maximum display width of a numeric variable (SPSS rule).
pub const MAX_NUMERIC_WIDTH: u32 = 40;
/// Maximum number of decimals for a numeric variable (SPSS rule).
pub const MAX_DECIMALS: u8 = 16;
/// Maximum number of discrete user-missing values (SPSS rule).
pub const MAX_DISCRETE_MISSING: usize = 3;
/// Maximum byte length of a discrete user-missing string value (classic SPSS rule).
pub const MAX_MISSING_STRING_BYTES: usize = 8;

/// Reserved keywords that can never be used as variable names (case-insensitive).
pub const SPSS_RESERVED_KEYWORDS: &[&str] = &[
    "ALL", "AND", "BY", "EQ", "GE", "GT", "LE", "LT", "NE", "NOT", "OR", "TO", "WITH",
];

// ---------------------------------------------------------------------------
// Variable View enums
// ---------------------------------------------------------------------------

/// Display format of a date/time variable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DateFormat {
    /// `dd-mmm-yyyy` (SPSS `DATE11`).
    DdMmmYyyy,
    /// `mm/dd/yyyy` (SPSS `ADATE10`).
    MmDdYyyy,
    /// `yyyy/mm/dd` (SPSS `SDATE10`).
    YyyyMmDd,
    /// `dd.mm.yyyy` (SPSS `EDATE10`).
    DdMmYyyy,
    /// ISO 8601 date `yyyy-mm-dd`.
    IsoDate,
    /// ISO 8601 date-time `yyyy-mm-ddThh:mm:ss`.
    IsoDateTime,
    /// `hh:mm:ss` (SPSS `TIME8`).
    TimeHhMmSs,
    /// `dd-mmm-yyyy hh:mm:ss` (SPSS `DATETIME20`).
    DateTimeDdMmmYyyyHhMmSs,
    /// `q Q yyyy` (SPSS `QYR8`).
    QuarterYear,
    /// `mmm yyyy` (SPSS `MOYR8`).
    MonthYear,
    /// `ww WK yyyy` (SPSS `WKYR10`).
    WeekYear,
}

impl DateFormat {
    /// Default display width (in characters) for this format.
    pub fn default_width(&self) -> u32 {
        match self {
            DateFormat::DdMmmYyyy => 11,
            DateFormat::MmDdYyyy
            | DateFormat::YyyyMmDd
            | DateFormat::DdMmYyyy
            | DateFormat::IsoDate
            | DateFormat::WeekYear => 10,
            DateFormat::IsoDateTime => 19,
            DateFormat::TimeHhMmSs | DateFormat::QuarterYear | DateFormat::MonthYear => 8,
            DateFormat::DateTimeDdMmmYyyyHhMmSs => 20,
        }
    }
}

/// Storage/display type of a variable (SPSS *Type* column).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum VariableType {
    /// Standard numeric.
    Numeric,
    /// Numeric with comma thousands separator.
    Comma,
    /// Numeric with dot thousands separator.
    Dot,
    /// Scientific notation.
    Scientific,
    /// Date / time (stored as a number).
    Date {
        /// Display format.
        format: DateFormat,
    },
    /// Dollar currency.
    Dollar,
    /// Custom currency CCA–CCE (`id` in `1..=5`).
    CustomCurrency {
        /// Currency slot (1 = CCA … 5 = CCE).
        id: u8,
    },
    /// String with a maximum storage length in bytes (`1..=32767`).
    String {
        /// Maximum length in bytes.
        max_bytes: usize,
    },
    /// Restricted numeric (integer with leading zeros, SPSS `N` format).
    RestrictedNumeric,
}

impl VariableType {
    /// `true` for every non-string type.
    pub fn is_numeric(&self) -> bool {
        !self.is_string()
    }

    /// `true` only for [`VariableType::String`].
    pub fn is_string(&self) -> bool {
        matches!(self, VariableType::String { .. })
    }

    /// Short human-readable description, used in error messages.
    pub fn describe(&self) -> &'static str {
        if self.is_string() {
            "string"
        } else {
            "numeric"
        }
    }
}

/// Level of measurement (SPSS *Measure* column).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeasureLevel {
    /// Unordered categories.
    Nominal,
    /// Ordered categories.
    Ordinal,
    /// Interval / ratio.
    Scale,
    /// Not yet determined.
    Unknown,
}

/// Cell alignment in the Data View (SPSS *Align* column).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Alignment {
    /// Left aligned.
    Left,
    /// Right aligned.
    Right,
    /// Centered.
    Center,
}

/// Predefined role used by dialogs to pre-select variables (SPSS *Role* column).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VariableRole {
    /// Predictor.
    Input,
    /// Outcome.
    Target,
    /// Both predictor and outcome.
    Both,
    /// No role.
    None,
    /// Partitions data into training / testing / validation samples.
    Partition,
    /// Split-file variable (compatibility with IBM SPSS Modeler).
    Split,
}

// ---------------------------------------------------------------------------
// Value labels
// ---------------------------------------------------------------------------

/// Key of a value label: either a numeric or a string value.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum ValueKey {
    /// Numeric value.
    Numeric(OrderedFloat<f64>),
    /// String value.
    String(String),
}

impl ValueKey {
    /// Builds a numeric key.
    pub fn num(v: f64) -> Self {
        ValueKey::Numeric(OrderedFloat(v))
    }

    /// Builds a string key.
    pub fn str(s: impl Into<String>) -> Self {
        ValueKey::String(s.into())
    }

    /// `true` if this is a numeric key.
    pub fn is_numeric(&self) -> bool {
        matches!(self, ValueKey::Numeric(_))
    }
}

impl std::fmt::Display for ValueKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ValueKey::Numeric(v) => write!(f, "{}", v.0),
            ValueKey::String(s) => write!(f, "{s}"),
        }
    }
}

/// A single `(key, label)` pair — the JSON wire format of [`ValueLabels`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ValueLabelEntry {
    /// Value.
    pub key: ValueKey,
    /// Label shown for the value.
    pub label: String,
}

/// Borrowed variant of [`ValueLabelEntry`] used for zero-copy serialization.
#[derive(Serialize)]
struct ValueLabelEntryRef<'a> {
    key: &'a ValueKey,
    label: &'a str,
}

/// Ordered value → label mapping of a variable.
///
/// Serialized as a JSON **array** of [`ValueLabelEntry`] to preserve insertion
/// order and to support non-string keys.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ValueLabels(IndexMap<ValueKey, String>);

impl ValueLabels {
    /// Creates an empty mapping.
    pub fn new() -> Self {
        Self(IndexMap::new())
    }

    /// Inserts or replaces a label, returning the previous label if any.
    pub fn insert(&mut self, key: ValueKey, label: impl Into<String>) -> Option<String> {
        self.0.insert(key, label.into())
    }

    /// Looks up the label of a key.
    pub fn get(&self, key: &ValueKey) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }

    /// Looks up the label of a numeric value.
    pub fn get_f64(&self, val: f64) -> Option<&str> {
        self.get(&ValueKey::num(val))
    }

    /// Looks up the label of a string value.
    pub fn get_str(&self, val: &str) -> Option<&str> {
        self.0
            .get(&ValueKey::String(val.to_string()))
            .map(String::as_str)
    }

    /// Removes a label while preserving the order of the others.
    pub fn remove(&mut self, key: &ValueKey) -> Option<String> {
        self.0.shift_remove(key)
    }

    /// Number of labels.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// `true` if there are no labels.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Iterates over `(key, label)` pairs in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (&ValueKey, &str)> {
        self.0.iter().map(|(k, v)| (k, v.as_str()))
    }
}

impl FromIterator<(ValueKey, String)> for ValueLabels {
    fn from_iter<T: IntoIterator<Item = (ValueKey, String)>>(iter: T) -> Self {
        Self(iter.into_iter().collect())
    }
}

impl Serialize for ValueLabels {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
        for (key, label) in &self.0 {
            seq.serialize_element(&ValueLabelEntryRef { key, label })?;
        }
        seq.end()
    }
}

impl<'de> Deserialize<'de> for ValueLabels {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let entries = Vec::<ValueLabelEntry>::deserialize(deserializer)?;
        Ok(entries.into_iter().map(|e| (e.key, e.label)).collect())
    }
}

// ---------------------------------------------------------------------------
// Missing values
// ---------------------------------------------------------------------------

/// User-missing value specification (SPSS *Missing* column).
///
/// Rules enforced by [`MissingValues::validate`]:
/// * numeric variants only on numeric variables, [`MissingValues::DiscreteString`]
///   only on string variables;
/// * discrete lists contain `1..=3` values;
/// * numeric values must be finite (no `NaN`/`±inf`; `NaN` is *system*-missing);
/// * string values must be non-empty, at most 8 bytes (classic SPSS rule) and no
///   longer than the variable's `max_bytes`;
/// * ranges need at least one bound and `low <= high`.
///
/// Wire format: adjacently tagged (`{"kind": ..., "value": ...}`) because
/// internally tagged enums cannot carry sequences.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum MissingValues {
    /// No user-missing values.
    #[default]
    None,
    /// Up to three discrete numeric values.
    DiscreteNumeric(Vec<OrderedFloat<f64>>),
    /// Up to three discrete string values.
    DiscreteString(Vec<String>),
    /// A numeric range plus an optional extra discrete value.
    ///
    /// * `low: None, high: Some(x)` → `LO THRU x`
    /// * `low: Some(x), high: None` → `x THRU HI`
    /// * `low: Some(a), high: Some(b)` → `a THRU b`
    RangeNumeric {
        /// Lower bound (`None` = `LOWEST`).
        low: Option<OrderedFloat<f64>>,
        /// Upper bound (`None` = `HIGHEST`).
        high: Option<OrderedFloat<f64>>,
        /// Optional additional discrete missing value.
        discrete: Option<OrderedFloat<f64>>,
    },
}

fn check_finite(v: f64, what: &str) -> StatResult<()> {
    if v.is_finite() {
        Ok(())
    } else {
        Err(StatError::InvalidMissingValueSpec(format!(
            "{what} must be a finite number (got {v})"
        )))
    }
}

impl MissingValues {
    /// Validates this specification against the variable type.
    pub fn validate(&self, var_type: &VariableType) -> StatResult<()> {
        match self {
            MissingValues::None => Ok(()),
            MissingValues::DiscreteNumeric(values) => {
                if var_type.is_string() {
                    return Err(StatError::InvalidMissingValueSpec(
                        "numeric missing values cannot be assigned to a string variable".into(),
                    ));
                }
                if values.is_empty() || values.len() > MAX_DISCRETE_MISSING {
                    return Err(StatError::InvalidMissingValueSpec(format!(
                        "discrete missing values must contain 1 to {MAX_DISCRETE_MISSING} values (got {})",
                        values.len()
                    )));
                }
                values
                    .iter()
                    .try_for_each(|v| check_finite(v.0, "discrete missing value"))
            }
            MissingValues::DiscreteString(values) => {
                let max_bytes = match var_type {
                    VariableType::String { max_bytes } => *max_bytes,
                    _ => {
                        return Err(StatError::InvalidMissingValueSpec(
                            "string missing values cannot be assigned to a numeric variable".into(),
                        ))
                    }
                };
                if values.is_empty() || values.len() > MAX_DISCRETE_MISSING {
                    return Err(StatError::InvalidMissingValueSpec(format!(
                        "discrete missing values must contain 1 to {MAX_DISCRETE_MISSING} values (got {})",
                        values.len()
                    )));
                }
                let limit = MAX_MISSING_STRING_BYTES.min(max_bytes);
                for v in values {
                    if v.is_empty() {
                        return Err(StatError::InvalidMissingValueSpec(
                            "string missing values must not be empty".into(),
                        ));
                    }
                    if v.len() > limit {
                        return Err(StatError::InvalidMissingValueSpec(format!(
                            "string missing value '{v}' exceeds {limit} bytes"
                        )));
                    }
                }
                Ok(())
            }
            MissingValues::RangeNumeric {
                low,
                high,
                discrete,
            } => {
                if var_type.is_string() {
                    return Err(StatError::InvalidMissingValueSpec(
                        "numeric missing range cannot be assigned to a string variable".into(),
                    ));
                }
                if let Some(l) = low {
                    check_finite(l.0, "range low bound")?;
                }
                if let Some(h) = high {
                    check_finite(h.0, "range high bound")?;
                }
                if let Some(d) = discrete {
                    check_finite(d.0, "range discrete value")?;
                }
                match (low, high) {
                    (None, None) => Err(StatError::InvalidMissingValueSpec(
                        "a missing range needs at least one bound".into(),
                    )),
                    (Some(l), Some(h)) if l > h => Err(StatError::InvalidMissingValueSpec(
                        format!("range low bound {} is greater than high bound {}", l.0, h.0),
                    )),
                    _ => Ok(()),
                }
            }
        }
    }

    /// `true` if `val` is user-missing. `NaN` is *system*-missing and returns `false`.
    pub fn is_user_missing_f64(&self, val: f64) -> bool {
        if val.is_nan() {
            return false;
        }
        match self {
            MissingValues::DiscreteNumeric(values) => values.iter().any(|v| v.0 == val),
            MissingValues::RangeNumeric {
                low,
                high,
                discrete,
            } => {
                let in_range = (low.is_some() || high.is_some())
                    && low.is_none_or(|l| val >= l.0)
                    && high.is_none_or(|h| val <= h.0);
                in_range || discrete.is_some_and(|d| d.0 == val)
            }
            MissingValues::None | MissingValues::DiscreteString(_) => false,
        }
    }

    /// `true` if `val` is user-missing. Trailing blanks are ignored on both
    /// sides, matching SPSS's blank-padded string comparison.
    pub fn is_user_missing_str(&self, val: &str) -> bool {
        match self {
            MissingValues::DiscreteString(values) => {
                let needle = val.trim_end_matches(' ');
                values.iter().any(|v| v.trim_end_matches(' ') == needle)
            }
            _ => false,
        }
    }
}

// ---------------------------------------------------------------------------
// Variable names
// ---------------------------------------------------------------------------

fn invalid_name(name: &str, reason: impl Into<String>) -> StatError {
    StatError::InvalidVariableName {
        name: name.to_string(),
        reason: reason.into(),
    }
}

/// Validates a variable name against SPSS rules.
///
/// * non-empty, at most 64 UTF-8 bytes;
/// * first character is a Unicode letter or `@`;
/// * remaining characters are letters, digits, `.`, `_`, `$`, `#` or `@`;
/// * does not end with `.` or `_`;
/// * is not a reserved keyword (case-insensitive).
pub fn validate_variable_name(name: &str) -> StatResult<()> {
    // Allow official SPSS system-generated variables that end with `_`.
    if matches!(name, "Imputation_" | "CARD_" | "STATUS_" | "T_") {
        return Ok(());
    }
    let first = match name.chars().next() {
        Some(c) => c,
        None => return Err(invalid_name(name, "name must not be empty")),
    };
    if name.len() > MAX_VARIABLE_NAME_BYTES {
        return Err(invalid_name(
            name,
            format!(
                "name is {} bytes long (maximum {MAX_VARIABLE_NAME_BYTES})",
                name.len()
            ),
        ));
    }
    if !(first.is_alphabetic() || first == '@') {
        return Err(invalid_name(name, "name must start with a letter or '@'"));
    }
    if name.ends_with('.') || name.ends_with('_') {
        return Err(invalid_name(name, "name must not end with '.' or '_'"));
    }
    if let Some(bad) = name
        .chars()
        .find(|c| !(c.is_alphanumeric() || matches!(c, '.' | '_' | '$' | '#' | '@')))
    {
        return Err(invalid_name(
            name,
            format!("name contains illegal character {bad:?}"),
        ));
    }
    if SPSS_RESERVED_KEYWORDS
        .iter()
        .any(|kw| kw.eq_ignore_ascii_case(name))
    {
        return Err(invalid_name(name, "name is a reserved keyword"));
    }
    Ok(())
}

/// Validates a multiple response set name: `$` followed by a valid variable name,
/// at most 64 bytes in total.
pub fn validate_mr_set_name(name: &str) -> StatResult<()> {
    let invalid = |reason: String| StatError::InvalidMultipleResponseSet {
        name: name.to_string(),
        reason,
    };
    let rest = name
        .strip_prefix('$')
        .ok_or_else(|| invalid("set name must start with '$'".into()))?;
    if name.len() > MAX_VARIABLE_NAME_BYTES {
        return Err(invalid(format!(
            "set name exceeds {MAX_VARIABLE_NAME_BYTES} bytes"
        )));
    }
    validate_variable_name(rest).map_err(|e| match e {
        StatError::InvalidVariableName { reason, .. } => invalid(reason),
        other => other,
    })
}

// ---------------------------------------------------------------------------
// VariableMetadata
// ---------------------------------------------------------------------------

/// One row of the SPSS *Variable View*.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VariableMetadata {
    /// Variable name.
    pub name: String,
    /// Storage / display type.
    pub var_type: VariableType,
    /// Display width (characters for numerics, bytes for strings).
    pub width: u32,
    /// Number of decimals (always 0 for strings).
    pub decimals: u8,
    /// Descriptive variable label.
    pub label: Option<String>,
    /// Value labels.
    pub value_labels: ValueLabels,
    /// User-missing value specification.
    pub missing_values: MissingValues,
    /// Column width in the Data View.
    pub columns: u32,
    /// Cell alignment.
    pub align: Alignment,
    /// Measurement level.
    pub measure: MeasureLevel,
    /// Role.
    pub role: VariableRole,
    /// Custom variable attributes.
    pub custom_attributes: IndexMap<String, String>,
}

impl VariableMetadata {
    fn with_defaults(name: String, var_type: VariableType) -> Self {
        let (width, decimals, align, measure) = match &var_type {
            VariableType::String { max_bytes } => (
                u32::try_from(*max_bytes).unwrap_or(u32::MAX),
                0,
                Alignment::Left,
                MeasureLevel::Nominal,
            ),
            VariableType::Date { format } => (
                format.default_width(),
                0,
                Alignment::Right,
                MeasureLevel::Scale,
            ),
            _ => (8, 2, Alignment::Right, MeasureLevel::Scale),
        };
        VariableMetadata {
            name,
            var_type,
            width,
            decimals,
            label: None,
            value_labels: ValueLabels::new(),
            missing_values: MissingValues::None,
            columns: 8,
            align,
            measure,
            role: VariableRole::Input,
            custom_attributes: IndexMap::new(),
        }
    }

    fn build(name: String, var_type: VariableType) -> StatResult<Self> {
        let meta = Self::with_defaults(name, var_type);
        meta.validate()?;
        Ok(meta)
    }

    /// Creates a numeric variable (`F8.2`, right aligned, scale).
    pub fn new_numeric(name: impl Into<String>) -> StatResult<Self> {
        Self::build(name.into(), VariableType::Numeric)
    }

    /// Creates a string variable (`A<max_bytes>`, left aligned, nominal).
    pub fn new_string(name: impl Into<String>, max_bytes: usize) -> StatResult<Self> {
        Self::build(name.into(), VariableType::String { max_bytes })
    }

    /// Creates a date variable with the given display format.
    pub fn new_date(name: impl Into<String>, format: DateFormat) -> StatResult<Self> {
        Self::build(name.into(), VariableType::Date { format })
    }

    fn invalid(&self, reason: impl Into<String>) -> StatError {
        StatError::InvalidMetadataSpec {
            variable: self.name.clone(),
            reason: reason.into(),
        }
    }

    /// Validates every property of this variable.
    pub fn validate(&self) -> StatResult<()> {
        validate_variable_name(&self.name)?;

        match &self.var_type {
            VariableType::CustomCurrency { id } if !(1..=5).contains(id) => {
                return Err(self.invalid(format!("custom currency id must be in 1..=5 (got {id})")));
            }
            VariableType::String { max_bytes } => {
                if !(1..=MAX_STRING_BYTES).contains(max_bytes) {
                    return Err(self.invalid(format!(
                        "string max_bytes must be in 1..={MAX_STRING_BYTES} (got {max_bytes})"
                    )));
                }
                if self.decimals != 0 {
                    return Err(self.invalid("string variables must have 0 decimals"));
                }
                if self.width == 0 || self.width as usize > MAX_STRING_BYTES {
                    return Err(self.invalid(format!(
                        "string width must be in 1..={MAX_STRING_BYTES} (got {})",
                        self.width
                    )));
                }
            }
            _ => {}
        }

        if self.var_type.is_numeric() {
            if !(1..=MAX_NUMERIC_WIDTH).contains(&self.width) {
                return Err(self.invalid(format!(
                    "numeric width must be in 1..={MAX_NUMERIC_WIDTH} (got {})",
                    self.width
                )));
            }
            if self.decimals > MAX_DECIMALS {
                return Err(self.invalid(format!(
                    "decimals must be <= {MAX_DECIMALS} (got {})",
                    self.decimals
                )));
            }
            if !matches!(self.var_type, VariableType::Scientific)
                && u32::from(self.decimals) >= self.width
            {
                return Err(self.invalid(format!(
                    "decimals ({}) must be smaller than width ({})",
                    self.decimals, self.width
                )));
            }
        }

        if self.columns == 0 {
            return Err(self.invalid("columns must be at least 1"));
        }

        for (key, _) in self.value_labels.iter() {
            match (key, &self.var_type) {
                (ValueKey::Numeric(v), t) if t.is_numeric() => {
                    if !v.0.is_finite() {
                        return Err(self.invalid("numeric value label keys must be finite"));
                    }
                }
                (ValueKey::String(s), VariableType::String { max_bytes }) => {
                    if s.len() > *max_bytes {
                        return Err(self.invalid(format!(
                            "value label key '{s}' exceeds the variable width of {max_bytes} bytes"
                        )));
                    }
                }
                _ => {
                    return Err(self.invalid(format!(
                        "value label key '{key}' does not match the {} variable type",
                        self.var_type.describe()
                    )));
                }
            }
        }

        self.missing_values.validate(&self.var_type)
    }
}

// ---------------------------------------------------------------------------
// Multiple response sets & split file
// ---------------------------------------------------------------------------

/// Kind of a multiple response set.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MultipleResponseType {
    /// Multiple dichotomy set: a case "has" the category when the variable equals `counted_value`.
    Dichotomy {
        /// The value that is counted.
        counted_value: ValueKey,
    },
    /// Multiple category set, optionally restricted to an integer range.
    Category {
        /// Minimum category (inclusive).
        min: Option<i64>,
        /// Maximum category (inclusive).
        max: Option<i64>,
    },
}

/// A multiple response set definition (SPSS `MRSETS`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MultipleResponseSet {
    /// Set name, starting with `$`.
    pub name: String,
    /// Optional label.
    pub label: Option<String>,
    /// Set kind.
    pub set_type: MultipleResponseType,
    /// Member variables (at least two, no duplicates).
    pub variables: Vec<String>,
}

impl MultipleResponseSet {
    /// Validates the set definition (independently of any dataset).
    pub fn validate(&self) -> StatResult<()> {
        validate_mr_set_name(&self.name)?;
        let invalid = |reason: String| StatError::InvalidMultipleResponseSet {
            name: self.name.clone(),
            reason,
        };
        if self.variables.len() < 2 {
            return Err(invalid("a set needs at least two variables".into()));
        }
        for (i, v) in self.variables.iter().enumerate() {
            validate_variable_name(v)?;
            if self.variables[..i].contains(v) {
                return Err(invalid(format!("variable '{v}' is listed more than once")));
            }
        }
        match &self.set_type {
            MultipleResponseType::Dichotomy {
                counted_value: ValueKey::Numeric(v),
            } if !v.0.is_finite() => Err(invalid("counted value must be finite".into())),
            MultipleResponseType::Category {
                min: Some(lo),
                max: Some(hi),
            } if lo > hi => Err(invalid(format!(
                "category range min {lo} is greater than max {hi}"
            ))),
            _ => Ok(()),
        }
    }
}

/// Split-file configuration (SPSS `SPLIT FILE`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(tag = "mode", content = "variables", rename_all = "snake_case")]
pub enum SplitFileConfig {
    /// No split.
    #[default]
    Off,
    /// `SPLIT FILE LAYERED BY ...` — groups compared in the same tables.
    CompareGroups(Vec<String>),
    /// `SPLIT FILE SEPARATE BY ...` — separate output per group.
    OrganizeOutputByGroups(Vec<String>),
}

impl SplitFileConfig {
    /// Split variables (empty when [`SplitFileConfig::Off`]).
    pub fn variables(&self) -> &[String] {
        match self {
            SplitFileConfig::Off => &[],
            SplitFileConfig::CompareGroups(v) | SplitFileConfig::OrganizeOutputByGroups(v) => v,
        }
    }

    /// Mutable access to the split variables (`None` when off).
    pub fn variables_mut(&mut self) -> Option<&mut Vec<String>> {
        match self {
            SplitFileConfig::Off => None,
            SplitFileConfig::CompareGroups(v) | SplitFileConfig::OrganizeOutputByGroups(v) => {
                Some(v)
            }
        }
    }

    /// `true` unless [`SplitFileConfig::Off`].
    pub fn is_active(&self) -> bool {
        !matches!(self, SplitFileConfig::Off)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(v: f64) -> OrderedFloat<f64> {
        OrderedFloat(v)
    }

    #[test]
    fn valid_names() {
        for n in [
            "age",
            "Var_1",
            "@temp",
            "nilai.akhir",
            "Q1$a#2",
            "ÜberZähl",
            "変数1",
            "a",
        ] {
            assert!(validate_variable_name(n).is_ok(), "{n} should be valid");
        }
        assert!(validate_variable_name(&"a".repeat(64)).is_ok());
    }

    #[test]
    fn invalid_names() {
        let long = "a".repeat(65);
        for n in [
            "", &long, "1var", "my var", "a-b", "a?b", "a!b", "a*b", "a+b", "a/b", "var.", "var_",
            "_x", "AND", "with", "To", "ALL", "by", "Eq", "ge", "gt", "le", "lt", "ne", "not",
            "or",
        ] {
            assert!(
                matches!(
                    validate_variable_name(n),
                    Err(StatError::InvalidVariableName { .. })
                ),
                "{n:?} should be invalid"
            );
        }
        // 22 three-byte characters = 66 bytes, even though only 22 chars.
        assert!(validate_variable_name(&"変".repeat(22)).is_err());
    }

    #[test]
    fn mr_set_names() {
        assert!(validate_mr_set_name("$brands").is_ok());
        assert!(validate_mr_set_name("brands").is_err());
        assert!(validate_mr_set_name("$1x").is_err());
        assert!(validate_mr_set_name("$").is_err());
    }

    #[test]
    fn missing_values_validation() {
        let num = VariableType::Numeric;
        let s8 = VariableType::String { max_bytes: 8 };
        assert!(MissingValues::None.validate(&num).is_ok());
        assert!(
            MissingValues::DiscreteNumeric(vec![of(1.0), of(2.0), of(3.0)])
                .validate(&num)
                .is_ok()
        );
        assert!(
            MissingValues::DiscreteNumeric(vec![of(1.0), of(2.0), of(3.0), of(4.0)])
                .validate(&num)
                .is_err()
        );
        assert!(MissingValues::DiscreteNumeric(vec![])
            .validate(&num)
            .is_err());
        assert!(MissingValues::DiscreteNumeric(vec![of(f64::NAN)])
            .validate(&num)
            .is_err());
        assert!(MissingValues::DiscreteNumeric(vec![of(1.0)])
            .validate(&s8)
            .is_err());
        assert!(MissingValues::DiscreteString(vec!["NA".into()])
            .validate(&num)
            .is_err());
        assert!(MissingValues::DiscreteString(vec!["NA".into()])
            .validate(&s8)
            .is_ok());
        assert!(MissingValues::DiscreteString(vec!["".into()])
            .validate(&s8)
            .is_err());
        assert!(MissingValues::DiscreteString(vec!["123456789".into()])
            .validate(&VariableType::String { max_bytes: 20 })
            .is_err());
        assert!(MissingValues::DiscreteString(vec!["abc".into()])
            .validate(&VariableType::String { max_bytes: 2 })
            .is_err());
        let range = |l: Option<f64>, h: Option<f64>| MissingValues::RangeNumeric {
            low: l.map(of),
            high: h.map(of),
            discrete: None,
        };
        assert!(range(Some(5.0), Some(1.0)).validate(&num).is_err());
        assert!(range(None, None).validate(&num).is_err());
        assert!(range(None, Some(-1.0)).validate(&num).is_ok());
        assert!(range(Some(99.0), None).validate(&num).is_ok());
        assert!(range(Some(1.0), Some(1.0)).validate(&num).is_ok());
        assert!(range(Some(1.0), Some(2.0)).validate(&s8).is_err());
    }

    #[test]
    fn user_missing_detection() {
        let d = MissingValues::DiscreteNumeric(vec![of(-9.0), of(99.0)]);
        assert!(d.is_user_missing_f64(-9.0));
        assert!(d.is_user_missing_f64(99.0));
        assert!(!d.is_user_missing_f64(1.0));
        assert!(!d.is_user_missing_f64(f64::NAN));

        let lo = MissingValues::RangeNumeric {
            low: None,
            high: Some(of(-1.0)),
            discrete: None,
        };
        assert!(lo.is_user_missing_f64(-1.0));
        assert!(lo.is_user_missing_f64(-1e9));
        assert!(!lo.is_user_missing_f64(0.0));
        assert!(!lo.is_user_missing_f64(f64::NAN));

        let hi = MissingValues::RangeNumeric {
            low: Some(of(99.0)),
            high: None,
            discrete: None,
        };
        assert!(hi.is_user_missing_f64(99.0));
        assert!(hi.is_user_missing_f64(1e6));
        assert!(!hi.is_user_missing_f64(98.9));

        let both = MissingValues::RangeNumeric {
            low: Some(of(90.0)),
            high: Some(of(99.0)),
            discrete: Some(of(-9.0)),
        };
        assert!(both.is_user_missing_f64(90.0));
        assert!(both.is_user_missing_f64(95.5));
        assert!(both.is_user_missing_f64(99.0));
        assert!(both.is_user_missing_f64(-9.0));
        assert!(!both.is_user_missing_f64(89.9));
        assert!(!both.is_user_missing_f64(100.0));
        assert!(!both.is_user_missing_f64(f64::NAN));

        let s = MissingValues::DiscreteString(vec!["NA".into(), "-".into()]);
        assert!(s.is_user_missing_str("NA"));
        assert!(s.is_user_missing_str("NA   "));
        assert!(!s.is_user_missing_str("na"));
        assert!(!MissingValues::None.is_user_missing_str("NA"));
    }

    #[test]
    fn metadata_defaults_and_validation() {
        let n = VariableMetadata::new_numeric("age").unwrap();
        assert_eq!((n.width, n.decimals), (8, 2));
        assert_eq!(n.align, Alignment::Right);
        assert_eq!(n.measure, MeasureLevel::Scale);
        assert_eq!(n.role, VariableRole::Input);

        let s = VariableMetadata::new_string("city", 20).unwrap();
        assert_eq!((s.width, s.decimals), (20, 0));
        assert_eq!(s.align, Alignment::Left);
        assert_eq!(s.measure, MeasureLevel::Nominal);

        let d = VariableMetadata::new_date("dob", DateFormat::DdMmmYyyy).unwrap();
        assert_eq!((d.width, d.decimals), (11, 0));

        assert!(VariableMetadata::new_numeric("1bad").is_err());
        assert!(VariableMetadata::new_string("s", 0).is_err());
        assert!(VariableMetadata::new_string("s", 32_768).is_err());
        assert!(VariableMetadata::new_string("s", 32_767).is_ok());

        let mut m = n.clone();
        m.var_type = VariableType::CustomCurrency { id: 6 };
        assert!(m.validate().is_err());
        m.var_type = VariableType::CustomCurrency { id: 5 };
        assert!(m.validate().is_ok());

        let mut m = n.clone();
        m.decimals = 8;
        assert!(m.validate().is_err(), "decimals == width");
        m.var_type = VariableType::Scientific;
        assert!(m.validate().is_ok(), "scientific ignores decimals < width");
        m.decimals = 17;
        m.width = 40;
        assert!(m.validate().is_err());

        let mut s2 = s.clone();
        s2.decimals = 1;
        assert!(s2.validate().is_err());

        let mut bad_label = n.clone();
        bad_label.value_labels.insert(ValueKey::str("x"), "X");
        assert!(bad_label.validate().is_err());

        let mut bad_missing = n;
        bad_missing.missing_values = MissingValues::DiscreteString(vec!["x".into()]);
        assert!(bad_missing.validate().is_err());
    }

    #[test]
    fn value_labels_api_and_order() {
        let mut vl = ValueLabels::new();
        assert!(vl.is_empty());
        vl.insert(ValueKey::num(2.0), "Two");
        vl.insert(ValueKey::num(1.0), "One");
        vl.insert(ValueKey::str("x"), "Ex");
        assert_eq!(vl.len(), 3);
        assert_eq!(vl.get_f64(1.0), Some("One"));
        assert_eq!(vl.get_str("x"), Some("Ex"));
        assert_eq!(vl.get(&ValueKey::num(3.0)), None);
        let keys: Vec<String> = vl.iter().map(|(k, _)| k.to_string()).collect();
        assert_eq!(keys, vec!["2", "1", "x"]);
        assert_eq!(vl.remove(&ValueKey::num(2.0)), Some("Two".into()));
        assert_eq!(vl.len(), 2);

        let json = serde_json::to_string(&vl).unwrap();
        assert!(json.starts_with('['));
        let back: ValueLabels = serde_json::from_str(&json).unwrap();
        assert_eq!(back, vl);
    }

    #[test]
    fn enums_serialize_as_expected() {
        let t = serde_json::to_value(VariableType::Date {
            format: DateFormat::IsoDate,
        })
        .unwrap();
        assert_eq!(t, serde_json::json!({"kind": "date", "format": "iso_date"}));
        let mv = MissingValues::DiscreteNumeric(vec![of(-9.0)]);
        let back: MissingValues =
            serde_json::from_str(&serde_json::to_string(&mv).unwrap()).unwrap();
        assert_eq!(back, mv);
        let sp = SplitFileConfig::CompareGroups(vec!["g".into()]);
        let back: SplitFileConfig =
            serde_json::from_str(&serde_json::to_string(&sp).unwrap()).unwrap();
        assert_eq!(back, sp);
        let off: SplitFileConfig =
            serde_json::from_str(&serde_json::to_string(&SplitFileConfig::Off).unwrap()).unwrap();
        assert_eq!(off, SplitFileConfig::Off);
    }

    #[test]
    fn mr_set_validation() {
        let mut set = MultipleResponseSet {
            name: "$brands".into(),
            label: None,
            set_type: MultipleResponseType::Dichotomy {
                counted_value: ValueKey::num(1.0),
            },
            variables: vec!["b1".into(), "b2".into()],
        };
        assert!(set.validate().is_ok());
        set.variables = vec!["b1".into()];
        assert!(set.validate().is_err());
        set.variables = vec!["b1".into(), "b1".into()];
        assert!(set.validate().is_err());
        set.variables = vec!["b1".into(), "b2".into()];
        set.set_type = MultipleResponseType::Category {
            min: Some(5),
            max: Some(1),
        };
        assert!(set.validate().is_err());
        set.name = "brands".into();
        assert!(set.validate().is_err());
    }
}
