//! Row-by-row evaluator for SPSS expressions with three-valued logic,
//! system/user missing propagation, and 35+ built-in SPSS functions.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{Datelike, NaiveDate, TimeDelta};
use rand::rngs::StdRng;
use rand::SeedableRng;
use rand_distr::{Bernoulli, Distribution, Normal, Poisson, Uniform};
use stat_core::prelude::{Dataset, StatError};

use crate::error::{TransformError, TransformResult};
use crate::expr::ast::{BinaryOp, Expr, UnaryOp};

/// Evaluated value of an SPSS expression for one case.
#[derive(Debug, Clone, PartialEq)]
pub enum EvalValue {
    /// Finite numeric result.
    Number(f64),
    /// String result.
    String(String),
    /// Logical result (`TRUE` / `FALSE`).
    Bool(bool),
    /// System-missing or propagated missing value.
    Missing,
}

impl EvalValue {
    /// Converts to `f64` (`Bool` maps `true -> 1.0`, `false -> 0.0`).
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            EvalValue::Number(v) if v.is_finite() => Some(*v),
            EvalValue::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            _ => None,
        }
    }

    /// Converts to `bool` (`Number` maps `0.0 -> false`, non-zero -> `true`).
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            EvalValue::Bool(b) => Some(*b),
            EvalValue::Number(v) if v.is_finite() => Some(*v != 0.0),
            _ => None,
        }
    }

    /// Converts to string slice if [`EvalValue::String`].
    pub fn as_str(&self) -> Option<&str> {
        match self {
            EvalValue::String(s) => Some(s.as_str()),
            _ => None,
        }
    }
}

enum ColumnCache {
    Numeric {
        raw: Vec<Option<f64>>,
        user_missing: Vec<bool>,
    },
    String {
        raw: Vec<Option<String>>,
        user_missing: Vec<bool>,
    },
}

struct EvalContext {
    /// Keyed by uppercase variable name for case-insensitive SPSS lookup.
    columns: HashMap<String, ColumnCache>,
    rng: StdRng,
}

impl EvalContext {
    fn build(dataset: &Dataset, expr: &Expr, seed: Option<u64>) -> TransformResult<Self> {
        let mut refs = Vec::new();
        expr.referenced_variables(&mut refs);

        // Map uppercase -> canonical column name in dataset.
        let canonical: HashMap<String, String> = dataset
            .variable_names()
            .into_iter()
            .map(|n| (n.to_ascii_uppercase(), n.to_string()))
            .collect();

        let mut columns = HashMap::with_capacity(refs.len());
        for var_ref in refs {
            let upper = var_ref.to_ascii_uppercase();
            if upper == "$CASENUM" {
                continue;
            }
            let Some(actual_name) = canonical.get(&upper) else {
                return Err(TransformError::Core(StatError::VariableNotFound(var_ref)));
            };
            let Some(meta) = dataset.get_variable(actual_name) else {
                return Err(TransformError::Core(StatError::VariableNotFound(var_ref)));
            };
            if meta.var_type.is_string() {
                let raw = dataset.extract_valid_str(actual_name, true, false)?;
                let user_missing = raw
                    .iter()
                    .map(|opt| {
                        opt.as_deref()
                            .is_some_and(|s| meta.missing_values.is_user_missing_str(s))
                    })
                    .collect();
                columns.insert(upper, ColumnCache::String { raw, user_missing });
            } else {
                let raw = dataset.extract_valid_f64(actual_name, true, false)?;
                let user_missing = raw
                    .iter()
                    .map(|opt| opt.is_some_and(|v| meta.missing_values.is_user_missing_f64(v)))
                    .collect();
                columns.insert(upper, ColumnCache::Numeric { raw, user_missing });
            }
        }

        let resolved_seed = seed.unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0x57A7_00BA_2026)
        });

        Ok(Self {
            columns,
            rng: StdRng::seed_from_u64(resolved_seed),
        })
    }

    fn read_var(&self, name: &str, row: usize, ignore_user_missing: bool) -> EvalValue {
        let upper = name.to_ascii_uppercase();
        if upper == "$CASENUM" {
            return EvalValue::Number((row + 1) as f64);
        }
        match self.columns.get(&upper) {
            Some(ColumnCache::Numeric { raw, user_missing }) => {
                match raw.get(row).copied().flatten() {
                    Some(v) if v.is_finite() => {
                        if !ignore_user_missing && user_missing.get(row).copied().unwrap_or(false) {
                            EvalValue::Missing
                        } else {
                            EvalValue::Number(v)
                        }
                    }
                    _ => EvalValue::Missing,
                }
            }
            Some(ColumnCache::String { raw, user_missing }) => {
                match raw.get(row).and_then(|o| o.as_ref()) {
                    Some(s) => {
                        if !ignore_user_missing && user_missing.get(row).copied().unwrap_or(false) {
                            EvalValue::Missing
                        } else {
                            EvalValue::String(s.clone())
                        }
                    }
                    None => EvalValue::Missing,
                }
            }
            None => EvalValue::Missing,
        }
    }

    fn is_sysmis_var(&self, name: &str, row: usize) -> bool {
        let upper = name.to_ascii_uppercase();
        if upper == "$CASENUM" {
            return false;
        }
        match self.columns.get(&upper) {
            Some(ColumnCache::Numeric { raw, .. }) => raw.get(row).copied().flatten().is_none(),
            Some(ColumnCache::String { raw, .. }) => {
                raw.get(row).and_then(|o| o.as_ref()).is_none()
            }
            None => true,
        }
    }

    fn is_any_missing_var(&self, name: &str, row: usize) -> bool {
        let upper = name.to_ascii_uppercase();
        if upper == "$CASENUM" {
            return false;
        }
        match self.columns.get(&upper) {
            Some(ColumnCache::Numeric { raw, user_missing }) => {
                raw.get(row).copied().flatten().is_none()
                    || user_missing.get(row).copied().unwrap_or(false)
            }
            Some(ColumnCache::String { raw, user_missing }) => {
                raw.get(row).and_then(|o| o.as_ref()).is_none()
                    || user_missing.get(row).copied().unwrap_or(false)
            }
            None => true,
        }
    }
}

fn num_or_missing(v: f64) -> EvalValue {
    if v.is_finite() {
        EvalValue::Number(v)
    } else {
        EvalValue::Missing
    }
}

fn expect_arity(name: &str, found: usize, min: usize, max: Option<usize>) -> TransformResult<()> {
    let ok = found >= min && max.is_none_or(|m| found <= m);
    if !ok {
        let expected = match max {
            Some(m) if m == min => format!("{min}"),
            Some(m) => format!("{min}..={m}"),
            None => format!("at least {min}"),
        };
        return Err(TransformError::InvalidArity {
            function: name.to_string(),
            expected,
            found,
        });
    }
    Ok(())
}

fn spss_secs_to_date(secs: f64) -> Option<NaiveDate> {
    let epoch = NaiveDate::from_ymd_opt(1582, 10, 14)?.and_hms_opt(0, 0, 0)?;
    let millis = (secs * 1000.0).round();
    if !millis.is_finite() {
        return None;
    }
    let delta = TimeDelta::try_milliseconds(millis as i64)?;
    epoch.checked_add_signed(delta).map(|dt| dt.date())
}

fn split_min_valid_suffix(name: &str) -> (&str, Option<usize>) {
    if let Some((base, suffix)) = name.rsplit_once('.') {
        if !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()) {
            if let Ok(k) = suffix.parse::<usize>() {
                return (base, Some(k));
            }
        }
    }
    (name, None)
}

fn eval_node(expr: &Expr, ctx: &mut EvalContext, row: usize) -> TransformResult<EvalValue> {
    match expr {
        Expr::Number(n) => Ok(num_or_missing(*n)),
        Expr::StringLit(s) => Ok(EvalValue::String(s.clone())),
        Expr::Bool(b) => Ok(EvalValue::Bool(*b)),
        Expr::MissingLiteral => Ok(EvalValue::Missing),
        Expr::Variable(v) => Ok(ctx.read_var(v, row, false)),
        Expr::Unary { op, expr } => {
            let val = eval_node(expr, ctx, row)?;
            match op {
                UnaryOp::Pos => Ok(val.as_f64().map_or(EvalValue::Missing, num_or_missing)),
                UnaryOp::Neg => Ok(val
                    .as_f64()
                    .map_or(EvalValue::Missing, |x| num_or_missing(-x))),
                UnaryOp::Not => Ok(val
                    .as_bool()
                    .map_or(EvalValue::Missing, |b| EvalValue::Bool(!b))),
            }
        }
        Expr::Binary { op, left, right } => eval_binary(*op, left, right, ctx, row),
        Expr::FunctionCall { name, args } => eval_function(name, args, ctx, row),
    }
}

fn eval_binary(
    op: BinaryOp,
    left: &Expr,
    right: &Expr,
    ctx: &mut EvalContext,
    row: usize,
) -> TransformResult<EvalValue> {
    // Three-valued logic for AND / OR.
    match op {
        BinaryOp::And => {
            let lv = eval_node(left, ctx, row)?.as_bool();
            let rv = eval_node(right, ctx, row)?.as_bool();
            return Ok(match (lv, rv) {
                (Some(false), _) | (_, Some(false)) => EvalValue::Bool(false),
                (Some(true), Some(true)) => EvalValue::Bool(true),
                _ => EvalValue::Missing,
            });
        }
        BinaryOp::Or => {
            let lv = eval_node(left, ctx, row)?.as_bool();
            let rv = eval_node(right, ctx, row)?.as_bool();
            return Ok(match (lv, rv) {
                (Some(true), _) | (_, Some(true)) => EvalValue::Bool(true),
                (Some(false), Some(false)) => EvalValue::Bool(false),
                _ => EvalValue::Missing,
            });
        }
        _ => {}
    }

    let lv = eval_node(left, ctx, row)?;
    let rv = eval_node(right, ctx, row)?;

    if matches!(lv, EvalValue::Missing) || matches!(rv, EvalValue::Missing) {
        return Ok(EvalValue::Missing);
    }

    match op {
        BinaryOp::Add => {
            if let (Some(a), Some(b)) = (lv.as_f64(), rv.as_f64()) {
                Ok(num_or_missing(a + b))
            } else if let (Some(a), Some(b)) = (lv.as_str(), rv.as_str()) {
                Ok(EvalValue::String(format!("{a}{b}")))
            } else {
                Ok(EvalValue::Missing)
            }
        }
        BinaryOp::Sub => Ok(match (lv.as_f64(), rv.as_f64()) {
            (Some(a), Some(b)) => num_or_missing(a - b),
            _ => EvalValue::Missing,
        }),
        BinaryOp::Mul => Ok(match (lv.as_f64(), rv.as_f64()) {
            (Some(a), Some(b)) => num_or_missing(a * b),
            _ => EvalValue::Missing,
        }),
        BinaryOp::Div => Ok(match (lv.as_f64(), rv.as_f64()) {
            (Some(a), Some(b)) if b != 0.0 => num_or_missing(a / b),
            _ => EvalValue::Missing,
        }),
        BinaryOp::Pow => Ok(match (lv.as_f64(), rv.as_f64()) {
            (Some(a), Some(b)) => num_or_missing(a.powf(b)),
            _ => EvalValue::Missing,
        }),
        BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
            let cmp = if let (Some(a), Some(b)) = (lv.as_f64(), rv.as_f64()) {
                a.partial_cmp(&b)
            } else if let (Some(a), Some(b)) = (lv.as_str(), rv.as_str()) {
                Some(a.trim_end_matches(' ').cmp(b.trim_end_matches(' ')))
            } else {
                None
            };
            let Some(ord) = cmp else {
                return Ok(EvalValue::Missing);
            };
            let res = match op {
                BinaryOp::Eq => ord.is_eq(),
                BinaryOp::Ne => ord.is_ne(),
                BinaryOp::Lt => ord.is_lt(),
                BinaryOp::Le => ord.is_le(),
                BinaryOp::Gt => ord.is_gt(),
                BinaryOp::Ge => ord.is_ge(),
                _ => false,
            };
            Ok(EvalValue::Bool(res))
        }
        BinaryOp::And | BinaryOp::Or => Ok(EvalValue::Missing),
    }
}

fn eval_function(
    name: &str,
    args: &[Expr],
    ctx: &mut EvalContext,
    row: usize,
) -> TransformResult<EvalValue> {
    // Special missing-inspection functions that inspect variable status directly.
    match name {
        "SYSMIS" => {
            expect_arity(name, args.len(), 1, Some(1))?;
            return match &args[0] {
                Expr::Variable(v) => Ok(EvalValue::Bool(ctx.is_sysmis_var(v, row))),
                other => {
                    let val = eval_node(other, ctx, row)?;
                    Ok(EvalValue::Bool(matches!(val, EvalValue::Missing)))
                }
            };
        }
        "MISSING" => {
            expect_arity(name, args.len(), 1, Some(1))?;
            return match &args[0] {
                Expr::Variable(v) => Ok(EvalValue::Bool(ctx.is_any_missing_var(v, row))),
                other => {
                    let val = eval_node(other, ctx, row)?;
                    Ok(EvalValue::Bool(matches!(val, EvalValue::Missing)))
                }
            };
        }
        "VALUE" => {
            expect_arity(name, args.len(), 1, Some(1))?;
            return match &args[0] {
                Expr::Variable(v) => Ok(ctx.read_var(v, row, true)),
                other => eval_node(other, ctx, row),
            };
        }
        _ => {}
    }

    // Evaluate positional arguments eagerly.
    let mut vals = Vec::with_capacity(args.len());
    for a in args {
        vals.push(eval_node(a, ctx, row)?);
    }

    // Row-wise statistical functions supporting `.k` minimum valid count suffix.
    let (base, suffix_k) = split_min_valid_suffix(name);
    match base {
        "SUM" | "MEAN" | "SD" | "VARIANCE" | "MIN" | "MAX" | "MEDIAN" | "CFVAR" => {
            expect_arity(name, vals.len(), 1, None)?;
            let nums: Vec<f64> = vals.iter().filter_map(EvalValue::as_f64).collect();
            let default_min = if matches!(base, "SD" | "VARIANCE" | "CFVAR") {
                2
            } else {
                1
            };
            let required = suffix_k.unwrap_or(default_min).max(default_min);
            if nums.len() < required {
                return Ok(EvalValue::Missing);
            }
            let n = nums.len() as f64;
            let sum: f64 = nums.iter().sum();
            let mean = sum / n;
            return Ok(match base {
                "SUM" => num_or_missing(sum),
                "MEAN" => num_or_missing(mean),
                "MIN" => nums
                    .iter()
                    .copied()
                    .reduce(f64::min)
                    .map_or(EvalValue::Missing, num_or_missing),
                "MAX" => nums
                    .iter()
                    .copied()
                    .reduce(f64::max)
                    .map_or(EvalValue::Missing, num_or_missing),
                "MEDIAN" => {
                    let mut sorted = nums;
                    sorted.sort_by(f64::total_cmp);
                    let mid = sorted.len() / 2;
                    let med = if sorted.len() % 2 == 1 {
                        sorted[mid]
                    } else {
                        (sorted[mid - 1] + sorted[mid]) * 0.5
                    };
                    num_or_missing(med)
                }
                "VARIANCE" => {
                    let ss: f64 = nums.iter().map(|x| (x - mean).powi(2)).sum();
                    num_or_missing(ss / (n - 1.0))
                }
                "SD" => {
                    let ss: f64 = nums.iter().map(|x| (x - mean).powi(2)).sum();
                    num_or_missing((ss / (n - 1.0)).sqrt())
                }
                "CFVAR" => {
                    if mean == 0.0 {
                        EvalValue::Missing
                    } else {
                        let ss: f64 = nums.iter().map(|x| (x - mean).powi(2)).sum();
                        num_or_missing((ss / (n - 1.0)).sqrt() / mean)
                    }
                }
                _ => EvalValue::Missing,
            });
        }
        _ => {}
    }

    match name {
        // --- Math ---
        "ABS" => {
            expect_arity(name, vals.len(), 1, Some(1))?;
            Ok(vals[0]
                .as_f64()
                .map_or(EvalValue::Missing, |x| num_or_missing(x.abs())))
        }
        "SQRT" => {
            expect_arity(name, vals.len(), 1, Some(1))?;
            Ok(vals[0]
                .as_f64()
                .filter(|&x| x >= 0.0)
                .map_or(EvalValue::Missing, |x| num_or_missing(x.sqrt())))
        }
        "LN" => {
            expect_arity(name, vals.len(), 1, Some(1))?;
            Ok(vals[0]
                .as_f64()
                .filter(|&x| x > 0.0)
                .map_or(EvalValue::Missing, |x| num_or_missing(x.ln())))
        }
        "LG10" => {
            expect_arity(name, vals.len(), 1, Some(1))?;
            Ok(vals[0]
                .as_f64()
                .filter(|&x| x > 0.0)
                .map_or(EvalValue::Missing, |x| num_or_missing(x.log10())))
        }
        "EXP" => {
            expect_arity(name, vals.len(), 1, Some(1))?;
            Ok(vals[0]
                .as_f64()
                .map_or(EvalValue::Missing, |x| num_or_missing(x.exp())))
        }
        "MOD" => {
            expect_arity(name, vals.len(), 2, Some(2))?;
            Ok(match (vals[0].as_f64(), vals[1].as_f64()) {
                (Some(a), Some(b)) if b != 0.0 => num_or_missing(a % b),
                _ => EvalValue::Missing,
            })
        }
        "RND" => {
            expect_arity(name, vals.len(), 1, Some(2))?;
            Ok(match vals[0].as_f64() {
                Some(x) => {
                    let step = vals.get(1).and_then(EvalValue::as_f64).unwrap_or(1.0);
                    if step == 0.0 {
                        EvalValue::Missing
                    } else {
                        num_or_missing((x / step).round() * step)
                    }
                }
                None => EvalValue::Missing,
            })
        }
        "TRUNC" => {
            expect_arity(name, vals.len(), 1, Some(2))?;
            Ok(match vals[0].as_f64() {
                Some(x) => {
                    let step = vals.get(1).and_then(EvalValue::as_f64).unwrap_or(1.0);
                    if step == 0.0 {
                        EvalValue::Missing
                    } else {
                        num_or_missing((x / step).trunc() * step)
                    }
                }
                None => EvalValue::Missing,
            })
        }
        "SIN" => {
            expect_arity(name, vals.len(), 1, Some(1))?;
            Ok(vals[0]
                .as_f64()
                .map_or(EvalValue::Missing, |x| num_or_missing(x.sin())))
        }
        "COS" => {
            expect_arity(name, vals.len(), 1, Some(1))?;
            Ok(vals[0]
                .as_f64()
                .map_or(EvalValue::Missing, |x| num_or_missing(x.cos())))
        }
        "TAN" => {
            expect_arity(name, vals.len(), 1, Some(1))?;
            Ok(vals[0]
                .as_f64()
                .map_or(EvalValue::Missing, |x| num_or_missing(x.tan())))
        }
        "ARSIN" => {
            expect_arity(name, vals.len(), 1, Some(1))?;
            Ok(vals[0]
                .as_f64()
                .filter(|&x| (-1.0..=1.0).contains(&x))
                .map_or(EvalValue::Missing, |x| num_or_missing(x.asin())))
        }
        "ARTAN" => {
            expect_arity(name, vals.len(), 1, Some(1))?;
            Ok(vals[0]
                .as_f64()
                .map_or(EvalValue::Missing, |x| num_or_missing(x.atan())))
        }

        // --- Missing & membership helpers ---
        "NMISS" => {
            expect_arity(name, vals.len(), 1, None)?;
            let count = vals
                .iter()
                .filter(|v| matches!(v, EvalValue::Missing))
                .count();
            Ok(EvalValue::Number(count as f64))
        }
        "NVALID" => {
            expect_arity(name, vals.len(), 1, None)?;
            let count = vals
                .iter()
                .filter(|v| !matches!(v, EvalValue::Missing))
                .count();
            Ok(EvalValue::Number(count as f64))
        }
        "ANY" => {
            expect_arity(name, vals.len(), 2, None)?;
            if matches!(vals[0], EvalValue::Missing) {
                return Ok(EvalValue::Missing);
            }
            let mut saw_missing = false;
            for cand in &vals[1..] {
                if matches!(cand, EvalValue::Missing) {
                    saw_missing = true;
                    continue;
                }
                let eq = match (&vals[0], cand) {
                    (EvalValue::Number(a), EvalValue::Number(b)) => (a - b).abs() == 0.0,
                    (EvalValue::String(a), EvalValue::String(b)) => {
                        a.trim_end_matches(' ') == b.trim_end_matches(' ')
                    }
                    _ => false,
                };
                if eq {
                    return Ok(EvalValue::Bool(true));
                }
            }
            if saw_missing {
                Ok(EvalValue::Missing)
            } else {
                Ok(EvalValue::Bool(false))
            }
        }
        "RANGE" => {
            expect_arity(name, vals.len(), 3, None)?;
            if (vals.len() - 1) % 2 != 0 {
                return Err(TransformError::InvalidArity {
                    function: name.into(),
                    expected: "target plus (low, high) pairs".into(),
                    found: vals.len(),
                });
            }
            let Some(target) = vals[0].as_f64() else {
                return Ok(EvalValue::Missing);
            };
            let mut saw_missing = false;
            for pair in vals[1..].as_chunks::<2>().0 {
                match (pair[0].as_f64(), pair[1].as_f64()) {
                    (Some(lo), Some(hi)) => {
                        if target >= lo && target <= hi {
                            return Ok(EvalValue::Bool(true));
                        }
                    }
                    _ => saw_missing = true,
                }
            }
            if saw_missing {
                Ok(EvalValue::Missing)
            } else {
                Ok(EvalValue::Bool(false))
            }
        }

        // --- String functions (SPSS 1-based indexing) ---
        "LOWER" => {
            expect_arity(name, vals.len(), 1, Some(1))?;
            Ok(vals[0]
                .as_str()
                .map_or(EvalValue::Missing, |s| EvalValue::String(s.to_lowercase())))
        }
        "UPCASE" | "UPPER" => {
            expect_arity(name, vals.len(), 1, Some(1))?;
            Ok(vals[0]
                .as_str()
                .map_or(EvalValue::Missing, |s| EvalValue::String(s.to_uppercase())))
        }
        "LENGTH" | "CHAR.LENGTH" => {
            expect_arity(name, vals.len(), 1, Some(1))?;
            Ok(vals[0].as_str().map_or(EvalValue::Missing, |s| {
                EvalValue::Number(s.chars().count() as f64)
            }))
        }
        "SUBSTR" | "CHAR.SUBSTR" => {
            expect_arity(name, vals.len(), 2, Some(3))?;
            let Some(s) = vals[0].as_str() else {
                return Ok(EvalValue::Missing);
            };
            let Some(start_f) = vals[1].as_f64() else {
                return Ok(EvalValue::Missing);
            };
            let start_1 = start_f.trunc() as isize;
            if start_1 < 1 {
                return Ok(EvalValue::String(String::new()));
            }
            let start_0 = (start_1 - 1) as usize;
            let chars: Vec<char> = s.chars().collect();
            if start_0 >= chars.len() {
                return Ok(EvalValue::String(String::new()));
            }
            let taken: String = if let Some(len_val) = vals.get(2) {
                let Some(len_f) = len_val.as_f64() else {
                    return Ok(EvalValue::Missing);
                };
                let count = len_f.trunc().max(0.0) as usize;
                chars.iter().skip(start_0).take(count).collect()
            } else {
                chars.iter().skip(start_0).collect()
            };
            Ok(EvalValue::String(taken))
        }
        "CONCAT" => {
            expect_arity(name, vals.len(), 1, None)?;
            let mut out = String::new();
            for v in &vals {
                match v {
                    EvalValue::String(s) => out.push_str(s),
                    EvalValue::Number(n) => out.push_str(&format!("{n}")),
                    EvalValue::Bool(b) => out.push_str(if *b { "1" } else { "0" }),
                    EvalValue::Missing => {}
                }
            }
            Ok(EvalValue::String(out))
        }
        "LTRIM" => {
            expect_arity(name, vals.len(), 1, Some(2))?;
            let Some(s) = vals[0].as_str() else {
                return Ok(EvalValue::Missing);
            };
            let trimmed = if let Some(pad) = vals.get(1).and_then(EvalValue::as_str) {
                if let Some(ch) = pad.chars().next() {
                    s.trim_start_matches(ch)
                } else {
                    s
                }
            } else {
                s.trim_start()
            };
            Ok(EvalValue::String(trimmed.to_string()))
        }
        "RTRIM" => {
            expect_arity(name, vals.len(), 1, Some(2))?;
            let Some(s) = vals[0].as_str() else {
                return Ok(EvalValue::Missing);
            };
            let trimmed = if let Some(pad) = vals.get(1).and_then(EvalValue::as_str) {
                if let Some(ch) = pad.chars().next() {
                    s.trim_end_matches(ch)
                } else {
                    s
                }
            } else {
                s.trim_end()
            };
            Ok(EvalValue::String(trimmed.to_string()))
        }
        "TRIM" => {
            expect_arity(name, vals.len(), 1, Some(1))?;
            Ok(vals[0].as_str().map_or(EvalValue::Missing, |s| {
                EvalValue::String(s.trim().to_string())
            }))
        }
        "REPLACE" => {
            expect_arity(name, vals.len(), 3, Some(4))?;
            let (Some(hay), Some(from), Some(to)) =
                (vals[0].as_str(), vals[1].as_str(), vals[2].as_str())
            else {
                return Ok(EvalValue::Missing);
            };
            if let Some(limit) = vals.get(3).and_then(EvalValue::as_f64) {
                let n = limit.trunc().max(0.0) as usize;
                Ok(EvalValue::String(hay.replacen(from, to, n)))
            } else {
                Ok(EvalValue::String(hay.replace(from, to)))
            }
        }
        "CHAR.INDEX" | "INDEX" => {
            expect_arity(name, vals.len(), 2, Some(2))?;
            let (Some(hay), Some(needle)) = (vals[0].as_str(), vals[1].as_str()) else {
                return Ok(EvalValue::Missing);
            };
            if needle.is_empty() {
                return Ok(EvalValue::Number(0.0));
            }
            let pos = hay
                .find(needle)
                .map(|byte_idx| hay[..byte_idx].chars().count() + 1)
                .unwrap_or(0);
            Ok(EvalValue::Number(pos as f64))
        }
        "LPAD" => {
            expect_arity(name, vals.len(), 2, Some(3))?;
            let (Some(s), Some(len_f)) = (vals[0].as_str(), vals[1].as_f64()) else {
                return Ok(EvalValue::Missing);
            };
            let target = len_f.trunc().max(0.0) as usize;
            let pad_ch = vals
                .get(2)
                .and_then(EvalValue::as_str)
                .and_then(|p| p.chars().next())
                .unwrap_or(' ');
            let cur_len = s.chars().count();
            if cur_len >= target {
                Ok(EvalValue::String(s.to_string()))
            } else {
                let mut out: String = std::iter::repeat_n(pad_ch, target - cur_len).collect();
                out.push_str(s);
                Ok(EvalValue::String(out))
            }
        }
        "RPAD" => {
            expect_arity(name, vals.len(), 2, Some(3))?;
            let (Some(s), Some(len_f)) = (vals[0].as_str(), vals[1].as_f64()) else {
                return Ok(EvalValue::Missing);
            };
            let target = len_f.trunc().max(0.0) as usize;
            let pad_ch = vals
                .get(2)
                .and_then(EvalValue::as_str)
                .and_then(|p| p.chars().next())
                .unwrap_or(' ');
            let cur_len = s.chars().count();
            if cur_len >= target {
                Ok(EvalValue::String(s.to_string()))
            } else {
                let mut out = s.to_string();
                out.extend(std::iter::repeat_n(pad_ch, target - cur_len));
                Ok(EvalValue::String(out))
            }
        }
        "NUMBER" => {
            expect_arity(name, vals.len(), 1, Some(2))?;
            match &vals[0] {
                EvalValue::Number(n) => Ok(num_or_missing(*n)),
                EvalValue::String(s) => {
                    let t = s.trim();
                    let parsed = t.parse::<f64>().ok().or_else(|| {
                        if !t.contains('.') && t.matches(',').count() == 1 {
                            t.replace(',', ".").parse::<f64>().ok()
                        } else {
                            None
                        }
                    });
                    Ok(parsed.map_or(EvalValue::Missing, num_or_missing))
                }
                _ => Ok(EvalValue::Missing),
            }
        }
        "STRING" => {
            expect_arity(name, vals.len(), 1, Some(2))?;
            let Some(n) = vals[0].as_f64() else {
                return Ok(EvalValue::Missing);
            };
            let dec = vals
                .get(1)
                .and_then(EvalValue::as_f64)
                .map(|d| d.trunc().clamp(0.0, 16.0) as usize)
                .unwrap_or(0);
            Ok(EvalValue::String(format!("{n:.dec$}")))
        }

        // --- Random distributions ---
        "RV.UNIFORM" => {
            expect_arity(name, vals.len(), 2, Some(2))?;
            let (Some(lo), Some(hi)) = (vals[0].as_f64(), vals[1].as_f64()) else {
                return Ok(EvalValue::Missing);
            };
            if lo >= hi {
                return Ok(if (lo - hi).abs() == 0.0 {
                    EvalValue::Number(lo)
                } else {
                    EvalValue::Missing
                });
            }
            match Uniform::new(lo, hi) {
                Ok(dist) => Ok(num_or_missing(dist.sample(&mut ctx.rng))),
                Err(_) => Ok(EvalValue::Missing),
            }
        }
        "UNIFORM" => {
            expect_arity(name, vals.len(), 1, Some(1))?;
            let Some(hi) = vals[0].as_f64() else {
                return Ok(EvalValue::Missing);
            };
            if hi <= 0.0 {
                return Ok(EvalValue::Missing);
            }
            match Uniform::new(0.0, hi) {
                Ok(dist) => Ok(num_or_missing(dist.sample(&mut ctx.rng))),
                Err(_) => Ok(EvalValue::Missing),
            }
        }
        "RV.NORMAL" => {
            expect_arity(name, vals.len(), 2, Some(2))?;
            let (Some(mean), Some(sd)) = (vals[0].as_f64(), vals[1].as_f64()) else {
                return Ok(EvalValue::Missing);
            };
            if sd < 0.0 {
                return Ok(EvalValue::Missing);
            }
            match Normal::new(mean, sd) {
                Ok(dist) => Ok(num_or_missing(dist.sample(&mut ctx.rng))),
                Err(_) => Ok(EvalValue::Missing),
            }
        }
        "NORMAL" => {
            expect_arity(name, vals.len(), 1, Some(1))?;
            let Some(sd) = vals[0].as_f64() else {
                return Ok(EvalValue::Missing);
            };
            if sd < 0.0 {
                return Ok(EvalValue::Missing);
            }
            match Normal::new(0.0, sd) {
                Ok(dist) => Ok(num_or_missing(dist.sample(&mut ctx.rng))),
                Err(_) => Ok(EvalValue::Missing),
            }
        }
        "RV.BERNOULLI" => {
            expect_arity(name, vals.len(), 1, Some(1))?;
            let Some(p) = vals[0].as_f64() else {
                return Ok(EvalValue::Missing);
            };
            match Bernoulli::new(p) {
                Ok(dist) => Ok(EvalValue::Number(if dist.sample(&mut ctx.rng) {
                    1.0
                } else {
                    0.0
                })),
                Err(_) => Ok(EvalValue::Missing),
            }
        }
        "RV.POISSON" => {
            expect_arity(name, vals.len(), 1, Some(1))?;
            let Some(lambda) = vals[0].as_f64() else {
                return Ok(EvalValue::Missing);
            };
            if lambda <= 0.0 {
                return Ok(EvalValue::Missing);
            }
            match Poisson::new(lambda) {
                Ok(dist) => Ok(num_or_missing(dist.sample(&mut ctx.rng))),
                Err(_) => Ok(EvalValue::Missing),
            }
        }

        // --- Date functions (SPSS epoch: seconds since 1582-10-14) ---
        "XDATE.YEAR" => {
            expect_arity(name, vals.len(), 1, Some(1))?;
            Ok(vals[0]
                .as_f64()
                .and_then(spss_secs_to_date)
                .map_or(EvalValue::Missing, |d| EvalValue::Number(d.year() as f64)))
        }
        "XDATE.MONTH" => {
            expect_arity(name, vals.len(), 1, Some(1))?;
            Ok(vals[0]
                .as_f64()
                .and_then(spss_secs_to_date)
                .map_or(EvalValue::Missing, |d| EvalValue::Number(d.month() as f64)))
        }
        "XDATE.MDAY" => {
            expect_arity(name, vals.len(), 1, Some(1))?;
            Ok(vals[0]
                .as_f64()
                .and_then(spss_secs_to_date)
                .map_or(EvalValue::Missing, |d| EvalValue::Number(d.day() as f64)))
        }
        "DATEDIFF" => {
            expect_arity(name, vals.len(), 3, Some(3))?;
            let (Some(d2), Some(d1), Some(unit)) =
                (vals[0].as_f64(), vals[1].as_f64(), vals[2].as_str())
            else {
                return Ok(EvalValue::Missing);
            };
            let diff_secs = d2 - d1;
            let result = match unit.trim().to_ascii_lowercase().as_str() {
                "seconds" | "second" => diff_secs.trunc(),
                "minutes" | "minute" => (diff_secs / 60.0).trunc(),
                "hours" | "hour" => (diff_secs / 3600.0).trunc(),
                "days" | "day" => (diff_secs / 86_400.0).trunc(),
                "weeks" | "week" => (diff_secs / (86_400.0 * 7.0)).trunc(),
                "months" | "month" => match (spss_secs_to_date(d2), spss_secs_to_date(d1)) {
                    (Some(a), Some(b)) => {
                        let months = (a.year() - b.year()) * 12
                            + (a.month() as i32 - b.month() as i32)
                            - if a.day() < b.day() { 1 } else { 0 };
                        months as f64
                    }
                    _ => return Ok(EvalValue::Missing),
                },
                "years" | "year" => match (spss_secs_to_date(d2), spss_secs_to_date(d1)) {
                    (Some(a), Some(b)) => {
                        let years = (a.year() - b.year())
                            - if (a.month(), a.day()) < (b.month(), b.day()) {
                                1
                            } else {
                                0
                            };
                        years as f64
                    }
                    _ => return Ok(EvalValue::Missing),
                },
                _ => return Ok(EvalValue::Missing),
            };
            Ok(num_or_missing(result))
        }

        _ => Err(TransformError::UnknownFunction(name.to_string())),
    }
}

/// Evaluates `expr` for every row in `dataset`, returning one [`EvalValue`] per case.
pub fn evaluate_expression(
    dataset: &Dataset,
    expr: &Expr,
    seed: Option<u64>,
) -> TransformResult<Vec<EvalValue>> {
    let mut ctx = EvalContext::build(dataset, expr, seed)?;
    let n = dataset.row_count();
    let mut out = Vec::with_capacity(n);
    for row in 0..n {
        out.push(eval_node(expr, &mut ctx, row)?);
    }
    Ok(out)
}

/// Validates that an expression parses cleanly, references only existing variables
/// (or `$CASENUM`), and invokes only known built-in SPSS functions.
pub fn validate_expression(dataset: &Dataset, input: &str) -> TransformResult<Expr> {
    let expr = crate::expr::parser::parse_expression(input)?;
    let mut refs = Vec::new();
    expr.referenced_variables(&mut refs);
    let known_vars: Vec<String> = dataset
        .variable_names()
        .into_iter()
        .map(|s| s.to_ascii_uppercase())
        .collect();
    for var in refs {
        let up = var.to_ascii_uppercase();
        if up != "$CASENUM" && !known_vars.iter().any(|k| k == &up) {
            return Err(TransformError::Core(StatError::VariableNotFound(var)));
        }
    }
    validate_functions_in_ast(&expr)?;
    Ok(expr)
}

const KNOWN_FUNCTIONS: &[&str] = &[
    "ABS",
    "SQRT",
    "LN",
    "LG10",
    "EXP",
    "MOD",
    "RND",
    "TRUNC",
    "SIN",
    "COS",
    "TAN",
    "ARSIN",
    "ARTAN",
    "SUM",
    "MEAN",
    "SD",
    "VARIANCE",
    "MIN",
    "MAX",
    "MEDIAN",
    "CFVAR",
    "SYSMIS",
    "MISSING",
    "VALUE",
    "NMISS",
    "NVALID",
    "ANY",
    "RANGE",
    "LOWER",
    "UPCASE",
    "UPPER",
    "LENGTH",
    "CHAR.LENGTH",
    "SUBSTR",
    "CHAR.SUBSTR",
    "CONCAT",
    "LTRIM",
    "RTRIM",
    "TRIM",
    "REPLACE",
    "CHAR.INDEX",
    "INDEX",
    "LPAD",
    "RPAD",
    "NUMBER",
    "STRING",
    "RV.UNIFORM",
    "RV.NORMAL",
    "RV.BERNOULLI",
    "RV.POISSON",
    "UNIFORM",
    "NORMAL",
    "XDATE.YEAR",
    "XDATE.MONTH",
    "XDATE.MDAY",
    "DATEDIFF",
];

fn validate_functions_in_ast(expr: &Expr) -> TransformResult<()> {
    match expr {
        Expr::FunctionCall { name, args } => {
            let (base, _) = split_min_valid_suffix(name);
            let is_known = KNOWN_FUNCTIONS.contains(&name.as_str())
                || matches!(
                    base,
                    "SUM" | "MEAN" | "SD" | "VARIANCE" | "MIN" | "MAX" | "MEDIAN" | "CFVAR"
                );
            if !is_known {
                return Err(TransformError::UnknownFunction(name.clone()));
            }
            for a in args {
                validate_functions_in_ast(a)?;
            }
            Ok(())
        }
        Expr::Unary { expr, .. } => validate_functions_in_ast(expr),
        Expr::Binary { left, right, .. } => {
            validate_functions_in_ast(left)?;
            validate_functions_in_ast(right)
        }
        _ => Ok(()),
    }
}

/// Evaluates an optional `IF` condition expression into a per-row boolean mask.
/// Rows where the condition evaluates to `Missing` or `false` become `false`.
pub fn evaluate_if_mask(
    dataset: &Dataset,
    if_condition: Option<&str>,
    seed: Option<u64>,
) -> TransformResult<Vec<bool>> {
    let n = dataset.row_count();
    let Some(cond) = if_condition.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(vec![true; n]);
    };
    let ast = validate_expression(dataset, cond)?;
    let values = evaluate_expression(dataset, &ast, seed)?;
    Ok(values
        .into_iter()
        .map(|v| v.as_bool().unwrap_or(false))
        .collect())
}
