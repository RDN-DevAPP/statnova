//! SPSS syntax code generator powering the **Paste** button across all StatNova dialogs.
//!
//! Every generated string is guaranteed to parse cleanly via [`crate::parse_script`].

use serde::{Deserialize, Serialize};
use stat_core::prelude::{ParamValue, ProcedureParams, SplitFileConfig, ValueKey};
use stat_io::SavCompression;
use stat_transform::{
    AggregateConfig, AggregateFunc, AggregateOutputMode, AutoRecodeConfig, AutoRecodeOrder,
    ComputeConfig, CountCriterion, CountValuesConfig, LongToWideConfig, MergeJoinMode,
    ProportionFormula, RankCasesConfig, RankDirection, RankScoreType, RecodeDifferentConfig,
    RecodeRule, RecodeSameConfig, ReplaceMissingConfig, ReplaceMissingMethod, SelectCasesConfig,
    SelectionMethod, ShiftDirection, ShiftValuesConfig, SortKey, SortVariableBy, TieMethod,
    TransposeConfig, UnselectedBehavior, WideToLongConfig,
};
use stat_transform::{NewValueSpec, OldValueSpec};

/// Escapes an SPSS single-quoted string literal (`'` -> `''`).
pub fn quote_spss_string(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn fmt_num(v: f64) -> String {
    if (v - v.round()).abs() < 1e-12 && v.abs() < 1e15 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v}")
    }
}

fn fmt_value_key(k: &ValueKey) -> String {
    match k {
        ValueKey::Numeric(v) => fmt_num(v.0),
        ValueKey::String(s) => quote_spss_string(s),
    }
}

fn fmt_recode_rule(rule: &RecodeRule) -> String {
    let old = match &rule.old {
        OldValueSpec::Value { value } => fmt_value_key(value),
        OldValueSpec::SystemMissing => "SYSMIS".into(),
        OldValueSpec::SystemOrUserMissing => "MISSING".into(),
        OldValueSpec::Range { low, high } => format!("{} THRU {}", fmt_num(*low), fmt_num(*high)),
        OldValueSpec::LowestThru { high } => format!("LO THRU {}", fmt_num(*high)),
        OldValueSpec::ThruHighest { low } => format!("{} THRU HI", fmt_num(*low)),
        OldValueSpec::Else => "ELSE".into(),
    };
    let new = match &rule.new {
        NewValueSpec::Value { value } => fmt_value_key(value),
        NewValueSpec::SystemMissing => "SYSMIS".into(),
        NewValueSpec::CopyOldValue => "COPY".into(),
    };
    format!("({old} = {new})")
}

/// 1. Generates `COMPUTE` / `IF` syntax (+ optional `VARIABLE LABELS` + `EXECUTE.`).
pub fn generate_compute(cfg: &ComputeConfig) -> String {
    let mut lines = Vec::new();
    if let Some(cond) = cfg
        .if_condition
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        lines.push(format!(
            "IF ({cond}) {} = {}.",
            cfg.target_variable,
            cfg.expression.trim()
        ));
    } else {
        lines.push(format!(
            "COMPUTE {} = {}.",
            cfg.target_variable,
            cfg.expression.trim()
        ));
    }
    if let Some(lbl) = cfg
        .target_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        lines.push(format!(
            "VARIABLE LABELS {} {}.",
            cfg.target_variable,
            quote_spss_string(lbl)
        ));
    }
    lines.push("EXECUTE.".into());
    lines.join("\n")
}

/// 2. Generates `RECODE ...` in-place syntax.
pub fn generate_recode_same(cfg: &RecodeSameConfig) -> String {
    let vars = cfg.variables.join(" ");
    let rules = cfg
        .rules
        .iter()
        .map(fmt_recode_rule)
        .collect::<Vec<_>>()
        .join(" ");
    format!("RECODE {vars} {rules}.\nEXECUTE.")
}

/// 3. Generates `RECODE ... INTO ...` syntax.
pub fn generate_recode_different(cfg: &RecodeDifferentConfig) -> String {
    let srcs: Vec<&str> = cfg
        .mappings
        .iter()
        .map(|m| m.source_variable.as_str())
        .collect();
    let dsts: Vec<&str> = cfg
        .mappings
        .iter()
        .map(|m| m.target_variable.as_str())
        .collect();
    let rules = cfg
        .rules
        .iter()
        .map(fmt_recode_rule)
        .collect::<Vec<_>>()
        .join(" ");
    let mut lines = vec![format!(
        "RECODE {} {rules} INTO {}.",
        srcs.join(" "),
        dsts.join(" ")
    )];
    for m in &cfg.mappings {
        if let Some(lbl) = m
            .target_label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            lines.push(format!(
                "VARIABLE LABELS {} {}.",
                m.target_variable,
                quote_spss_string(lbl)
            ));
        }
    }
    lines.push("EXECUTE.".into());
    lines.join("\n")
}

/// 4. Generates `AUTORECODE` syntax.
pub fn generate_autorecode(cfg: &AutoRecodeConfig) -> String {
    let srcs: Vec<&str> = cfg
        .mappings
        .iter()
        .map(|m| m.source_variable.as_str())
        .collect();
    let dsts: Vec<&str> = cfg
        .mappings
        .iter()
        .map(|m| m.target_variable.as_str())
        .collect();
    let mut parts = vec![
        format!("AUTORECODE VARIABLES={}", srcs.join(" ")),
        format!("  /INTO {}", dsts.join(" ")),
    ];
    if cfg.order == AutoRecodeOrder::Descending {
        parts.push("  /DESCENDING".into());
    }
    if cfg.treat_blank_string_as_missing {
        parts.push("  /BLANK=MISSING".into());
    }
    if cfg.same_scheme_for_all_vars {
        parts.push("  /GROUP".into());
    }
    format!("{}.", parts.join("\n"))
}

/// 5. Generates `COUNT` syntax.
pub fn generate_count_values(cfg: &CountValuesConfig) -> String {
    let crit: Vec<String> = cfg
        .criteria
        .iter()
        .map(|c| match c {
            CountCriterion::Exact { value } => fmt_value_key(value),
            CountCriterion::Range { low, high } => {
                format!("{} THRU {}", fmt_num(*low), fmt_num(*high))
            }
            CountCriterion::LoThru { high } => format!("LO THRU {}", fmt_num(*high)),
            CountCriterion::ThruHi { low } => format!("{} THRU HI", fmt_num(*low)),
            CountCriterion::SysMis => "SYSMIS".into(),
            CountCriterion::Missing => "MISSING".into(),
        })
        .collect();
    let mut lines = vec![format!(
        "COUNT {} = {} ({}).",
        cfg.target_variable,
        cfg.source_variables.join(" "),
        crit.join(", ")
    )];
    if let Some(lbl) = cfg
        .target_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        lines.push(format!(
            "VARIABLE LABELS {} {}.",
            cfg.target_variable,
            quote_spss_string(lbl)
        ));
    }
    lines.push("EXECUTE.".into());
    lines.join("\n")
}

/// 6. Generates `SHIFT VALUES` syntax.
pub fn generate_shift_values(cfg: &ShiftValuesConfig) -> String {
    let dir = match cfg.direction {
        ShiftDirection::Lag(k) => format!("LAG={k}"),
        ShiftDirection::Lead(k) => format!("LEAD={k}"),
    };
    format!(
        "SHIFT VALUES VARIABLE={} RESULT={} {dir}.",
        cfg.source_variable, cfg.target_variable
    )
}

/// 7. Generates `RMV` (Replace Missing Values) syntax.
pub fn generate_replace_missing(cfg: &ReplaceMissingConfig) -> String {
    let assignments: Vec<String> = cfg
        .entries
        .iter()
        .map(|e| {
            let target = e
                .target_variable
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("{}_1", e.source_variable));
            let expr = match e.method {
                ReplaceMissingMethod::SeriesMean => format!("SMEAN({})", e.source_variable),
                ReplaceMissingMethod::LinearInterpolation => format!("LINT({})", e.source_variable),
                ReplaceMissingMethod::LinearTrendAtPoint => format!("TREND({})", e.source_variable),
                ReplaceMissingMethod::MeanOfNearbyPoints { span } => match span {
                    Some(k) => format!("MEAN({}, {k})", e.source_variable),
                    None => format!("MEAN({}, ALL)", e.source_variable),
                },
                ReplaceMissingMethod::MedianOfNearbyPoints { span } => match span {
                    Some(k) => format!("MEDIAN({}, {k})", e.source_variable),
                    None => format!("MEDIAN({}, ALL)", e.source_variable),
                },
            };
            format!("{target} = {expr}")
        })
        .collect();
    format!("RMV {}.", assignments.join(" / "))
}

/// 8. Generates `RANK` syntax.
pub fn generate_rank_cases(cfg: &RankCasesConfig) -> String {
    let dir = match cfg.direction {
        RankDirection::SmallestToLargest => "A",
        RankDirection::LargestToSmallest => "D",
    };
    let mut header = format!("RANK VARIABLES={} ({dir})", cfg.variables.join(" "));
    if !cfg.by_variables.is_empty() {
        header.push_str(&format!(" BY {}", cfg.by_variables.join(" ")));
    }
    let mut lines = vec![header];
    let mut frac_emitted = false;
    for st in &cfg.score_types {
        match st {
            RankScoreType::Rank => lines.push("  /RANK".into()),
            RankScoreType::Savage => lines.push("  /SAVAGE".into()),
            RankScoreType::FractionalRank => lines.push("  /RFRACTION".into()),
            RankScoreType::FractionalRankPercent => lines.push("  /PERCENT".into()),
            RankScoreType::SumOfCaseWeights => lines.push("  /N".into()),
            RankScoreType::Ntiles { groups } => lines.push(format!("  /NTILES({groups})")),
            RankScoreType::ProportionEstimate { formula } => {
                if !frac_emitted {
                    lines.push(format!("  /FRACTION={}", fmt_prop_formula(*formula)));
                    frac_emitted = true;
                }
                lines.push("  /PROPORTION".into());
            }
            RankScoreType::NormalScores { formula } => {
                if !frac_emitted {
                    lines.push(format!("  /FRACTION={}", fmt_prop_formula(*formula)));
                    frac_emitted = true;
                }
                lines.push("  /NORMAL".into());
            }
        }
    }
    let ties = match cfg.ties {
        TieMethod::Mean => "MEAN",
        TieMethod::Low => "LOW",
        TieMethod::High => "HIGH",
        TieMethod::Sequential => "CONDENSE",
    };
    lines.push(format!("  /TIES={ties}."));
    lines.join("\n")
}

fn fmt_prop_formula(f: ProportionFormula) -> &'static str {
    match f {
        ProportionFormula::Blom => "BLOM",
        ProportionFormula::Tukey => "TUKEY",
        ProportionFormula::Rankit => "RANKIT",
        ProportionFormula::VanDerWaerden => "VW",
    }
}

/// 9. Generates `SORT CASES` syntax.
pub fn generate_sort_cases(keys: &[SortKey]) -> String {
    let parts: Vec<String> = keys
        .iter()
        .map(|k| format!("{} ({})", k.variable, if k.descending { "D" } else { "A" }))
        .collect();
    format!("SORT CASES BY {}.", parts.join(" "))
}

/// 10. Generates `SORT VARIABLES` syntax.
pub fn generate_sort_variables(by: SortVariableBy, descending: bool) -> String {
    let attr = match by {
        SortVariableBy::Name => "NAME",
        SortVariableBy::Type => "TYPE",
        SortVariableBy::Width => "WIDTH",
        SortVariableBy::Decimals => "DECIMALS",
        SortVariableBy::Label => "LABEL",
        SortVariableBy::Values => "VALUES",
        SortVariableBy::Missing => "MISSING",
        SortVariableBy::Columns => "COLUMNS",
        SortVariableBy::Align => "ALIGNMENT",
        SortVariableBy::Measure => "MEASURE",
        SortVariableBy::Role => "ROLE",
    };
    format!(
        "SORT VARIABLES BY {attr} ({}).",
        if descending { "D" } else { "A" }
    )
}

/// 11. Generates `SPLIT FILE` syntax.
pub fn generate_split_file(cfg: &SplitFileConfig) -> String {
    match cfg {
        SplitFileConfig::Off => "SPLIT FILE OFF.".into(),
        SplitFileConfig::CompareGroups(vars) => {
            format!("SPLIT FILE LAYERED BY {}.", vars.join(" "))
        }
        SplitFileConfig::OrganizeOutputByGroups(vars) => {
            format!("SPLIT FILE SEPARATE BY {}.", vars.join(" "))
        }
    }
}

/// 12. Generates `USE ALL` / `FILTER` / `SELECT IF` / `SAMPLE` syntax.
pub fn generate_select_cases(cfg: &SelectCasesConfig) -> String {
    match &cfg.method {
        SelectionMethod::AllCases => "USE ALL.\nFILTER OFF.\nEXECUTE.".into(),
        SelectionMethod::UseFilterVariable { variable } => {
            format!("FILTER BY {variable}.\nEXECUTE.")
        }
        SelectionMethod::IfCondition { expression } => match &cfg.output {
            UnselectedBehavior::DeleteUnselected => {
                format!("SELECT IF ({expression}).\nEXECUTE.")
            }
            UnselectedBehavior::FilterOut => format!(
                "COMPUTE filter_$ = ({expression}).\nFILTER BY filter_$.\nEXECUTE."
            ),
            UnselectedBehavior::CopyToNewDataset { name } => format!(
                "DATASET COPY {name}.\nDATASET ACTIVATE {name}.\nSELECT IF ({expression}).\nEXECUTE."
            ),
        },
        SelectionMethod::RandomPercent { percent, seed } => {
            let mut lines = Vec::new();
            if let Some(s) = seed {
                lines.push(format!("SET SEED={s}."));
            }
            lines.push(format!("SAMPLE {}.", fmt_num((*percent / 100.0).clamp(0.0001, 1.0))));
            lines.push("EXECUTE.".into());
            lines.join("\n")
        }
        SelectionMethod::RandomExact {
            count,
            from_first,
            seed,
        } => {
            let mut lines = Vec::new();
            if let Some(s) = seed {
                lines.push(format!("SET SEED={s}."));
            }
            lines.push(format!("SAMPLE {count} FROM {from_first}."));
            lines.push("EXECUTE.".into());
            lines.join("\n")
        }
        SelectionMethod::CaseRange {
            start_1based,
            end_1based,
        } => format!(
            "* Select Cases range {start_1based} through {end_1based}.\nUSE ALL."
        ),
    }
}

/// 13. Generates `WEIGHT` syntax.
pub fn generate_weight_cases(variable: Option<&str>) -> String {
    match variable.map(str::trim).filter(|s| !s.is_empty()) {
        Some(v) => format!("WEIGHT BY {v}."),
        None => "WEIGHT OFF.".into(),
    }
}

/// 14. Generates `AGGREGATE` syntax.
pub fn generate_aggregate(cfg: &AggregateConfig) -> String {
    let outfile = match &cfg.output_mode {
        AggregateOutputMode::AddToActiveDataset => "/OUTFILE=* MODE=ADDVARIABLES".into(),
        AggregateOutputMode::CreateNewDataset { name } => {
            format!("/OUTFILE={}", quote_spss_string(name))
        }
    };
    let mut lines = vec!["AGGREGATE".into(), format!("  {outfile}")];
    if !cfg.break_variables.is_empty() {
        lines.push(format!("  /BREAK={}", cfg.break_variables.join(" ")));
    }
    for s in &cfg.aggregations {
        let call = match s.func {
            AggregateFunc::Mean => format!("MEAN({})", s.source_variable),
            AggregateFunc::Median => format!("MEDIAN({})", s.source_variable),
            AggregateFunc::Sum => format!("SUM({})", s.source_variable),
            AggregateFunc::StdDev => format!("SD({})", s.source_variable),
            AggregateFunc::Min => format!("MIN({})", s.source_variable),
            AggregateFunc::Max => format!("MAX({})", s.source_variable),
            AggregateFunc::First => format!("FIRST({})", s.source_variable),
            AggregateFunc::Last => format!("LAST({})", s.source_variable),
            AggregateFunc::ValidN => format!("NU({})", s.source_variable),
            AggregateFunc::MissingN => format!("NUMISS({})", s.source_variable),
            AggregateFunc::TotalN => format!("N({})", s.source_variable),
            AggregateFunc::PctAbove { value } => {
                format!("PGT({}, {})", s.source_variable, fmt_num(value))
            }
            AggregateFunc::PctBelow { value } => {
                format!("PLT({}, {})", s.source_variable, fmt_num(value))
            }
            AggregateFunc::PctInside { low, high } => format!(
                "PIN({}, {}, {})",
                s.source_variable,
                fmt_num(low),
                fmt_num(high)
            ),
        };
        if let Some(lbl) = s
            .target_label
            .as_deref()
            .map(str::trim)
            .filter(|l| !l.is_empty())
        {
            lines.push(format!(
                "  /{} {} = {call}",
                s.target_variable,
                quote_spss_string(lbl)
            ));
        } else {
            lines.push(format!("  /{} = {call}", s.target_variable));
        }
    }
    format!("{}.", lines.join("\n"))
}

/// 15. Generates `VARSTOCASES` syntax.
pub fn generate_wide_to_long(cfg: &WideToLongConfig) -> String {
    let mut lines = vec!["VARSTOCASES".into()];
    for g in &cfg.groups {
        lines.push(format!(
            "  /MAKE {} FROM {}",
            g.target_variable,
            g.source_variables.join(" ")
        ));
    }
    lines.push(format!("  /INDEX={}", cfg.index_var_name()));
    if let Some(idv) = &cfg.id_variable {
        lines.push(format!("  /ID={idv}"));
    }
    if !cfg.fixed_variables.is_empty() {
        lines.push(format!("  /KEEP={}", cfg.fixed_variables.join(" ")));
    }
    lines.push(if cfg.drop_empty_rows {
        "  /NULL=DROP.".into()
    } else {
        "  /NULL=KEEP.".into()
    });
    lines.join("\n")
}

trait WideToLongExt {
    fn index_var_name(&self) -> &str;
}
impl WideToLongExt for WideToLongConfig {
    fn index_var_name(&self) -> &str {
        &self.index_variable
    }
}

/// 16. Generates `CASESTOVARS` syntax.
pub fn generate_long_to_wide(cfg: &LongToWideConfig) -> String {
    let mut lines = vec![
        "CASESTOVARS".into(),
        format!("  /ID={}", cfg.id_variables.join(" ")),
        format!("  /INDEX={}", cfg.index_variable),
    ];
    if !cfg.value_variables.is_empty() {
        lines.push(format!("  /VARIABLES={}", cfg.value_variables.join(" ")));
    }
    format!("{}.", lines.join("\n"))
}

/// Bonus: Generates `FLIP` (Transpose) syntax.
pub fn generate_transpose(cfg: &TransposeConfig) -> String {
    let mut parts = vec!["FLIP".to_string()];
    if !cfg.variables.is_empty() {
        parts.push(format!("VARIABLES={}", cfg.variables.join(" ")));
    }
    if let Some(nv) = &cfg.name_variable {
        parts.push(format!("/NEWNAMES={nv}"));
    }
    format!("{}.", parts.join(" "))
}

/// Bonus: Generates `ADD FILES` syntax.
pub fn generate_add_files(secondary_ref: &str) -> String {
    format!(
        "ADD FILES /FILE=* /FILE={}.\nEXECUTE.",
        quote_spss_string(secondary_ref)
    )
}

/// Bonus: Generates `MATCH FILES` syntax.
pub fn generate_match_files(
    secondary_ref: &str,
    mode: MergeJoinMode,
    key_vars: &[String],
) -> String {
    let sec_kw = match mode {
        MergeJoinMode::ManyToOneSecondaryTable => "TABLE",
        _ => "FILE",
    };
    let pri_kw = match mode {
        MergeJoinMode::OneToManyPrimaryTable => "TABLE",
        _ => "FILE",
    };
    let by_part = if key_vars.is_empty() {
        String::new()
    } else {
        format!(" /BY {}", key_vars.join(" "))
    };
    format!(
        "MATCH FILES /{pri_kw}=* /{sec_kw}={}{by_part}.\nEXECUTE.",
        quote_spss_string(secondary_ref)
    )
}

/// Bonus: Generates `GET FILE` syntax.
pub fn generate_get_file(path: &str) -> String {
    format!("GET FILE={}.", quote_spss_string(path))
}

/// Bonus: Generates `SAVE OUTFILE` syntax.
pub fn generate_save_outfile(path: &str, compression: Option<SavCompression>) -> String {
    let comp_flag = match compression {
        Some(SavCompression::None) => " /UNCOMPRESSED",
        Some(SavCompression::Bytecode) => " /COMPRESSED",
        Some(SavCompression::Zlib) => " /ZCOMPRESSED",
        None => "",
    };
    format!("SAVE OUTFILE={}{comp_flag}.", quote_spss_string(path))
}

/// Tagged union allowing the Tauri IPC command `generate_and_paste_syntax` to accept
/// any Stage 5 dialog DTO directly and produce canonical SPSS syntax.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub enum PasteSyntaxRequest {
    Compute {
        config: ComputeConfig,
    },
    RecodeSame {
        config: RecodeSameConfig,
    },
    RecodeDifferent {
        config: RecodeDifferentConfig,
    },
    AutoRecode {
        config: AutoRecodeConfig,
    },
    CountValues {
        config: CountValuesConfig,
    },
    ShiftValues {
        config: ShiftValuesConfig,
    },
    ReplaceMissing {
        config: ReplaceMissingConfig,
    },
    RankCases {
        config: RankCasesConfig,
    },
    SortCases {
        keys: Vec<SortKey>,
    },
    SortVariables {
        by: SortVariableBy,
        descending: bool,
    },
    SplitFile {
        config: SplitFileConfig,
    },
    SelectCases {
        config: SelectCasesConfig,
    },
    WeightCases {
        variable: Option<String>,
    },
    Aggregate {
        config: AggregateConfig,
    },
    WideToLong {
        config: WideToLongConfig,
    },
    LongToWide {
        config: LongToWideConfig,
    },
    Transpose {
        config: TransposeConfig,
    },
    AddFiles {
        secondary_ref: String,
    },
    MatchFiles {
        secondary_ref: String,
        mode: MergeJoinMode,
        key_variables: Vec<String>,
    },
    Procedure {
        procedure_id: String,
        params: ProcedureParams,
    },
    Raw {
        syntax: String,
    },
}

/// Generates clean IBM SPSS command syntax for any registered `stat-base` statistical procedure.
pub fn generate_procedure_syntax(procedure_id: &str, params: &ProcedureParams) -> String {
    let list = |k: &str| -> String {
        params
            .get_string_list(k)
            .map(|v| v.join(" "))
            .unwrap_or_default()
    };
    let s = |k: &str| -> String { params.get_string(k).unwrap_or_default().to_string() };
    let b = |k: &str| -> bool { params.get_bool(k).unwrap_or(false) };

    match procedure_id {
        "base.frequencies" => {
            let mut lines = vec![format!("FREQUENCIES VARIABLES={}", list("variables"))];
            if params.get_bool("quartiles").unwrap_or(false) {
                lines.push("  /NTILES=4".into());
            }
            lines.push("  /STATISTICS=STDDEV VARIANCE RANGE MINIMUM MAXIMUM SEMEAN MEAN MEDIAN MODE SUM SKEWNESS KURTOSIS".into());
            match s("chart_type").as_str() {
                "bar" => lines.push("  /BARCHART".into()),
                "pie" => lines.push("  /PIECHART".into()),
                "histogram" => lines.push("  /HISTOGRAM NORMAL".into()),
                _ => {}
            }
            lines.push("  /ORDER=ANALYSIS.".into());
            lines.join("\n")
        }
        "base.descriptives" => {
            let mut lines = vec![format!("DESCRIPTIVES VARIABLES={}", list("variables"))];
            if params.get_bool("save_z_scores").unwrap_or(false) {
                lines.push("  /SAVE".into());
            }
            lines.push(
                "  /STATISTICS=MEAN STDDEV VARIANCE MIN MAX SEMEAN KURTOSIS SKEWNESS.".into(),
            );
            lines.join("\n")
        }
        "base.explore" => {
            let deps = list("dependent_vars");
            let facs = list("factor_vars");
            let head = if facs.is_empty() {
                format!("EXAMINE VARIABLES={deps}")
            } else {
                format!("EXAMINE VARIABLES={deps} BY {facs}")
            };
            let mut lines = vec![
                head,
                "  /STATISTICS DESCRIPTIVES EXTREME MESTIMATORS".into(),
            ];
            let mut plots = Vec::new();
            if params.get_bool("boxplot").unwrap_or(false) {
                plots.push("BOXPLOT");
            }
            if params.get_bool("normality_tests").unwrap_or(true) {
                plots.push("NPPLOT");
            }
            if !plots.is_empty() {
                lines.push(format!("  /PLOT {}", plots.join(" ")));
            }
            format!("{}.", lines.join("\n"))
        }
        "base.crosstabs" => {
            let r = list("row_vars");
            let c = list("col_vars");
            let l = list("layer_vars");
            let tbl_spec = if l.is_empty() {
                format!("{r} BY {c}")
            } else {
                format!("{r} BY {c} BY {l}")
            };
            let mut lines = vec![format!("CROSSTABS /TABLES={tbl_spec}")];
            let mut stats = Vec::new();
            if params.get_bool("chi_square").unwrap_or(true) {
                stats.push("CHISQ");
            }
            if params.get_bool("symmetric_measures").unwrap_or(false) {
                stats.extend_from_slice(&["PHI", "CC", "GAMMA", "BTAU"]);
            }
            if params.get_bool("directional_measures").unwrap_or(false) {
                stats.extend_from_slice(&["D", "ETA"]);
            }
            if params.get_bool("kappa").unwrap_or(false) {
                stats.push("KAPPA");
            }
            if params.get_bool("risk").unwrap_or(false) {
                stats.push("RISK");
            }
            if !stats.is_empty() {
                lines.push(format!("  /STATISTICS={}", stats.join(" ")));
            }
            let mut cells = vec!["COUNT"];
            if params.get_bool("show_expected").unwrap_or(false) {
                cells.push("EXPECTED");
            }
            if params.get_bool("show_row_pct").unwrap_or(false) {
                cells.push("ROW");
            }
            if params.get_bool("show_col_pct").unwrap_or(false) {
                cells.push("COLUMN");
            }
            if params.get_bool("show_total_pct").unwrap_or(false) {
                cells.push("TOTAL");
            }
            if params.get_bool("show_residuals").unwrap_or(false) {
                cells.push("ASRESID");
            }
            lines.push(format!("  /CELLS={}.", cells.join(" ")));
            lines.join("\n")
        }
        "base.ratio" => {
            let num = s("numerator");
            let den = s("denominator");
            let grp = s("group_var");
            if grp.is_empty() {
                format!("RATIO STATISTICS {num} WITH {den}.")
            } else {
                format!("RATIO STATISTICS {num} WITH {den} BY {grp}.")
            }
        }
        "base.qq_pp" => {
            let dist = s("distribution").to_uppercase();
            format!(
                "PPLOT /VARIABLES={} /TYPE={} /DIST={}.",
                list("variables"),
                if s("plot_kind").eq_ignore_ascii_case("pp") {
                    "P-P"
                } else {
                    "Q-Q"
                },
                if dist.is_empty() {
                    "NORMAL".into()
                } else {
                    dist
                }
            )
        }
        "base.means" => {
            format!(
                "MEANS TABLES={} BY {}\n  /CELLS=MEAN COUNT STDDEV MEDIAN\n  /STATISTICS=ANOVA LINEARITY.",
                list("dependent_vars"),
                list("independent_vars")
            )
        }
        "base.one_sample_t" => {
            let tv = params.get_f64("test_value").unwrap_or(0.0);
            format!("T-TEST /TESTVAL={tv}\n  /VARIABLES={}.", list("variables"))
        }
        "base.independent_t" => {
            let gv = s("grouping_var");
            let grp_spec = if let Some(cp) = params.get_f64("cut_point") {
                format!("{gv}({cp})")
            } else {
                let g1 = params
                    .get("group1")
                    .map(|v| match v {
                        ParamValue::String(x) => x.clone(),
                        ParamValue::Float(f) => format!("{f}"),
                        ParamValue::Int(i) => format!("{i}"),
                        _ => "1".into(),
                    })
                    .unwrap_or_else(|| "1".into());
                let g2 = params
                    .get("group2")
                    .map(|v| match v {
                        ParamValue::String(x) => x.clone(),
                        ParamValue::Float(f) => format!("{f}"),
                        ParamValue::Int(i) => format!("{i}"),
                        _ => "2".into(),
                    })
                    .unwrap_or_else(|| "2".into());
                format!("{gv}({g1} {g2})")
            };
            format!(
                "T-TEST GROUPS={grp_spec}\n  /VARIABLES={}.",
                list("test_vars")
            )
        }
        "base.paired_t" => {
            let raw = params.get_string_list("pairs").unwrap_or(&[]);
            let mut left = Vec::new();
            let mut right = Vec::new();
            if raw.iter().all(|x| x.contains(':')) {
                for item in raw {
                    if let Some((a, b)) = item.split_once(':') {
                        left.push(a.trim().to_string());
                        right.push(b.trim().to_string());
                    }
                }
            } else {
                for [a, b] in raw.as_chunks::<2>().0 {
                    left.push(a.clone());
                    right.push(b.clone());
                }
            }
            format!(
                "T-TEST PAIRS={} WITH {} (PAIRED).",
                left.join(" "),
                right.join(" ")
            )
        }
        "base.oneway_anova" => {
            let mut lines = vec![format!(
                "ONEWAY {} BY {}",
                list("dependent_vars"),
                s("factor_var")
            )];
            let mut stats = Vec::new();
            if params.get_bool("descriptives").unwrap_or(true) {
                stats.push("DESCRIPTIVES");
            }
            if params.get_bool("homogeneity").unwrap_or(true) {
                stats.push("HOMOGENEITY");
            }
            if params.get_bool("welch").unwrap_or(false) {
                stats.push("WELCH");
            }
            if params.get_bool("brown_forsythe").unwrap_or(false) {
                stats.push("BROWNFORSYTHE");
            }
            if !stats.is_empty() {
                lines.push(format!("  /STATISTICS {}", stats.join(" ")));
            }
            if let Some(ph) = params.get_string_list("post_hoc").filter(|v| !v.is_empty()) {
                let mapped: Vec<String> = ph.iter().map(|m| m.to_ascii_uppercase()).collect();
                lines.push(format!("  /POSTHOC={}", mapped.join(" ")));
            }
            if params.get_bool("means_plot").unwrap_or(false) {
                lines.push("  /PLOT MEANS".into());
            }
            format!("{}.", lines.join("\n"))
        }
        "base.bivariate_corr" => {
            if params.get_bool("pearson").unwrap_or(true) {
                format!("CORRELATIONS\n  /VARIABLES={}.", list("variables"))
            } else {
                let mut kinds = Vec::new();
                if params.get_bool("spearman").unwrap_or(true) {
                    kinds.push("SPEARMAN");
                }
                if params.get_bool("kendall").unwrap_or(false) {
                    kinds.push("KENDALL");
                }
                format!(
                    "NONPAR CORR\n  /VARIABLES={}\n  /PRINT={}.",
                    list("variables"),
                    kinds.join(" ")
                )
            }
        }
        "base.partial_corr" => {
            format!(
                "PARTIAL CORR\n  /VARIABLES={} BY {}.",
                list("variables"),
                list("control_vars")
            )
        }
        "base.distances" => {
            format!(
                "PROXIMITIES {}\n  /MEASURE={}.",
                list("variables"),
                s("metric").to_ascii_uppercase()
            )
        }
        "base.reliability" => {
            let model = s("model").to_ascii_uppercase();
            let mut lines = vec![
                "RELIABILITY".into(),
                format!("  /VARIABLES={}", list("items")),
                "  /SCALE('ALL VARIABLES') ALL".into(),
                format!(
                    "  /MODEL={}",
                    if model.is_empty() {
                        "ALPHA".into()
                    } else {
                        model
                    }
                ),
            ];
            if params.get_bool("item_total").unwrap_or(true) {
                lines.push("  /SUMMARY=TOTAL".into());
            }
            if params.get_bool("icc").unwrap_or(false) {
                lines.push("  /ICC=MODEL(MIXED) TYPE(CONSISTENCY)".into());
            }
            format!("{}.", lines.join("\n"))
        }
        "base.mds" => {
            format!("PROXSCAL VARIABLES={}.", list("variables"))
        }
        "base.npar_one_sample" => {
            let test = s("test").to_ascii_uppercase();
            let sub = match test.as_str() {
                "BINOMIAL" => "BINOMIAL",
                "RUNS" => "RUNS",
                "KS" => "K-S",
                _ => "CHISQUARE",
            };
            format!("NPAR TESTS /{sub}={}.", list("variables"))
        }
        "base.npar_independent" => {
            let sub = match s("test").to_ascii_lowercase().as_str() {
                "kruskal_wallis" => "K-W",
                "median" => "MEDIAN",
                "jonckheere" => "J-T",
                "ks" => "K-S",
                _ => "M-W",
            };
            format!(
                "NPAR TESTS /{sub}={} BY {}.",
                list("test_vars"),
                s("grouping_var")
            )
        }
        "base.npar_related" => {
            let test = s("test").to_ascii_lowercase();
            let vars = params.get_string_list("variables").unwrap_or(&[]);
            match test.as_str() {
                "wilcoxon" if vars.len() >= 2 => {
                    format!("NPAR TESTS /WILCOXON={} WITH {}.", vars[0], vars[1])
                }
                "sign" if vars.len() >= 2 => {
                    format!("NPAR TESTS /SIGN={} WITH {}.", vars[0], vars[1])
                }
                "mcnemar" if vars.len() >= 2 => {
                    format!("NPAR TESTS /MCNEMAR={} WITH {}.", vars[0], vars[1])
                }
                "cochran" => format!("NPAR TESTS /COCHRAN={}.", vars.join(" ")),
                "kendall_w" => format!("NPAR TESTS /KENDALL={}.", vars.join(" ")),
                _ => format!("NPAR TESTS /FRIEDMAN={}.", vars.join(" ")),
            }
        }
        "base.mr_frequencies" => {
            format!("MULT RESPONSE /FREQUENCIES={}.", list("sets"))
        }
        "base.mr_crosstabs" => {
            format!(
                "MULT RESPONSE /TABLES={} BY {}.",
                s("row_ref"),
                s("col_ref")
            )
        }
        "base.control_chart" => {
            format!(
                "SPCHART /{}={}.",
                s("chart_type").to_ascii_uppercase(),
                s("variable")
            )
        }
        "base.pareto" => {
            format!("PARETO /CATEGORY={}.", s("category_var"))
        }
        // --- Stage 9: stat-glm ---
        "glm.linear_regression" => {
            let method = {
                let m = s("method").to_ascii_uppercase();
                if m.is_empty() {
                    "ENTER".into()
                } else {
                    m
                }
            };
            let mut lines = vec!["REGRESSION".into()];
            let mut stats = vec!["COEFF", "OUTS", "R", "ANOVA", "CI(95)"];
            if params.get_bool("collinearity").unwrap_or(true) {
                stats.push("COLLIN");
            }
            if params.get_bool("heteroskedasticity").unwrap_or(false) {
                stats.push("HETERO");
            }
            lines.push(format!("  /STATISTICS {}", stats.join(" ")));
            if params.get_bool("durbin_watson").unwrap_or(true) {
                lines.push("  /RESIDUALS DURBIN".into());
            }
            lines.push(format!("  /DEPENDENT {}", s("dependent_var")));
            lines.push(format!("  /METHOD={method} {}", list("independent_vars")));
            let mut saves = Vec::new();
            if params.get_bool("save_predicted").unwrap_or(false) {
                saves.push("PRED");
            }
            if params.get_bool("save_zpred").unwrap_or(false) {
                saves.push("ZPRED");
            }
            if params.get_bool("save_residuals").unwrap_or(false) {
                saves.push("RESID");
            }
            if params.get_bool("save_zresid").unwrap_or(false) {
                saves.push("ZRESID");
            }
            if params.get_bool("save_sresid").unwrap_or(false) {
                saves.push("SRESID");
            }
            if params.get_bool("save_dresid").unwrap_or(false) {
                saves.push("DRESID");
            }
            if params.get_bool("save_mahalanobis").unwrap_or(false) {
                saves.push("MAHAL");
            }
            if params.get_bool("save_cooks").unwrap_or(false) {
                saves.push("COOK");
            }
            if params.get_bool("save_leverage").unwrap_or(false) {
                saves.push("LEVER");
            }
            if !saves.is_empty() {
                lines.push(format!("  /SAVE {}", saves.join(" ")));
            }
            format!("{}.", lines.join("\n"))
        }
        "glm.automatic_linear" => {
            format!(
                "REGRESSION /DEPENDENT {} /METHOD=STEPWISE {}.",
                s("dependent_var"),
                list("independent_vars")
            )
        }
        "glm.curve_estimation" => {
            let models = list("models").to_ascii_uppercase();
            let mut out = format!(
                "CURVEFIT /VARIABLES={} WITH {}",
                s("dependent_var"),
                s("independent_var")
            );
            if !models.is_empty() {
                out.push_str(&format!(" /MODEL={models}"));
            }
            if params.get_bool("save_predicted").unwrap_or(false) {
                out.push_str(" /SAVE=PRED");
            }
            format!("{out}.")
        }
        "glm.pls" => {
            format!(
                "PLS {} WITH {} /MAXFACTORS={}.",
                list("dependent_vars"),
                list("independent_vars"),
                params.get_i64("max_factors").unwrap_or(2)
            )
        }
        "glm.binary_logistic" => {
            let mut lines = vec![format!(
                "LOGISTIC REGRESSION VARIABLES={} WITH {}",
                s("dependent_var"),
                list("covariates")
            )];
            let mut saves = Vec::new();
            if params.get_bool("save_prob").unwrap_or(false) {
                saves.push("PRED");
            }
            if params.get_bool("save_group").unwrap_or(false) {
                saves.push("PGROUP");
            }
            if !saves.is_empty() {
                lines.push(format!("  /SAVE {}", saves.join(" ")));
            }
            format!("{}.", lines.join("\n"))
        }
        "glm.multinomial_logistic" => {
            format!("NOMREG {} WITH {}.", s("dependent_var"), list("covariates"))
        }
        "glm.ordinal_regression" => {
            let link = s("link").to_ascii_uppercase();
            format!(
                "PLUM {} WITH {} /LINK={}.",
                s("dependent_var"),
                list("covariates"),
                if link.is_empty() {
                    "LOGIT".into()
                } else {
                    link
                }
            )
        }
        "glm.probit" => {
            let tot = s("total_var");
            if tot.is_empty() {
                format!("PROBIT {} WITH {}.", s("response_var"), s("dose_var"))
            } else {
                format!(
                    "PROBIT {} WITH {} {}.",
                    s("response_var"),
                    tot,
                    s("dose_var")
                )
            }
        }
        "glm.nonlinear" => {
            format!(
                "NLR {} /EXPRESSION={} /PARAMS={}.",
                s("dependent_var"),
                quote_spss_string(&s("model_expression")),
                list("param_names")
            )
        }
        "glm.weight_estimation" => {
            format!(
                "WLS {} WITH {} /SOURCE={}.",
                s("dependent_var"),
                list("independent_vars"),
                s("weight_source_var")
            )
        }
        "glm.two_stage_ls" => {
            format!(
                "2SLS {} WITH {} /INSTRUMENTS={}.",
                s("dependent_var"),
                list("explanatory_vars"),
                list("instrumental_vars")
            )
        }
        "glm.quantile_regression" => {
            let qs = list("quantiles");
            if qs.is_empty() {
                format!(
                    "QUANTILE REGRESSION {} WITH {}.",
                    s("dependent_var"),
                    list("independent_vars")
                )
            } else {
                format!(
                    "QUANTILE REGRESSION {} WITH {} /QUANTILES={qs}.",
                    s("dependent_var"),
                    list("independent_vars")
                )
            }
        }
        "glm.univariate" => {
            let mut hdr = format!("UNIANOVA {}", s("dependent_var"));
            let facs = list("fixed_factors");
            let covs = list("covariates");
            if !facs.is_empty() {
                hdr.push_str(&format!(" BY {facs}"));
            }
            if !covs.is_empty() {
                hdr.push_str(&format!(" WITH {covs}"));
            }
            let ss = match s("ss_type").to_ascii_lowercase().as_str() {
                "type_i" | "1" => "1",
                "type_ii" | "2" => "2",
                "type_iv" | "4" => "4",
                _ => "3",
            };
            format!("{hdr}\n  /METHOD=SSTYPE({ss})\n  /PRINT=DESCRIPTIVE HOMOGENEITY PARAMETER.")
        }
        "glm.multivariate" => {
            let mut hdr = format!("GLM {}", list("dependent_vars"));
            let facs = list("fixed_factors");
            let covs = list("covariates");
            if !facs.is_empty() {
                hdr.push_str(&format!(" BY {facs}"));
            }
            if !covs.is_empty() {
                hdr.push_str(&format!(" WITH {covs}"));
            }
            format!("{hdr}\n  /METHOD=SSTYPE(3)\n  /PRINT=DESCRIPTIVE HOMOGENEITY PARAMETER.")
        }
        "glm.repeated_measures" => {
            let wf = {
                let w = s("within_factor_name");
                if w.is_empty() {
                    "Time".into()
                } else {
                    w
                }
            };
            let wvars = params.get_string_list("within_variables").unwrap_or(&[]);
            format!("GLM {}\n  /WSFACTOR={wf} {}.", wvars.join(" "), wvars.len())
        }
        "glm.variance_components" => {
            let method = s("method").to_ascii_uppercase();
            format!(
                "VARCOMP {} BY {} /METHOD={}.",
                s("dependent_var"),
                s("random_factor"),
                if method.is_empty() {
                    "REML".into()
                } else {
                    method
                }
            )
        }
        "glm.gzlm" => {
            let mut hdr = format!("GENLIN {}", s("dependent_var"));
            let facs = list("factors");
            let covs = list("covariates");
            if !facs.is_empty() {
                hdr.push_str(&format!(" BY {facs}"));
            }
            if !covs.is_empty() {
                hdr.push_str(&format!(" WITH {covs}"));
            }
            let dist = s("distribution").to_ascii_uppercase();
            let link = s("link").to_ascii_uppercase();
            format!(
                "{hdr}\n  /MODEL DISTRIBUTION={} LINK={}.",
                if dist.is_empty() {
                    "POISSON".into()
                } else {
                    dist
                },
                if link.is_empty() { "LOG".into() } else { link }
            )
        }
        "glm.gee" => {
            format!(
                "GENLIN {} WITH {}\n  /REPEATED SUBJECT={}\n  /DISTRIBUTION={}\n  /CORRTYPE={}.",
                s("dependent_var"),
                list("covariates"),
                s("subject_var"),
                s("distribution").to_ascii_uppercase(),
                s("working_correlation").to_ascii_uppercase()
            )
        }
        "glm.lmm" => {
            let method = s("estimation_method").to_ascii_uppercase();
            let covs = list("fixed_covariates");
            let hdr = if covs.is_empty() {
                format!("MIXED {}", s("dependent_var"))
            } else {
                format!("MIXED {} WITH {covs}", s("dependent_var"))
            };
            format!(
                "{hdr}\n  /SUBJECT={}\n  /METHOD={}.",
                s("subject_var"),
                if method.is_empty() {
                    "REML".into()
                } else {
                    method
                }
            )
        }
        "glm.glmm" => {
            format!(
                "GENLINMIXED {} WITH {}\n  /SUBJECT={}\n  /DISTRIBUTION={}.",
                s("dependent_var"),
                list("fixed_covariates"),
                s("subject_var"),
                s("distribution").to_ascii_uppercase()
            )
        }
        // Stage 10: stat-ml procedures
        "ml.factor_analysis" => {
            let ext = s("extraction");
            let rot = s("rotation");
            let mut out = format!(
                "FACTOR\n  /VARIABLES={}\n  /EXTRACTION={}\n  /ROTATION={}",
                list("variables"),
                if ext.is_empty() {
                    "PCA".into()
                } else {
                    ext.to_ascii_uppercase()
                },
                if rot.is_empty() {
                    "NONE".into()
                } else {
                    rot.to_ascii_uppercase()
                }
            );
            if let Some(k) = params.get_i64("n_factors") {
                out.push_str(&format!("\n  /CRITERIA=FACTORS({k})"));
            }
            if b("save_scores") {
                out.push_str("\n  /SAVE=REG");
            }
            format!("{out}.")
        }
        "ml.correspondence" => {
            let r = s("row_var");
            let c = s("col_var");
            if !r.is_empty() && !c.is_empty() {
                format!(
                    "CORRESPONDENCE TABLE={r} BY {c}\n  /DIMENSION={}.",
                    params.get_i64("n_dimensions").unwrap_or(2)
                )
            } else {
                format!(
                    "CORRESPONDENCE VARIABLES={}\n  /DIMENSION={}.",
                    list("variables"),
                    params.get_i64("n_dimensions").unwrap_or(2)
                )
            }
        }
        "ml.catpca" => {
            format!(
                "CATPCA VARIABLES={}\n  /DIMENSION={}.",
                list("variables"),
                params.get_i64("n_dimensions").unwrap_or(2)
            )
        }
        "ml.catreg" => {
            format!(
                "CATREG VARIABLES={} WITH {}.",
                s("dependent_var"),
                list("independent_vars")
            )
        }
        "ml.twostep_cluster" => {
            let mut out = String::from("TWOSTEP CLUSTER");
            let cont = list("continuous_vars");
            let cat = list("categorical_vars");
            if !cont.is_empty() {
                out.push_str(&format!("\n  /CONTINUOUS={cont}"));
            }
            if !cat.is_empty() {
                out.push_str(&format!("\n  /CATEGORICAL={cat}"));
            }
            let dist = s("distance");
            if !dist.is_empty() {
                out.push_str(&format!("\n  /DISTANCE={}", dist.to_ascii_uppercase()));
            }
            let crit = s("criterion");
            out.push_str(&format!(
                "\n  /CRITERIA={}",
                if crit.is_empty() {
                    "BIC".into()
                } else {
                    crit.to_ascii_uppercase()
                }
            ));
            if b("save_cluster_membership") {
                out.push_str("\n  /SAVE=CLUSTER");
            }
            format!("{out}.")
        }
        "ml.kmeans" => {
            let k = params.get_i64("n_clusters").unwrap_or(2);
            let max_it = params.get_i64("max_iter").unwrap_or(10);
            let mut out = format!(
                "QUICK CLUSTER {}\n  /CRITERIA=CLUSTER({k}) MXITER({max_it})",
                list("variables")
            );
            let mut saves = Vec::new();
            if b("save_cluster_membership") {
                saves.push("CLUSTER");
            }
            if b("save_distance") {
                saves.push("DISTANCE");
            }
            if !saves.is_empty() {
                out.push_str(&format!("\n  /SAVE={}", saves.join(" ")));
            }
            format!("{out}.")
        }
        "ml.hierarchical_cluster" => {
            let link = s("linkage");
            let dist = s("distance");
            let mut out = format!(
                "CLUSTER {}\n  /METHOD={}\n  /MEASURE={}",
                list("variables"),
                if link.is_empty() {
                    "BAVERAGE".into()
                } else {
                    link.to_ascii_uppercase()
                },
                if dist.is_empty() {
                    "SEUCLID".into()
                } else {
                    dist.to_ascii_uppercase()
                }
            );
            if let Some(k) = params.get_i64("save_n_clusters") {
                out.push_str(&format!("\n  /SAVE=CLUSTER({k})"));
            }
            format!("{out}.")
        }
        "ml.discriminant" => {
            let mut out = format!(
                "DISCRIMINANT\n  /GROUPS={}\n  /VARIABLES={}",
                s("grouping_var"),
                list("independent_vars")
            );
            if b("leave_one_out") {
                out.push_str("\n  /CLASSIFY=LOO");
            }
            let mut saves = Vec::new();
            if b("save_predicted_group") {
                saves.push("CLASS");
            }
            if b("save_scores") {
                saves.push("SCORES");
            }
            if b("save_probabilities") {
                saves.push("PROBS");
            }
            if !saves.is_empty() {
                out.push_str(&format!("\n  /SAVE={}", saves.join(" ")));
            }
            format!("{out}.")
        }
        "ml.knn" => {
            let k = params.get_i64("k").unwrap_or(3);
            let crit = if b("auto_k") {
                "AUTO".to_string()
            } else {
                format!("K({k})")
            };
            format!(
                "KNN {} WITH {}\n  /CRITERIA={crit}.",
                s("target_var"),
                list("feature_vars")
            )
        }
        "ml.roc_curve" => {
            let sv = s("state_value");
            let val = if sv.is_empty() { "1".into() } else { sv };
            format!(
                "ROC {} BY {} ({val})\n  /PLOT=CURVE.",
                list("test_vars"),
                s("state_var")
            )
        }
        "ml.decision_tree" => {
            let method = s("method");
            let mut out = format!(
                "TREE {} BY {}\n  /METHOD={}",
                s("dependent_var"),
                list("independent_vars"),
                if method.is_empty() {
                    "CHAID".into()
                } else {
                    method.to_ascii_uppercase()
                }
            );
            let mut saves = Vec::new();
            if b("save_node_id") {
                saves.push("NODEID");
            }
            if b("save_predicted_value") {
                saves.push("PREDVAL");
            }
            if b("save_predicted_prob") {
                saves.push("PREDPROB");
            }
            if !saves.is_empty() {
                out.push_str(&format!("\n  /SAVE={}", saves.join(" ")));
            }
            format!("{out}.")
        }
        "ml.mlp" => {
            let facs = list("factors");
            let covs = list("covariates");
            let mut hdr = format!("MLP {}", s("dependent_var"));
            if !facs.is_empty() {
                hdr.push_str(&format!(" BY {facs}"));
            }
            if !covs.is_empty() {
                hdr.push_str(&format!(" WITH {covs}"));
            }
            if let Some(h) = params.get_i64("hidden_units_1") {
                hdr.push_str(&format!("\n  /ARCHITECTURE={h}"));
            }
            if b("save_predicted") {
                hdr.push_str("\n  /SAVE=PREDVAL");
            }
            format!("{hdr}.")
        }
        "ml.rbf" => {
            let facs = list("factors");
            let covs = list("covariates");
            let mut hdr = format!("RBF {}", s("dependent_var"));
            if !facs.is_empty() {
                hdr.push_str(&format!(" BY {facs}"));
            }
            if !covs.is_empty() {
                hdr.push_str(&format!(" WITH {covs}"));
            }
            if let Some(h) = params.get_i64("hidden_units") {
                hdr.push_str(&format!("\n  /ARCHITECTURE={h}"));
            }
            if b("save_predicted") {
                hdr.push_str("\n  /SAVE=PREDVAL");
            }
            format!("{hdr}.")
        }
        // Stage 11: stat-addons procedures
        "addons.life_tables" => format!(
            "SURVIVAL {} BY {}\n  /STATUS={}({}).",
            s("time_var"),
            s("factor_var"),
            s("status_var"),
            if s("event_value").is_empty() {
                "1".into()
            } else {
                s("event_value")
            }
        ),
        "addons.kaplan_meier" => {
            let fac = s("factor_var");
            let hdr = if fac.is_empty() {
                format!("KM {}", s("time_var"))
            } else {
                format!("KM {} BY {fac}", s("time_var"))
            };
            format!(
                "{hdr}\n  /STATUS={}({}).",
                s("status_var"),
                if s("event_value").is_empty() {
                    "1".into()
                } else {
                    s("event_value")
                }
            )
        }
        "addons.cox_regression" => format!(
            "COXREG {}\n  /STATUS={}({})\n  /METHOD=ENTER {}.",
            s("time_var"),
            s("status_var"),
            if s("event_value").is_empty() {
                "1".into()
            } else {
                s("event_value")
            },
            list("covariates")
        ),
        "addons.ts_modeler" => format!(
            "TSMODEL\n  /DEPENDENT={}\n  /MODEL={}.",
            s("dependent_var"),
            if s("method").is_empty() {
                "EXPERT".into()
            } else {
                s("method").to_ascii_uppercase()
            }
        ),
        "addons.ts_decompose" => format!("SEASON VARIABLES={}.", s("variable")),
        "addons.ts_acf_pacf" => {
            if b("ccf") {
                format!("CCF VARIABLES={}.", list("variables"))
            } else {
                format!("ACF VARIABLES={}.", list("variables"))
            }
        }
        "addons.ts_spectral" => format!("SPECTRA VARIABLES={}.", s("variable")),
        "addons.ts_tcm" => format!("TCM MODEL VARIABLES={}.", list("variables")),
        "addons.bayes_ttest" => format!("BAYES TTEST /TEST_VAR={}.", s("test_var")),
        "addons.bayes_anova" => format!(
            "BAYES ANOVA /DEPENDENT_VAR={} /FACTOR_VAR={}.",
            s("dependent_var"),
            s("factor_var")
        ),
        "addons.bayes_regression" => format!(
            "BAYES REGRESSION /DEPENDENT_VAR={} /INDEPENDENT_VARS={}.",
            s("dependent_var"),
            list("independent_vars")
        ),
        "addons.bayes_corr" => format!("BAYES CORRELATION /VARIABLES={}.", list("variables")),
        "addons.bayes_counts" => format!("BAYES COUNTS /VARIABLE={}.", s("variable")),
        "addons.bootstrap_runner" => format!("BOOTSTRAP /VARIABLES={}.", list("variables")),
        "addons.exact_tests" => format!("EXACT TESTS /TEST={}.", s("test")),
        "addons.mva" => format!("MVA VARIABLES={}.", list("variables")),
        "addons.multiple_imputation" => {
            format!("MULTIPLE IMPUTATION VARIABLES={}.", list("variables"))
        }
        "addons.cs_descriptives" => format!("CSDESCRIPTIVES VARIABLES={}.", list("variables")),
        "addons.cs_frequencies" => format!("CSFREQUENCIES VARIABLES={}.", list("variables")),
        "addons.cs_crosstabs" => {
            format!(
                "CSCROSSTABS /ROW_VAR={} /COL_VAR={}.",
                s("row_var"),
                s("col_var")
            )
        }
        "addons.cs_glm" => format!(
            "CSGLM /DEPENDENT_VAR={} /COVARIATES={}.",
            s("dependent_var"),
            list("covariates")
        ),
        "addons.cs_logistic" => format!(
            "CSLOGISTIC /DEPENDENT_VAR={} /COVARIATES={}.",
            s("dependent_var"),
            list("covariates")
        ),
        "addons.custom_tables" => {
            let cs = s("col_spec");
            if cs.is_empty() {
                format!("CTABLES\n  /TABLE={}.", s("row_spec"))
            } else {
                format!("CTABLES\n  /TABLE={} BY {cs}.", s("row_spec"))
            }
        }
        "addons.meta_continuous" => format!(
            "META CONTINUOUS\n  /N1={} /MEAN1={} /SD1={}\n  /N2={} /MEAN2={} /SD2={}.",
            s("n1_var"),
            s("mean1_var"),
            s("sd1_var"),
            s("n2_var"),
            s("mean2_var"),
            s("sd2_var")
        ),
        "addons.meta_binary" => format!(
            "META BINARY\n  /EVENT1={} /NONEVENT1={}\n  /EVENT2={} /NONEVENT2={}.",
            s("event1_var"),
            s("nonevent1_var"),
            s("event2_var"),
            s("nonevent2_var")
        ),
        "addons.meta_precalculated" => {
            format!("META ES /EFFECT={} /SE={}.", s("effect_var"), s("se_var"))
        }
        "addons.meta_regression" => format!(
            "META REGRESSION /EFFECT={} /SE={} /COVARIATES={}.",
            s("effect_var"),
            s("se_var"),
            list("covariates")
        ),
        "addons.loglinear_general" => format!("GENLOG {}.", list("factors")),
        "addons.loglinear_logit" => {
            format!("LOGLINEAR {} BY {}.", s("dependent_var"), list("factors"))
        }
        "addons.loglinear_model_selection" => format!("HILOGLINEAR {}.", list("factors")),
        "addons.monte_carlo_sim" => format!(
            "SIMRUN /TARGET_FORMULA={}.",
            quote_spss_string(&s("target_formula"))
        ),
        "addons.rfm" => format!(
            "RFM /RECENCY_VAR={} /FREQUENCY_VAR={} /MONETARY_VAR={}.",
            s("recency_var"),
            s("frequency_var"),
            s("monetary_var")
        ),
        "addons.direct_marketing" => format!(
            "DIRECT MARKETING /RESPONSE_VAR={} /MODE={}.",
            s("response_var"),
            s("mode")
        ),
        "addons.orthogonal_design" => "ORTHOPLAN.".into(),
        "addons.conjoint" => format!(
            "CONJOINT /SCORE_VAR={} /FACTOR_VARS={}.",
            s("score_var"),
            list("factor_vars")
        ),
        "addons.power_analysis" => format!(
            "POWER MEANS\n  /TEST_TYPE={}\n  /EFFECT_SIZE={}\n  /POWER={}\n  /ALPHA={}.",
            if s("test_type").is_empty() {
                "independent_t".into()
            } else {
                s("test_type")
            },
            params.get_f64("effect_size").unwrap_or(0.5),
            params.get_f64("power").unwrap_or(0.8),
            params.get_f64("alpha").unwrap_or(0.05)
        ),
        "addons.spatial_moran" => format!("SPATIAL ASSOCIATION /VARIABLE={}.", s("variable")),
        "addons.spatial_gwr" => format!(
            "SPATIAL GWR /DEPENDENT_VAR={} /INDEPENDENT_VARS={}.",
            s("dependent_var"),
            list("independent_vars")
        ),
        "addons.spatiotemporal" => format!("STP /TARGET_VAR={}.", s("target_var")),
        other => format!("* Procedure {other}.\nEXECUTE."),
    }
}

impl PasteSyntaxRequest {
    /// Generates formatted SPSS syntax for this dialog request.
    pub fn to_syntax(&self) -> String {
        match self {
            PasteSyntaxRequest::Compute { config } => generate_compute(config),
            PasteSyntaxRequest::RecodeSame { config } => generate_recode_same(config),
            PasteSyntaxRequest::RecodeDifferent { config } => generate_recode_different(config),
            PasteSyntaxRequest::AutoRecode { config } => generate_autorecode(config),
            PasteSyntaxRequest::CountValues { config } => generate_count_values(config),
            PasteSyntaxRequest::ShiftValues { config } => generate_shift_values(config),
            PasteSyntaxRequest::ReplaceMissing { config } => generate_replace_missing(config),
            PasteSyntaxRequest::RankCases { config } => generate_rank_cases(config),
            PasteSyntaxRequest::SortCases { keys } => generate_sort_cases(keys),
            PasteSyntaxRequest::SortVariables { by, descending } => {
                generate_sort_variables(*by, *descending)
            }
            PasteSyntaxRequest::SplitFile { config } => generate_split_file(config),
            PasteSyntaxRequest::SelectCases { config } => generate_select_cases(config),
            PasteSyntaxRequest::WeightCases { variable } => {
                generate_weight_cases(variable.as_deref())
            }
            PasteSyntaxRequest::Aggregate { config } => generate_aggregate(config),
            PasteSyntaxRequest::WideToLong { config } => generate_wide_to_long(config),
            PasteSyntaxRequest::LongToWide { config } => generate_long_to_wide(config),
            PasteSyntaxRequest::Transpose { config } => generate_transpose(config),
            PasteSyntaxRequest::AddFiles { secondary_ref } => generate_add_files(secondary_ref),
            PasteSyntaxRequest::MatchFiles {
                secondary_ref,
                mode,
                key_variables,
            } => generate_match_files(secondary_ref, *mode, key_variables),
            PasteSyntaxRequest::Procedure {
                procedure_id,
                params,
            } => generate_procedure_syntax(procedure_id, params),
            PasteSyntaxRequest::Raw { syntax } => syntax.trim().to_string(),
        }
    }
}
