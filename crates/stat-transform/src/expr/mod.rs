//! SPSS Expression parser, validator, and evaluator.

pub mod ast;
pub mod eval;
pub mod lexer;
pub mod parser;

pub use ast::{BinaryOp, Expr, UnaryOp};
pub use eval::{evaluate_expression, evaluate_if_mask, validate_expression, EvalValue};
pub use parser::parse_expression;
