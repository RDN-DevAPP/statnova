//! Tokenizer for IBM SPSS expressions.

use crate::error::{TransformError, TransformResult};

/// A single lexical token with its byte offset in the source string.
#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    /// Token variant.
    pub kind: TokenKind,
    /// Start byte offset in source.
    pub pos: usize,
}

/// Token variants recognized by the SPSS expression lexer.
#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    Number(f64),
    StringLit(String),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Power,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Not,
    LParen,
    RParen,
    Comma,
    Eof,
}

/// Tokenizes an SPSS expression string into a stream ending with [`TokenKind::Eof`].
pub fn tokenize(input: &str) -> TransformResult<Vec<Token>> {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut tokens = Vec::new();

    while i < len {
        let ch = input[i..].chars().next();
        let Some(c) = ch else { break };

        if c.is_whitespace() {
            i += c.len_utf8();
            continue;
        }

        let start = i;

        // String literal ('...' or "..."), supporting doubled quote escapes.
        if c == '\'' || c == '"' {
            let quote = c;
            i += 1;
            let mut val = String::new();
            let mut closed = false;
            while i < len {
                let Some(nc) = input[i..].chars().next() else {
                    break;
                };
                i += nc.len_utf8();
                if nc == quote {
                    if i < len && input[i..].starts_with(quote) {
                        i += 1;
                        val.push(quote);
                    } else {
                        closed = true;
                        break;
                    }
                } else {
                    val.push(nc);
                }
            }
            if !closed {
                return Err(TransformError::ExpressionSyntax {
                    position: start,
                    message: "unterminated string literal".into(),
                });
            }
            tokens.push(Token {
                kind: TokenKind::StringLit(val),
                pos: start,
            });
            continue;
        }

        // Number literal (including leading decimal like `.5`).
        if c.is_ascii_digit() || (c == '.' && i + 1 < len && bytes[i + 1].is_ascii_digit()) {
            while i < len && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i < len && bytes[i] == b'.' {
                i += 1;
                while i < len && bytes[i].is_ascii_digit() {
                    i += 1;
                }
            }
            if i < len && (bytes[i] == b'e' || bytes[i] == b'E') {
                let exp_mark = i;
                i += 1;
                if i < len && (bytes[i] == b'+' || bytes[i] == b'-') {
                    i += 1;
                }
                let digits_start = i;
                while i < len && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                if i == digits_start {
                    i = exp_mark;
                }
            }
            let slice = &input[start..i];
            let num = slice
                .parse::<f64>()
                .map_err(|_| TransformError::ExpressionSyntax {
                    position: start,
                    message: format!("invalid numeric literal '{slice}'"),
                })?;
            tokens.push(Token {
                kind: TokenKind::Number(num),
                pos: start,
            });
            continue;
        }

        // Identifiers, dotted function names (`CHAR.SUBSTR`, `RV.NORMAL`, `MEAN.2`),
        // system variables (`$SYSMIS`, `$CASENUM`), and keyword operators.
        if c.is_alphabetic() || c == '@' || c == '$' || c == '_' {
            i += c.len_utf8();
            while i < len {
                let Some(nc) = input[i..].chars().next() else {
                    break;
                };
                if nc.is_alphanumeric() || matches!(nc, '_' | '$' | '#' | '@') {
                    i += nc.len_utf8();
                } else if nc == '.' {
                    // Consume `.` inside dotted identifiers/functions when followed by alnum/`_`.
                    let next_pos = i + 1;
                    if let Some(after) = input.get(next_pos..).and_then(|s| s.chars().next()) {
                        if after.is_alphanumeric() || after == '_' {
                            i += 1;
                            continue;
                        }
                    }
                    break;
                } else {
                    break;
                }
            }
            let ident = &input[start..i];
            tokens.push(Token {
                kind: TokenKind::Ident(ident.to_string()),
                pos: start,
            });
            continue;
        }

        // Multi-char and single-char operators / punctuation.
        let rest = &input[i..];
        let (kind, advance) = if rest.starts_with("**") {
            (TokenKind::Power, 2)
        } else if rest.starts_with("<=") {
            (TokenKind::Le, 2)
        } else if rest.starts_with(">=") {
            (TokenKind::Ge, 2)
        } else if rest.starts_with("<>") || rest.starts_with("~=") || rest.starts_with("!=") {
            (TokenKind::Ne, 2)
        } else if rest.starts_with("==") {
            (TokenKind::Eq, 2)
        } else if rest.starts_with("&&") {
            (TokenKind::And, 2)
        } else if rest.starts_with("||") {
            (TokenKind::Or, 2)
        } else {
            match c {
                '+' => (TokenKind::Plus, 1),
                '-' => (TokenKind::Minus, 1),
                '*' => (TokenKind::Star, 1),
                '/' => (TokenKind::Slash, 1),
                '=' => (TokenKind::Eq, 1),
                '<' => (TokenKind::Lt, 1),
                '>' => (TokenKind::Gt, 1),
                '&' => (TokenKind::And, 1),
                '|' => (TokenKind::Or, 1),
                '~' | '!' => (TokenKind::Not, 1),
                '(' => (TokenKind::LParen, 1),
                ')' => (TokenKind::RParen, 1),
                ',' => (TokenKind::Comma, 1),
                other => {
                    return Err(TransformError::ExpressionSyntax {
                        position: start,
                        message: format!("unexpected character '{other}'"),
                    });
                }
            }
        };
        i += advance;
        tokens.push(Token { kind, pos: start });
    }

    tokens.push(Token {
        kind: TokenKind::Eof,
        pos: len,
    });
    Ok(tokens)
}
