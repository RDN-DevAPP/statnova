//! Abstract Syntax Tree for IBM SPSS compute / filter / validation expressions.

use serde::{Deserialize, Serialize};

/// Unary operators supported by SPSS expressions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnaryOp {
    /// Numeric negation (`-x`).
    Neg,
    /// Numeric identity (`+x`).
    Pos,
    /// Three-valued logical negation (`NOT x` / `~x`).
    Not,
}

/// Binary operators supported by SPSS expressions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BinaryOp {
    /// Exponentiation (`**`), right-associative.
    Pow,
    /// Multiplication (`*`).
    Mul,
    /// Division (`/`).
    Div,
    /// Addition (`+`).
    Add,
    /// Subtraction (`-`).
    Sub,
    /// Equality (`=` / `EQ`).
    Eq,
    /// Inequality (`<>` / `~=` / `!=` / `NE`).
    Ne,
    /// Less than (`<` / `LT`).
    Lt,
    /// Less than or equal (`<=` / `LE`).
    Le,
    /// Greater than (`>` / `GT`).
    Gt,
    /// Greater than or equal (`>=` / `GE`).
    Ge,
    /// Three-valued logical AND (`AND` / `&`).
    And,
    /// Three-valued logical OR (`OR` / `|`).
    Or,
}

/// Parsed SPSS expression AST node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Expr {
    /// Numeric literal.
    Number(f64),
    /// String literal.
    StringLit(String),
    /// Boolean literal (`TRUE` / `FALSE`).
    Bool(bool),
    /// System-missing literal (`SYSMIS` / `$SYSMIS`).
    MissingLiteral,
    /// Variable reference (case-preserved; resolved against dataset columns).
    Variable(String),
    /// Unary operation.
    Unary {
        /// Operator.
        op: UnaryOp,
        /// Operand.
        expr: Box<Expr>,
    },
    /// Binary operation.
    Binary {
        /// Operator.
        op: BinaryOp,
        /// Left operand.
        left: Box<Expr>,
        /// Right operand.
        right: Box<Expr>,
    },
    /// Built-in function invocation (e.g. `MEAN.2(x1, x2, x3)`, `CHAR.SUBSTR(s, 1, 4)`).
    FunctionCall {
        /// Normalized uppercase function name (may include `.N` minimum valid suffix).
        name: String,
        /// Positional arguments.
        args: Vec<Expr>,
    },
}

impl Expr {
    /// Collects all unique variable names referenced anywhere in this expression.
    pub fn referenced_variables(&self, out: &mut Vec<String>) {
        match self {
            Expr::Variable(v) => {
                if !out.iter().any(|existing| existing.eq_ignore_ascii_case(v)) {
                    out.push(v.clone());
                }
            }
            Expr::Unary { expr, .. } => expr.referenced_variables(out),
            Expr::Binary { left, right, .. } => {
                left.referenced_variables(out);
                right.referenced_variables(out);
            }
            Expr::FunctionCall { args, .. } => {
                for a in args {
                    a.referenced_variables(out);
                }
            }
            Expr::Number(_) | Expr::StringLit(_) | Expr::Bool(_) | Expr::MissingLiteral => {}
        }
    }
}
