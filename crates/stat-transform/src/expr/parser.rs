//! Recursive-descent parser matching IBM SPSS operator precedence.
//!
//! Precedence (lowest to highest):
//! 1. `OR` / `|`
//! 2. `AND` / `&`
//! 3. `NOT` / `~`
//! 4. Relational (`=`/`EQ`, `<>`/`~=`/`!=`/`NE`, `<`/`LT`, `<=`/`LE`, `>`/`GT`, `>=`/`GE`)
//! 5. Additive (`+`, `-`)
//! 6. Multiplicative (`*`, `/`)
//! 7. Unary (`+`, `-`)
//! 8. Power (`**`, right-associative)
//! 9. Primary (literals, variables, function calls, parenthesized expressions)

use crate::error::{TransformError, TransformResult};
use crate::expr::ast::{BinaryOp, Expr, UnaryOp};
use crate::expr::lexer::{tokenize, Token, TokenKind};

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn new(tokens: Vec<Token>) -> Self {
        Self { tokens, pos: 0 }
    }

    fn peek(&self) -> &Token {
        self.tokens
            .get(self.pos)
            .unwrap_or_else(|| &self.tokens[self.tokens.len() - 1])
    }

    fn peek_next(&self) -> Option<&Token> {
        self.tokens.get(self.pos + 1)
    }

    fn advance(&mut self) -> Token {
        let tok = self.peek().clone();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        tok
    }

    fn is_ident_kw(&self, kw: &str) -> bool {
        matches!(&self.peek().kind, TokenKind::Ident(s) if s.eq_ignore_ascii_case(kw))
            && !matches!(self.peek_next().map(|t| &t.kind), Some(TokenKind::LParen))
    }

    fn parse_or(&mut self) -> TransformResult<Expr> {
        let mut lhs = self.parse_and()?;
        while matches!(self.peek().kind, TokenKind::Or) || self.is_ident_kw("OR") {
            self.advance();
            let rhs = self.parse_and()?;
            lhs = Expr::Binary {
                op: BinaryOp::Or,
                left: Box::new(lhs),
                right: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn parse_and(&mut self) -> TransformResult<Expr> {
        let mut lhs = self.parse_not()?;
        while matches!(self.peek().kind, TokenKind::And) || self.is_ident_kw("AND") {
            self.advance();
            let rhs = self.parse_not()?;
            lhs = Expr::Binary {
                op: BinaryOp::And,
                left: Box::new(lhs),
                right: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn parse_not(&mut self) -> TransformResult<Expr> {
        if matches!(self.peek().kind, TokenKind::Not) || self.is_ident_kw("NOT") {
            self.advance();
            let expr = self.parse_not()?;
            return Ok(Expr::Unary {
                op: UnaryOp::Not,
                expr: Box::new(expr),
            });
        }
        self.parse_relational()
    }

    fn match_rel_op(&self) -> Option<BinaryOp> {
        match &self.peek().kind {
            TokenKind::Eq => Some(BinaryOp::Eq),
            TokenKind::Ne => Some(BinaryOp::Ne),
            TokenKind::Lt => Some(BinaryOp::Lt),
            TokenKind::Le => Some(BinaryOp::Le),
            TokenKind::Gt => Some(BinaryOp::Gt),
            TokenKind::Ge => Some(BinaryOp::Ge),
            TokenKind::Ident(s)
                if !matches!(self.peek_next().map(|t| &t.kind), Some(TokenKind::LParen)) =>
            {
                if s.eq_ignore_ascii_case("EQ") {
                    Some(BinaryOp::Eq)
                } else if s.eq_ignore_ascii_case("NE") {
                    Some(BinaryOp::Ne)
                } else if s.eq_ignore_ascii_case("LT") {
                    Some(BinaryOp::Lt)
                } else if s.eq_ignore_ascii_case("LE") {
                    Some(BinaryOp::Le)
                } else if s.eq_ignore_ascii_case("GT") {
                    Some(BinaryOp::Gt)
                } else if s.eq_ignore_ascii_case("GE") {
                    Some(BinaryOp::Ge)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn parse_relational(&mut self) -> TransformResult<Expr> {
        let mut lhs = self.parse_additive()?;
        while let Some(op) = self.match_rel_op() {
            self.advance();
            let rhs = self.parse_additive()?;
            lhs = Expr::Binary {
                op,
                left: Box::new(lhs),
                right: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn parse_additive(&mut self) -> TransformResult<Expr> {
        let mut lhs = self.parse_multiplicative()?;
        loop {
            let op = match self.peek().kind {
                TokenKind::Plus => BinaryOp::Add,
                TokenKind::Minus => BinaryOp::Sub,
                _ => break,
            };
            self.advance();
            let rhs = self.parse_multiplicative()?;
            lhs = Expr::Binary {
                op,
                left: Box::new(lhs),
                right: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn parse_multiplicative(&mut self) -> TransformResult<Expr> {
        let mut lhs = self.parse_unary()?;
        loop {
            let op = match self.peek().kind {
                TokenKind::Star => BinaryOp::Mul,
                TokenKind::Slash => BinaryOp::Div,
                _ => break,
            };
            self.advance();
            let rhs = self.parse_unary()?;
            lhs = Expr::Binary {
                op,
                left: Box::new(lhs),
                right: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> TransformResult<Expr> {
        match self.peek().kind {
            TokenKind::Minus => {
                self.advance();
                let expr = self.parse_unary()?;
                Ok(Expr::Unary {
                    op: UnaryOp::Neg,
                    expr: Box::new(expr),
                })
            }
            TokenKind::Plus => {
                self.advance();
                let expr = self.parse_unary()?;
                Ok(Expr::Unary {
                    op: UnaryOp::Pos,
                    expr: Box::new(expr),
                })
            }
            _ => self.parse_power(),
        }
    }

    fn parse_power(&mut self) -> TransformResult<Expr> {
        let base = self.parse_primary()?;
        if matches!(self.peek().kind, TokenKind::Power) {
            self.advance();
            // Right-associative; allows `2 ** -3` and `2 ** 3 ** 2`.
            let exp = self.parse_unary()?;
            return Ok(Expr::Binary {
                op: BinaryOp::Pow,
                left: Box::new(base),
                right: Box::new(exp),
            });
        }
        Ok(base)
    }

    fn parse_primary(&mut self) -> TransformResult<Expr> {
        let tok = self.advance();
        match tok.kind {
            TokenKind::Number(n) => Ok(Expr::Number(n)),
            TokenKind::StringLit(s) => Ok(Expr::StringLit(s)),
            TokenKind::LParen => {
                let inner = self.parse_or()?;
                let close = self.peek().clone();
                if !matches!(close.kind, TokenKind::RParen) {
                    return Err(TransformError::ExpressionSyntax {
                        position: close.pos,
                        message: "expected closing ')'".into(),
                    });
                }
                self.advance();
                Ok(inner)
            }
            TokenKind::Ident(ident) => {
                // Function call when followed by `(`.
                if matches!(self.peek().kind, TokenKind::LParen) {
                    self.advance(); // consume '('
                    let mut args = Vec::new();
                    if !matches!(self.peek().kind, TokenKind::RParen) {
                        loop {
                            args.push(self.parse_or()?);
                            if matches!(self.peek().kind, TokenKind::Comma) {
                                self.advance();
                                continue;
                            }
                            break;
                        }
                    }
                    let close = self.peek().clone();
                    if !matches!(close.kind, TokenKind::RParen) {
                        return Err(TransformError::ExpressionSyntax {
                            position: close.pos,
                            message: format!("expected ')' after arguments of '{ident}'"),
                        });
                    }
                    self.advance();
                    return Ok(Expr::FunctionCall {
                        name: ident.to_ascii_uppercase(),
                        args,
                    });
                }

                if ident.eq_ignore_ascii_case("SYSMIS") || ident.eq_ignore_ascii_case("$SYSMIS") {
                    return Ok(Expr::MissingLiteral);
                }
                if ident.eq_ignore_ascii_case("TRUE") {
                    return Ok(Expr::Bool(true));
                }
                if ident.eq_ignore_ascii_case("FALSE") {
                    return Ok(Expr::Bool(false));
                }

                Ok(Expr::Variable(ident))
            }
            TokenKind::Eof => Err(TransformError::ExpressionSyntax {
                position: tok.pos,
                message: "unexpected end of expression".into(),
            }),
            other => Err(TransformError::ExpressionSyntax {
                position: tok.pos,
                message: format!("unexpected token {other:?}"),
            }),
        }
    }
}

/// Parses an SPSS expression string into an [`Expr`] AST.
pub fn parse_expression(input: &str) -> TransformResult<Expr> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(TransformError::ExpressionSyntax {
            position: 0,
            message: "expression cannot be empty".into(),
        });
    }
    let tokens = tokenize(trimmed)?;
    let mut parser = Parser::new(tokens);
    let expr = parser.parse_or()?;
    let trailing = parser.peek().clone();
    if !matches!(trailing.kind, TokenKind::Eof) {
        return Err(TransformError::ExpressionSyntax {
            position: trailing.pos,
            message: format!("unexpected trailing token {:?}", trailing.kind),
        });
    }
    Ok(expr)
}
