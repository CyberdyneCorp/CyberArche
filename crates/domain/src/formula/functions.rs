//! The functions a formula may call. `None` means the arguments do not fit.

use super::eval::Context;
use super::ops;
use super::parser::CompareOp;
use super::value::FormulaValue::{self, Bool, Float, Int, Str};
use crate::pyvalue::Num;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Function {
    Prop,
    Now,
    If,
    Round,
    Abs,
    Min,
    Max,
    Number,
    Date,
    DaysBetween,
    Concat,
    Length,
    Contains,
    Lower,
    Upper,
}

impl Function {
    pub(super) fn named(name: &str) -> Option<Self> {
        Some(match name {
            "prop" => Self::Prop,
            "now" => Self::Now,
            // The second spelling was reachable in stored formulas before.
            "if" | "__formula_if__" => Self::If,
            "round" => Self::Round,
            "abs" => Self::Abs,
            "min" => Self::Min,
            "max" => Self::Max,
            "number" => Self::Number,
            "date" => Self::Date,
            "days_between" => Self::DaysBetween,
            "concat" => Self::Concat,
            "length" => Self::Length,
            "contains" => Self::Contains,
            "lower" => Self::Lower,
            "upper" => Self::Upper,
            _ => return None,
        })
    }

    pub(super) fn call(self, args: &[FormulaValue], context: &Context<'_>) -> Option<FormulaValue> {
        match self {
            Self::Prop => Some((context.resolver)(&args.first()?.text())),
            Self::Now => Some(FormulaValue::DateTime(context.now.into())),
            Self::If => {
                let [test, then, otherwise] = args else {
                    return None;
                };
                Some(if test.truthy() { then } else { otherwise }.clone())
            }
            Self::Round => round(args),
            Self::Abs => number_or_none(args.first()?, absolute),
            Self::Min => Some(best(args, CompareOp::Lt)),
            Self::Max => Some(best(args, CompareOp::Gt)),
            Self::Number => number_or_none(args.first()?, |number| Some(number.into())),
            Self::Date => {
                let date = args.first()?.to_datetime();
                Some(date.map_or(FormulaValue::None, FormulaValue::DateTime))
            }
            Self::DaysBetween => days_between(args.first()?, args.get(1)?),
            Self::Concat => Some(Str(args.iter().map(FormulaValue::text).collect())),
            Self::Length => length(args.first()?),
            Self::Contains => Some(Bool(args.first()?.text().contains(&args.get(1)?.text()))),
            Self::Lower => Some(Str(args.first()?.text().to_lowercase())),
            Self::Upper => Some(Str(args.first()?.text().to_uppercase())),
        }
    }
}

fn number_or_none(
    value: &FormulaValue,
    apply: impl Fn(Num) -> Option<FormulaValue>,
) -> Option<FormulaValue> {
    value.to_number().map_or(Some(FormulaValue::None), apply)
}

fn absolute(number: Num) -> Option<FormulaValue> {
    Some(match number {
        Num::Int(value) => Int(value.checked_abs()?),
        Num::Float(value) => Float(value.abs()),
    })
}

fn best(args: &[FormulaValue], op: CompareOp) -> FormulaValue {
    let numbers = args
        .iter()
        .filter_map(FormulaValue::to_number)
        .map(FormulaValue::from);
    numbers
        .reduce(|best, next| {
            if ops::compare(op, &next, &best) == Some(true) {
                next
            } else {
                best
            }
        })
        .unwrap_or(FormulaValue::None)
}

fn days_between(start: &FormulaValue, end: &FormulaValue) -> Option<FormulaValue> {
    let (Some(start), Some(end)) = (start.to_datetime(), end.to_datetime()) else {
        return Some(FormulaValue::None);
    };
    Some(Int((end.local.date() - start.local.date())
        .num_days()
        .into()))
}

fn length(value: &FormulaValue) -> Option<FormulaValue> {
    let count = match value {
        FormulaValue::None => 0,
        FormulaValue::List(items) => items.len(),
        other => other.py_str().chars().count(),
    };
    Some(Int(count.try_into().ok()?))
}

fn round(args: &[FormulaValue]) -> Option<FormulaValue> {
    let Some(number) = args.first()?.to_number() else {
        return Some(FormulaValue::None);
    };
    let digits = args.get(1).map_or(Some(0), whole_number)?;
    match number {
        Num::Int(value) if digits >= 0 => Some(Int(value)),
        Num::Int(value) => Some(Int(round_int(value, digits.unsigned_abs())?)),
        Num::Float(value) => Some(Float(round_float(value, digits)?)),
    }
}

/// `int(value)`.
fn whole_number(value: &FormulaValue) -> Option<i64> {
    match value {
        Str(text) => text.trim().parse().ok(),
        other => match other.operand()? {
            Num::Int(value) => value.try_into().ok(),
            Num::Float(value) if value.is_finite() && value.abs() < 9e15 => Some(value as i64),
            Num::Float(_) => None,
        },
    }
}

/// Rounds to a power of ten, ties to even.
fn round_int(value: i128, zeros: u64) -> Option<i128> {
    let Some(unit) = u32::try_from(zeros)
        .ok()
        .and_then(|zeros| 10_i128.checked_pow(zeros))
    else {
        return Some(0);
    };
    let (quotient, rest) = (value.div_euclid(unit), value.rem_euclid(unit));
    let up = match (rest * 2).cmp(&unit) {
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => quotient % 2 != 0,
        std::cmp::Ordering::Greater => true,
    };
    (quotient + i128::from(up)).checked_mul(unit)
}

fn round_float(value: f64, digits: i64) -> Option<f64> {
    if !value.is_finite() || digits > 323 {
        return Some(value);
    }
    if digits < -308 {
        return Some(0.0_f64.copysign(value));
    }
    if let Ok(digits) = usize::try_from(digits) {
        // Formatting rounds the exact binary value, ties to even, as Python does.
        return format!("{value:.digits$}").parse().ok();
    }
    let unit = 10_f64.powi(i32::try_from(-digits).ok()?);
    let rounded = (value / unit).round_ties_even() * unit;
    rounded.is_finite().then_some(rounded)
}
