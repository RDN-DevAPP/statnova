//! Lexer for the IBM SPSS Statistics command syntax language (`.sps`).
//!
//! Handles SPSS-specific lexical rules:
//! - Command terminator `.` (distinguished from decimal numbers `3.14` / `.5` and
//!   dotted identifiers/functions such as `MEAN.2`, `CHAR.SUBSTR`, `var.1`)
//! - Line/command comments (`* ... .`, `COMMENT ... .`) and block comments (`/* ... */`)
//! - Single- and double-quoted string literals with doubled-quote escaping (`''`, `""`)
//! - Raw data blocks (`BEGIN DATA. ... END DATA.`)
//! - External program blocks (`BEGIN PROGRAM [PYTHON3|PYTHON|R]. ... END PROGRAM.`)

use serde::{Deserialize, Serialize};

use crate::error::SyntaxDiagnostic;
use crate::span::{LineIndex, SourceSpan};

/// External scripting language runtime supported by `BEGIN PROGRAM`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptRuntime {
    /// Python 3 (`BEGIN PROGRAM PYTHON3.` / `BEGIN PROGRAM PYTHON.` / `BEGIN PROGRAM.`).
    Python3,
    /// GNU R (`BEGIN PROGRAM R.`).
    R,
}

impl ScriptRuntime {
    /// Human-readable display label.
    pub fn display_name(self) -> &'static str {
        match self {
            ScriptRuntime::Python3 => "Python3",
            ScriptRuntime::R => "R",
        }
    }
}

/// Lexical token kinds emitted by [`tokenize`].
#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    /// Identifier or keyword (original case preserved; compare ASCII case-insensitively).
    Ident(String),
    /// Numeric literal (integer or floating-point).
    Number(f64, String),
    /// Single- or double-quoted string literal (unescaped content).
    StringLit(String),
    /// Comment text (`* ... .`, `COMMENT ... .`, or `/* ... */`).
    Comment(String),
    /// Raw block inside `BEGIN DATA. ... END DATA.`.
    RawDataBlock(String),
    /// Raw block inside `BEGIN PROGRAM ... . ... END PROGRAM.`.
    RawProgramBlock {
        runtime: ScriptRuntime,
        code: String,
    },
    /// Command terminator `.`.
    Period,
    /// `/`
    Slash,
    /// `=`
    Eq,
    /// `<>`, `~=`, `!=`
    Ne,
    /// `<`
    Lt,
    /// `<=`
    Le,
    /// `>`
    Gt,
    /// `>=`
    Ge,
    /// `(`
    LParen,
    /// `)`
    RParen,
    /// `[`
    LBracket,
    /// `]`
    RBracket,
    /// `,`
    Comma,
    /// `+`
    Plus,
    /// `-`
    Minus,
    /// `*`
    Star,
    /// `**`
    Power,
    /// `&`
    Amp,
    /// `|`
    Pipe,
    /// `~`
    Tilde,
    /// `:`
    Colon,
}

/// One lexical token together with its [`SourceSpan`].
#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    /// Token payload.
    pub kind: TokenKind,
    /// Exact byte and line/col location in the source script.
    pub span: SourceSpan,
}

/// Result of tokenizing an SPSS script (supports error recovery).
#[derive(Debug, Clone)]
pub struct LexOutput {
    /// Successfully lexed tokens.
    pub tokens: Vec<Token>,
    /// Any lexical diagnostics encountered.
    pub diagnostics: Vec<SyntaxDiagnostic>,
}

/// Tokenizes an entire SPSS syntax script.
pub fn tokenize(source: &str) -> LexOutput {
    let line_index = LineIndex::new(source);
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut pos = 0usize;
    let mut at_command_start = true;
    let mut tokens: Vec<Token> = Vec::new();
    let mut diagnostics: Vec<SyntaxDiagnostic> = Vec::new();

    while pos < len {
        // Skip ASCII whitespace.
        let b = bytes[pos];
        if b.is_ascii_whitespace() {
            pos += 1;
            continue;
        }

        // Block comment /* ... */
        if b == b'/' && pos + 1 < len && bytes[pos + 1] == b'*' {
            let start = pos;
            pos += 2;
            let mut closed = false;
            while pos + 1 < len {
                if bytes[pos] == b'*' && bytes[pos + 1] == b'/' {
                    pos += 2;
                    closed = true;
                    break;
                }
                pos += 1;
            }
            if !closed {
                pos = len;
                diagnostics.push(SyntaxDiagnostic::error(
                    line_index.span(source, start, pos),
                    "LEX_UNTERMINATED_COMMENT",
                    "Unterminated block comment '/*'",
                    Some("Close the comment with '*/'.".into()),
                ));
            } else {
                let text = source
                    .get(start + 2..pos.saturating_sub(2))
                    .unwrap_or("")
                    .trim()
                    .to_string();
                tokens.push(Token {
                    kind: TokenKind::Comment(text),
                    span: line_index.span(source, start, pos),
                });
            }
            continue;
        }

        // Star command comment at command start: `* ... .`
        if at_command_start && b == b'*' {
            let start = pos;
            pos += 1;
            let (end_pos, found_period) = scan_to_command_period(source, pos);
            let raw_comment = source
                .get(start + 1..end_pos)
                .unwrap_or("")
                .trim_end_matches('.')
                .trim()
                .to_string();
            pos = end_pos;
            if !found_period {
                diagnostics.push(SyntaxDiagnostic::warning(
                    line_index.span(source, start, pos),
                    "LEX_COMMENT_NO_PERIOD",
                    "Comment line missing terminating period '.'",
                    Some("End SPSS '*' comments with a '.'.".into()),
                ));
            }
            tokens.push(Token {
                kind: TokenKind::Comment(raw_comment),
                span: line_index.span(source, start, pos),
            });
            at_command_start = true;
            continue;
        }

        // Check for `COMMENT ... .`, `BEGIN DATA. ... END DATA.`, or `BEGIN PROGRAM ... END PROGRAM.`
        if at_command_start && is_ident_start_byte(source, pos) {
            let word_end = scan_ascii_word_end(bytes, pos);
            let first_word = source.get(pos..word_end).unwrap_or("");
            if first_word.eq_ignore_ascii_case("COMMENT") && is_word_boundary(bytes, word_end) {
                let start = pos;
                let (end_pos, _) = scan_to_command_period(source, word_end);
                let text = source
                    .get(word_end..end_pos)
                    .unwrap_or("")
                    .trim_end_matches('.')
                    .trim()
                    .to_string();
                pos = end_pos;
                tokens.push(Token {
                    kind: TokenKind::Comment(text),
                    span: line_index.span(source, start, pos),
                });
                at_command_start = true;
                continue;
            }

            if first_word.eq_ignore_ascii_case("BEGIN") && is_word_boundary(bytes, word_end) {
                if let Some((tok, next_pos, diag)) = try_scan_begin_block(source, pos, &line_index)
                {
                    if let Some(d) = diag {
                        diagnostics.push(d);
                    }
                    tokens.push(tok);
                    pos = next_pos;
                    at_command_start = true;
                    continue;
                }
            }
        }

        // String literals '...' or "..."
        if b == b'\'' || b == b'"' {
            let quote = b;
            let start = pos;
            pos += 1;
            let mut value = String::new();
            let mut closed = false;
            while pos < len {
                if bytes[pos] == quote {
                    if pos + 1 < len && bytes[pos + 1] == quote {
                        value.push(quote as char);
                        pos += 2;
                        continue;
                    }
                    pos += 1;
                    closed = true;
                    break;
                }
                if let Some(ch) = source.get(pos..).and_then(|s| s.chars().next()) {
                    value.push(ch);
                    pos += ch.len_utf8();
                } else {
                    break;
                }
            }
            if !closed {
                diagnostics.push(SyntaxDiagnostic::error(
                    line_index.span(source, start, pos),
                    "LEX_UNTERMINATED_STRING",
                    format!(
                        "Unterminated string literal starting with {}",
                        quote as char
                    ),
                    Some(format!("Add a closing {} quote.", quote as char)),
                ));
            }
            tokens.push(Token {
                kind: TokenKind::StringLit(value),
                span: line_index.span(source, start, pos),
            });
            at_command_start = false;
            continue;
        }

        // Period: either decimal number `.5` or command terminator `.`
        if b == b'.' {
            if pos + 1 < len && bytes[pos + 1].is_ascii_digit() {
                let start = pos;
                let (val, end_pos, text) = scan_number(source, pos);
                pos = end_pos;
                tokens.push(Token {
                    kind: TokenKind::Number(val, text),
                    span: line_index.span(source, start, pos),
                });
                at_command_start = false;
            } else {
                let start = pos;
                pos += 1;
                tokens.push(Token {
                    kind: TokenKind::Period,
                    span: line_index.span(source, start, pos),
                });
                at_command_start = true;
            }
            continue;
        }

        // Numeric literal starting with digit
        if b.is_ascii_digit() {
            let start = pos;
            let (val, end_pos, text) = scan_number(source, pos);
            pos = end_pos;
            tokens.push(Token {
                kind: TokenKind::Number(val, text),
                span: line_index.span(source, start, pos),
            });
            at_command_start = false;
            continue;
        }

        // Identifier / keyword (including `$set`, `@var`, `var.1`, `MEAN.2`, `CHAR.SUBSTR`, `filter_$`)
        if is_ident_start_byte(source, pos) {
            let start = pos;
            pos = scan_identifier_end(source, pos);
            let ident = source.get(start..pos).unwrap_or("").to_string();
            tokens.push(Token {
                kind: TokenKind::Ident(ident),
                span: line_index.span(source, start, pos),
            });
            at_command_start = false;
            continue;
        }

        // Operators and punctuation
        let start = pos;
        let kind_opt = match b {
            b'/' => {
                pos += 1;
                Some(TokenKind::Slash)
            }
            b'=' => {
                pos += 1;
                Some(TokenKind::Eq)
            }
            b'(' => {
                pos += 1;
                Some(TokenKind::LParen)
            }
            b')' => {
                pos += 1;
                Some(TokenKind::RParen)
            }
            b'[' => {
                pos += 1;
                Some(TokenKind::LBracket)
            }
            b']' => {
                pos += 1;
                Some(TokenKind::RBracket)
            }
            b',' => {
                pos += 1;
                Some(TokenKind::Comma)
            }
            b'+' => {
                pos += 1;
                Some(TokenKind::Plus)
            }
            b'-' => {
                pos += 1;
                Some(TokenKind::Minus)
            }
            b'&' => {
                pos += 1;
                Some(TokenKind::Amp)
            }
            b'|' => {
                pos += 1;
                Some(TokenKind::Pipe)
            }
            b':' => {
                pos += 1;
                Some(TokenKind::Colon)
            }
            b'*' => {
                if pos + 1 < len && bytes[pos + 1] == b'*' {
                    pos += 2;
                    Some(TokenKind::Power)
                } else {
                    pos += 1;
                    Some(TokenKind::Star)
                }
            }
            b'<' => {
                if pos + 1 < len && bytes[pos + 1] == b'=' {
                    pos += 2;
                    Some(TokenKind::Le)
                } else if pos + 1 < len && bytes[pos + 1] == b'>' {
                    pos += 2;
                    Some(TokenKind::Ne)
                } else {
                    pos += 1;
                    Some(TokenKind::Lt)
                }
            }
            b'>' => {
                if pos + 1 < len && bytes[pos + 1] == b'=' {
                    pos += 2;
                    Some(TokenKind::Ge)
                } else {
                    pos += 1;
                    Some(TokenKind::Gt)
                }
            }
            b'~' => {
                if pos + 1 < len && bytes[pos + 1] == b'=' {
                    pos += 2;
                    Some(TokenKind::Ne)
                } else {
                    pos += 1;
                    Some(TokenKind::Tilde)
                }
            }
            b'!' => {
                if pos + 1 < len && bytes[pos + 1] == b'=' {
                    pos += 2;
                    Some(TokenKind::Ne)
                } else {
                    pos += 1;
                    diagnostics.push(SyntaxDiagnostic::error(
                        line_index.span(source, start, pos),
                        "LEX_UNEXPECTED_CHAR",
                        "Unexpected character '!' (use '~=' or '<>' or '!=' for not-equal)",
                        None,
                    ));
                    None
                }
            }
            _ => {
                let ch_len = source
                    .get(pos..)
                    .and_then(|s| s.chars().next())
                    .map_or(1, char::len_utf8);
                let bad = source.get(pos..pos + ch_len).unwrap_or("?");
                pos += ch_len;
                diagnostics.push(SyntaxDiagnostic::error(
                    line_index.span(source, start, pos),
                    "LEX_UNEXPECTED_CHAR",
                    format!("Unexpected character '{bad}'"),
                    None,
                ));
                None
            }
        };

        if let Some(kind) = kind_opt {
            tokens.push(Token {
                kind,
                span: line_index.span(source, start, pos),
            });
            at_command_start = false;
        }
    }

    LexOutput {
        tokens,
        diagnostics,
    }
}

fn is_ident_start_byte(source: &str, pos: usize) -> bool {
    source
        .get(pos..)
        .and_then(|s| s.chars().next())
        .is_some_and(|c| c.is_alphabetic() || matches!(c, '@' | '$' | '#' | '_'))
}

fn scan_ascii_word_end(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() && bytes[pos].is_ascii_alphanumeric() {
        pos += 1;
    }
    pos
}

fn is_word_boundary(bytes: &[u8], pos: usize) -> bool {
    pos >= bytes.len()
        || bytes[pos].is_ascii_whitespace()
        || matches!(bytes[pos], b'.' | b'/' | b'(' | b')' | b'=' | b',')
}

fn scan_identifier_end(source: &str, start: usize) -> usize {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut pos = start;
    while pos < len {
        let Some(ch) = source.get(pos..).and_then(|s| s.chars().next()) else {
            break;
        };
        if ch.is_alphanumeric() || matches!(ch, '_' | '$' | '#' | '@') {
            pos += ch.len_utf8();
        } else if ch == '.' {
            // A '.' is part of an identifier (e.g. `MEAN.2`, `CHAR.SUBSTR`, `var.1`)
            // ONLY if immediately followed by an alphanumeric/ident char (NOT whitespace, EOF, or another `.`).
            let next_pos = pos + 1;
            let next_is_ident_part = source
                .get(next_pos..)
                .and_then(|s| s.chars().next())
                .is_some_and(|n| n.is_alphanumeric() || matches!(n, '_' | '$' | '#' | '@'));
            if next_is_ident_part {
                pos = next_pos;
            } else {
                break;
            }
        } else {
            break;
        }
    }
    pos
}

fn scan_number(source: &str, start: usize) -> (f64, usize, String) {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut pos = start;
    while pos < len && bytes[pos].is_ascii_digit() {
        pos += 1;
    }
    // Decimal dot only if followed by a digit (otherwise it is the command terminator `.`!)
    if pos < len && bytes[pos] == b'.' && pos + 1 < len && bytes[pos + 1].is_ascii_digit() {
        pos += 1;
        while pos < len && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
    }
    // Scientific exponent e.g. 1e-5, 2.5E+3
    if pos < len && matches!(bytes[pos], b'e' | b'E') {
        let save = pos;
        pos += 1;
        if pos < len && matches!(bytes[pos], b'+' | b'-') {
            pos += 1;
        }
        if pos < len && bytes[pos].is_ascii_digit() {
            while pos < len && bytes[pos].is_ascii_digit() {
                pos += 1;
            }
        } else {
            pos = save;
        }
    }
    let text = source.get(start..pos).unwrap_or("0").to_string();
    let val = text.parse::<f64>().unwrap_or(0.0);
    (val, pos, text)
}

fn scan_to_command_period(source: &str, mut pos: usize) -> (usize, bool) {
    let bytes = source.as_bytes();
    let len = bytes.len();
    while pos < len {
        if bytes[pos] == b'.' {
            let next_is_boundary = pos + 1 >= len
                || bytes[pos + 1].is_ascii_whitespace()
                || (bytes[pos + 1] == b'/' && pos + 2 < len && bytes[pos + 2] == b'*');
            if next_is_boundary {
                return (pos + 1, true);
            }
        }
        pos += 1;
    }
    (len, false)
}

fn try_scan_begin_block(
    source: &str,
    start: usize,
    line_index: &LineIndex,
) -> Option<(Token, usize, Option<SyntaxDiagnostic>)> {
    let rest = source.get(start..)?;
    // Find the end of the BEGIN ... . header line/terminator
    let bytes = rest.as_bytes();
    let mut idx = 0usize;
    let mut header_end_rel = None;
    while idx < bytes.len() {
        if bytes[idx] == b'.' {
            header_end_rel = Some(idx + 1);
            break;
        }
        if bytes[idx] == b'\n' {
            // Allow `BEGIN DATA` without trailing dot on header line if followed by newline
            header_end_rel = Some(idx);
            break;
        }
        idx += 1;
    }
    let header_end_rel = header_end_rel?;
    let header_text = rest
        .get(..header_end_rel)?
        .trim()
        .trim_end_matches('.')
        .trim();
    let parts: Vec<String> = header_text
        .split_whitespace()
        .map(str::to_ascii_uppercase)
        .collect();

    if parts.len() == 2 && parts[0] == "BEGIN" && parts[1] == "DATA" {
        let body_start = start + header_end_rel;
        let (body, end_pos, closed) = scan_until_end_marker(source, body_start, "DATA");
        let span = line_index.span(source, start, end_pos);
        let diag = if closed {
            None
        } else {
            Some(SyntaxDiagnostic::error(
                span,
                "LEX_UNTERMINATED_BEGIN_DATA",
                "Unterminated 'BEGIN DATA.' block (missing 'END DATA.')",
                Some("Add 'END DATA.' after your inline data rows.".into()),
            ))
        };
        return Some((
            Token {
                kind: TokenKind::RawDataBlock(body),
                span,
            },
            end_pos,
            diag,
        ));
    }

    if parts.len() >= 2 && parts[0] == "BEGIN" && parts[1] == "PROGRAM" {
        let runtime = match parts.get(2).map(String::as_str) {
            None | Some("PYTHON") | Some("PYTHON3") => ScriptRuntime::Python3,
            Some("R") => ScriptRuntime::R,
            Some(other) => {
                let span = line_index.span(source, start, start + header_end_rel);
                let (body, end_pos, _) =
                    scan_until_end_marker(source, start + header_end_rel, "PROGRAM");
                return Some((
                    Token {
                        kind: TokenKind::RawProgramBlock {
                            runtime: ScriptRuntime::Python3,
                            code: body,
                        },
                        span: line_index.span(source, start, end_pos),
                    },
                    end_pos,
                    Some(SyntaxDiagnostic::error(
                        span,
                        "LEX_UNKNOWN_PROGRAM_RUNTIME",
                        format!(
                            "Unsupported BEGIN PROGRAM runtime '{other}' (expected PYTHON3 or R)"
                        ),
                        Some("Use 'BEGIN PROGRAM PYTHON3.' or 'BEGIN PROGRAM R.'.".into()),
                    )),
                ));
            }
        };
        let body_start = start + header_end_rel;
        let (body, end_pos, closed) = scan_until_end_marker(source, body_start, "PROGRAM");
        let span = line_index.span(source, start, end_pos);
        let diag = if closed {
            None
        } else {
            Some(SyntaxDiagnostic::error(
                span,
                "LEX_UNTERMINATED_BEGIN_PROGRAM",
                "Unterminated 'BEGIN PROGRAM.' block (missing 'END PROGRAM.')",
                Some("Add 'END PROGRAM.' at the end of the embedded script.".into()),
            ))
        };
        return Some((
            Token {
                kind: TokenKind::RawProgramBlock {
                    runtime,
                    code: body,
                },
                span,
            },
            end_pos,
            diag,
        ));
    }

    None
}

fn scan_until_end_marker(source: &str, body_start: usize, kind: &str) -> (String, usize, bool) {
    let mut cursor = body_start;
    let bytes = source.as_bytes();
    let len = bytes.len();

    // Advance past immediate newline after header if present.
    if cursor < len && bytes[cursor] == b'\r' {
        cursor += 1;
    }
    if cursor < len && bytes[cursor] == b'\n' {
        cursor += 1;
    }
    let content_start = cursor;

    while cursor < len {
        let line_start = cursor;
        let mut line_end = cursor;
        while line_end < len && bytes[line_end] != b'\n' {
            line_end += 1;
        }
        let next_line = if line_end < len && bytes[line_end] == b'\n' {
            line_end + 1
        } else {
            line_end
        };
        let line = source
            .get(line_start..line_end)
            .unwrap_or("")
            .trim()
            .trim_end_matches('.');
        let words: Vec<String> = line
            .split_whitespace()
            .map(str::to_ascii_uppercase)
            .collect();
        if words.len() == 2 && words[0] == "END" && words[1] == kind {
            let body = source
                .get(content_start..line_start)
                .unwrap_or("")
                .trim_end_matches(&['\r', '\n'][..])
                .to_string();
            return (body, next_line, true);
        }
        cursor = next_line;
    }

    let body = source.get(content_start..len).unwrap_or("").to_string();
    (body, len, false)
}
