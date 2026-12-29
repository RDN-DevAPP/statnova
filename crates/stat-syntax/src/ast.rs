//! Abstract Syntax Tree (AST) for IBM SPSS Statistics command syntax (`.sps`).

use serde::{Deserialize, Serialize};
use stat_core::prelude::{
    Alignment, DateFormat, MeasureLevel, MissingValues, ProcedureParams, SplitFileConfig, ValueKey,
    VariableType,
};
use stat_io::SavCompression;
use stat_output::ExportFormat;
use stat_transform::{
    AggregateSpec, CountCriterion, RankScoreType, RecodeRule, ReplaceMissingEntry, ShiftDirection,
    SortKey, SortVariableBy, TieMethod, WideToLongGroup,
};

use crate::lexer::ScriptRuntime;
use crate::span::SourceSpan;

/// A parsed SPSS syntax script containing an ordered list of statements.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Script {
    /// Parsed commands in source order.
    pub statements: Vec<Statement>,
}

/// One top-level SPSS command statement with source span and canonical command label.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Statement {
    /// Exact source span from first token to terminating `.`.
    pub span: SourceSpan,
    /// Uppercase canonical command name (used by Outline Pane & execution logs).
    pub command_name: String,
    /// Parsed command payload.
    pub node: CommandNode,
}

/// Variable declaration inside `DATA LIST FREE / ...`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DataListVar {
    /// Variable name.
    pub name: String,
    /// Declared variable type (default `Numeric`; `(A20)` -> `String { max_bytes: 20 }`).
    pub var_type: VariableType,
}

/// Target for `DATASET CLOSE`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DatasetCloseTarget {
    /// Close a specific named dataset.
    Named { name: String },
    /// Close all open datasets.
    All,
}

/// One group of variables sharing value labels inside `VALUE LABELS` / `ADD VALUE LABELS`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValueLabelGroup {
    /// Target variables.
    pub variables: Vec<String>,
    /// `(value, label)` pairs.
    pub labels: Vec<(ValueKey, String)>,
}

/// Format specifier parsed from `FORMATS var (F8.2)`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FormatSpec {
    /// Target `VariableType`.
    pub var_type: VariableType,
    /// Display width.
    pub width: u32,
    /// Decimal places.
    pub decimals: u8,
}

/// Multiple response set kind inside `MRSETS`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MrSetCommandKind {
    /// Multiple dichotomy group (`/MDGROUP`).
    Dichotomy,
    /// Multiple category group (`/MCGROUP`).
    Category,
}

/// Sampling specification for `SAMPLE`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SampleSpec {
    /// Approximate proportion (`0 < p <= 1`), e.g. `SAMPLE 0.5.`.
    Proportion { proportion: f64 },
    /// Exact count from first N cases, e.g. `SAMPLE 10 FROM 50.`.
    Exact { count: usize, from: usize },
}

/// Destination for `AGGREGATE /OUTFILE=...`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AggregateOutfileTarget {
    /// Attach aggregated columns to the active dataset (`* MODE=ADDVARIABLES`).
    AddVariables,
    /// Create a new named dataset (or replace active dataset if `*` without `ADDVARIABLES`).
    NewDataset { name: String },
}

/// Reference to either the active dataset (`*`), another named dataset, or an external file path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FileOrDatasetRef {
    /// Active dataset (`*`).
    Active,
    /// Named in-memory dataset or file path.
    NameOrPath { value: String },
}

/// All SPSS commands supported by `stat-syntax`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum CommandNode {
    /// Comment statement (`* ... .`, `COMMENT ... .`, `/* ... */`).
    Comment { text: String },

    /// `DATA LIST FREE / v1 v2 (A20) v3.` optionally paired with `BEGIN DATA. ... END DATA.`.
    DataListFree {
        variables: Vec<DataListVar>,
        raw_data: Option<String>,
    },

    /// Standalone `BEGIN DATA. ... END DATA.` (if parsed separately).
    BeginData { raw_data: String },

    /// `DATASET NAME name [WINDOW=FRONT].`
    DatasetName { name: String, window_front: bool },

    /// `DATASET ACTIVATE name.`
    DatasetActivate { name: String },

    /// `DATASET DECLARE name.`
    DatasetDeclare { name: String },

    /// `DATASET COPY new_name.`
    DatasetCopy { name: String },

    /// `DATASET CLOSE name | ALL.`
    DatasetClose { target: DatasetCloseTarget },

    /// `EXECUTE.`
    Execute,

    /// `TITLE 'text'.`
    Title { text: String },

    /// `SUBTITLE 'text'.`
    Subtitle { text: String },

    /// `SET SEED=12345.`
    SetSeed { seed: u64 },

    /// `TEMPORARY.`
    Temporary,

    /// `GET FILE='path'.`
    GetFile { path: String },

    /// `GET DATA /TYPE=XLSX|TXT /FILE='path' ... .`
    GetData {
        file_type: String,
        path: String,
        sheet: Option<String>,
        cell_range: Option<String>,
        read_names: bool,
        delimiter: Option<u8>,
        first_case: usize,
    },

    /// `SAVE OUTFILE='path' [/COMPRESSED | /UNCOMPRESSED | /ZCOMPRESSED].`
    SaveOutfile {
        path: String,
        compression: Option<SavCompression>,
    },

    /// `SAVE TRANSLATE /OUTFILE='path' /TYPE=XLSX|CSV|STATA [/FIELDNAMES] [/CELLS=VALUES|LABELS] [/REPLACE].`
    SaveTranslate {
        path: String,
        file_type: String,
        field_names: bool,
        write_value_labels: bool,
        replace: bool,
    },

    /// `VARIABLE LABELS v1 'Label 1' / v2 'Label 2'.`
    VariableLabels { entries: Vec<(String, String)> },

    /// `VALUE LABELS ... .` or `ADD VALUE LABELS ... .`
    ValueLabels {
        add: bool,
        groups: Vec<ValueLabelGroup>,
    },

    /// `MISSING VALUES v1 (99, -9) / v2 (LO THRU -1, 999) / v3 ().`
    MissingValues {
        entries: Vec<(String, MissingValues)>,
    },

    /// `VARIABLE LEVEL v1 v2 (SCALE) / v3 (NOMINAL).`
    VariableLevel {
        entries: Vec<(Vec<String>, MeasureLevel)>,
    },

    /// `VARIABLE ALIGNMENT v1 (RIGHT|LEFT|CENTER).`
    VariableAlignment {
        entries: Vec<(Vec<String>, Alignment)>,
    },

    /// `VARIABLE WIDTH v1 (12).`
    VariableWidth { entries: Vec<(Vec<String>, u32)> },

    /// `FORMATS v1 (F8.2).`
    Formats {
        entries: Vec<(Vec<String>, FormatSpec)>,
    },

    /// `RENAME VARIABLES (old1 = new1) (old2 = new2).`
    RenameVariables { pairs: Vec<(String, String)> },

    /// `DELETE VARIABLES v1 v2.`
    DeleteVariables { variables: Vec<String> },

    /// `MRSETS /MDGROUP ...` or `/MCGROUP ...`.
    MrSets {
        kind: MrSetCommandKind,
        name: String,
        label: Option<String>,
        variables: Vec<String>,
        counted_value: Option<ValueKey>,
        category_min: Option<i64>,
        category_max: Option<i64>,
    },

    /// `COMPUTE target = expr.` or `IF (cond) target = expr.`
    Compute {
        target: String,
        expression: String,
        if_condition: Option<String>,
    },

    /// `RECODE v1 v2 (1=5) (LO THRU 0=SYSMIS) (ELSE=COPY) [INTO n1 n2].`
    Recode {
        source_vars: Vec<String>,
        rules: Vec<RecodeRule>,
        into_vars: Option<Vec<String>>,
    },

    /// `AUTORECODE VARIABLES=v1 /INTO v1_num [/DESCENDING] [/BLANK=MISSING] [/GROUP].`
    AutoRecode {
        source_vars: Vec<String>,
        into_vars: Vec<String>,
        descending: bool,
        blank_missing: bool,
        group: bool,
    },

    /// `COUNT target = v1 v2 (1, 2, 10 THRU HI).`
    Count {
        target: String,
        source_vars: Vec<String>,
        criteria: Vec<CountCriterion>,
    },

    /// `SHIFT VALUES VARIABLE=v1 RESULT=v1_lag LAG=1 | LEAD=1.`
    ShiftValues {
        source_var: String,
        target_var: String,
        direction: ShiftDirection,
    },

    /// `RMV new_var = SMEAN(v1) | LINT(v1) | TREND(v1) | MEAN(v1, 2) | MEDIAN(v1, 2).`
    Rmv { entries: Vec<ReplaceMissingEntry> },

    /// `RANK VARIABLES=v1 (A|D) [BY grp] [/RANK] [/NTILES(4)] [/NORMAL] [/TIES=...].`
    Rank {
        variables: Vec<String>,
        descending: bool,
        by_vars: Vec<String>,
        score_types: Vec<RankScoreType>,
        ties: TieMethod,
    },

    /// `SORT CASES BY v1 (A) v2 (D).`
    SortCases { keys: Vec<SortKey> },

    /// `SORT VARIABLES BY NAME (A).`
    SortVariables {
        by: SortVariableBy,
        descending: bool,
    },

    /// `SPLIT FILE OFF | LAYERED BY v1 | SEPARATE BY v1.`
    SplitFile { config: SplitFileConfig },

    /// `WEIGHT OFF | BY v_weight.`
    Weight { variable: Option<String> },

    /// `USE ALL.`
    UseAll,

    /// `FILTER OFF | BY v_filter.`
    Filter { variable: Option<String> },

    /// `SELECT IF (condition).`
    SelectIf { condition: String },

    /// `SAMPLE 0.5.` or `SAMPLE 10 FROM 50.`
    Sample { spec: SampleSpec },

    /// `AGGREGATE /OUTFILE=... /BREAK=... /new=FUNC(src).`
    Aggregate {
        outfile: AggregateOutfileTarget,
        break_vars: Vec<String>,
        specs: Vec<AggregateSpec>,
    },

    /// `ADD FILES /FILE=* /FILE='other'.`
    AddFiles {
        sources: Vec<FileOrDatasetRef>,
        include_unpaired: bool,
    },

    /// `MATCH FILES /FILE=* /TABLE='lookup' /BY key.`
    MatchFiles {
        primary: FileOrDatasetRef,
        secondary: FileOrDatasetRef,
        secondary_is_table: bool,
        primary_is_table: bool,
        by_vars: Vec<String>,
    },

    /// `VARSTOCASES /MAKE new FROM v1 v2 /INDEX=idx.`
    VarsToCases {
        groups: Vec<WideToLongGroup>,
        index_var: String,
        id_var: Option<String>,
        fixed_vars: Vec<String>,
        drop_empty: bool,
    },

    /// `CASESTOVARS /ID=id /INDEX=idx.`
    CasesToVars {
        id_vars: Vec<String>,
        index_var: String,
        value_vars: Vec<String>,
    },

    /// `FLIP [/VARIABLES=v1 v2] [/NEWNAMES=name_var].`
    Flip {
        variables: Vec<String>,
        new_names_var: Option<String>,
    },

    /// Generic statistical procedure command dispatched to `stat_core::ProcedureRegistry`.
    Procedure {
        raw_command: String,
        procedure_id: String,
        params: ProcedureParams,
    },

    /// `BEGIN PROGRAM PYTHON3. ... END PROGRAM.` or `BEGIN PROGRAM R. ... END PROGRAM.`
    Program {
        runtime: ScriptRuntime,
        code: String,
    },

    /// `OMS /SELECT ... [/IF COMMANDS=[...]] /DESTINATION FORMAT=... OUTFILE='...' [/VIEWER=YES|NO].`
    Oms {
        select: Vec<String>,
        commands: Vec<String>,
        format: ExportFormat,
        outfile: String,
        viewer: bool,
    },

    /// `OMSEND.` — flushes all active OMS rules to their destination files.
    OmsEnd,
}

/// Parses an SPSS format specifier string such as `F8.2`, `A20`, `COMMA10.2`, `DATE11`, `DOLLAR12.2`.
pub fn parse_format_spec_str(raw: &str) -> Option<FormatSpec> {
    let upper = raw.trim().to_ascii_uppercase();
    let split_idx = upper.find(|c: char| c.is_ascii_digit())?;
    let prefix = &upper[..split_idx];
    let rest = &upper[split_idx..];
    let (w_str, d_str) = match rest.split_once('.') {
        Some((w, d)) => (w, Some(d)),
        None => (rest, None),
    };
    let width: u32 = w_str.parse().ok()?;
    let decimals: u8 = match d_str {
        Some(d) => d.parse().ok()?,
        None => 0,
    };
    let var_type = match prefix {
        "F" => VariableType::Numeric,
        "COMMA" => VariableType::Comma,
        "DOT" => VariableType::Dot,
        "E" => VariableType::Scientific,
        "DOLLAR" => VariableType::Dollar,
        "N" => VariableType::RestrictedNumeric,
        "A" => VariableType::String {
            max_bytes: (width as usize).clamp(1, stat_core::metadata::MAX_STRING_BYTES),
        },
        "CCA" => VariableType::CustomCurrency { id: 1 },
        "CCB" => VariableType::CustomCurrency { id: 2 },
        "CCC" => VariableType::CustomCurrency { id: 3 },
        "CCD" => VariableType::CustomCurrency { id: 4 },
        "CCE" => VariableType::CustomCurrency { id: 5 },
        "DATE" => VariableType::Date {
            format: DateFormat::DdMmmYyyy,
        },
        "ADATE" => VariableType::Date {
            format: DateFormat::MmDdYyyy,
        },
        "EDATE" => VariableType::Date {
            format: DateFormat::DdMmYyyy,
        },
        "SDATE" => VariableType::Date {
            format: DateFormat::YyyyMmDd,
        },
        "DATETIME" => VariableType::Date {
            format: DateFormat::DateTimeDdMmmYyyyHhMmSs,
        },
        "TIME" => VariableType::Date {
            format: DateFormat::TimeHhMmSs,
        },
        _ => return None,
    };
    let decimals = if var_type.is_string() { 0 } else { decimals };
    Some(FormatSpec {
        var_type,
        width,
        decimals,
    })
}
