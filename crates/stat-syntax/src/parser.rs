//! Recursive-descent SPSS syntax parser with command-level error recovery,
//! outline extraction, and `extract_command_at_line` for *Run Current Command*.

use ordered_float::OrderedFloat;
use serde::{Deserialize, Serialize};
use stat_core::prelude::{
    validate_variable_name, Alignment, MeasureLevel, MissingValues, ParamValue, ProcedureParams,
    SplitFileConfig, ValueKey, VariableType,
};
use stat_io::SavCompression;
use stat_output::ExportFormat;
use stat_transform::{
    AggregateFunc, AggregateSpec, CountCriterion, ProportionFormula, RankScoreType, RecodeRule,
    ReplaceMissingEntry, ReplaceMissingMethod, ShiftDirection, SortKey, SortVariableBy, TieMethod,
    WideToLongGroup,
};
use stat_transform::{NewValueSpec, OldValueSpec};

use crate::ast::{
    parse_format_spec_str, AggregateOutfileTarget, CommandNode, DataListVar, DatasetCloseTarget,
    FileOrDatasetRef, FormatSpec, MrSetCommandKind, SampleSpec, Script, Statement, ValueLabelGroup,
};
use crate::error::{DiagnosticSeverity, SyntaxDiagnostic};
use crate::lexer::{tokenize, Token, TokenKind};
use crate::span::SourceSpan;

/// Lightweight outline item for the Syntax Editor navigation pane.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandOutlineEntry {
    /// Uppercase canonical command name (e.g. `"COMPUTE"`, `"RECODE"`).
    pub command_name: String,
    /// 1-based starting line number.
    pub line: usize,
    /// Single-line preview snippet (trimmed, max ~80 chars).
    pub preview: String,
    /// Full command span.
    pub span: SourceSpan,
}

/// Parses an SPSS syntax script into a [`Script`] AST.
///
/// Uses command-level error recovery: if any command has a syntax error, parsing
/// skips to the next command terminator `.` so all errors are reported together.
pub fn parse_script(source: &str) -> Result<Script, Vec<SyntaxDiagnostic>> {
    let (script, diagnostics) = parse_script_tolerant(source);
    let errors: Vec<SyntaxDiagnostic> = diagnostics
        .into_iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error)
        .collect();
    if errors.is_empty() {
        Ok(script)
    } else {
        Err(errors)
    }
}

/// Validates an SPSS syntax script and returns all error & warning diagnostics.
pub fn validate_script(source: &str) -> Vec<SyntaxDiagnostic> {
    let (_, diagnostics) = parse_script_tolerant(source);
    diagnostics
}

/// Extracts a navigable list of commands from `source` (tolerant of syntax errors).
pub fn extract_command_outline(source: &str) -> Vec<CommandOutlineEntry> {
    let (script, _) = parse_script_tolerant(source);
    script
        .statements
        .into_iter()
        .filter(|s| !matches!(s.node, CommandNode::Comment { .. }))
        .map(|s| {
            let raw = source
                .get(s.span.start_byte..s.span.end_byte)
                .unwrap_or("")
                .lines()
                .next()
                .unwrap_or("")
                .trim();
            let preview = if raw.chars().count() > 72 {
                let truncated: String = raw.chars().take(71).collect();
                format!("{truncated}…")
            } else {
                raw.to_string()
            };
            CommandOutlineEntry {
                command_name: s.command_name,
                line: s.span.start_line,
                preview,
                span: s.span,
            }
        })
        .collect()
}

/// Extracts the full SPSS command spanning `line_1based` (for *Run Current Command* `Ctrl+R`).
///
/// If the cursor is on a blank line between commands, returns `None`.
pub fn extract_command_at_line(source: &str, line_1based: usize) -> Option<(SourceSpan, String)> {
    if line_1based == 0 {
        return None;
    }
    let lex = tokenize(source);
    let chunks = split_token_chunks(&lex.tokens);
    for chunk in chunks {
        let first = chunk.first()?;
        let last = chunk.last()?;
        let span = first.span.merge(last.span);
        if line_1based >= span.start_line && line_1based <= span.end_line {
            if matches!(first.kind, TokenKind::Comment(_)) {
                return None;
            }
            let snippet = source.get(span.start_byte..span.end_byte)?.to_string();
            return Some((span, snippet));
        }
    }
    None
}

/// Parses as many valid statements as possible while collecting all diagnostics.
pub fn parse_script_tolerant(source: &str) -> (Script, Vec<SyntaxDiagnostic>) {
    let lex = tokenize(source);
    let mut diagnostics = lex.diagnostics;
    let chunks = split_token_chunks(&lex.tokens);
    let mut statements: Vec<Statement> = Vec::new();

    for chunk in chunks {
        if chunk.is_empty() {
            continue;
        }
        // Single-token special blocks: Comment, RawDataBlock, RawProgramBlock.
        if chunk.len() == 1 {
            match &chunk[0].kind {
                TokenKind::Comment(text) => {
                    statements.push(Statement {
                        span: chunk[0].span,
                        command_name: "COMMENT".into(),
                        node: CommandNode::Comment { text: text.clone() },
                    });
                    continue;
                }
                TokenKind::RawDataBlock(body) => {
                    if let Some(prev) = statements.last_mut() {
                        if let CommandNode::DataListFree { raw_data, .. } = &mut prev.node {
                            if raw_data.is_none() {
                                *raw_data = Some(body.clone());
                                prev.span = prev.span.merge(chunk[0].span);
                                continue;
                            }
                        }
                    }
                    statements.push(Statement {
                        span: chunk[0].span,
                        command_name: "BEGIN DATA".into(),
                        node: CommandNode::BeginData {
                            raw_data: body.clone(),
                        },
                    });
                    continue;
                }
                TokenKind::RawProgramBlock { runtime, code } => {
                    statements.push(Statement {
                        span: chunk[0].span,
                        command_name: format!(
                            "BEGIN PROGRAM {}",
                            runtime.display_name().to_uppercase()
                        ),
                        node: CommandNode::Program {
                            runtime: *runtime,
                            code: code.clone(),
                        },
                    });
                    continue;
                }
                TokenKind::Period => continue,
                _ => {}
            }
        }

        // Check missing terminating period (if chunk did not end with Period).
        let has_period = matches!(chunk.last().map(|t| &t.kind), Some(TokenKind::Period));
        let full_span = match (chunk.first(), chunk.last()) {
            (Some(f), Some(l)) => f.span.merge(l.span),
            _ => continue,
        };
        if !has_period {
            diagnostics.push(SyntaxDiagnostic::error(
                full_span,
                "SYNTAX_MISSING_PERIOD",
                "Command is missing terminating period '.'",
                Some("Every SPSS command must end with a period '.'.".into()),
            ));
            continue;
        }

        // Strip trailing Period and inline block comments inside the command.
        let body: Vec<Token> = chunk[..chunk.len().saturating_sub(1)]
            .iter()
            .filter(|t| !matches!(t.kind, TokenKind::Comment(_)))
            .cloned()
            .collect();
        if body.is_empty() {
            continue;
        }

        match parse_command(source, &body, full_span) {
            Ok(stmt) => statements.push(stmt),
            Err(diag) => diagnostics.push(*diag),
        }
    }

    (Script { statements }, diagnostics)
}

fn split_token_chunks(tokens: &[Token]) -> Vec<Vec<Token>> {
    let mut chunks: Vec<Vec<Token>> = Vec::new();
    let mut current: Vec<Token> = Vec::new();

    for tok in tokens {
        match tok.kind {
            TokenKind::Comment(_) if current.is_empty() => {
                chunks.push(vec![tok.clone()]);
            }
            TokenKind::RawDataBlock(_) | TokenKind::RawProgramBlock { .. } => {
                if !current.is_empty() {
                    chunks.push(std::mem::take(&mut current));
                }
                chunks.push(vec![tok.clone()]);
            }
            TokenKind::Period => {
                current.push(tok.clone());
                chunks.push(std::mem::take(&mut current));
            }
            _ => current.push(tok.clone()),
        }
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

// ---------------------------------------------------------------------------
// Command Cursor Helpers
// ---------------------------------------------------------------------------

fn boxed_err(
    span: SourceSpan,
    code: &str,
    msg: impl Into<String>,
    hint: Option<String>,
) -> Box<SyntaxDiagnostic> {
    Box::new(SyntaxDiagnostic::error(span, code, msg, hint))
}

struct Cursor<'a> {
    source: &'a str,
    tokens: &'a [Token],
    pos: usize,
    cmd_span: SourceSpan,
}

impl<'a> Cursor<'a> {
    fn new(source: &'a str, tokens: &'a [Token], cmd_span: SourceSpan) -> Self {
        Self {
            source,
            tokens,
            pos: 0,
            cmd_span,
        }
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.tokens.len()
    }

    fn peek(&self) -> Option<&'a Token> {
        self.tokens.get(self.pos)
    }

    fn peek_at(&self, offset: usize) -> Option<&'a Token> {
        self.tokens.get(self.pos + offset)
    }

    fn next(&mut self) -> Option<&'a Token> {
        let tok = self.tokens.get(self.pos)?;
        self.pos += 1;
        Some(tok)
    }

    fn current_span(&self) -> SourceSpan {
        self.peek()
            .map(|t| t.span)
            .or_else(|| self.tokens.last().map(|t| t.span))
            .unwrap_or(self.cmd_span)
    }

    fn err(
        &self,
        code: &str,
        msg: impl Into<String>,
        hint: Option<String>,
    ) -> Box<SyntaxDiagnostic> {
        boxed_err(self.current_span(), code, msg, hint)
    }

    fn peek_ident_eq(&self, kw: &str) -> bool {
        matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Ident(s)) if s.eq_ignore_ascii_case(kw))
    }

    fn eat_ident_eq(&mut self, kw: &str) -> bool {
        if self.peek_ident_eq(kw) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn eat_kind(&mut self, expected: &TokenKind) -> bool {
        if self.peek().is_some_and(|t| &t.kind == expected) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect_kind(
        &mut self,
        expected: &TokenKind,
        label: &str,
    ) -> Result<SourceSpan, Box<SyntaxDiagnostic>> {
        match self.next() {
            Some(tok) if &tok.kind == expected => Ok(tok.span),
            Some(tok) => Err(boxed_err(
                tok.span,
                "SYNTAX_UNEXPECTED_TOKEN",
                format!("Expected {label}, found {:?}", tok.kind),
                None,
            )),
            None => Err(self.err("SYNTAX_UNEXPECTED_EOF", format!("Expected {label}"), None)),
        }
    }

    fn expect_ident(&mut self, label: &str) -> Result<String, Box<SyntaxDiagnostic>> {
        match self.next() {
            Some(Token {
                kind: TokenKind::Ident(s),
                ..
            }) => Ok(s.clone()),
            Some(tok) => Err(boxed_err(
                tok.span,
                "SYNTAX_EXPECTED_IDENT",
                format!("Expected {label}, found {:?}", tok.kind),
                None,
            )),
            None => Err(self.err("SYNTAX_UNEXPECTED_EOF", format!("Expected {label}"), None)),
        }
    }

    fn expect_string(&mut self, label: &str) -> Result<String, Box<SyntaxDiagnostic>> {
        match self.next() {
            Some(Token {
                kind: TokenKind::StringLit(s),
                ..
            }) => Ok(s.clone()),
            Some(tok) => Err(boxed_err(
                tok.span,
                "SYNTAX_EXPECTED_STRING",
                format!("Expected {label} string literal, found {:?}", tok.kind),
                Some("Enclose text or file paths in single quotes '...'.".into()),
            )),
            None => Err(self.err(
                "SYNTAX_UNEXPECTED_EOF",
                format!("Expected {label} string literal"),
                None,
            )),
        }
    }

    fn expect_string_or_ident(&mut self, label: &str) -> Result<String, Box<SyntaxDiagnostic>> {
        match self.next() {
            Some(Token {
                kind: TokenKind::StringLit(s),
                ..
            })
            | Some(Token {
                kind: TokenKind::Ident(s),
                ..
            }) => Ok(s.clone()),
            Some(tok) => Err(boxed_err(
                tok.span,
                "SYNTAX_EXPECTED_VALUE",
                format!("Expected {label}, found {:?}", tok.kind),
                None,
            )),
            None => Err(self.err("SYNTAX_UNEXPECTED_EOF", format!("Expected {label}"), None)),
        }
    }

    fn parse_signed_number(&mut self) -> Result<f64, Box<SyntaxDiagnostic>> {
        let sign = if self.eat_kind(&TokenKind::Minus) {
            -1.0
        } else {
            let _ = self.eat_kind(&TokenKind::Plus);
            1.0
        };
        match self.next() {
            Some(Token {
                kind: TokenKind::Number(v, _),
                ..
            }) => Ok(sign * *v),
            Some(tok) => Err(boxed_err(
                tok.span,
                "SYNTAX_EXPECTED_NUMBER",
                format!("Expected numeric literal, found {:?}", tok.kind),
                None,
            )),
            None => Err(self.err("SYNTAX_UNEXPECTED_EOF", "Expected numeric literal", None)),
        }
    }

    fn parse_value_key(&mut self) -> Result<ValueKey, Box<SyntaxDiagnostic>> {
        match self.peek().map(|t| &t.kind) {
            Some(TokenKind::StringLit(_)) => {
                let s = self.expect_string("value")?;
                Ok(ValueKey::str(s))
            }
            Some(TokenKind::Number(_, _)) | Some(TokenKind::Minus) | Some(TokenKind::Plus) => {
                let n = self.parse_signed_number()?;
                Ok(ValueKey::num(n))
            }
            _ => Err(self.err(
                "SYNTAX_EXPECTED_VALUE_KEY",
                "Expected numeric or string value",
                None,
            )),
        }
    }

    fn slice_source(&self, start_idx: usize, end_idx_excl: usize) -> String {
        if start_idx >= end_idx_excl || end_idx_excl > self.tokens.len() {
            return String::new();
        }
        let s = self.tokens[start_idx].span.start_byte;
        let e = self.tokens[end_idx_excl - 1].span.end_byte;
        self.source.get(s..e).unwrap_or("").trim().to_string()
    }
}

// ---------------------------------------------------------------------------
// Command Dispatch
// ---------------------------------------------------------------------------

fn parse_command(
    source: &str,
    tokens: &[Token],
    cmd_span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let mut cur = Cursor::new(source, tokens, cmd_span);
    // Support digit-leading command `2SLS` (tokenized as Number("2") + Ident("SLS"))
    if matches!(cur.peek().map(|t| &t.kind), Some(TokenKind::Number(_, raw)) if raw == "2")
        && matches!(cur.peek_at(1).map(|t| &t.kind), Some(TokenKind::Ident(s)) if s.eq_ignore_ascii_case("SLS"))
    {
        cur.next();
        cur.next();
        return parse_generic_procedure(&mut cur, "2SLS", "glm.two_stage_ls", cmd_span);
    }
    let first = cur.expect_ident("SPSS command name")?;
    let w1 = first.to_ascii_uppercase();

    // Check hyphenated `T-TEST`
    if w1 == "T" && cur.eat_kind(&TokenKind::Minus) && cur.eat_ident_eq("TEST") {
        return parse_generic_procedure(&mut cur, "T-TEST", "base.t_test", cmd_span);
    }
    // Check `2SLS` (lexer tokenizes leading `2` as Number followed by Ident `SLS`)
    if w1 == "TWOSLS" {
        return parse_generic_procedure(&mut cur, "2SLS", "glm.two_stage_ls", cmd_span);
    }

    // Two-word commands & abbreviations
    match w1.as_str() {
        "DATA" => {
            if cur.eat_ident_eq("LIST") {
                return parse_data_list(&mut cur, cmd_span);
            }
            return Err(cur.err("SYNTAX_UNKNOWN_COMMAND", "Expected 'DATA LIST'", None));
        }
        "DATASET" => return parse_dataset_cmd(&mut cur, cmd_span),
        "EXEC" | "EXECUTE" => {
            return Ok(Statement {
                span: cmd_span,
                command_name: "EXECUTE".into(),
                node: CommandNode::Execute,
            });
        }
        "TITLE" => {
            let text = cur.expect_string("TITLE text")?;
            return Ok(Statement {
                span: cmd_span,
                command_name: "TITLE".into(),
                node: CommandNode::Title { text },
            });
        }
        "SUBTITLE" => {
            let text = cur.expect_string("SUBTITLE text")?;
            return Ok(Statement {
                span: cmd_span,
                command_name: "SUBTITLE".into(),
                node: CommandNode::Subtitle { text },
            });
        }
        "TEMPORARY" | "TEMP" => {
            return Ok(Statement {
                span: cmd_span,
                command_name: "TEMPORARY".into(),
                node: CommandNode::Temporary,
            });
        }
        "SET" => return parse_set_cmd(&mut cur, cmd_span),
        "GET" => return parse_get_cmd(&mut cur, cmd_span),
        "SAVE" => return parse_save_cmd(&mut cur, cmd_span),
        "VAR" | "VARIABLE" => {
            if cur.eat_ident_eq("LABELS") || cur.eat_ident_eq("LAB") {
                return parse_variable_labels(&mut cur, cmd_span);
            }
            if cur.eat_ident_eq("LEVEL") {
                return parse_variable_level(&mut cur, cmd_span);
            }
            if cur.eat_ident_eq("ALIGNMENT") || cur.eat_ident_eq("ALIGN") {
                return parse_variable_alignment(&mut cur, cmd_span);
            }
            if cur.eat_ident_eq("WIDTH") {
                return parse_variable_width(&mut cur, cmd_span);
            }
            return Err(cur.err(
                "SYNTAX_UNKNOWN_COMMAND",
                "Expected VARIABLE LABELS, LEVEL, ALIGNMENT, or WIDTH",
                None,
            ));
        }
        "VAL" | "VALUE" => {
            if cur.eat_ident_eq("LABELS") || cur.eat_ident_eq("LAB") {
                return parse_value_labels(&mut cur, false, cmd_span);
            }
            return Err(cur.err("SYNTAX_UNKNOWN_COMMAND", "Expected VALUE LABELS", None));
        }
        "ADD" => {
            if (cur.eat_ident_eq("VALUE") || cur.eat_ident_eq("VAL"))
                && (cur.eat_ident_eq("LABELS") || cur.eat_ident_eq("LAB"))
            {
                return parse_value_labels(&mut cur, true, cmd_span);
            }
            if cur.eat_ident_eq("FILES") {
                return parse_add_files(&mut cur, cmd_span);
            }
            return Err(cur.err(
                "SYNTAX_UNKNOWN_COMMAND",
                "Expected ADD VALUE LABELS or ADD FILES",
                None,
            ));
        }
        "MIS" | "MISSING" => {
            if cur.eat_ident_eq("VALUES") || cur.eat_ident_eq("VAL") {
                return parse_missing_values(&mut cur, cmd_span);
            }
            return Err(cur.err("SYNTAX_UNKNOWN_COMMAND", "Expected MISSING VALUES", None));
        }
        "FORMATS" | "FORMAT" => return parse_formats(&mut cur, cmd_span),
        "RENAME" => {
            let _ = cur.eat_ident_eq("VARIABLES") || cur.eat_ident_eq("VARS");
            return parse_rename_variables(&mut cur, cmd_span);
        }
        "DELETE" => {
            if cur.eat_ident_eq("VARIABLES") || cur.eat_ident_eq("VARS") {
                return parse_delete_variables(&mut cur, cmd_span);
            }
            return Err(cur.err("SYNTAX_UNKNOWN_COMMAND", "Expected DELETE VARIABLES", None));
        }
        "MRSETS" => return parse_mrsets(&mut cur, cmd_span),
        "COMP" | "COMPUTE" => return parse_compute(&mut cur, None, cmd_span),
        "IF" => return parse_if_compute(&mut cur, cmd_span),
        "RECODE" => return parse_recode(&mut cur, cmd_span),
        "AUTORECODE" => return parse_autorecode(&mut cur, cmd_span),
        "COUNT" => return parse_count(&mut cur, cmd_span),
        "SHIFT" => {
            let _ = cur.eat_ident_eq("VALUES");
            return parse_shift_values(&mut cur, cmd_span);
        }
        "RMV" => return parse_rmv(&mut cur, cmd_span),
        "RANK" => return parse_rank(&mut cur, cmd_span),
        "SORT" => {
            if cur.eat_ident_eq("CASES") {
                return parse_sort_cases(&mut cur, cmd_span);
            }
            if cur.eat_ident_eq("VARIABLES") || cur.eat_ident_eq("VARS") {
                return parse_sort_variables(&mut cur, cmd_span);
            }
            return Err(cur.err(
                "SYNTAX_UNKNOWN_COMMAND",
                "Expected SORT CASES or SORT VARIABLES",
                None,
            ));
        }
        "SPLIT" => {
            let _ = cur.eat_ident_eq("FILE");
            return parse_split_file(&mut cur, cmd_span);
        }
        "WEIGHT" => return parse_weight(&mut cur, cmd_span),
        "USE" => {
            if cur.eat_ident_eq("ALL") {
                return Ok(Statement {
                    span: cmd_span,
                    command_name: "USE ALL".into(),
                    node: CommandNode::UseAll,
                });
            }
            return Err(cur.err("SYNTAX_UNKNOWN_COMMAND", "Expected USE ALL", None));
        }
        "FILTER" => return parse_filter(&mut cur, cmd_span),
        "SELECT" => {
            if cur.eat_ident_eq("IF") {
                return parse_select_if(&mut cur, cmd_span);
            }
            return Err(cur.err("SYNTAX_UNKNOWN_COMMAND", "Expected SELECT IF", None));
        }
        "SAMPLE" => return parse_sample(&mut cur, cmd_span),
        "AGGREGATE" => return parse_aggregate(&mut cur, cmd_span),
        "MATCH" => {
            if cur.eat_ident_eq("FILES") {
                return parse_match_files(&mut cur, cmd_span);
            }
            return Err(cur.err("SYNTAX_UNKNOWN_COMMAND", "Expected MATCH FILES", None));
        }
        "VARSTOCASES" => return parse_varstocases(&mut cur, cmd_span),
        "CASESTOVARS" => return parse_casestovars(&mut cur, cmd_span),
        "FLIP" => return parse_flip(&mut cur, cmd_span),
        "OMS" => return parse_oms(&mut cur, cmd_span),
        "OMSEND" => {
            return Ok(Statement {
                span: cmd_span,
                command_name: "OMSEND".into(),
                node: CommandNode::OmsEnd,
            });
        }
        // Generic Statistical Procedure Commands (Stage 8-11 bridge)
        "FREQ" | "FREQUENCIES" => {
            return parse_generic_procedure(&mut cur, "FREQUENCIES", "base.frequencies", cmd_span);
        }
        "DESC" | "DESCRIPTIVES" => {
            return parse_generic_procedure(
                &mut cur,
                "DESCRIPTIVES",
                "base.descriptives",
                cmd_span,
            );
        }
        "EXAMINE" => {
            return parse_generic_procedure(&mut cur, "EXAMINE", "base.explore", cmd_span);
        }
        "CROSSTABS" => {
            return parse_generic_procedure(&mut cur, "CROSSTABS", "base.crosstabs", cmd_span);
        }
        "MEANS" => {
            return parse_generic_procedure(&mut cur, "MEANS", "base.means", cmd_span);
        }
        "ONEWAY" => {
            return parse_generic_procedure(&mut cur, "ONEWAY", "base.oneway_anova", cmd_span);
        }
        "CORRELATIONS" | "CORR" => {
            return parse_generic_procedure(
                &mut cur,
                "CORRELATIONS",
                "base.bivariate_corr",
                cmd_span,
            );
        }
        "NONPAR" => {
            if cur.eat_ident_eq("CORR") || cur.eat_ident_eq("CORRELATIONS") {
                return parse_generic_procedure(
                    &mut cur,
                    "NONPAR CORR",
                    "base.bivariate_corr",
                    cmd_span,
                );
            }
            return Err(cur.err("SYNTAX_UNKNOWN_COMMAND", "Expected NONPAR CORR", None));
        }
        "PARTIAL" => {
            if cur.eat_ident_eq("CORR") || cur.eat_ident_eq("CORRELATIONS") {
                return parse_generic_procedure(
                    &mut cur,
                    "PARTIAL CORR",
                    "base.partial_corr",
                    cmd_span,
                );
            }
            return Err(cur.err("SYNTAX_UNKNOWN_COMMAND", "Expected PARTIAL CORR", None));
        }
        "PROXIMITIES" => {
            return parse_generic_procedure(&mut cur, "PROXIMITIES", "base.distances", cmd_span);
        }
        "RELIABILITY" => {
            return parse_generic_procedure(&mut cur, "RELIABILITY", "base.reliability", cmd_span);
        }
        "ALSCAL" | "PROXSCAL" | "MDS" => {
            return parse_generic_procedure(&mut cur, &w1, "base.mds", cmd_span);
        }
        "RATIO" => {
            let _ = cur.eat_ident_eq("STATISTICS");
            return parse_generic_procedure(&mut cur, "RATIO STATISTICS", "base.ratio", cmd_span);
        }
        "PPLOT" => {
            return parse_generic_procedure(&mut cur, "PPLOT", "base.qq_pp", cmd_span);
        }
        "MULT" => {
            if cur.eat_ident_eq("RESPONSE") {
                return parse_generic_procedure(
                    &mut cur,
                    "MULT RESPONSE",
                    "base.mr_frequencies",
                    cmd_span,
                );
            }
            return Err(cur.err("SYNTAX_UNKNOWN_COMMAND", "Expected MULT RESPONSE", None));
        }
        "SPCHART" => {
            return parse_generic_procedure(&mut cur, "SPCHART", "base.control_chart", cmd_span);
        }
        "PARETO" => {
            return parse_generic_procedure(&mut cur, "PARETO", "base.pareto", cmd_span);
        }
        "REGRESSION" => {
            return parse_generic_procedure(
                &mut cur,
                "REGRESSION",
                "glm.linear_regression",
                cmd_span,
            );
        }
        "CURVEFIT" => {
            return parse_generic_procedure(&mut cur, "CURVEFIT", "glm.curve_estimation", cmd_span);
        }
        "PLS" => {
            return parse_generic_procedure(&mut cur, "PLS", "glm.pls", cmd_span);
        }
        "LOGISTIC" => {
            if cur.eat_ident_eq("REGRESSION") {
                return parse_generic_procedure(
                    &mut cur,
                    "LOGISTIC REGRESSION",
                    "glm.binary_logistic",
                    cmd_span,
                );
            }
            return Err(cur.err(
                "SYNTAX_UNKNOWN_COMMAND",
                "Expected LOGISTIC REGRESSION",
                None,
            ));
        }
        "NOMREG" => {
            return parse_generic_procedure(
                &mut cur,
                "NOMREG",
                "glm.multinomial_logistic",
                cmd_span,
            );
        }
        "PLUM" => {
            return parse_generic_procedure(&mut cur, "PLUM", "glm.ordinal_regression", cmd_span);
        }
        "PROBIT" => {
            return parse_generic_procedure(&mut cur, "PROBIT", "glm.probit", cmd_span);
        }
        "NLR" | "CNLR" => {
            return parse_generic_procedure(&mut cur, &w1, "glm.nonlinear", cmd_span);
        }
        "WLS" => {
            return parse_generic_procedure(&mut cur, "WLS", "glm.weight_estimation", cmd_span);
        }
        "QUANTILE" => {
            let _ = cur.eat_ident_eq("REGRESSION");
            return parse_generic_procedure(
                &mut cur,
                "QUANTILE REGRESSION",
                "glm.quantile_regression",
                cmd_span,
            );
        }
        "UNIANOVA" => {
            return parse_generic_procedure(&mut cur, "UNIANOVA", "glm.univariate", cmd_span);
        }
        "GLM" => {
            return parse_generic_procedure(&mut cur, "GLM", "glm.univariate", cmd_span);
        }
        "VARCOMP" => {
            return parse_generic_procedure(
                &mut cur,
                "VARCOMP",
                "glm.variance_components",
                cmd_span,
            );
        }
        "GENLIN" => {
            return parse_generic_procedure(&mut cur, "GENLIN", "glm.gzlm", cmd_span);
        }
        "MIXED" => {
            return parse_generic_procedure(&mut cur, "MIXED", "glm.lmm", cmd_span);
        }
        "GENLINMIXED" => {
            return parse_generic_procedure(&mut cur, "GENLINMIXED", "glm.glmm", cmd_span);
        }
        "FACTOR" => {
            return parse_generic_procedure(&mut cur, "FACTOR", "ml.factor_analysis", cmd_span);
        }
        "CORRESPONDENCE" => {
            return parse_generic_procedure(
                &mut cur,
                "CORRESPONDENCE",
                "ml.correspondence",
                cmd_span,
            );
        }
        "CATPCA" => {
            return parse_generic_procedure(&mut cur, "CATPCA", "ml.catpca", cmd_span);
        }
        "CATREG" => {
            return parse_generic_procedure(&mut cur, "CATREG", "ml.catreg", cmd_span);
        }
        "TWOSTEP" => {
            if cur.eat_ident_eq("CLUSTER") {
                return parse_generic_procedure(
                    &mut cur,
                    "TWOSTEP CLUSTER",
                    "ml.twostep_cluster",
                    cmd_span,
                );
            }
            return Err(cur.err("SYNTAX_UNKNOWN_COMMAND", "Expected TWOSTEP CLUSTER", None));
        }
        "CLUSTER" => {
            return parse_generic_procedure(
                &mut cur,
                "CLUSTER",
                "ml.hierarchical_cluster",
                cmd_span,
            );
        }
        "QUICK" => {
            if cur.eat_ident_eq("CLUSTER") {
                return parse_generic_procedure(&mut cur, "QUICK CLUSTER", "ml.kmeans", cmd_span);
            }
            return Err(cur.err("SYNTAX_UNKNOWN_COMMAND", "Expected QUICK CLUSTER", None));
        }
        "DISCRIMINANT" => {
            return parse_generic_procedure(&mut cur, "DISCRIMINANT", "ml.discriminant", cmd_span);
        }
        "KNN" => {
            return parse_generic_procedure(&mut cur, "KNN", "ml.knn", cmd_span);
        }
        "ROC" => {
            return parse_generic_procedure(&mut cur, "ROC", "ml.roc_curve", cmd_span);
        }
        "TREE" => {
            return parse_generic_procedure(&mut cur, "TREE", "ml.decision_tree", cmd_span);
        }
        "MLP" => {
            return parse_generic_procedure(&mut cur, "MLP", "ml.mlp", cmd_span);
        }
        "RBF" => {
            return parse_generic_procedure(&mut cur, "RBF", "ml.rbf", cmd_span);
        }
        "NPAR" => {
            if cur.eat_ident_eq("TESTS") {
                return parse_generic_procedure(
                    &mut cur,
                    "NPAR TESTS",
                    "base.npar_tests",
                    cmd_span,
                );
            }
            return Err(cur.err("SYNTAX_UNKNOWN_COMMAND", "Expected NPAR TESTS", None));
        }
        "SURVIVAL" => {
            return parse_generic_procedure(&mut cur, "SURVIVAL", "addons.life_tables", cmd_span);
        }
        "KM" => {
            return parse_generic_procedure(&mut cur, "KM", "addons.kaplan_meier", cmd_span);
        }
        "COXREG" => {
            return parse_generic_procedure(&mut cur, "COXREG", "addons.cox_regression", cmd_span);
        }
        "TSMODEL" => {
            return parse_generic_procedure(&mut cur, "TSMODEL", "addons.ts_modeler", cmd_span);
        }
        "SEASON" => {
            return parse_generic_procedure(&mut cur, "SEASON", "addons.ts_decompose", cmd_span);
        }
        "ACF" => {
            return parse_generic_procedure(&mut cur, "ACF", "addons.ts_acf_pacf", cmd_span);
        }
        "CCF" => {
            return parse_generic_procedure(&mut cur, "CCF", "addons.ts_acf_pacf", cmd_span);
        }
        "SPECTRA" => {
            return parse_generic_procedure(&mut cur, "SPECTRA", "addons.ts_spectral", cmd_span);
        }
        "TCM" => {
            let _ = cur.eat_ident_eq("MODEL");
            return parse_generic_procedure(&mut cur, "TCM MODEL", "addons.ts_tcm", cmd_span);
        }
        "BAYES" => {
            if cur.eat_ident_eq("TTEST") {
                return parse_generic_procedure(
                    &mut cur,
                    "BAYES TTEST",
                    "addons.bayes_ttest",
                    cmd_span,
                );
            }
            if cur.eat_ident_eq("ANOVA") {
                return parse_generic_procedure(
                    &mut cur,
                    "BAYES ANOVA",
                    "addons.bayes_anova",
                    cmd_span,
                );
            }
            if cur.eat_ident_eq("REGRESSION") {
                return parse_generic_procedure(
                    &mut cur,
                    "BAYES REGRESSION",
                    "addons.bayes_regression",
                    cmd_span,
                );
            }
            if cur.eat_ident_eq("CORRELATION") {
                return parse_generic_procedure(
                    &mut cur,
                    "BAYES CORRELATION",
                    "addons.bayes_corr",
                    cmd_span,
                );
            }
            let _ = cur.eat_ident_eq("COUNTS");
            return parse_generic_procedure(
                &mut cur,
                "BAYES COUNTS",
                "addons.bayes_counts",
                cmd_span,
            );
        }
        "BOOTSTRAP" => {
            return parse_generic_procedure(
                &mut cur,
                "BOOTSTRAP",
                "addons.bootstrap_runner",
                cmd_span,
            );
        }
        "EXACT" => {
            let _ = cur.eat_ident_eq("TESTS");
            return parse_generic_procedure(
                &mut cur,
                "EXACT TESTS",
                "addons.exact_tests",
                cmd_span,
            );
        }
        "MVA" => {
            return parse_generic_procedure(&mut cur, "MVA", "addons.mva", cmd_span);
        }
        "MULTIPLE" => {
            if cur.eat_ident_eq("IMPUTATION") {
                return parse_generic_procedure(
                    &mut cur,
                    "MULTIPLE IMPUTATION",
                    "addons.multiple_imputation",
                    cmd_span,
                );
            }
            return Err(cur.err(
                "SYNTAX_UNKNOWN_COMMAND",
                "Expected MULTIPLE IMPUTATION",
                None,
            ));
        }
        "CSDESCRIPTIVES" => {
            return parse_generic_procedure(
                &mut cur,
                "CSDESCRIPTIVES",
                "addons.cs_descriptives",
                cmd_span,
            );
        }
        "CSFREQUENCIES" => {
            return parse_generic_procedure(
                &mut cur,
                "CSFREQUENCIES",
                "addons.cs_frequencies",
                cmd_span,
            );
        }
        "CSCROSSTABS" => {
            return parse_generic_procedure(
                &mut cur,
                "CSCROSSTABS",
                "addons.cs_crosstabs",
                cmd_span,
            );
        }
        "CSGLM" => {
            return parse_generic_procedure(&mut cur, "CSGLM", "addons.cs_glm", cmd_span);
        }
        "CSLOGISTIC" => {
            return parse_generic_procedure(&mut cur, "CSLOGISTIC", "addons.cs_logistic", cmd_span);
        }
        "CTABLES" => {
            return parse_generic_procedure(&mut cur, "CTABLES", "addons.custom_tables", cmd_span);
        }
        "META" => {
            if cur.eat_ident_eq("CONTINUOUS") {
                return parse_generic_procedure(
                    &mut cur,
                    "META CONTINUOUS",
                    "addons.meta_continuous",
                    cmd_span,
                );
            }
            if cur.eat_ident_eq("BINARY") {
                return parse_generic_procedure(
                    &mut cur,
                    "META BINARY",
                    "addons.meta_binary",
                    cmd_span,
                );
            }
            if cur.eat_ident_eq("REGRESSION") {
                return parse_generic_procedure(
                    &mut cur,
                    "META REGRESSION",
                    "addons.meta_regression",
                    cmd_span,
                );
            }
            let _ = cur.eat_ident_eq("ES");
            return parse_generic_procedure(
                &mut cur,
                "META ES",
                "addons.meta_precalculated",
                cmd_span,
            );
        }
        "GENLOG" => {
            return parse_generic_procedure(
                &mut cur,
                "GENLOG",
                "addons.loglinear_general",
                cmd_span,
            );
        }
        "LOGLINEAR" => {
            return parse_generic_procedure(
                &mut cur,
                "LOGLINEAR",
                "addons.loglinear_logit",
                cmd_span,
            );
        }
        "HILOGLINEAR" => {
            return parse_generic_procedure(
                &mut cur,
                "HILOGLINEAR",
                "addons.loglinear_model_selection",
                cmd_span,
            );
        }
        "SIMRUN" => {
            return parse_generic_procedure(&mut cur, "SIMRUN", "addons.monte_carlo_sim", cmd_span);
        }
        "RFM" => {
            return parse_generic_procedure(&mut cur, "RFM", "addons.rfm", cmd_span);
        }
        "DIRECT" => {
            let _ = cur.eat_ident_eq("MARKETING");
            return parse_generic_procedure(
                &mut cur,
                "DIRECT MARKETING",
                "addons.direct_marketing",
                cmd_span,
            );
        }
        "ORTHOPLAN" => {
            return parse_generic_procedure(
                &mut cur,
                "ORTHOPLAN",
                "addons.orthogonal_design",
                cmd_span,
            );
        }
        "CONJOINT" => {
            return parse_generic_procedure(&mut cur, "CONJOINT", "addons.conjoint", cmd_span);
        }
        "POWER" => {
            if cur.eat_ident_eq("PROPORTIONS") {
                return parse_generic_procedure(
                    &mut cur,
                    "POWER PROPORTIONS",
                    "addons.power_analysis",
                    cmd_span,
                );
            }
            if cur.eat_ident_eq("CORRELATION") {
                return parse_generic_procedure(
                    &mut cur,
                    "POWER CORRELATION",
                    "addons.power_analysis",
                    cmd_span,
                );
            }
            if cur.eat_ident_eq("REGRESSION") {
                return parse_generic_procedure(
                    &mut cur,
                    "POWER REGRESSION",
                    "addons.power_analysis",
                    cmd_span,
                );
            }
            let _ = cur.eat_ident_eq("MEANS");
            return parse_generic_procedure(
                &mut cur,
                "POWER MEANS",
                "addons.power_analysis",
                cmd_span,
            );
        }
        "SPATIAL" => {
            if cur.eat_ident_eq("GWR") {
                return parse_generic_procedure(
                    &mut cur,
                    "SPATIAL GWR",
                    "addons.spatial_gwr",
                    cmd_span,
                );
            }
            let _ = cur.eat_ident_eq("ASSOCIATION");
            return parse_generic_procedure(
                &mut cur,
                "SPATIAL ASSOCIATION",
                "addons.spatial_moran",
                cmd_span,
            );
        }
        "STP" => {
            return parse_generic_procedure(&mut cur, "STP", "addons.spatiotemporal", cmd_span);
        }
        _ => {}
    }

    Err(boxed_err(
        cmd_span,
        "SYNTAX_UNKNOWN_COMMAND",
        format!("Unrecognized SPSS command '{first}'"),
        Some("Check spelling or ensure the previous command ended with a period '.'.".into()),
    ))
}

// ---------------------------------------------------------------------------
// Individual Command Parsers
// ---------------------------------------------------------------------------

fn parse_data_list(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    // Optional FREE or LIST keyword
    let _ = cur.eat_ident_eq("FREE") || cur.eat_ident_eq("LIST");
    // Optional format delimiter e.g. (',') or TAB
    if cur.eat_kind(&TokenKind::LParen) {
        while !cur.is_eof() && !cur.eat_kind(&TokenKind::RParen) {
            cur.next();
        }
    }
    cur.expect_kind(&TokenKind::Slash, "'/' before variable list in DATA LIST")?;
    let mut variables: Vec<DataListVar> = Vec::new();
    while !cur.is_eof() {
        let name = cur.expect_ident("variable name")?;
        if validate_variable_name(&name).is_err() {
            return Err(cur.err(
                "SYNTAX_INVALID_VAR_NAME",
                format!("Invalid SPSS variable name '{name}'"),
                None,
            ));
        }
        let mut var_type = VariableType::Numeric;
        if cur.eat_kind(&TokenKind::LParen) {
            let spec_str = cur.expect_ident("format specifier e.g. A20 or F8.2")?;
            cur.expect_kind(&TokenKind::RParen, "')'")?;
            if let Some(fmt) = parse_format_spec_str(&spec_str) {
                var_type = fmt.var_type;
            } else {
                return Err(cur.err(
                    "SYNTAX_INVALID_FORMAT",
                    format!("Invalid DATA LIST format specifier '({spec_str})'"),
                    Some("Examples: (A20), (F8.2), (DATE11).".into()),
                ));
            }
        }
        variables.push(DataListVar { name, var_type });
    }
    if variables.is_empty() {
        return Err(cur.err(
            "SYNTAX_EMPTY_VAR_LIST",
            "DATA LIST requires at least one variable",
            None,
        ));
    }
    Ok(Statement {
        span,
        command_name: "DATA LIST".into(),
        node: CommandNode::DataListFree {
            variables,
            raw_data: None,
        },
    })
}

fn parse_dataset_cmd(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let sub = cur.expect_ident("DATASET subcommand (NAME, ACTIVATE, DECLARE, COPY, CLOSE)")?;
    match sub.to_ascii_uppercase().as_str() {
        "NAME" => {
            let name = cur.expect_ident("dataset name")?;
            let mut window_front = false;
            if cur.eat_ident_eq("WINDOW") {
                let _ = cur.eat_kind(&TokenKind::Eq);
                if cur.eat_ident_eq("FRONT") {
                    window_front = true;
                } else {
                    let _ = cur.next();
                }
            }
            Ok(Statement {
                span,
                command_name: "DATASET NAME".into(),
                node: CommandNode::DatasetName { name, window_front },
            })
        }
        "ACTIVATE" => {
            let name = cur.expect_ident("dataset name")?;
            Ok(Statement {
                span,
                command_name: "DATASET ACTIVATE".into(),
                node: CommandNode::DatasetActivate { name },
            })
        }
        "DECLARE" => {
            let name = cur.expect_ident("dataset name")?;
            Ok(Statement {
                span,
                command_name: "DATASET DECLARE".into(),
                node: CommandNode::DatasetDeclare { name },
            })
        }
        "COPY" => {
            let name = cur.expect_ident("new dataset name")?;
            Ok(Statement {
                span,
                command_name: "DATASET COPY".into(),
                node: CommandNode::DatasetCopy { name },
            })
        }
        "CLOSE" => {
            let target = if cur.eat_ident_eq("ALL") {
                DatasetCloseTarget::All
            } else {
                DatasetCloseTarget::Named {
                    name: cur.expect_ident("dataset name or ALL")?,
                }
            };
            Ok(Statement {
                span,
                command_name: "DATASET CLOSE".into(),
                node: CommandNode::DatasetClose { target },
            })
        }
        _ => Err(cur.err(
            "SYNTAX_UNKNOWN_SUBCOMMAND",
            format!("Unknown DATASET subcommand '{sub}'"),
            Some("Use NAME, ACTIVATE, DECLARE, COPY, or CLOSE.".into()),
        )),
    }
}

fn parse_set_cmd(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    if cur.eat_ident_eq("SEED") {
        let _ = cur.eat_kind(&TokenKind::Eq);
        let num = cur.parse_signed_number()?;
        if num < 0.0 || !num.is_finite() {
            return Err(cur.err(
                "SYNTAX_INVALID_SEED",
                "SET SEED requires a non-negative integer",
                None,
            ));
        }
        return Ok(Statement {
            span,
            command_name: "SET".into(),
            node: CommandNode::SetSeed { seed: num as u64 },
        });
    }
    Err(cur.err(
        "SYNTAX_UNKNOWN_SUBCOMMAND",
        "Expected SEED=<integer> in SET command",
        None,
    ))
}

fn parse_get_cmd(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    if cur.eat_ident_eq("FILE") {
        cur.expect_kind(&TokenKind::Eq, "'=' after GET FILE")?;
        let path = cur.expect_string("file path")?;
        return Ok(Statement {
            span,
            command_name: "GET FILE".into(),
            node: CommandNode::GetFile { path },
        });
    }
    if cur.eat_ident_eq("DATA") {
        let mut file_type = String::from("TXT");
        let mut path = String::new();
        let mut sheet: Option<String> = None;
        let mut cell_range: Option<String> = None;
        let mut read_names = true;
        let mut delimiter: Option<u8> = None;
        let mut first_case = 1usize;

        while !cur.is_eof() {
            let _ = cur.eat_kind(&TokenKind::Slash);
            let sub = cur.expect_ident("GET DATA subcommand")?;
            let sub_u = sub.to_ascii_uppercase();
            match sub_u.as_str() {
                "TYPE" => {
                    let _ = cur.eat_kind(&TokenKind::Eq);
                    file_type = cur
                        .expect_string_or_ident("file type")?
                        .to_ascii_uppercase();
                }
                "FILE" => {
                    let _ = cur.eat_kind(&TokenKind::Eq);
                    path = cur.expect_string("file path")?;
                }
                "SHEET" => {
                    let _ = cur.eat_kind(&TokenKind::Eq);
                    let _ = cur.eat_ident_eq("NAME");
                    sheet = Some(cur.expect_string_or_ident("sheet name")?);
                }
                "CELLRANGE" => {
                    let _ = cur.eat_kind(&TokenKind::Eq);
                    if cur.eat_ident_eq("RANGE") {
                        cell_range = Some(cur.expect_string("cell range")?);
                    } else if cur.eat_ident_eq("FULL") {
                        cell_range = None;
                    } else {
                        cell_range = Some(cur.expect_string("cell range")?);
                    }
                }
                "READNAMES" => {
                    let _ = cur.eat_kind(&TokenKind::Eq);
                    let v = cur.expect_ident("ON or OFF")?;
                    read_names = !v.eq_ignore_ascii_case("OFF");
                }
                "DELIMITERS" => {
                    let _ = cur.eat_kind(&TokenKind::Eq);
                    let d = cur.expect_string("delimiter")?;
                    delimiter = d.as_bytes().first().copied();
                }
                "FIRSTCASE" => {
                    let _ = cur.eat_kind(&TokenKind::Eq);
                    let n = cur.parse_signed_number()?;
                    first_case = (n.max(1.0)) as usize;
                }
                _ => {
                    // Skip optional `= value` for extra SPSS subcommands like `/ARRANGEMENT=DELIMITED`
                    if cur.eat_kind(&TokenKind::Eq) {
                        while !cur.is_eof()
                            && !matches!(cur.peek().map(|t| &t.kind), Some(TokenKind::Slash))
                        {
                            cur.next();
                        }
                    }
                }
            }
        }
        if path.is_empty() {
            return Err(cur.err("SYNTAX_MISSING_FILE", "GET DATA requires /FILE='...'", None));
        }
        return Ok(Statement {
            span,
            command_name: "GET DATA".into(),
            node: CommandNode::GetData {
                file_type,
                path,
                sheet,
                cell_range,
                read_names,
                delimiter,
                first_case,
            },
        });
    }
    Err(cur.err(
        "SYNTAX_UNKNOWN_COMMAND",
        "Expected GET FILE='...' or GET DATA /TYPE=...",
        None,
    ))
}

fn parse_save_cmd(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    if cur.eat_ident_eq("OUTFILE") {
        cur.expect_kind(&TokenKind::Eq, "'=' after SAVE OUTFILE")?;
        let path = cur.expect_string("output file path")?;
        let mut compression: Option<SavCompression> = None;
        while !cur.is_eof() {
            let _ = cur.eat_kind(&TokenKind::Slash);
            let opt = cur.expect_ident("SAVE option")?;
            match opt.to_ascii_uppercase().as_str() {
                "COMPRESSED" => compression = Some(SavCompression::Bytecode),
                "UNCOMPRESSED" => compression = Some(SavCompression::None),
                "ZCOMPRESSED" => compression = Some(SavCompression::Zlib),
                _ => {
                    if cur.eat_kind(&TokenKind::Eq) {
                        let _ = cur.next();
                    }
                }
            }
        }
        return Ok(Statement {
            span,
            command_name: "SAVE OUTFILE".into(),
            node: CommandNode::SaveOutfile { path, compression },
        });
    }

    if cur.eat_ident_eq("TRANSLATE") {
        let mut path = String::new();
        let mut file_type = String::from("CSV");
        let mut field_names = true;
        let mut write_value_labels = false;
        let mut replace = false;

        while !cur.is_eof() {
            let _ = cur.eat_kind(&TokenKind::Slash);
            let sub = cur.expect_ident("SAVE TRANSLATE subcommand")?;
            match sub.to_ascii_uppercase().as_str() {
                "OUTFILE" => {
                    let _ = cur.eat_kind(&TokenKind::Eq);
                    path = cur.expect_string("output file path")?;
                }
                "TYPE" => {
                    let _ = cur.eat_kind(&TokenKind::Eq);
                    file_type = cur
                        .expect_string_or_ident("export type")?
                        .to_ascii_uppercase();
                }
                "FIELDNAMES" => {
                    field_names = true;
                }
                "CELLS" => {
                    let _ = cur.eat_kind(&TokenKind::Eq);
                    let v = cur.expect_ident("VALUES or LABELS")?;
                    write_value_labels = v.eq_ignore_ascii_case("LABELS");
                }
                "REPLACE" => {
                    replace = true;
                }
                _ => {
                    if cur.eat_kind(&TokenKind::Eq) {
                        let _ = cur.next();
                    }
                }
            }
        }
        if path.is_empty() {
            return Err(cur.err(
                "SYNTAX_MISSING_OUTFILE",
                "SAVE TRANSLATE requires /OUTFILE='...'",
                None,
            ));
        }
        return Ok(Statement {
            span,
            command_name: "SAVE TRANSLATE".into(),
            node: CommandNode::SaveTranslate {
                path,
                file_type,
                field_names,
                write_value_labels,
                replace,
            },
        });
    }

    Err(cur.err(
        "SYNTAX_UNKNOWN_COMMAND",
        "Expected SAVE OUTFILE='...' or SAVE TRANSLATE /OUTFILE=...",
        None,
    ))
}

fn parse_variable_labels(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let mut entries = Vec::new();
    while !cur.is_eof() {
        let _ = cur.eat_kind(&TokenKind::Slash);
        if cur.is_eof() {
            break;
        }
        let var = cur.expect_ident("variable name")?;
        let label = cur.expect_string("variable label")?;
        entries.push((var, label));
    }
    if entries.is_empty() {
        return Err(cur.err(
            "SYNTAX_EMPTY_LABELS",
            "VARIABLE LABELS requires at least one variable and label",
            None,
        ));
    }
    Ok(Statement {
        span,
        command_name: "VARIABLE LABELS".into(),
        node: CommandNode::VariableLabels { entries },
    })
}

fn parse_value_labels(
    cur: &mut Cursor<'_>,
    add: bool,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let mut groups = Vec::new();
    while !cur.is_eof() {
        let _ = cur.eat_kind(&TokenKind::Slash);
        if cur.is_eof() {
            break;
        }
        let mut vars = Vec::new();
        while let Some(Token {
            kind: TokenKind::Ident(_),
            ..
        }) = cur.peek()
        {
            vars.push(cur.expect_ident("variable name")?);
        }
        if vars.is_empty() {
            return Err(cur.err(
                "SYNTAX_EXPECTED_VAR",
                "VALUE LABELS requires at least one variable name before value pairs",
                None,
            ));
        }
        let mut labels = Vec::new();
        while !cur.is_eof() && !matches!(cur.peek().map(|t| &t.kind), Some(TokenKind::Slash)) {
            let key = cur.parse_value_key()?;
            let label = cur.expect_string("value label")?;
            labels.push((key, label));
        }
        groups.push(ValueLabelGroup {
            variables: vars,
            labels,
        });
    }
    Ok(Statement {
        span,
        command_name: if add {
            "ADD VALUE LABELS".into()
        } else {
            "VALUE LABELS".into()
        },
        node: CommandNode::ValueLabels { add, groups },
    })
}

fn parse_missing_values(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let mut entries = Vec::new();
    while !cur.is_eof() {
        let _ = cur.eat_kind(&TokenKind::Slash);
        if cur.is_eof() {
            break;
        }
        let mut vars = Vec::new();
        while let Some(Token {
            kind: TokenKind::Ident(_),
            ..
        }) = cur.peek()
        {
            vars.push(cur.expect_ident("variable name")?);
        }
        if vars.is_empty() {
            return Err(cur.err(
                "SYNTAX_EXPECTED_VAR",
                "MISSING VALUES requires at least one variable name",
                None,
            ));
        }
        cur.expect_kind(&TokenKind::LParen, "'(' for missing values list")?;
        let mv = parse_missing_spec_inside_parens(cur)?;
        for v in vars {
            entries.push((v, mv.clone()));
        }
    }
    Ok(Statement {
        span,
        command_name: "MISSING VALUES".into(),
        node: CommandNode::MissingValues { entries },
    })
}

fn parse_missing_spec_inside_parens(
    cur: &mut Cursor<'_>,
) -> Result<MissingValues, Box<SyntaxDiagnostic>> {
    if cur.eat_kind(&TokenKind::RParen) {
        return Ok(MissingValues::None);
    }

    // String discrete missing values
    if matches!(cur.peek().map(|t| &t.kind), Some(TokenKind::StringLit(_))) {
        let mut strs = Vec::new();
        while !cur.is_eof() && !cur.eat_kind(&TokenKind::RParen) {
            strs.push(cur.expect_string("missing string value")?);
            let _ = cur.eat_kind(&TokenKind::Comma);
        }
        return Ok(MissingValues::DiscreteString(strs));
    }

    // Numeric: either discrete list or range (`LO THRU x`, `x THRU HI`, `a THRU b` [, discrete])
    let mut is_range = false;
    let mut low: Option<OrderedFloat<f64>> = None;
    let mut high: Option<OrderedFloat<f64>> = None;
    let mut discrete_vals: Vec<OrderedFloat<f64>> = Vec::new();

    while !cur.is_eof() && !cur.eat_kind(&TokenKind::RParen) {
        if cur.eat_ident_eq("LO") || cur.eat_ident_eq("LOWEST") {
            if !cur.eat_ident_eq("THRU") {
                return Err(cur.err("SYNTAX_EXPECTED_THRU", "Expected THRU after LO", None));
            }
            let h = cur.parse_signed_number()?;
            is_range = true;
            low = None;
            high = Some(OrderedFloat(h));
        } else {
            let first_val = cur.parse_signed_number()?;
            if cur.eat_ident_eq("THRU") {
                is_range = true;
                low = Some(OrderedFloat(first_val));
                if cur.eat_ident_eq("HI") || cur.eat_ident_eq("HIGHEST") {
                    high = None;
                } else {
                    high = Some(OrderedFloat(cur.parse_signed_number()?));
                }
            } else {
                discrete_vals.push(OrderedFloat(first_val));
            }
        }
        let _ = cur.eat_kind(&TokenKind::Comma);
    }

    if is_range {
        if discrete_vals.len() > 1 {
            return Err(cur.err(
                "SYNTAX_INVALID_MISSING",
                "Range missing values may include at most one extra discrete value",
                None,
            ));
        }
        Ok(MissingValues::RangeNumeric {
            low,
            high,
            discrete: discrete_vals.first().copied(),
        })
    } else if discrete_vals.is_empty() {
        Ok(MissingValues::None)
    } else {
        Ok(MissingValues::DiscreteNumeric(discrete_vals))
    }
}

fn parse_variable_level(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let mut entries = Vec::new();
    while !cur.is_eof() {
        let _ = cur.eat_kind(&TokenKind::Slash);
        if cur.is_eof() {
            break;
        }
        let mut vars = Vec::new();
        while let Some(Token {
            kind: TokenKind::Ident(_),
            ..
        }) = cur.peek()
        {
            vars.push(cur.expect_ident("variable name")?);
        }
        cur.expect_kind(&TokenKind::LParen, "'('")?;
        let lvl_str = cur.expect_ident("NOMINAL, ORDINAL, or SCALE")?;
        cur.expect_kind(&TokenKind::RParen, "')'")?;
        let lvl = match lvl_str.to_ascii_uppercase().as_str() {
            "NOMINAL" => MeasureLevel::Nominal,
            "ORDINAL" => MeasureLevel::Ordinal,
            "SCALE" => MeasureLevel::Scale,
            "UNKNOWN" => MeasureLevel::Unknown,
            _ => {
                return Err(cur.err(
                    "SYNTAX_INVALID_MEASURE",
                    format!("Unknown measurement level '{lvl_str}'"),
                    Some("Use NOMINAL, ORDINAL, or SCALE.".into()),
                ));
            }
        };
        entries.push((vars, lvl));
    }
    Ok(Statement {
        span,
        command_name: "VARIABLE LEVEL".into(),
        node: CommandNode::VariableLevel { entries },
    })
}

fn parse_variable_alignment(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let mut entries = Vec::new();
    while !cur.is_eof() {
        let _ = cur.eat_kind(&TokenKind::Slash);
        if cur.is_eof() {
            break;
        }
        let mut vars = Vec::new();
        while let Some(Token {
            kind: TokenKind::Ident(_),
            ..
        }) = cur.peek()
        {
            vars.push(cur.expect_ident("variable name")?);
        }
        cur.expect_kind(&TokenKind::LParen, "'('")?;
        let al = cur.expect_ident("LEFT, RIGHT, or CENTER")?;
        cur.expect_kind(&TokenKind::RParen, "')'")?;
        let align = match al.to_ascii_uppercase().as_str() {
            "LEFT" => Alignment::Left,
            "RIGHT" => Alignment::Right,
            "CENTER" => Alignment::Center,
            _ => {
                return Err(cur.err(
                    "SYNTAX_INVALID_ALIGNMENT",
                    format!("Unknown alignment '{al}'"),
                    None,
                ));
            }
        };
        entries.push((vars, align));
    }
    Ok(Statement {
        span,
        command_name: "VARIABLE ALIGNMENT".into(),
        node: CommandNode::VariableAlignment { entries },
    })
}

fn parse_variable_width(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let mut entries = Vec::new();
    while !cur.is_eof() {
        let _ = cur.eat_kind(&TokenKind::Slash);
        if cur.is_eof() {
            break;
        }
        let mut vars = Vec::new();
        while let Some(Token {
            kind: TokenKind::Ident(_),
            ..
        }) = cur.peek()
        {
            vars.push(cur.expect_ident("variable name")?);
        }
        cur.expect_kind(&TokenKind::LParen, "'('")?;
        let w = cur.parse_signed_number()?;
        cur.expect_kind(&TokenKind::RParen, "')'")?;
        if w < 1.0 {
            return Err(cur.err("SYNTAX_INVALID_WIDTH", "Width must be >= 1", None));
        }
        entries.push((vars, w as u32));
    }
    Ok(Statement {
        span,
        command_name: "VARIABLE WIDTH".into(),
        node: CommandNode::VariableWidth { entries },
    })
}

fn parse_formats(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let mut entries: Vec<(Vec<String>, FormatSpec)> = Vec::new();
    while !cur.is_eof() {
        let _ = cur.eat_kind(&TokenKind::Slash);
        if cur.is_eof() {
            break;
        }
        let mut vars = Vec::new();
        while let Some(Token {
            kind: TokenKind::Ident(_),
            ..
        }) = cur.peek()
        {
            vars.push(cur.expect_ident("variable name")?);
        }
        cur.expect_kind(&TokenKind::LParen, "'('")?;
        let raw_fmt = cur.expect_ident("format e.g. F8.2")?;
        cur.expect_kind(&TokenKind::RParen, "')'")?;
        let fmt = parse_format_spec_str(&raw_fmt).ok_or_else(|| {
            cur.err(
                "SYNTAX_INVALID_FORMAT",
                format!("Unrecognized format specifier '{raw_fmt}'"),
                Some("Examples: F8.2, COMMA10.2, DOLLAR12.2, A20, DATE11.".into()),
            )
        })?;
        entries.push((vars, fmt));
    }
    Ok(Statement {
        span,
        command_name: "FORMATS".into(),
        node: CommandNode::Formats { entries },
    })
}

fn parse_rename_variables(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let mut pairs = Vec::new();
    while !cur.is_eof() {
        if cur.eat_kind(&TokenKind::LParen) {
            let old = cur.expect_ident("old variable name")?;
            cur.expect_kind(&TokenKind::Eq, "'='")?;
            let new = cur.expect_ident("new variable name")?;
            cur.expect_kind(&TokenKind::RParen, "')'")?;
            pairs.push((old, new));
        } else {
            let old = cur.expect_ident("old variable name")?;
            cur.expect_kind(&TokenKind::Eq, "'='")?;
            let new = cur.expect_ident("new variable name")?;
            pairs.push((old, new));
        }
    }
    if pairs.is_empty() {
        return Err(cur.err(
            "SYNTAX_EMPTY_RENAME",
            "RENAME VARIABLES requires at least one (old = new) pair",
            None,
        ));
    }
    Ok(Statement {
        span,
        command_name: "RENAME VARIABLES".into(),
        node: CommandNode::RenameVariables { pairs },
    })
}

fn parse_delete_variables(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let mut variables = Vec::new();
    while !cur.is_eof() {
        variables.push(cur.expect_ident("variable name")?);
    }
    if variables.is_empty() {
        return Err(cur.err(
            "SYNTAX_EMPTY_VAR_LIST",
            "DELETE VARIABLES requires at least one variable",
            None,
        ));
    }
    Ok(Statement {
        span,
        command_name: "DELETE VARIABLES".into(),
        node: CommandNode::DeleteVariables { variables },
    })
}

fn parse_mrsets(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let _ = cur.eat_kind(&TokenKind::Slash);
    let kind_tok = cur.expect_ident("MDGROUP or MCGROUP")?;
    let kind = match kind_tok.to_ascii_uppercase().as_str() {
        "MDGROUP" => MrSetCommandKind::Dichotomy,
        "MCGROUP" => MrSetCommandKind::Category,
        _ => {
            return Err(cur.err(
                "SYNTAX_UNKNOWN_SUBCOMMAND",
                format!("Expected /MDGROUP or /MCGROUP in MRSETS, found '{kind_tok}'"),
                None,
            ));
        }
    };
    let mut name = String::new();
    let mut label: Option<String> = None;
    let mut variables = Vec::new();
    let mut counted_value: Option<ValueKey> = None;
    let mut category_min: Option<i64> = None;
    let mut category_max: Option<i64> = None;

    while !cur.is_eof() {
        let key = cur.expect_ident("MRSETS keyword")?;
        match key.to_ascii_uppercase().as_str() {
            "NAME" => {
                cur.expect_kind(&TokenKind::Eq, "'='")?;
                name = cur.expect_string_or_ident("set name")?;
            }
            "LABEL" => {
                cur.expect_kind(&TokenKind::Eq, "'='")?;
                label = Some(cur.expect_string("set label")?);
            }
            "VARIABLES" => {
                cur.expect_kind(&TokenKind::Eq, "'='")?;
                while let Some(Token {
                    kind: TokenKind::Ident(s),
                    ..
                }) = cur.peek()
                {
                    let upper = s.to_ascii_uppercase();
                    if matches!(
                        upper.as_str(),
                        "NAME" | "LABEL" | "VALUE" | "MIN" | "MAX" | "CATEGORYLABELS"
                    ) {
                        break;
                    }
                    variables.push(cur.expect_ident("variable")?);
                }
            }
            "VALUE" => {
                cur.expect_kind(&TokenKind::Eq, "'='")?;
                counted_value = Some(cur.parse_value_key()?);
            }
            "MIN" => {
                cur.expect_kind(&TokenKind::Eq, "'='")?;
                category_min = Some(cur.parse_signed_number()? as i64);
            }
            "MAX" => {
                cur.expect_kind(&TokenKind::Eq, "'='")?;
                category_max = Some(cur.parse_signed_number()? as i64);
            }
            _ => {
                if cur.eat_kind(&TokenKind::Eq) {
                    let _ = cur.next();
                }
            }
        }
    }

    if name.is_empty() {
        return Err(cur.err(
            "SYNTAX_MISSING_MRSET_NAME",
            "MRSETS requires NAME=$set",
            None,
        ));
    }
    Ok(Statement {
        span,
        command_name: "MRSETS".into(),
        node: CommandNode::MrSets {
            kind,
            name,
            label,
            variables,
            counted_value,
            category_min,
            category_max,
        },
    })
}

fn parse_compute(
    cur: &mut Cursor<'_>,
    if_condition: Option<String>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let target = cur.expect_ident("target variable name")?;
    cur.expect_kind(&TokenKind::Eq, "'=' after target variable")?;
    let expr_start = cur.pos;
    if expr_start >= cur.tokens.len() {
        return Err(cur.err("SYNTAX_MISSING_EXPR", "Missing expression after '='", None));
    }
    let expression = cur.slice_source(expr_start, cur.tokens.len());
    // Validate expression syntax immediately using stat-transform's parser!
    if let Err(e) = stat_transform::parse_expression(&expression) {
        return Err(boxed_err(
            cur.tokens[expr_start]
                .span
                .merge(cur.tokens.last().map(|t| t.span).unwrap_or(span)),
            "SYNTAX_INVALID_EXPRESSION",
            format!("Invalid expression '{expression}': {e}"),
            None,
        ));
    }
    Ok(Statement {
        span,
        command_name: if if_condition.is_some() {
            "IF".into()
        } else {
            "COMPUTE".into()
        },
        node: CommandNode::Compute {
            target,
            expression,
            if_condition,
        },
    })
}

fn parse_if_compute(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    cur.expect_kind(&TokenKind::LParen, "'(' after IF")?;
    let cond_start = cur.pos;
    let mut depth = 1usize;
    while let Some(tok) = cur.next() {
        match tok.kind {
            TokenKind::LParen => depth += 1,
            TokenKind::RParen => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
    }
    if depth != 0 {
        return Err(cur.err(
            "SYNTAX_UNCLOSED_PAREN",
            "Unclosed '(' in IF condition",
            None,
        ));
    }
    let cond_end = cur.pos.saturating_sub(1);
    let condition = cur.slice_source(cond_start, cond_end);
    if condition.is_empty() {
        return Err(cur.err(
            "SYNTAX_EMPTY_CONDITION",
            "Empty condition in IF (...)",
            None,
        ));
    }
    if let Err(e) = stat_transform::parse_expression(&condition) {
        return Err(boxed_err(
            span,
            "SYNTAX_INVALID_CONDITION",
            format!("Invalid IF condition '{condition}': {e}"),
            None,
        ));
    }
    parse_compute(cur, Some(condition), span)
}

fn parse_recode(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let mut source_vars = Vec::new();
    while let Some(Token {
        kind: TokenKind::Ident(_),
        ..
    }) = cur.peek()
    {
        source_vars.push(cur.expect_ident("variable name")?);
    }
    if source_vars.is_empty() {
        return Err(cur.err(
            "SYNTAX_EXPECTED_VAR",
            "RECODE requires at least one source variable",
            None,
        ));
    }

    let mut rules = Vec::new();
    while cur.eat_kind(&TokenKind::LParen) {
        // Parse one or more old value specs before '='
        let mut old_specs = Vec::new();
        while !cur.is_eof() && !matches!(cur.peek().map(|t| &t.kind), Some(TokenKind::Eq)) {
            let old = parse_recode_old_spec(cur)?;
            old_specs.push(old);
            let _ = cur.eat_kind(&TokenKind::Comma);
        }
        cur.expect_kind(&TokenKind::Eq, "'=' inside RECODE rule")?;
        let new_spec = parse_recode_new_spec(cur)?;
        cur.expect_kind(&TokenKind::RParen, "')' after RECODE rule")?;
        for old in old_specs {
            rules.push(RecodeRule {
                old,
                new: new_spec.clone(),
            });
        }
    }

    if rules.is_empty() {
        return Err(cur.err(
            "SYNTAX_EMPTY_RECODE_RULES",
            "RECODE requires at least one (old = new) rule",
            None,
        ));
    }

    let mut into_vars = None;
    if cur.eat_ident_eq("INTO") {
        let mut targets = Vec::new();
        while !cur.is_eof() {
            targets.push(cur.expect_ident("target variable name")?);
        }
        if targets.len() != source_vars.len() {
            return Err(cur.err(
                "SYNTAX_RECODE_INTO_MISMATCH",
                format!(
                    "RECODE INTO count ({}) must match source variable count ({})",
                    targets.len(),
                    source_vars.len()
                ),
                None,
            ));
        }
        into_vars = Some(targets);
    }

    Ok(Statement {
        span,
        command_name: "RECODE".into(),
        node: CommandNode::Recode {
            source_vars,
            rules,
            into_vars,
        },
    })
}

fn parse_recode_old_spec(cur: &mut Cursor<'_>) -> Result<OldValueSpec, Box<SyntaxDiagnostic>> {
    if cur.eat_ident_eq("ELSE") {
        return Ok(OldValueSpec::Else);
    }
    if cur.eat_ident_eq("SYSMIS") {
        return Ok(OldValueSpec::SystemMissing);
    }
    if cur.eat_ident_eq("MISSING") {
        return Ok(OldValueSpec::SystemOrUserMissing);
    }
    if cur.eat_ident_eq("LO") || cur.eat_ident_eq("LOWEST") {
        if !cur.eat_ident_eq("THRU") {
            return Err(cur.err("SYNTAX_EXPECTED_THRU", "Expected THRU after LO", None));
        }
        let high = cur.parse_signed_number()?;
        return Ok(OldValueSpec::LowestThru { high });
    }
    if matches!(cur.peek().map(|t| &t.kind), Some(TokenKind::StringLit(_))) {
        let s = cur.expect_string("old string value")?;
        return Ok(OldValueSpec::Value {
            value: ValueKey::str(s),
        });
    }
    let val = cur.parse_signed_number()?;
    if cur.eat_ident_eq("THRU") {
        if cur.eat_ident_eq("HI") || cur.eat_ident_eq("HIGHEST") {
            return Ok(OldValueSpec::ThruHighest { low: val });
        }
        let high = cur.parse_signed_number()?;
        return Ok(OldValueSpec::Range { low: val, high });
    }
    Ok(OldValueSpec::Value {
        value: ValueKey::num(val),
    })
}

fn parse_recode_new_spec(cur: &mut Cursor<'_>) -> Result<NewValueSpec, Box<SyntaxDiagnostic>> {
    if cur.eat_ident_eq("SYSMIS") {
        return Ok(NewValueSpec::SystemMissing);
    }
    if cur.eat_ident_eq("COPY") {
        return Ok(NewValueSpec::CopyOldValue);
    }
    let val = cur.parse_value_key()?;
    Ok(NewValueSpec::Value { value: val })
}

fn parse_autorecode(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let mut source_vars = Vec::new();
    let mut into_vars = Vec::new();
    let mut descending = false;
    let mut blank_missing = false;
    let mut group = false;

    while !cur.is_eof() {
        let _ = cur.eat_kind(&TokenKind::Slash);
        if cur.eat_ident_eq("VARIABLES") || cur.eat_ident_eq("VARS") {
            let _ = cur.eat_kind(&TokenKind::Eq);
            while !cur.is_eof() && !matches!(cur.peek().map(|t| &t.kind), Some(TokenKind::Slash)) {
                source_vars.push(cur.expect_ident("source variable")?);
            }
        } else if cur.eat_ident_eq("INTO") {
            let _ = cur.eat_kind(&TokenKind::Eq);
            while !cur.is_eof() && !matches!(cur.peek().map(|t| &t.kind), Some(TokenKind::Slash)) {
                into_vars.push(cur.expect_ident("target variable")?);
            }
        } else if cur.eat_ident_eq("DESCENDING") {
            descending = true;
        } else if cur.eat_ident_eq("ASCENDING") {
            descending = false;
        } else if cur.eat_ident_eq("BLANK") {
            let _ = cur.eat_kind(&TokenKind::Eq);
            blank_missing = cur.eat_ident_eq("MISSING");
            if !blank_missing {
                let _ = cur.eat_ident_eq("VALID");
            }
        } else if cur.eat_ident_eq("GROUP") {
            group = true;
        } else if cur.eat_ident_eq("PRINT") {
            // Accepted SPSS option
        } else {
            let tok = cur.next();
            return Err(boxed_err(
                tok.map(|t| t.span).unwrap_or(span),
                "SYNTAX_UNEXPECTED_TOKEN",
                "Unexpected option in AUTORECODE",
                None,
            ));
        }
    }

    if source_vars.is_empty() || source_vars.len() != into_vars.len() {
        return Err(cur.err(
            "SYNTAX_INVALID_AUTORECODE",
            "AUTORECODE requires matching VARIABLES=... and /INTO ... variable counts",
            None,
        ));
    }

    Ok(Statement {
        span,
        command_name: "AUTORECODE".into(),
        node: CommandNode::AutoRecode {
            source_vars,
            into_vars,
            descending,
            blank_missing,
            group,
        },
    })
}

fn parse_count(cur: &mut Cursor<'_>, span: SourceSpan) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let target = cur.expect_ident("target count variable")?;
    cur.expect_kind(&TokenKind::Eq, "'=' after COUNT target variable")?;
    let mut source_vars = Vec::new();
    while let Some(Token {
        kind: TokenKind::Ident(_),
        ..
    }) = cur.peek()
    {
        source_vars.push(cur.expect_ident("source variable")?);
    }
    cur.expect_kind(&TokenKind::LParen, "'(' before COUNT criteria")?;
    let mut criteria = Vec::new();
    while !cur.is_eof() && !cur.eat_kind(&TokenKind::RParen) {
        if cur.eat_ident_eq("SYSMIS") {
            criteria.push(CountCriterion::SysMis);
        } else if cur.eat_ident_eq("MISSING") {
            criteria.push(CountCriterion::Missing);
        } else if cur.eat_ident_eq("LO") || cur.eat_ident_eq("LOWEST") {
            if !cur.eat_ident_eq("THRU") {
                return Err(cur.err("SYNTAX_EXPECTED_THRU", "Expected THRU after LO", None));
            }
            let high = cur.parse_signed_number()?;
            criteria.push(CountCriterion::LoThru { high });
        } else if matches!(cur.peek().map(|t| &t.kind), Some(TokenKind::StringLit(_))) {
            let s = cur.expect_string("string criterion")?;
            criteria.push(CountCriterion::Exact {
                value: ValueKey::str(s),
            });
        } else {
            let v = cur.parse_signed_number()?;
            if cur.eat_ident_eq("THRU") {
                if cur.eat_ident_eq("HI") || cur.eat_ident_eq("HIGHEST") {
                    criteria.push(CountCriterion::ThruHi { low: v });
                } else {
                    let high = cur.parse_signed_number()?;
                    criteria.push(CountCriterion::Range { low: v, high });
                }
            } else {
                criteria.push(CountCriterion::Exact {
                    value: ValueKey::num(v),
                });
            }
        }
        let _ = cur.eat_kind(&TokenKind::Comma);
    }
    Ok(Statement {
        span,
        command_name: "COUNT".into(),
        node: CommandNode::Count {
            target,
            source_vars,
            criteria,
        },
    })
}

fn parse_shift_values(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let mut source_var = String::new();
    let mut target_var = String::new();
    let mut direction: Option<ShiftDirection> = None;

    while !cur.is_eof() {
        let _ = cur.eat_kind(&TokenKind::Slash);
        let kw = cur.expect_ident("SHIFT VALUES parameter")?;
        cur.expect_kind(&TokenKind::Eq, "'='")?;
        match kw.to_ascii_uppercase().as_str() {
            "VARIABLE" => source_var = cur.expect_ident("source variable")?,
            "RESULT" => target_var = cur.expect_ident("result variable")?,
            "LAG" => {
                let k = cur.parse_signed_number()? as usize;
                direction = Some(ShiftDirection::Lag(k));
            }
            "LEAD" => {
                let k = cur.parse_signed_number()? as usize;
                direction = Some(ShiftDirection::Lead(k));
            }
            _ => {
                return Err(cur.err(
                    "SYNTAX_UNKNOWN_SUBCOMMAND",
                    format!("Unknown SHIFT VALUES parameter '{kw}'"),
                    None,
                ));
            }
        }
    }

    let Some(dir) = direction else {
        return Err(cur.err(
            "SYNTAX_MISSING_SHIFT",
            "SHIFT VALUES requires LAG=<n> or LEAD=<n>",
            None,
        ));
    };
    if source_var.is_empty() || target_var.is_empty() {
        return Err(cur.err(
            "SYNTAX_MISSING_SHIFT_VARS",
            "SHIFT VALUES requires VARIABLE=<src> and RESULT=<dst>",
            None,
        ));
    }

    Ok(Statement {
        span,
        command_name: "SHIFT VALUES".into(),
        node: CommandNode::ShiftValues {
            source_var,
            target_var,
            direction: dir,
        },
    })
}

fn parse_rmv(cur: &mut Cursor<'_>, span: SourceSpan) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let mut entries = Vec::new();
    while !cur.is_eof() {
        let _ = cur.eat_kind(&TokenKind::Slash);
        if cur.is_eof() {
            break;
        }
        let target = cur.expect_ident("target variable")?;
        cur.expect_kind(&TokenKind::Eq, "'='")?;
        let func = cur.expect_ident("RMV function (SMEAN, LINT, TREND, MEAN, MEDIAN)")?;
        cur.expect_kind(&TokenKind::LParen, "'('")?;
        let source = cur.expect_ident("source variable")?;
        let mut span_arg: Option<usize> = None;
        if cur.eat_kind(&TokenKind::Comma) {
            if cur.eat_ident_eq("ALL") {
                span_arg = None;
            } else {
                span_arg = Some(cur.parse_signed_number()?.max(1.0) as usize);
            }
        }
        cur.expect_kind(&TokenKind::RParen, "')'")?;
        let method = match func.to_ascii_uppercase().as_str() {
            "SMEAN" => ReplaceMissingMethod::SeriesMean,
            "LINT" => ReplaceMissingMethod::LinearInterpolation,
            "TREND" => ReplaceMissingMethod::LinearTrendAtPoint,
            "MEAN" => ReplaceMissingMethod::MeanOfNearbyPoints { span: span_arg },
            "MEDIAN" => ReplaceMissingMethod::MedianOfNearbyPoints { span: span_arg },
            _ => {
                return Err(cur.err(
                    "SYNTAX_UNKNOWN_RMV_FUNC",
                    format!("Unknown RMV function '{func}'"),
                    Some("Use SMEAN, MEAN, MEDIAN, LINT, or TREND.".into()),
                ));
            }
        };
        entries.push(ReplaceMissingEntry {
            source_variable: source,
            target_variable: Some(target),
            method,
        });
    }
    if entries.is_empty() {
        return Err(cur.err(
            "SYNTAX_EMPTY_RMV",
            "RMV requires at least one assignment",
            None,
        ));
    }
    Ok(Statement {
        span,
        command_name: "RMV".into(),
        node: CommandNode::Rmv { entries },
    })
}

fn parse_rank(cur: &mut Cursor<'_>, span: SourceSpan) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let mut variables = Vec::new();
    let mut descending = false;
    let mut by_vars = Vec::new();
    let mut score_types: Vec<RankScoreType> = Vec::new();
    let mut ties = TieMethod::Mean;
    let mut formula = ProportionFormula::Blom;

    while !cur.is_eof() {
        let _ = cur.eat_kind(&TokenKind::Slash);
        if cur.eat_ident_eq("VARIABLES") || cur.eat_ident_eq("VARS") {
            let _ = cur.eat_kind(&TokenKind::Eq);
            while !cur.is_eof() && !matches!(cur.peek().map(|t| &t.kind), Some(TokenKind::Slash)) {
                if cur.eat_ident_eq("BY") {
                    while !cur.is_eof()
                        && !matches!(cur.peek().map(|t| &t.kind), Some(TokenKind::Slash))
                    {
                        by_vars.push(cur.expect_ident("BY variable")?);
                    }
                    break;
                }
                if cur.eat_kind(&TokenKind::LParen) {
                    let dir = cur.expect_ident("A or D")?;
                    descending = dir.eq_ignore_ascii_case("D");
                    cur.expect_kind(&TokenKind::RParen, "')'")?;
                    continue;
                }
                variables.push(cur.expect_ident("variable name")?);
            }
        } else if cur.eat_ident_eq("RANK") {
            score_types.push(RankScoreType::Rank);
        } else if cur.eat_ident_eq("SAVAGE") {
            score_types.push(RankScoreType::Savage);
        } else if cur.eat_ident_eq("RFRACTION") {
            score_types.push(RankScoreType::FractionalRank);
        } else if cur.eat_ident_eq("PERCENT") {
            score_types.push(RankScoreType::FractionalRankPercent);
        } else if cur.eat_ident_eq("N") {
            score_types.push(RankScoreType::SumOfCaseWeights);
        } else if cur.eat_ident_eq("NTILES") {
            cur.expect_kind(&TokenKind::LParen, "'(' after NTILES")?;
            let groups = cur.parse_signed_number()?.max(2.0) as usize;
            cur.expect_kind(&TokenKind::RParen, "')'")?;
            score_types.push(RankScoreType::Ntiles { groups });
        } else if cur.eat_ident_eq("PROPORTION") {
            score_types.push(RankScoreType::ProportionEstimate { formula });
        } else if cur.eat_ident_eq("NORMAL") {
            score_types.push(RankScoreType::NormalScores { formula });
        } else if cur.eat_ident_eq("FRACTION") {
            let _ = cur.eat_kind(&TokenKind::Eq);
            let f = cur.expect_ident("BLOM, TUKEY, RANKIT, or VW")?;
            formula = match f.to_ascii_uppercase().as_str() {
                "BLOM" => ProportionFormula::Blom,
                "TUKEY" => ProportionFormula::Tukey,
                "RANKIT" => ProportionFormula::Rankit,
                "VW" | "VANDERWAERDEN" => ProportionFormula::VanDerWaerden,
                _ => ProportionFormula::Blom,
            };
        } else if cur.eat_ident_eq("TIES") {
            let _ = cur.eat_kind(&TokenKind::Eq);
            let t = cur.expect_ident("MEAN, LOW, HIGH, or CONDENSE")?;
            ties = match t.to_ascii_uppercase().as_str() {
                "MEAN" => TieMethod::Mean,
                "LOW" => TieMethod::Low,
                "HIGH" => TieMethod::High,
                "CONDENSE" | "SEQUENTIAL" => TieMethod::Sequential,
                _ => {
                    return Err(cur.err(
                        "SYNTAX_INVALID_TIES",
                        format!("Unknown TIES option '{t}'"),
                        None,
                    ));
                }
            };
        } else if cur.eat_ident_eq("PRINT") {
            let _ = cur.eat_kind(&TokenKind::Eq);
            let _ = cur.next();
        } else {
            let _ = cur.next();
        }
    }

    if variables.is_empty() {
        return Err(cur.err("SYNTAX_EMPTY_VAR_LIST", "RANK requires VARIABLES=...", None));
    }
    if score_types.is_empty() {
        score_types.push(RankScoreType::Rank);
    }

    Ok(Statement {
        span,
        command_name: "RANK".into(),
        node: CommandNode::Rank {
            variables,
            descending,
            by_vars,
            score_types,
            ties,
        },
    })
}

fn parse_sort_cases(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let _ = cur.eat_ident_eq("BY");
    let mut keys = Vec::new();
    while !cur.is_eof() {
        let var = cur.expect_ident("sort variable")?;
        let mut descending = false;
        if cur.eat_kind(&TokenKind::LParen) {
            let dir = cur.expect_ident("A or D")?;
            descending = dir.eq_ignore_ascii_case("D") || dir.eq_ignore_ascii_case("DOWN");
            cur.expect_kind(&TokenKind::RParen, "')'")?;
        }
        keys.push(SortKey {
            variable: var,
            descending,
        });
    }
    if keys.is_empty() {
        return Err(cur.err(
            "SYNTAX_EMPTY_SORT",
            "SORT CASES requires at least one variable",
            None,
        ));
    }
    Ok(Statement {
        span,
        command_name: "SORT CASES".into(),
        node: CommandNode::SortCases { keys },
    })
}

fn parse_sort_variables(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let _ = cur.eat_ident_eq("BY");
    let attr = cur.expect_ident("attribute name (NAME, TYPE, LABEL, MEASURE, ...)")?;
    let by = match attr.to_ascii_uppercase().as_str() {
        "NAME" => SortVariableBy::Name,
        "TYPE" => SortVariableBy::Type,
        "WIDTH" => SortVariableBy::Width,
        "DECIMALS" => SortVariableBy::Decimals,
        "LABEL" => SortVariableBy::Label,
        "VALUES" => SortVariableBy::Values,
        "MISSING" => SortVariableBy::Missing,
        "COLUMNS" => SortVariableBy::Columns,
        "ALIGNMENT" | "ALIGN" => SortVariableBy::Align,
        "MEASURE" => SortVariableBy::Measure,
        "ROLE" => SortVariableBy::Role,
        _ => {
            return Err(cur.err(
                "SYNTAX_INVALID_SORT_ATTR",
                format!("Unknown SORT VARIABLES attribute '{attr}'"),
                None,
            ));
        }
    };
    let mut descending = false;
    if cur.eat_kind(&TokenKind::LParen) {
        let d = cur.expect_ident("A or D")?;
        descending = d.eq_ignore_ascii_case("D");
        cur.expect_kind(&TokenKind::RParen, "')'")?;
    }
    Ok(Statement {
        span,
        command_name: "SORT VARIABLES".into(),
        node: CommandNode::SortVariables { by, descending },
    })
}

fn parse_split_file(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    if cur.eat_ident_eq("OFF") {
        return Ok(Statement {
            span,
            command_name: "SPLIT FILE".into(),
            node: CommandNode::SplitFile {
                config: SplitFileConfig::Off,
            },
        });
    }
    let separate = if cur.eat_ident_eq("SEPARATE") {
        true
    } else {
        let _ = cur.eat_ident_eq("LAYERED");
        false
    };
    let _ = cur.eat_ident_eq("BY");
    let mut vars = Vec::new();
    while !cur.is_eof() {
        vars.push(cur.expect_ident("grouping variable")?);
    }
    if vars.is_empty() {
        return Err(cur.err(
            "SYNTAX_EMPTY_SPLIT",
            "SPLIT FILE requires OFF or BY <variables>",
            None,
        ));
    }
    let config = if separate {
        SplitFileConfig::OrganizeOutputByGroups(vars)
    } else {
        SplitFileConfig::CompareGroups(vars)
    };
    Ok(Statement {
        span,
        command_name: "SPLIT FILE".into(),
        node: CommandNode::SplitFile { config },
    })
}

fn parse_weight(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    if cur.eat_ident_eq("OFF") {
        return Ok(Statement {
            span,
            command_name: "WEIGHT".into(),
            node: CommandNode::Weight { variable: None },
        });
    }
    let _ = cur.eat_ident_eq("BY");
    let var = cur.expect_ident("weight variable")?;
    Ok(Statement {
        span,
        command_name: "WEIGHT".into(),
        node: CommandNode::Weight {
            variable: Some(var),
        },
    })
}

fn parse_filter(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    if cur.eat_ident_eq("OFF") {
        return Ok(Statement {
            span,
            command_name: "FILTER".into(),
            node: CommandNode::Filter { variable: None },
        });
    }
    let _ = cur.eat_ident_eq("BY");
    let var = cur.expect_ident("filter variable")?;
    Ok(Statement {
        span,
        command_name: "FILTER".into(),
        node: CommandNode::Filter {
            variable: Some(var),
        },
    })
}

fn parse_select_if(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let start = cur.pos;
    if start >= cur.tokens.len() {
        return Err(cur.err(
            "SYNTAX_EMPTY_CONDITION",
            "SELECT IF requires a condition",
            None,
        ));
    }
    let raw = cur.slice_source(start, cur.tokens.len());
    let condition = raw
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .map(str::trim)
        .unwrap_or(raw.as_str())
        .to_string();
    if let Err(e) = stat_transform::parse_expression(&condition) {
        return Err(boxed_err(
            span,
            "SYNTAX_INVALID_CONDITION",
            format!("Invalid SELECT IF condition '{condition}': {e}"),
            None,
        ));
    }
    Ok(Statement {
        span,
        command_name: "SELECT IF".into(),
        node: CommandNode::SelectIf { condition },
    })
}

fn parse_sample(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let first = cur.parse_signed_number()?;
    if cur.eat_ident_eq("FROM") {
        let from = cur.parse_signed_number()?;
        if first < 1.0 || from < 1.0 {
            return Err(cur.err(
                "SYNTAX_INVALID_SAMPLE",
                "SAMPLE n FROM m requires positive integers",
                None,
            ));
        }
        return Ok(Statement {
            span,
            command_name: "SAMPLE".into(),
            node: CommandNode::Sample {
                spec: SampleSpec::Exact {
                    count: first as usize,
                    from: from as usize,
                },
            },
        });
    }
    if !(first > 0.0 && first <= 1.0) {
        return Err(cur.err(
            "SYNTAX_INVALID_SAMPLE",
            "SAMPLE proportion must be between 0 and 1 (e.g. SAMPLE 0.5.)",
            None,
        ));
    }
    Ok(Statement {
        span,
        command_name: "SAMPLE".into(),
        node: CommandNode::Sample {
            spec: SampleSpec::Proportion { proportion: first },
        },
    })
}

fn parse_aggregate(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let mut outfile = AggregateOutfileTarget::AddVariables;
    let mut break_vars = Vec::new();
    let mut specs = Vec::new();

    while !cur.is_eof() {
        let _ = cur.eat_kind(&TokenKind::Slash);
        if cur.is_eof() {
            break;
        }
        if cur.eat_ident_eq("OUTFILE") {
            let _ = cur.eat_kind(&TokenKind::Eq);
            if cur.eat_kind(&TokenKind::Star) {
                let mut add_mode = false;
                if cur.eat_ident_eq("MODE") {
                    let _ = cur.eat_kind(&TokenKind::Eq);
                    add_mode = cur.eat_ident_eq("ADDVARIABLES");
                    if !add_mode {
                        let _ = cur.next();
                    }
                }
                outfile = if add_mode {
                    AggregateOutfileTarget::AddVariables
                } else {
                    AggregateOutfileTarget::NewDataset { name: "*".into() }
                };
            } else {
                let name = cur.expect_string_or_ident("output dataset name")?;
                outfile = AggregateOutfileTarget::NewDataset { name };
            }
        } else if cur.eat_ident_eq("BREAK") {
            let _ = cur.eat_kind(&TokenKind::Eq);
            while !cur.is_eof() && !matches!(cur.peek().map(|t| &t.kind), Some(TokenKind::Slash)) {
                break_vars.push(cur.expect_ident("break variable")?);
            }
        } else if cur.eat_ident_eq("PRESORTED") {
            // Optional SPSS keyword
        } else {
            // `/target_var ['label'] = FUNC(src_var [, args])`
            let target = cur.expect_ident("aggregated target variable")?;
            let label = if matches!(cur.peek().map(|t| &t.kind), Some(TokenKind::StringLit(_))) {
                Some(cur.expect_string("aggregated label")?)
            } else {
                None
            };
            cur.expect_kind(&TokenKind::Eq, "'=' in AGGREGATE specification")?;
            let func_name = cur.expect_ident("aggregation function")?;
            cur.expect_kind(&TokenKind::LParen, "'('")?;
            let src = cur.expect_ident("source variable")?;
            let mut extra_nums = Vec::new();
            while cur.eat_kind(&TokenKind::Comma) {
                extra_nums.push(cur.parse_signed_number()?);
            }
            cur.expect_kind(&TokenKind::RParen, "')'")?;
            let func = match func_name.to_ascii_uppercase().as_str() {
                "MEAN" => AggregateFunc::Mean,
                "MEDIAN" => AggregateFunc::Median,
                "SUM" => AggregateFunc::Sum,
                "SD" | "STDDEV" => AggregateFunc::StdDev,
                "MIN" => AggregateFunc::Min,
                "MAX" => AggregateFunc::Max,
                "FIRST" => AggregateFunc::First,
                "LAST" => AggregateFunc::Last,
                "NU" | "N" => AggregateFunc::ValidN,
                "NUMISS" | "NMISS" => AggregateFunc::MissingN,
                "TOTALN" | "N_TOTAL" => AggregateFunc::TotalN,
                "PGT" => AggregateFunc::PctAbove {
                    value: extra_nums.first().copied().unwrap_or(0.0),
                },
                "PLT" => AggregateFunc::PctBelow {
                    value: extra_nums.first().copied().unwrap_or(0.0),
                },
                "PIN" => AggregateFunc::PctInside {
                    low: extra_nums.first().copied().unwrap_or(0.0),
                    high: extra_nums.get(1).copied().unwrap_or(0.0),
                },
                _ => {
                    return Err(cur.err(
                        "SYNTAX_UNKNOWN_AGG_FUNC",
                        format!("Unknown AGGREGATE function '{func_name}'"),
                        Some(
                            "Use MEAN, MEDIAN, SUM, SD, MIN, MAX, FIRST, LAST, NU, NUMISS.".into(),
                        ),
                    ));
                }
            };
            specs.push(AggregateSpec {
                source_variable: src,
                target_variable: target,
                func,
                target_label: label,
            });
        }
    }

    if specs.is_empty() {
        return Err(cur.err(
            "SYNTAX_EMPTY_AGGREGATE",
            "AGGREGATE requires at least one /target=FUNC(source) specification",
            None,
        ));
    }
    Ok(Statement {
        span,
        command_name: "AGGREGATE".into(),
        node: CommandNode::Aggregate {
            outfile,
            break_vars,
            specs,
        },
    })
}

fn parse_file_or_dataset_ref(
    cur: &mut Cursor<'_>,
) -> Result<FileOrDatasetRef, Box<SyntaxDiagnostic>> {
    if cur.eat_kind(&TokenKind::Star) {
        Ok(FileOrDatasetRef::Active)
    } else {
        let value = cur.expect_string_or_ident("dataset name or file path")?;
        Ok(FileOrDatasetRef::NameOrPath { value })
    }
}

fn parse_add_files(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let mut sources = Vec::new();
    let include_unpaired = true;
    while !cur.is_eof() {
        let _ = cur.eat_kind(&TokenKind::Slash);
        if cur.eat_ident_eq("FILE") {
            let _ = cur.eat_kind(&TokenKind::Eq);
            sources.push(parse_file_or_dataset_ref(cur)?);
        } else {
            let _ = cur.next();
        }
    }
    if sources.len() < 2 {
        return Err(cur.err(
            "SYNTAX_ADD_FILES_SOURCES",
            "ADD FILES requires at least two /FILE=... subcommands",
            None,
        ));
    }
    Ok(Statement {
        span,
        command_name: "ADD FILES".into(),
        node: CommandNode::AddFiles {
            sources,
            include_unpaired,
        },
    })
}

fn parse_match_files(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let mut entries: Vec<(FileOrDatasetRef, bool)> = Vec::new();
    let mut by_vars = Vec::new();
    while !cur.is_eof() {
        let _ = cur.eat_kind(&TokenKind::Slash);
        if cur.eat_ident_eq("FILE") {
            let _ = cur.eat_kind(&TokenKind::Eq);
            entries.push((parse_file_or_dataset_ref(cur)?, false));
        } else if cur.eat_ident_eq("TABLE") {
            let _ = cur.eat_kind(&TokenKind::Eq);
            entries.push((parse_file_or_dataset_ref(cur)?, true));
        } else if cur.eat_ident_eq("BY") {
            while !cur.is_eof() && !matches!(cur.peek().map(|t| &t.kind), Some(TokenKind::Slash)) {
                by_vars.push(cur.expect_ident("BY key variable")?);
            }
        } else {
            let _ = cur.next();
        }
    }
    if entries.len() < 2 {
        return Err(cur.err(
            "SYNTAX_MATCH_FILES_SOURCES",
            "MATCH FILES requires two /FILE= or /TABLE= subcommands",
            None,
        ));
    }
    let (primary, primary_is_table) = entries[0].clone();
    let (secondary, secondary_is_table) = entries[1].clone();
    Ok(Statement {
        span,
        command_name: "MATCH FILES".into(),
        node: CommandNode::MatchFiles {
            primary,
            secondary,
            secondary_is_table,
            primary_is_table,
            by_vars,
        },
    })
}

fn parse_varstocases(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let mut groups = Vec::new();
    let mut index_var = String::from("Index1");
    let mut id_var = None;
    let mut fixed_vars = Vec::new();
    let mut drop_empty = true;

    while !cur.is_eof() {
        let _ = cur.eat_kind(&TokenKind::Slash);
        if cur.eat_ident_eq("MAKE") {
            let target = cur.expect_ident("target variable")?;
            if !cur.eat_ident_eq("FROM") {
                return Err(cur.err("SYNTAX_EXPECTED_FROM", "Expected FROM in /MAKE", None));
            }
            let mut src_vars = Vec::new();
            while !cur.is_eof() && !matches!(cur.peek().map(|t| &t.kind), Some(TokenKind::Slash)) {
                src_vars.push(cur.expect_ident("source variable")?);
            }
            groups.push(WideToLongGroup {
                target_variable: target,
                source_variables: src_vars,
            });
        } else if cur.eat_ident_eq("INDEX") {
            let _ = cur.eat_kind(&TokenKind::Eq);
            index_var = cur.expect_ident("index variable")?;
            if cur.eat_kind(&TokenKind::LParen) {
                while !cur.is_eof() && !cur.eat_kind(&TokenKind::RParen) {
                    cur.next();
                }
            }
        } else if cur.eat_ident_eq("ID") {
            let _ = cur.eat_kind(&TokenKind::Eq);
            id_var = Some(cur.expect_ident("id variable")?);
        } else if cur.eat_ident_eq("KEEP") {
            let _ = cur.eat_kind(&TokenKind::Eq);
            while !cur.is_eof() && !matches!(cur.peek().map(|t| &t.kind), Some(TokenKind::Slash)) {
                fixed_vars.push(cur.expect_ident("fixed variable")?);
            }
        } else if cur.eat_ident_eq("NULL") {
            let _ = cur.eat_kind(&TokenKind::Eq);
            drop_empty = !cur.eat_ident_eq("KEEP");
            if drop_empty {
                let _ = cur.eat_ident_eq("DROP");
            }
        } else {
            let _ = cur.next();
        }
    }

    if groups.is_empty() {
        return Err(cur.err(
            "SYNTAX_VARSTOCASES_MAKE",
            "VARSTOCASES requires at least one /MAKE target FROM v1 v2 ...",
            None,
        ));
    }

    Ok(Statement {
        span,
        command_name: "VARSTOCASES".into(),
        node: CommandNode::VarsToCases {
            groups,
            index_var,
            id_var,
            fixed_vars,
            drop_empty,
        },
    })
}

fn parse_casestovars(
    cur: &mut Cursor<'_>,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let mut id_vars = Vec::new();
    let mut index_var = String::new();
    let mut value_vars = Vec::new();

    while !cur.is_eof() {
        let _ = cur.eat_kind(&TokenKind::Slash);
        if cur.eat_ident_eq("ID") {
            let _ = cur.eat_kind(&TokenKind::Eq);
            while !cur.is_eof() && !matches!(cur.peek().map(|t| &t.kind), Some(TokenKind::Slash)) {
                id_vars.push(cur.expect_ident("ID variable")?);
            }
        } else if cur.eat_ident_eq("INDEX") {
            let _ = cur.eat_kind(&TokenKind::Eq);
            index_var = cur.expect_ident("index variable")?;
        } else if cur.eat_ident_eq("VIZ") || cur.eat_ident_eq("VARIABLES") {
            let _ = cur.eat_kind(&TokenKind::Eq);
            while !cur.is_eof() && !matches!(cur.peek().map(|t| &t.kind), Some(TokenKind::Slash)) {
                value_vars.push(cur.expect_ident("value variable")?);
            }
        } else {
            let _ = cur.next();
        }
    }

    if id_vars.is_empty() || index_var.is_empty() {
        return Err(cur.err(
            "SYNTAX_CASESTOVARS_ARGS",
            "CASESTOVARS requires /ID=... and /INDEX=...",
            None,
        ));
    }

    Ok(Statement {
        span,
        command_name: "CASESTOVARS".into(),
        node: CommandNode::CasesToVars {
            id_vars,
            index_var,
            value_vars,
        },
    })
}

fn parse_flip(cur: &mut Cursor<'_>, span: SourceSpan) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let mut variables = Vec::new();
    let mut new_names_var = None;
    while !cur.is_eof() {
        let _ = cur.eat_kind(&TokenKind::Slash);
        if cur.eat_ident_eq("VARIABLES") || cur.eat_ident_eq("VARS") {
            let _ = cur.eat_kind(&TokenKind::Eq);
            while !cur.is_eof() && !matches!(cur.peek().map(|t| &t.kind), Some(TokenKind::Slash)) {
                variables.push(cur.expect_ident("variable")?);
            }
        } else if cur.eat_ident_eq("NEWNAMES") {
            let _ = cur.eat_kind(&TokenKind::Eq);
            new_names_var = Some(cur.expect_ident("new names variable")?);
        } else {
            let _ = cur.next();
        }
    }
    Ok(Statement {
        span,
        command_name: "FLIP".into(),
        node: CommandNode::Flip {
            variables,
            new_names_var,
        },
    })
}

fn parse_oms(cur: &mut Cursor<'_>, span: SourceSpan) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let mut select: Vec<String> = Vec::new();
    let mut commands: Vec<String> = Vec::new();
    let mut format = ExportFormat::Html;
    let mut outfile = String::new();
    let mut viewer = true;

    while !cur.is_eof() {
        let _ = cur.eat_kind(&TokenKind::Slash);
        if cur.is_eof() {
            break;
        }
        if cur.eat_ident_eq("SELECT") {
            let _ = cur.eat_kind(&TokenKind::Eq);
            while !cur.is_eof() && !matches!(cur.peek().map(|t| &t.kind), Some(TokenKind::Slash)) {
                let s = cur.expect_string_or_ident("OMS select type (TABLES, TEXTS, ALL)")?;
                select.push(s.to_ascii_uppercase());
            }
        } else if cur.eat_ident_eq("IF") {
            while !cur.is_eof() && !matches!(cur.peek().map(|t| &t.kind), Some(TokenKind::Slash)) {
                if cur.eat_ident_eq("COMMANDS") {
                    let _ = cur.eat_kind(&TokenKind::Eq);
                    let in_brackets = cur.eat_kind(&TokenKind::LBracket);
                    while !cur.is_eof() {
                        if in_brackets && cur.eat_kind(&TokenKind::RBracket) {
                            break;
                        }
                        if !in_brackets
                            && matches!(cur.peek().map(|t| &t.kind), Some(TokenKind::Slash))
                        {
                            break;
                        }
                        if cur.eat_kind(&TokenKind::Comma) {
                            continue;
                        }
                        let c = cur.expect_string_or_ident("command filter")?;
                        commands.push(c);
                    }
                } else {
                    let _ = cur.next();
                }
            }
        } else if cur.eat_ident_eq("DESTINATION") {
            while !cur.is_eof() && !matches!(cur.peek().map(|t| &t.kind), Some(TokenKind::Slash)) {
                if cur.eat_ident_eq("FORMAT") {
                    let _ = cur.eat_kind(&TokenKind::Eq);
                    let f_str = cur.expect_string_or_ident("OMS format")?;
                    format = ExportFormat::from_keyword(&f_str).ok_or_else(|| {
                        cur.err(
                            "SYNTAX_INVALID_OMS_FORMAT",
                            format!("Unsupported OMS destination format '{f_str}'"),
                            Some("Use HTML, DOCX, XLSX, PDF, LATEX, MD, TXT, or JSON.".into()),
                        )
                    })?;
                } else if cur.eat_ident_eq("OUTFILE") {
                    let _ = cur.eat_kind(&TokenKind::Eq);
                    outfile = cur.expect_string("OMS OUTFILE path")?;
                } else if cur.eat_ident_eq("VIEWER") {
                    let _ = cur.eat_kind(&TokenKind::Eq);
                    let v = cur.expect_ident("YES or NO")?;
                    viewer = !v.eq_ignore_ascii_case("NO") && !v.eq_ignore_ascii_case("OFF");
                } else {
                    let _ = cur.next();
                }
            }
        } else if cur.eat_ident_eq("VIEWER") {
            let _ = cur.eat_kind(&TokenKind::Eq);
            let v = cur.expect_ident("YES or NO")?;
            viewer = !v.eq_ignore_ascii_case("NO") && !v.eq_ignore_ascii_case("OFF");
        } else {
            let _ = cur.next();
        }
    }

    if outfile.is_empty() {
        return Err(cur.err(
            "SYNTAX_OMS_MISSING_OUTFILE",
            "OMS /DESTINATION requires OUTFILE='path'",
            None,
        ));
    }

    Ok(Statement {
        span,
        command_name: "OMS".into(),
        node: CommandNode::Oms {
            select,
            commands,
            format,
            outfile,
            viewer,
        },
    })
}

// ---------------------------------------------------------------------------
// Generic Statistical Procedure Command Parser (Stage 8-11 Bridge)
// ---------------------------------------------------------------------------

fn parse_generic_procedure(
    cur: &mut Cursor<'_>,
    raw_command: &str,
    procedure_id: &str,
    span: SourceSpan,
) -> Result<Statement, Box<SyntaxDiagnostic>> {
    let mut params = ProcedureParams::new();
    let mut positional: Vec<String> = Vec::new();

    // Parse leading positional tokens or `KEY=val...` before the first `/SUBCOMMAND`.
    while !cur.is_eof() && !matches!(cur.peek().map(|t| &t.kind), Some(TokenKind::Slash)) {
        if matches!(
            (cur.peek().map(|t| &t.kind), cur.peek_at(1).map(|t| &t.kind)),
            (Some(TokenKind::Ident(_)), Some(TokenKind::Eq))
        ) {
            let key = cur.expect_ident("parameter")?.to_ascii_lowercase();
            let _ = cur.eat_kind(&TokenKind::Eq);
            let vals = collect_subcommand_values(cur);
            params.insert(key, collapse_param_values(vals));
        } else if let Some(tok) = cur.next() {
            positional.push(token_to_param_string(tok));
        }
    }
    if !positional.is_empty() {
        params.insert("variables", ParamValue::StringList(positional));
    }

    // Parse `/SUBCOMMAND [= val1 val2 ...]`
    while !cur.is_eof() {
        let _ = cur.eat_kind(&TokenKind::Slash);
        if cur.is_eof() {
            break;
        }
        let mut sub = cur.expect_ident("subcommand name")?.to_ascii_lowercase();
        while cur.eat_kind(&TokenKind::Minus) {
            if let Ok(part) = cur.expect_ident("subcommand suffix") {
                sub.push('-');
                sub.push_str(&part.to_ascii_lowercase());
            }
        }
        let _ = cur.eat_kind(&TokenKind::Eq);
        let vals = collect_subcommand_values(cur);
        if vals.is_empty() {
            params.insert(sub, ParamValue::Bool(true));
        } else {
            params.insert(sub, collapse_param_values(vals));
        }
    }

    let resolved_id = normalize_procedure_params(raw_command, procedure_id, &mut params);

    Ok(Statement {
        span,
        command_name: raw_command.to_string(),
        node: CommandNode::Procedure {
            raw_command: raw_command.to_string(),
            procedure_id: resolved_id,
            params,
        },
    })
}

fn param_to_vec(val: Option<&ParamValue>) -> Vec<String> {
    match val {
        Some(ParamValue::StringList(list)) => list.clone(),
        Some(ParamValue::String(s)) => vec![s.clone()],
        Some(ParamValue::Int(i)) => vec![i.to_string()],
        Some(ParamValue::Float(f)) => vec![f.to_string()],
        _ => Vec::new(),
    }
}

fn ensure_string_list(params: &mut ProcedureParams, key: &str) {
    if let Some(v) = params.get(key).cloned() {
        if !matches!(v, ParamValue::StringList(_)) {
            let list = param_to_vec(Some(&v));
            if !list.is_empty() {
                params.insert(key, ParamValue::StringList(list));
            }
        }
    }
}

fn split_by_keyword(tokens: &[String], kw: &str) -> (Vec<String>, Vec<String>) {
    if let Some(pos) = tokens.iter().position(|t| t.eq_ignore_ascii_case(kw)) {
        (tokens[..pos].to_vec(), tokens[(pos + 1)..].to_vec())
    } else {
        (tokens.to_vec(), Vec::new())
    }
}

fn strip_parens(tokens: &[String]) -> (Option<String>, Vec<String>) {
    let mut name: Option<String> = None;
    let mut inside: Vec<String> = Vec::new();
    let mut in_p = false;
    for t in tokens {
        if t == "(" {
            in_p = true;
            continue;
        }
        if t == ")" {
            in_p = false;
            continue;
        }
        if in_p {
            inside.push(t.clone());
        } else if name.is_none() {
            name = Some(t.clone());
        }
    }
    (name, inside)
}

/// Normalizes classic SPSS procedure syntax subcommands into canonical `stat-base`
/// procedure IDs and typed [`ProcedureParams`].
fn normalize_procedure_params(
    raw_command: &str,
    default_id: &str,
    params: &mut ProcedureParams,
) -> String {
    let mut resolved = default_id.to_string();

    match raw_command {
        "FREQUENCIES" => {
            ensure_string_list(params, "variables");
            if params.get("barchart").is_some() {
                params.insert("chart_type", ParamValue::String("bar".into()));
            } else if params.get("piechart").is_some() {
                params.insert("chart_type", ParamValue::String("pie".into()));
            } else if params.get("histogram").is_some() {
                params.insert("chart_type", ParamValue::String("histogram".into()));
            }
            if params.get("ntiles").is_some() || params.get("quartiles").is_some() {
                params.insert("quartiles", ParamValue::Bool(true));
            }
        }
        "DESCRIPTIVES" => {
            ensure_string_list(params, "variables");
            if params.get("save").is_some() {
                params.insert("save_z_scores", ParamValue::Bool(true));
            }
        }
        "EXAMINE" => {
            let raw_vars = param_to_vec(params.get("variables"));
            if !raw_vars.is_empty() && params.get("dependent_vars").is_none() {
                let (deps, facs) = split_by_keyword(&raw_vars, "BY");
                if !deps.is_empty() {
                    params.insert("dependent_vars", ParamValue::StringList(deps));
                }
                if !facs.is_empty() {
                    params.insert("factor_vars", ParamValue::StringList(facs));
                }
            }
            ensure_string_list(params, "dependent_vars");
            ensure_string_list(params, "factor_vars");
            let plot_toks = param_to_vec(params.get("plot"));
            if plot_toks.iter().any(|t| t.eq_ignore_ascii_case("BOXPLOT")) {
                params.insert("boxplot", ParamValue::Bool(true));
            }
            if plot_toks.iter().any(|t| t.eq_ignore_ascii_case("NPPLOT")) {
                params.insert("normality_tests", ParamValue::Bool(true));
                params.insert("qq_plot", ParamValue::Bool(true));
            }
        }
        "CROSSTABS" => {
            let tbl_toks = param_to_vec(params.get("tables"));
            if !tbl_toks.is_empty() && params.get("row_vars").is_none() {
                let parts: Vec<Vec<String>> = tbl_toks
                    .split(|t| t.eq_ignore_ascii_case("BY"))
                    .map(|s| s.to_vec())
                    .collect();
                if let Some(r) = parts.first().filter(|v| !v.is_empty()) {
                    params.insert("row_vars", ParamValue::StringList(r.clone()));
                }
                if let Some(c) = parts.get(1).filter(|v| !v.is_empty()) {
                    params.insert("col_vars", ParamValue::StringList(c.clone()));
                }
                if let Some(l) = parts.get(2).filter(|v| !v.is_empty()) {
                    params.insert("layer_vars", ParamValue::StringList(l.clone()));
                }
            }
            ensure_string_list(params, "row_vars");
            ensure_string_list(params, "col_vars");
            ensure_string_list(params, "layer_vars");
            let stats = param_to_vec(params.get("statistics"));
            for s in stats {
                match s.to_ascii_uppercase().as_str() {
                    "CHISQ" => {
                        params.insert("chi_square", ParamValue::Bool(true));
                    }
                    "PHI" | "CC" | "GAMMA" | "BTAU" | "CTAU" => {
                        params.insert("symmetric_measures", ParamValue::Bool(true));
                    }
                    "D" | "ETA" => {
                        params.insert("directional_measures", ParamValue::Bool(true));
                    }
                    "KAPPA" => {
                        params.insert("kappa", ParamValue::Bool(true));
                    }
                    "RISK" => {
                        params.insert("risk", ParamValue::Bool(true));
                    }
                    _ => {}
                }
            }
            let cells = param_to_vec(params.get("cells"));
            for c in cells {
                match c.to_ascii_uppercase().as_str() {
                    "EXPECTED" => {
                        params.insert("show_expected", ParamValue::Bool(true));
                    }
                    "ROW" => {
                        params.insert("show_row_pct", ParamValue::Bool(true));
                    }
                    "COLUMN" | "COL" => {
                        params.insert("show_col_pct", ParamValue::Bool(true));
                    }
                    "TOTAL" => {
                        params.insert("show_total_pct", ParamValue::Bool(true));
                    }
                    "RESID" | "SRESID" | "ASRESID" => {
                        params.insert("show_residuals", ParamValue::Bool(true));
                    }
                    _ => {}
                }
            }
        }
        "MEANS" => {
            let tbl_toks = param_to_vec(params.get("tables"));
            if !tbl_toks.is_empty() && params.get("dependent_vars").is_none() {
                let (deps, inds) = split_by_keyword(&tbl_toks, "BY");
                if !deps.is_empty() {
                    params.insert("dependent_vars", ParamValue::StringList(deps));
                }
                if !inds.is_empty() {
                    params.insert("independent_vars", ParamValue::StringList(inds));
                }
            }
            ensure_string_list(params, "dependent_vars");
            ensure_string_list(params, "independent_vars");
        }
        "T-TEST" => {
            if params.get("groups").is_some() {
                resolved = "base.independent_t".into();
                let grp_toks = param_to_vec(params.get("groups"));
                let (gvar, vals) = strip_parens(&grp_toks);
                if let Some(gv) = gvar {
                    params.insert("grouping_var", ParamValue::String(gv));
                }
                if vals.len() >= 2 {
                    params.insert("group1", ParamValue::String(vals[0].clone()));
                    params.insert("group2", ParamValue::String(vals[1].clone()));
                } else if vals.len() == 1 {
                    if let Ok(cp) = vals[0].parse::<f64>() {
                        params.insert("cut_point", ParamValue::Float(cp));
                    }
                }
                if params.get("test_vars").is_none() {
                    let vs = param_to_vec(params.get("variables"));
                    if !vs.is_empty() {
                        params.insert("test_vars", ParamValue::StringList(vs));
                    }
                }
                ensure_string_list(params, "test_vars");
            } else if params.get("pairs").is_some() {
                resolved = "base.paired_t".into();
                let p_toks = param_to_vec(params.get("pairs"));
                let (left, right) = split_by_keyword(&p_toks, "WITH");
                if !right.is_empty() {
                    let mut paired = Vec::new();
                    for (a, b) in left.iter().zip(&right) {
                        paired.push(a.clone());
                        paired.push(b.clone());
                    }
                    params.insert("pairs", ParamValue::StringList(paired));
                } else {
                    ensure_string_list(params, "pairs");
                }
            } else {
                resolved = "base.one_sample_t".into();
                if let Some(tv) = params.get_f64("testval") {
                    params.insert("test_value", ParamValue::Float(tv));
                }
                ensure_string_list(params, "variables");
            }
        }
        "ONEWAY" => {
            let raw_vars = param_to_vec(params.get("variables"));
            if !raw_vars.is_empty() && params.get("dependent_vars").is_none() {
                let (deps, facs) = split_by_keyword(&raw_vars, "BY");
                if !deps.is_empty() {
                    params.insert("dependent_vars", ParamValue::StringList(deps));
                }
                if let Some(f) = facs.first() {
                    params.insert("factor_var", ParamValue::String(f.clone()));
                }
            }
            ensure_string_list(params, "dependent_vars");
            let stats = param_to_vec(params.get("statistics"));
            for s in stats {
                match s.to_ascii_uppercase().as_str() {
                    "DESCRIPTIVES" => {
                        params.insert("descriptives", ParamValue::Bool(true));
                    }
                    "HOMOGENEITY" => {
                        params.insert("homogeneity", ParamValue::Bool(true));
                    }
                    "WELCH" => {
                        params.insert("welch", ParamValue::Bool(true));
                    }
                    "BROWNFORSYTHE" => {
                        params.insert("brown_forsythe", ParamValue::Bool(true));
                    }
                    "EFFECTS" => {
                        params.insert("effect_sizes", ParamValue::Bool(true));
                    }
                    _ => {}
                }
            }
            if params.get("posthoc").is_some() && params.get("post_hoc").is_none() {
                let mapped: Vec<String> = param_to_vec(params.get("posthoc"))
                    .into_iter()
                    .filter_map(|t| match t.to_ascii_uppercase().as_str() {
                        "TUKEY" => Some("tukey".into()),
                        "BONFERRONI" => Some("bonferroni".into()),
                        "SIDAK" => Some("sidak".into()),
                        "SCHEFFE" => Some("scheffe".into()),
                        "LSD" => Some("lsd".into()),
                        "GABRIEL" => Some("gabriel".into()),
                        "GT2" | "HOCHBERG" => Some("hochberg".into()),
                        "SNK" => Some("snk".into()),
                        "DUNCAN" => Some("duncan".into()),
                        "DUNNETT" => Some("dunnett".into()),
                        "GH" | "GAMES_HOWELL" => Some("games_howell".into()),
                        "T2" | "TAMHANE" => Some("tamhane".into()),
                        "T3" | "DUNNETT_T3" => Some("dunnett_t3".into()),
                        "C" | "DUNNETT_C" => Some("dunnett_c".into()),
                        _ => None,
                    })
                    .collect();
                if !mapped.is_empty() {
                    params.insert("post_hoc", ParamValue::StringList(mapped));
                }
            }
            if params.get("plot").is_some() {
                params.insert("means_plot", ParamValue::Bool(true));
            }
        }
        "CORRELATIONS" | "CORR" => {
            ensure_string_list(params, "variables");
            if params.get("pearson").is_none() {
                params.insert("pearson", ParamValue::Bool(true));
            }
        }
        "NONPAR CORR" => {
            ensure_string_list(params, "variables");
            params.insert("pearson", ParamValue::Bool(false));
            let print_toks = param_to_vec(params.get("print"));
            if print_toks.iter().any(|t| t.eq_ignore_ascii_case("KENDALL")) {
                params.insert("kendall", ParamValue::Bool(true));
            }
            if print_toks
                .iter()
                .any(|t| t.eq_ignore_ascii_case("SPEARMAN"))
                || params.get("kendall").is_none()
            {
                params.insert("spearman", ParamValue::Bool(true));
            }
        }
        "PARTIAL CORR" => {
            let raw_vars = param_to_vec(params.get("variables"));
            let (vs, ctrls) = split_by_keyword(&raw_vars, "BY");
            if !ctrls.is_empty() {
                params.insert("variables", ParamValue::StringList(vs));
                params.insert("control_vars", ParamValue::StringList(ctrls));
            } else {
                ensure_string_list(params, "variables");
                ensure_string_list(params, "control_vars");
            }
        }
        "PROXIMITIES" | "ALSCAL" | "PROXSCAL" | "MDS" | "PPLOT" => {
            ensure_string_list(params, "variables");
        }
        "RELIABILITY" => {
            if params.get("items").is_none() {
                let vs = param_to_vec(params.get("variables"));
                if !vs.is_empty() {
                    params.insert("items", ParamValue::StringList(vs));
                }
            }
            ensure_string_list(params, "items");
            if let Some(m) = params.get_string("model").map(str::to_ascii_lowercase) {
                let mapped = match m.as_str() {
                    "split" | "split_half" => "split_half",
                    "guttman" => "guttman",
                    "parallel" => "parallel",
                    "strictparallel" | "strict_parallel" => "strict_parallel",
                    _ => "alpha",
                };
                params.insert("model", ParamValue::String(mapped.into()));
            }
            if params.get("icc").is_some() {
                params.insert("icc", ParamValue::Bool(true));
            }
        }
        "NPAR TESTS" => {
            if let Some(v) = params
                .get("m-w")
                .or_else(|| params.get("mann_whitney"))
                .cloned()
            {
                resolved = "base.npar_independent".into();
                params.insert("test", ParamValue::String("mann_whitney".into()));
                let toks = param_to_vec(Some(&v));
                let (tvs, grp) = split_by_keyword(&toks, "BY");
                params.insert("test_vars", ParamValue::StringList(tvs));
                if let (Some(gv), _) = strip_parens(&grp) {
                    params.insert("grouping_var", ParamValue::String(gv));
                }
            } else if let Some(v) = params
                .get("k-w")
                .or_else(|| params.get("kruskal_wallis"))
                .cloned()
            {
                resolved = "base.npar_independent".into();
                params.insert("test", ParamValue::String("kruskal_wallis".into()));
                let toks = param_to_vec(Some(&v));
                let (tvs, grp) = split_by_keyword(&toks, "BY");
                params.insert("test_vars", ParamValue::StringList(tvs));
                if let (Some(gv), _) = strip_parens(&grp) {
                    params.insert("grouping_var", ParamValue::String(gv));
                }
            } else if let Some(v) = params.get("wilcoxon").cloned() {
                resolved = "base.npar_related".into();
                params.insert("test", ParamValue::String("wilcoxon".into()));
                let toks = param_to_vec(Some(&v));
                let (l, r) = split_by_keyword(&toks, "WITH");
                let mut vs = l;
                vs.extend(r);
                params.insert("variables", ParamValue::StringList(vs));
            } else if let Some(v) = params.get("friedman").cloned() {
                resolved = "base.npar_related".into();
                params.insert("test", ParamValue::String("friedman".into()));
                params.insert("variables", ParamValue::StringList(param_to_vec(Some(&v))));
            } else if let Some(v) = params.get("chisquare").cloned() {
                resolved = "base.npar_one_sample".into();
                params.insert("test", ParamValue::String("chi_square".into()));
                params.insert("variables", ParamValue::StringList(param_to_vec(Some(&v))));
            } else if let Some(v) = params.get("binomial").cloned() {
                resolved = "base.npar_one_sample".into();
                params.insert("test", ParamValue::String("binomial".into()));
                params.insert("variables", ParamValue::StringList(param_to_vec(Some(&v))));
            }
        }
        "MULT RESPONSE" => {
            if let Some(t) = params.get("tables").cloned() {
                resolved = "base.mr_crosstabs".into();
                let toks = param_to_vec(Some(&t));
                let (r, c) = split_by_keyword(&toks, "BY");
                if let Some(rv) = r.first() {
                    params.insert("row_ref", ParamValue::String(rv.clone()));
                }
                if let Some(cv) = c.first() {
                    params.insert("col_ref", ParamValue::String(cv.clone()));
                }
            } else if let Some(f) = params.get("frequencies").cloned() {
                resolved = "base.mr_frequencies".into();
                params.insert("sets", ParamValue::StringList(param_to_vec(Some(&f))));
            }
        }
        // --- Stage 9: stat-glm ---
        "REGRESSION" => {
            if params.get("dependent_var").is_none() {
                if let Some(d) = params.get_string("dependent").map(str::to_string) {
                    params.insert("dependent_var", ParamValue::String(d));
                }
            }
            if params.get("independent_vars").is_none() {
                let mut preds = Vec::new();
                let method_toks = param_to_vec(params.get("method"));
                if method_toks.len() >= 2 {
                    let m = method_toks[0].to_ascii_lowercase();
                    if matches!(
                        m.as_str(),
                        "enter" | "stepwise" | "forward" | "backward" | "remove"
                    ) {
                        params.insert("method", ParamValue::String(m));
                        preds = method_toks[1..].to_vec();
                    }
                }
                if preds.is_empty() {
                    for k in ["enter", "stepwise", "forward", "backward", "remove"] {
                        let vs = param_to_vec(params.get(k));
                        if !vs.is_empty() {
                            params.insert("method", ParamValue::String(k.into()));
                            preds = vs;
                            break;
                        }
                    }
                }
                if preds.is_empty() {
                    let raw = param_to_vec(params.get("variables"));
                    if !raw.is_empty()
                        && params.get("dependent").is_none()
                        && params.get("dependent_var").is_none()
                    {
                        params.insert("dependent_var", ParamValue::String(raw[0].clone()));
                        if raw.len() > 1 {
                            preds = raw[1..].to_vec();
                        }
                    } else if raw.len() > 1 {
                        let dep = params.get_string("dependent_var").unwrap_or("");
                        preds = raw
                            .into_iter()
                            .filter(|v| !v.eq_ignore_ascii_case(dep))
                            .collect();
                    }
                }
                if !preds.is_empty() {
                    params.insert("independent_vars", ParamValue::StringList(preds));
                }
            }
            ensure_string_list(params, "independent_vars");
            for t in param_to_vec(params.get("save")) {
                match t.to_ascii_uppercase().as_str() {
                    "PRED" => {
                        params.insert("save_predicted", ParamValue::Bool(true));
                    }
                    "ZPRED" => {
                        params.insert("save_zpred", ParamValue::Bool(true));
                    }
                    "RESID" => {
                        params.insert("save_residuals", ParamValue::Bool(true));
                    }
                    "ZRESID" => {
                        params.insert("save_zresid", ParamValue::Bool(true));
                    }
                    "SRESID" => {
                        params.insert("save_sresid", ParamValue::Bool(true));
                    }
                    "DRESID" => {
                        params.insert("save_dresid", ParamValue::Bool(true));
                    }
                    "MAHAL" => {
                        params.insert("save_mahalanobis", ParamValue::Bool(true));
                    }
                    "COOK" => {
                        params.insert("save_cooks", ParamValue::Bool(true));
                    }
                    "LEVER" => {
                        params.insert("save_leverage", ParamValue::Bool(true));
                    }
                    _ => {}
                }
            }
            for t in param_to_vec(params.get("statistics")) {
                match t.to_ascii_uppercase().as_str() {
                    "COLLIN" => {
                        params.insert("collinearity", ParamValue::Bool(true));
                        params.insert("collinearity_diagnostics", ParamValue::Bool(true));
                    }
                    "HETERO" | "BREUSCH" => {
                        params.insert("heteroskedasticity", ParamValue::Bool(true));
                    }
                    "CASEWISE" => {
                        params.insert("casewise", ParamValue::Bool(true));
                    }
                    _ => {}
                }
            }
            for t in param_to_vec(params.get("residuals")) {
                if t.eq_ignore_ascii_case("DURBIN") {
                    params.insert("durbin_watson", ParamValue::Bool(true));
                }
            }
            if params.get("scatterplot").is_some() {
                params.insert("plots", ParamValue::Bool(true));
            }
        }
        "CURVEFIT" => {
            let raw = param_to_vec(params.get("variables"));
            if !raw.is_empty() && params.get("dependent_var").is_none() {
                let (deps, inds) = split_by_keyword(&raw, "WITH");
                if let Some(d) = deps.first() {
                    params.insert("dependent_var", ParamValue::String(d.clone()));
                }
                if let Some(x) = inds.first() {
                    params.insert("independent_var", ParamValue::String(x.clone()));
                }
            }
            if let Some(m) = params.get("model").cloned() {
                let lower: Vec<String> = param_to_vec(Some(&m))
                    .into_iter()
                    .map(|s| s.to_ascii_lowercase())
                    .collect();
                if !lower.is_empty() {
                    params.insert("models", ParamValue::StringList(lower));
                }
            }
            if params.get("save").is_some() {
                params.insert("save_predicted", ParamValue::Bool(true));
            }
        }
        "PLS" => {
            let raw = param_to_vec(params.get("variables"));
            if !raw.is_empty() && params.get("dependent_vars").is_none() {
                let (deps, inds) = split_by_keyword(&raw, "WITH");
                if !deps.is_empty() {
                    params.insert("dependent_vars", ParamValue::StringList(deps));
                }
                if !inds.is_empty() {
                    params.insert("independent_vars", ParamValue::StringList(inds));
                }
            }
            ensure_string_list(params, "dependent_vars");
            ensure_string_list(params, "independent_vars");
        }
        "LOGISTIC REGRESSION" => {
            let mut raw = param_to_vec(params.get("variables"));
            if raw
                .first()
                .is_some_and(|t| t.eq_ignore_ascii_case("VARIABLES"))
            {
                raw.remove(0);
            }
            if !raw.is_empty() && params.get("dependent_var").is_none() {
                let (deps, covs) = split_by_keyword(&raw, "WITH");
                if let Some(d) = deps.first() {
                    params.insert("dependent_var", ParamValue::String(d.clone()));
                }
                if !covs.is_empty() {
                    params.insert("covariates", ParamValue::StringList(covs));
                }
            }
            if params.get("covariates").is_none() {
                let method_toks = param_to_vec(params.get("method"));
                if method_toks.len() >= 2
                    && matches!(
                        method_toks[0].to_ascii_lowercase().as_str(),
                        "enter" | "fstep" | "bstep" | "forward" | "backward"
                    )
                {
                    params.insert(
                        "covariates",
                        ParamValue::StringList(method_toks[1..].to_vec()),
                    );
                }
            }
            ensure_string_list(params, "covariates");
            ensure_string_list(params, "factors");
            for t in param_to_vec(params.get("save")) {
                match t.to_ascii_uppercase().as_str() {
                    "PRED" | "PROB" => {
                        params.insert("save_prob", ParamValue::Bool(true));
                    }
                    "PGROUP" | "GROUP" => {
                        params.insert("save_group", ParamValue::Bool(true));
                    }
                    _ => {}
                }
            }
        }
        "NOMREG" | "PLUM" => {
            let raw = param_to_vec(params.get("variables"));
            if !raw.is_empty() && params.get("dependent_var").is_none() {
                let (deps, rest) = split_by_keyword(&raw, "WITH");
                if let Some(d) = deps.first() {
                    params.insert("dependent_var", ParamValue::String(d.clone()));
                }
                if !rest.is_empty() {
                    params.insert("covariates", ParamValue::StringList(rest));
                }
            }
            ensure_string_list(params, "covariates");
        }
        "PROBIT" => {
            let raw = param_to_vec(params.get("variables"));
            if !raw.is_empty() && params.get("response_var").is_none() {
                let (lhs, rhs) = split_by_keyword(&raw, "WITH");
                if let Some(r) = lhs.first() {
                    params.insert("response_var", ParamValue::String(r.clone()));
                }
                if let Some(tot) = rhs.first() {
                    params.insert("total_var", ParamValue::String(tot.clone()));
                }
                if let Some(dose) = rhs.get(1) {
                    params.insert("dose_var", ParamValue::String(dose.clone()));
                }
            }
        }
        "UNIANOVA" | "GLM" | "VARCOMP" => {
            let raw = param_to_vec(params.get("variables"));
            if !raw.is_empty() {
                let (lhs, facs, covs) = if raw.iter().any(|t| t.eq_ignore_ascii_case("BY")) {
                    let (l, rest) = split_by_keyword(&raw, "BY");
                    let (f, c) = split_by_keyword(&rest, "WITH");
                    (l, f, c)
                } else {
                    let (l, c) = split_by_keyword(&raw, "WITH");
                    (l, Vec::new(), c)
                };
                if raw_command == "GLM" {
                    if params.get("wsfactor").is_some() {
                        resolved = "glm.repeated_measures".into();
                        let ws = param_to_vec(params.get("wsfactor"));
                        if let Some(wname) = ws.first() {
                            params.insert("within_factor_name", ParamValue::String(wname.clone()));
                        }
                        if params.get("within_variables").is_none() && !lhs.is_empty() {
                            params.insert("within_variables", ParamValue::StringList(lhs.clone()));
                        }
                    } else if lhs.len() >= 2 {
                        resolved = "glm.multivariate".into();
                        if params.get("dependent_vars").is_none() {
                            params.insert("dependent_vars", ParamValue::StringList(lhs.clone()));
                        }
                        if !facs.is_empty() && params.get("fixed_factors").is_none() {
                            params.insert("fixed_factors", ParamValue::StringList(facs.clone()));
                        }
                    } else if let Some(d) = lhs.first() {
                        if params.get("dependent_var").is_none() {
                            params.insert("dependent_var", ParamValue::String(d.clone()));
                        }
                        if !facs.is_empty() && params.get("fixed_factors").is_none() {
                            params.insert("fixed_factors", ParamValue::StringList(facs.clone()));
                        }
                        if !covs.is_empty() && params.get("covariates").is_none() {
                            params.insert("covariates", ParamValue::StringList(covs.clone()));
                        }
                    }
                } else if raw_command == "VARCOMP" {
                    if let Some(d) = lhs.first() {
                        if params.get("dependent_var").is_none() {
                            params.insert("dependent_var", ParamValue::String(d.clone()));
                        }
                    }
                    if let Some(rf) = facs.first() {
                        if params.get("random_factor").is_none() {
                            params.insert("random_factor", ParamValue::String(rf.clone()));
                        }
                    }
                } else {
                    if let Some(d) = lhs.first() {
                        if params.get("dependent_var").is_none() {
                            params.insert("dependent_var", ParamValue::String(d.clone()));
                        }
                    }
                    if !facs.is_empty() && params.get("fixed_factors").is_none() {
                        params.insert("fixed_factors", ParamValue::StringList(facs.clone()));
                    }
                    if !covs.is_empty() && params.get("covariates").is_none() {
                        params.insert("covariates", ParamValue::StringList(covs.clone()));
                    }
                }
            }
            if let Some(method_val) = params.get("method").cloned() {
                let txt = param_to_vec(Some(&method_val))
                    .join(" ")
                    .to_ascii_uppercase();
                if txt.contains("SSTYPE") {
                    if txt.contains('1') {
                        params.insert("ss_type", ParamValue::String("type_i".into()));
                    } else if txt.contains('2') {
                        params.insert("ss_type", ParamValue::String("type_ii".into()));
                    } else if txt.contains('4') {
                        params.insert("ss_type", ParamValue::String("type_iv".into()));
                    } else {
                        params.insert("ss_type", ParamValue::String("type_iii".into()));
                    }
                }
            }
            ensure_string_list(params, "fixed_factors");
            ensure_string_list(params, "covariates");
        }
        "GENLIN" => {
            if params.get("repeated").is_some() {
                resolved = "glm.gee".into();
                let rep = param_to_vec(params.get("repeated"));
                if let Some(s) = rep.first().filter(|t| !t.eq_ignore_ascii_case("SUBJECT")) {
                    params.insert("subject_var", ParamValue::String(s.clone()));
                } else if let Some(s) = rep.get(1) {
                    params.insert("subject_var", ParamValue::String(s.clone()));
                }
            }
            let raw = param_to_vec(params.get("variables"));
            if !raw.is_empty() && params.get("dependent_var").is_none() {
                let (lhs, facs, covs) = if raw.iter().any(|t| t.eq_ignore_ascii_case("BY")) {
                    let (l, rest) = split_by_keyword(&raw, "BY");
                    let (f, c) = split_by_keyword(&rest, "WITH");
                    (l, f, c)
                } else {
                    let (l, c) = split_by_keyword(&raw, "WITH");
                    (l, Vec::new(), c)
                };
                if let Some(d) = lhs.first() {
                    params.insert("dependent_var", ParamValue::String(d.clone()));
                }
                if !facs.is_empty() {
                    params.insert("factors", ParamValue::StringList(facs));
                }
                if !covs.is_empty() {
                    params.insert("covariates", ParamValue::StringList(covs));
                }
            }
            ensure_string_list(params, "covariates");
            ensure_string_list(params, "factors");
        }
        "MIXED" | "GENLINMIXED" => {
            let raw = param_to_vec(params.get("variables"));
            if !raw.is_empty() && params.get("dependent_var").is_none() {
                let (lhs, rest) = split_by_keyword(&raw, "WITH");
                if let Some(d) = lhs.first() {
                    params.insert("dependent_var", ParamValue::String(d.clone()));
                }
                if !rest.is_empty() {
                    params.insert("fixed_covariates", ParamValue::StringList(rest));
                }
            }
            if params.get("subject_var").is_none() {
                if let Some(subj) = params.get_string("subject").map(str::to_string) {
                    params.insert("subject_var", ParamValue::String(subj));
                }
            }
            ensure_string_list(params, "fixed_covariates");
        }
        "WLS" => {
            let raw = param_to_vec(params.get("variables"));
            if !raw.is_empty() && params.get("dependent_var").is_none() {
                let (deps, preds) = split_by_keyword(&raw, "WITH");
                if let Some(d) = deps.first() {
                    params.insert("dependent_var", ParamValue::String(d.clone()));
                }
                if !preds.is_empty() {
                    params.insert("independent_vars", ParamValue::StringList(preds));
                }
            }
            if params.get("weight_source_var").is_none() {
                if let Some(s) = params.get_string("source").map(str::to_string) {
                    params.insert("weight_source_var", ParamValue::String(s));
                }
            }
            ensure_string_list(params, "independent_vars");
        }
        "2SLS" => {
            let raw = param_to_vec(params.get("variables"));
            if !raw.is_empty() && params.get("dependent_var").is_none() {
                let (deps, exps) = split_by_keyword(&raw, "WITH");
                if let Some(d) = deps.first() {
                    params.insert("dependent_var", ParamValue::String(d.clone()));
                }
                if !exps.is_empty() {
                    params.insert("explanatory_vars", ParamValue::StringList(exps));
                }
            }
            if params.get("instrumental_vars").is_none() {
                let insts = param_to_vec(params.get("instruments"));
                if !insts.is_empty() {
                    params.insert("instrumental_vars", ParamValue::StringList(insts));
                }
            }
            ensure_string_list(params, "explanatory_vars");
            ensure_string_list(params, "instrumental_vars");
        }
        "QUANTILE REGRESSION" => {
            let raw = param_to_vec(params.get("variables"));
            if !raw.is_empty() && params.get("dependent_var").is_none() {
                let (deps, preds) = split_by_keyword(&raw, "WITH");
                if let Some(d) = deps.first() {
                    params.insert("dependent_var", ParamValue::String(d.clone()));
                }
                if !preds.is_empty() {
                    params.insert("independent_vars", ParamValue::StringList(preds));
                }
            }
            ensure_string_list(params, "independent_vars");
        }
        // Stage 10: stat-ml procedures
        "FACTOR" => {
            ensure_string_list(params, "variables");
            if let Some(ext) = params
                .get_string("extraction")
                .map(|s| s.to_ascii_lowercase())
            {
                let mapped = match ext.as_str() {
                    "pc" | "pca" => "pca",
                    "paf" => "paf",
                    "uls" => "uls",
                    "gls" => "gls",
                    "ml" => "ml",
                    other => other,
                };
                params.insert("extraction", ParamValue::String(mapped.to_string()));
            }
            if let Some(rot) = params
                .get_string("rotation")
                .map(|s| s.to_ascii_lowercase())
            {
                let mapped = match rot.as_str() {
                    "oblimin" | "direct_oblimin" => "direct_oblimin",
                    "norotate" | "none" => "none",
                    other => other,
                };
                params.insert("rotation", ParamValue::String(mapped.to_string()));
            }
            if let Some(sv) = params.get("save") {
                if !matches!(sv, ParamValue::Bool(false)) {
                    params.insert("save_scores", ParamValue::Bool(true));
                }
            }
            let crit = param_to_vec(params.get("criteria"));
            for (i, tok) in crit.iter().enumerate() {
                if tok.eq_ignore_ascii_case("FACTORS") {
                    let (_, inside) = strip_parens(&crit[i..]);
                    if let Some(k) = inside.first().and_then(|s| s.parse::<i64>().ok()) {
                        params.insert("extraction_criterion", ParamValue::String("fixed".into()));
                        params.insert("n_factors", ParamValue::Int(k));
                    }
                } else if tok.eq_ignore_ascii_case("MINEIGEN") {
                    let (_, inside) = strip_parens(&crit[i..]);
                    if let Some(v) = inside.first().and_then(|s| s.parse::<f64>().ok()) {
                        params.insert("eigenvalue_cutoff", ParamValue::Float(v));
                    }
                }
            }
        }
        "CORRESPONDENCE" => {
            let tbl = param_to_vec(params.get("table"));
            if !tbl.is_empty() && params.get("row_var").is_none() {
                let (lhs, rhs) = split_by_keyword(&tbl, "BY");
                if let (Some(r), Some(c)) = (lhs.first(), rhs.first()) {
                    params.insert("row_var", ParamValue::String(r.clone()));
                    params.insert("col_var", ParamValue::String(c.clone()));
                }
            }
            ensure_string_list(params, "variables");
            if let Some(d) = params.get_i64("dimension") {
                params.insert("n_dimensions", ParamValue::Int(d));
            }
        }
        "CATPCA" => {
            ensure_string_list(params, "variables");
            if let Some(d) = params.get_i64("dimension") {
                params.insert("n_dimensions", ParamValue::Int(d));
            }
        }
        "CATREG" => {
            let raw = param_to_vec(params.get("variables"));
            if !raw.is_empty() && params.get("dependent_var").is_none() {
                let (deps, preds) = split_by_keyword(&raw, "WITH");
                if let Some(d) = deps.first() {
                    params.insert("dependent_var", ParamValue::String(d.clone()));
                }
                if !preds.is_empty() {
                    params.insert("independent_vars", ParamValue::StringList(preds));
                }
            }
            ensure_string_list(params, "independent_vars");
        }
        "TWOSTEP CLUSTER" => {
            if params.get("continuous_vars").is_none() {
                let c = param_to_vec(params.get("continuous"));
                if !c.is_empty() {
                    params.insert("continuous_vars", ParamValue::StringList(c));
                }
            }
            if params.get("categorical_vars").is_none() {
                let c = param_to_vec(params.get("categorical"));
                if !c.is_empty() {
                    params.insert("categorical_vars", ParamValue::StringList(c));
                }
            }
            ensure_string_list(params, "continuous_vars");
            ensure_string_list(params, "categorical_vars");
            ensure_string_list(params, "variables");
            if let Some(d) = params
                .get_string("distance")
                .map(|s| s.to_ascii_lowercase())
            {
                let mapped = if d.contains("euclid") {
                    "euclidean"
                } else {
                    "log_likelihood"
                };
                params.insert("distance", ParamValue::String(mapped.into()));
            }
            let crit = param_to_vec(params.get("criteria"));
            for (i, tok) in crit.iter().enumerate() {
                if tok.eq_ignore_ascii_case("AIC") {
                    params.insert("criterion", ParamValue::String("aic".into()));
                } else if tok.eq_ignore_ascii_case("BIC") {
                    params.insert("criterion", ParamValue::String("bic".into()));
                } else if tok.eq_ignore_ascii_case("FIXED") {
                    let (_, inside) = strip_parens(&crit[i..]);
                    if let Some(k) = inside.first().and_then(|s| s.parse::<i64>().ok()) {
                        params.insert("fixed_clusters", ParamValue::Int(k));
                    }
                }
            }
            if params.get("save").is_some() {
                params.insert("save_cluster_membership", ParamValue::Bool(true));
            }
        }
        "QUICK CLUSTER" => {
            ensure_string_list(params, "variables");
            let crit = param_to_vec(params.get("criteria"));
            for (i, tok) in crit.iter().enumerate() {
                if tok.eq_ignore_ascii_case("CLUSTER") {
                    let (_, inside) = strip_parens(&crit[i..]);
                    if let Some(k) = inside.first().and_then(|s| s.parse::<i64>().ok()) {
                        params.insert("n_clusters", ParamValue::Int(k));
                    }
                } else if tok.eq_ignore_ascii_case("MXITER") {
                    let (_, inside) = strip_parens(&crit[i..]);
                    if let Some(m) = inside.first().and_then(|s| s.parse::<i64>().ok()) {
                        params.insert("max_iter", ParamValue::Int(m));
                    }
                }
            }
            let sv = param_to_vec(params.get("save"));
            for tok in &sv {
                if tok.eq_ignore_ascii_case("CLUSTER") {
                    params.insert("save_cluster_membership", ParamValue::Bool(true));
                } else if tok.eq_ignore_ascii_case("DISTANCE") {
                    params.insert("save_distance", ParamValue::Bool(true));
                }
            }
        }
        "CLUSTER" => {
            ensure_string_list(params, "variables");
            if let Some(m) = params.get_string("method").map(|s| s.to_ascii_lowercase()) {
                let mapped = match m.as_str() {
                    "baverage" | "between_groups" => "between_groups",
                    "waverage" | "within_groups" => "within_groups",
                    "single" | "nearest_neighbor" => "nearest_neighbor",
                    "complete" | "furthest_neighbor" => "furthest_neighbor",
                    "centroid" => "centroid",
                    "median" => "median",
                    "ward" => "ward",
                    other => other,
                };
                params.insert("linkage", ParamValue::String(mapped.into()));
            }
            if let Some(meas) = params.get_string("measure").map(|s| s.to_ascii_lowercase()) {
                let mapped = match meas.as_str() {
                    "seuclid" | "squared_euclidean" => "squared_euclidean",
                    "euclid" | "euclidean" => "euclidean",
                    "block" | "manhattan" => "manhattan",
                    "chebychev" | "chebyshev" => "chebychev",
                    "cosine" => "cosine",
                    "corr" | "pearson" => "pearson_correlation",
                    other => other,
                };
                params.insert("distance", ParamValue::String(mapped.into()));
            }
            let sv = param_to_vec(params.get("save"));
            for (i, tok) in sv.iter().enumerate() {
                if tok.eq_ignore_ascii_case("CLUSTER") {
                    let (_, inside) = strip_parens(&sv[i..]);
                    if inside.len() >= 2 {
                        if let (Ok(lo), Ok(hi)) =
                            (inside[0].parse::<i64>(), inside[1].parse::<i64>())
                        {
                            params.insert("min_clusters", ParamValue::Int(lo));
                            params.insert("max_clusters", ParamValue::Int(hi));
                        }
                    } else if let Some(k) = inside.first().and_then(|s| s.parse::<i64>().ok()) {
                        params.insert("save_n_clusters", ParamValue::Int(k));
                    }
                }
            }
        }
        "DISCRIMINANT" => {
            if params.get("grouping_var").is_none() {
                let g = param_to_vec(params.get("groups"));
                let (name, _) = strip_parens(&g);
                if let Some(gv) = name {
                    params.insert("grouping_var", ParamValue::String(gv));
                }
            }
            if params.get("independent_vars").is_none() {
                let vars = param_to_vec(params.get("variables"));
                if !vars.is_empty() {
                    params.insert("independent_vars", ParamValue::StringList(vars));
                }
            }
            ensure_string_list(params, "independent_vars");
            let cls = param_to_vec(params.get("classify"));
            for tok in &cls {
                if tok.eq_ignore_ascii_case("SEPARATE") {
                    params.insert("covariance_mode", ParamValue::String("separate".into()));
                } else if tok.eq_ignore_ascii_case("LOO") {
                    params.insert("leave_one_out", ParamValue::Bool(true));
                }
            }
            let sv = param_to_vec(params.get("save"));
            for tok in &sv {
                if tok.eq_ignore_ascii_case("CLASS") {
                    params.insert("save_predicted_group", ParamValue::Bool(true));
                } else if tok.eq_ignore_ascii_case("SCORES") {
                    params.insert("save_scores", ParamValue::Bool(true));
                } else if tok.eq_ignore_ascii_case("PROBS") {
                    params.insert("save_probabilities", ParamValue::Bool(true));
                }
            }
        }
        "KNN" => {
            let raw = param_to_vec(params.get("variables"));
            if !raw.is_empty() && params.get("target_var").is_none() {
                let (deps, feats) = split_by_keyword(&raw, "WITH");
                if let Some(d) = deps.first() {
                    params.insert("target_var", ParamValue::String(d.clone()));
                }
                if !feats.is_empty() {
                    params.insert("feature_vars", ParamValue::StringList(feats));
                }
            }
            ensure_string_list(params, "feature_vars");
            let crit = param_to_vec(params.get("criteria"));
            for (i, tok) in crit.iter().enumerate() {
                if tok.eq_ignore_ascii_case("K") {
                    let (_, inside) = strip_parens(&crit[i..]);
                    if let Some(k) = inside.first().and_then(|s| s.parse::<i64>().ok()) {
                        params.insert("k", ParamValue::Int(k));
                    }
                } else if tok.eq_ignore_ascii_case("AUTO") {
                    params.insert("auto_k", ParamValue::Bool(true));
                }
            }
        }
        "ROC" => {
            let raw = param_to_vec(params.get("variables"));
            if !raw.is_empty() && params.get("test_vars").is_none() {
                let (tests, rest) = split_by_keyword(&raw, "BY");
                if !tests.is_empty() {
                    params.insert("test_vars", ParamValue::StringList(tests));
                }
                if !rest.is_empty() {
                    let (st_var, inside) = strip_parens(&rest);
                    if let Some(sv) = st_var {
                        params.insert("state_var", ParamValue::String(sv));
                    }
                    if let Some(v) = inside.first() {
                        params.insert("state_value", ParamValue::String(v.clone()));
                    }
                }
            }
            ensure_string_list(params, "test_vars");
        }
        "TREE" => {
            let raw = param_to_vec(params.get("variables"));
            if !raw.is_empty() && params.get("dependent_var").is_none() {
                let (deps, preds) = split_by_keyword(&raw, "BY");
                if let Some(d) = deps.first() {
                    params.insert("dependent_var", ParamValue::String(d.clone()));
                }
                if !preds.is_empty() {
                    params.insert("independent_vars", ParamValue::StringList(preds));
                }
            }
            ensure_string_list(params, "independent_vars");
            if let Some(m) = params.get_string("method").map(|s| s.to_ascii_lowercase()) {
                params.insert("method", ParamValue::String(m));
            }
            let sv = param_to_vec(params.get("save"));
            for tok in &sv {
                if tok.eq_ignore_ascii_case("NODEID") {
                    params.insert("save_node_id", ParamValue::Bool(true));
                } else if tok.eq_ignore_ascii_case("PREDVAL") {
                    params.insert("save_predicted_value", ParamValue::Bool(true));
                } else if tok.eq_ignore_ascii_case("PREDPROB") {
                    params.insert("save_predicted_prob", ParamValue::Bool(true));
                }
            }
        }
        "MLP" | "RBF" => {
            let raw = param_to_vec(params.get("variables"));
            if !raw.is_empty() && params.get("dependent_var").is_none() {
                let (lhs, covs) = split_by_keyword(&raw, "WITH");
                let (deps, facs) = split_by_keyword(&lhs, "BY");
                if let Some(d) = deps.first() {
                    params.insert("dependent_var", ParamValue::String(d.clone()));
                }
                if !facs.is_empty() {
                    params.insert("factors", ParamValue::StringList(facs));
                }
                if !covs.is_empty() {
                    params.insert("covariates", ParamValue::StringList(covs));
                }
            }
            ensure_string_list(params, "covariates");
            ensure_string_list(params, "factors");
            if let Some(h) = params.get_i64("architecture") {
                if raw_command == "MLP" {
                    params.insert("hidden_units_1", ParamValue::Int(h));
                } else {
                    params.insert("hidden_units", ParamValue::Int(h));
                }
            }
            if params.get("save").is_some() {
                params.insert("save_predicted", ParamValue::Bool(true));
            }
        }
        // Stage 11: stat-addons procedures
        "SURVIVAL" | "KM" => {
            let raw = param_to_vec(params.get("variables"));
            if !raw.is_empty() && params.get("time_var").is_none() {
                let (t_part, f_part) = split_by_keyword(&raw, "BY");
                if let Some(t) = t_part.first() {
                    params.insert("time_var", ParamValue::String(t.clone()));
                }
                if let Some(f) = f_part.first() {
                    params.insert("factor_var", ParamValue::String(f.clone()));
                }
            }
            let st = param_to_vec(params.get("status"));
            if !st.is_empty() && params.get("status_var").is_none() {
                let (sname, inside) = strip_parens(&st);
                if let Some(sv) = sname {
                    params.insert("status_var", ParamValue::String(sv));
                }
                if let Some(ev) = inside.first() {
                    params.insert("event_value", ParamValue::String(ev.clone()));
                }
            }
        }
        "COXREG" => {
            let raw = param_to_vec(params.get("variables"));
            if let Some(t) = raw.first() {
                if params.get("time_var").is_none() {
                    params.insert("time_var", ParamValue::String(t.clone()));
                }
            }
            let st = param_to_vec(params.get("status"));
            if !st.is_empty() && params.get("status_var").is_none() {
                let (sname, inside) = strip_parens(&st);
                if let Some(sv) = sname {
                    params.insert("status_var", ParamValue::String(sv));
                }
                if let Some(ev) = inside.first() {
                    params.insert("event_value", ParamValue::String(ev.clone()));
                }
            }
            let m = param_to_vec(params.get("method"));
            if !m.is_empty() && params.get("covariates").is_none() {
                let covs: Vec<String> = m
                    .into_iter()
                    .filter(|t| !t.eq_ignore_ascii_case("ENTER"))
                    .collect();
                if !covs.is_empty() {
                    params.insert("covariates", ParamValue::StringList(covs));
                }
            }
            ensure_string_list(params, "covariates");
        }
        "TSMODEL" => {
            if params.get("dependent_var").is_none() {
                if let Some(d) = params.get_string("dependent").map(str::to_string) {
                    params.insert("dependent_var", ParamValue::String(d));
                } else {
                    let raw = param_to_vec(params.get("variables"));
                    if let Some(d) = raw.first() {
                        params.insert("dependent_var", ParamValue::String(d.clone()));
                    }
                }
            }
            if let Some(m) = params.get_string("model").map(|s| s.to_ascii_lowercase()) {
                params.insert("method", ParamValue::String(m));
            }
        }
        "SEASON" | "SPECTRA" => {
            if params.get("variable").is_none() {
                let raw = param_to_vec(params.get("variables"));
                if let Some(v) = raw.first() {
                    params.insert("variable", ParamValue::String(v.clone()));
                }
            }
        }
        "ACF" | "CCF" => {
            ensure_string_list(params, "variables");
            if raw_command == "CCF" {
                params.insert("ccf", ParamValue::Bool(true));
            }
        }
        "TCM MODEL"
        | "BOOTSTRAP"
        | "MVA"
        | "MULTIPLE IMPUTATION"
        | "CSDESCRIPTIVES"
        | "CSFREQUENCIES" => {
            ensure_string_list(params, "variables");
        }
        "CTABLES" => {
            let tbl = param_to_vec(params.get("table"));
            if !tbl.is_empty() && params.get("row_spec").is_none() {
                let (r_part, c_part) = split_by_keyword(&tbl, "BY");
                if !r_part.is_empty() {
                    params.insert("row_spec", ParamValue::String(r_part.join(" ")));
                }
                if !c_part.is_empty() {
                    params.insert("col_spec", ParamValue::String(c_part.join(" ")));
                }
            }
        }
        "META CONTINUOUS" => {
            for (src, dst) in [
                ("n1", "n1_var"),
                ("mean1", "mean1_var"),
                ("sd1", "sd1_var"),
                ("n2", "n2_var"),
                ("mean2", "mean2_var"),
                ("sd2", "sd2_var"),
            ] {
                if params.get(dst).is_none() {
                    if let Some(v) = params.get_string(src).map(str::to_string) {
                        params.insert(dst, ParamValue::String(v));
                    }
                }
            }
        }
        "META BINARY" => {
            for (src, dst) in [
                ("event1", "event1_var"),
                ("nonevent1", "nonevent1_var"),
                ("event2", "event2_var"),
                ("nonevent2", "nonevent2_var"),
            ] {
                if params.get(dst).is_none() {
                    if let Some(v) = params.get_string(src).map(str::to_string) {
                        params.insert(dst, ParamValue::String(v));
                    }
                }
            }
        }
        "META ES" | "META REGRESSION" => {
            if params.get("effect_var").is_none() {
                if let Some(v) = params.get_string("effect").map(str::to_string) {
                    params.insert("effect_var", ParamValue::String(v));
                }
            }
            if params.get("se_var").is_none() {
                if let Some(v) = params.get_string("se").map(str::to_string) {
                    params.insert("se_var", ParamValue::String(v));
                }
            }
            ensure_string_list(params, "covariates");
        }
        "POWER MEANS" | "POWER PROPORTIONS" | "POWER CORRELATION" | "POWER REGRESSION" => {
            if params.get("test_type").is_none() {
                let default_t = match raw_command {
                    "POWER PROPORTIONS" => "two_proportions",
                    "POWER CORRELATION" => "pearson_corr",
                    "POWER REGRESSION" => "linear_regression",
                    _ => "independent_t",
                };
                params.insert("test_type", ParamValue::String(default_t.into()));
            }
        }
        "GENLOG" | "HILOGLINEAR" => {
            if params.get("factors").is_none() {
                let raw = param_to_vec(params.get("variables"));
                if !raw.is_empty() {
                    params.insert("factors", ParamValue::StringList(raw));
                }
            }
            ensure_string_list(params, "factors");
        }
        _ => {}
    }

    resolved
}

fn collect_subcommand_values(cur: &mut Cursor<'_>) -> Vec<String> {
    let mut vals = Vec::new();
    while !cur.is_eof() && !matches!(cur.peek().map(|t| &t.kind), Some(TokenKind::Slash)) {
        // Stop if next pair is `KEY=` inside positional area
        if !vals.is_empty()
            && matches!(
                (cur.peek().map(|t| &t.kind), cur.peek_at(1).map(|t| &t.kind)),
                (Some(TokenKind::Ident(_)), Some(TokenKind::Eq))
            )
        {
            break;
        }
        if let Some(tok) = cur.next() {
            if matches!(tok.kind, TokenKind::Comma) {
                continue;
            }
            vals.push(token_to_param_string(tok));
        }
    }
    vals
}

fn collapse_param_values(vals: Vec<String>) -> ParamValue {
    if vals.len() == 1 {
        let s = &vals[0];
        if let Ok(i) = s.parse::<i64>() {
            return ParamValue::Int(i);
        }
        if let Ok(f) = s.parse::<f64>() {
            return ParamValue::Float(f);
        }
        if s.eq_ignore_ascii_case("TRUE") || s.eq_ignore_ascii_case("ON") {
            return ParamValue::Bool(true);
        }
        if s.eq_ignore_ascii_case("FALSE") || s.eq_ignore_ascii_case("OFF") {
            return ParamValue::Bool(false);
        }
        ParamValue::String(s.clone())
    } else {
        ParamValue::StringList(vals)
    }
}

fn token_to_param_string(tok: &Token) -> String {
    match &tok.kind {
        TokenKind::Ident(s) | TokenKind::StringLit(s) => s.clone(),
        TokenKind::Number(_, raw) => raw.clone(),
        TokenKind::Eq => "=".into(),
        TokenKind::LParen => "(".into(),
        TokenKind::RParen => ")".into(),
        TokenKind::Minus => "-".into(),
        TokenKind::Plus => "+".into(),
        TokenKind::Star => "*".into(),
        other => format!("{other:?}"),
    }
}

#[cfg(test)]
mod stage14_regression_tests {
    use super::*;

    #[test]
    fn logistic_variables_method_and_npar_hyphenated_subcommands() {
        let src = "LOGISTIC REGRESSION VARIABLES lulus /METHOD=ENTER x1 x2.\nNPAR TESTS /M-W=y BY g(1 2).\nNPAR TESTS /K-W=y BY g(1 3).";
        let parsed = parse_script(src).expect("should parse cleanly");
        assert_eq!(parsed.statements.len(), 3);

        if let CommandNode::Procedure {
            procedure_id,
            params,
            ..
        } = &parsed.statements[0].node
        {
            assert_eq!(procedure_id, "glm.binary_logistic");
            assert_eq!(params.get_string("dependent_var"), Some("lulus"));
            assert_eq!(
                params.get_string_list("covariates"),
                Some(&["x1".to_string(), "x2".to_string()][..])
            );
        } else {
            panic!("expected logistic procedure");
        }

        if let CommandNode::Procedure {
            procedure_id,
            params,
            ..
        } = &parsed.statements[1].node
        {
            assert_eq!(procedure_id, "base.npar_independent");
            assert_eq!(params.get_string("test"), Some("mann_whitney"));
        } else {
            panic!("expected mann_whitney procedure");
        }

        if let CommandNode::Procedure {
            procedure_id,
            params,
            ..
        } = &parsed.statements[2].node
        {
            assert_eq!(procedure_id, "base.npar_independent");
            assert_eq!(params.get_string("test"), Some("kruskal_wallis"));
        } else {
            panic!("expected kruskal_wallis procedure");
        }
    }
}
