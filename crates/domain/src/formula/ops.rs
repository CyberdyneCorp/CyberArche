//! Operators with Python's type rules. `None` means Python would have raised.

use super::parser::{BinaryOp, CompareOp, UnaryOp};
use super::value::FormulaValue::{self, Bool, DateTime, Delta, Float, Int, List, Str};
use crate::pyvalue::{Num, py_eq};
use serde_json::Value;
use std::cmp::Ordering;

/// Longest text or list that repetition may build.
const MAX_REPEATED: usize = 1_000_000;

pub(super) fn unary(op: UnaryOp, value: &FormulaValue) -> Option<FormulaValue> {
    if op == UnaryOp::Not {
        return Some(Bool(!value.truthy()));
    }
    if let Delta(micros) = value {
        return Some(Delta(if op == UnaryOp::Neg {
            micros.checked_neg()?
        } else {
            *micros
        }));
    }
    Some(match (op, value.operand()?) {
        (UnaryOp::Neg, Num::Int(number)) => Int(number.checked_neg()?),
        (UnaryOp::Neg, Num::Float(number)) => Float(-number),
        (_, number) => number.into(),
    })
}

pub(super) fn binary(
    op: BinaryOp,
    left: &FormulaValue,
    right: &FormulaValue,
) -> Option<FormulaValue> {
    let divides = matches!(op, BinaryOp::Div | BinaryOp::Mod);
    if divides && right.operand().is_some_and(|number| number.as_f64() == 0.0) {
        return Some(FormulaValue::None); // blank on division by zero
    }
    if let (Some(a), Some(b)) = (left.operand(), right.operand()) {
        return arithmetic(op, a, b);
    }
    match op {
        BinaryOp::Add => add(left, right),
        BinaryOp::Sub => subtract(left, right),
        BinaryOp::Mul => multiply(left, right),
        BinaryOp::Div => divide(left, right),
        BinaryOp::Mod => modulo(left, right),
        BinaryOp::Pow => None,
    }
}

fn arithmetic(op: BinaryOp, left: Num, right: Num) -> Option<FormulaValue> {
    if let (Num::Int(a), Num::Int(b)) = (left, right) {
        let exact = match op {
            BinaryOp::Add => a.checked_add(b),
            BinaryOp::Sub => a.checked_sub(b),
            BinaryOp::Mul => a.checked_mul(b),
            BinaryOp::Mod => floor_mod(a, b),
            BinaryOp::Pow => u32::try_from(b).ok().and_then(|b| a.checked_pow(b)),
            BinaryOp::Div => None,
        };
        // Past 128 bits an int continues as a float.
        if let Some(value) = exact {
            return Some(Int(value));
        }
    }
    let (a, b) = (left.as_f64(), right.as_f64());
    match op {
        BinaryOp::Add => Some(Float(a + b)),
        BinaryOp::Sub => Some(Float(a - b)),
        BinaryOp::Mul => Some(Float(a * b)),
        BinaryOp::Div => Some(Float(a / b)),
        BinaryOp::Mod => Some(Float(float_mod(a, b))),
        BinaryOp::Pow => float_pow(a, b).map(Float),
    }
}

/// Remainder with the divisor's sign.
fn floor_mod(a: i128, b: i128) -> Option<i128> {
    let rest = a.checked_rem(b)?;
    Some(if rest != 0 && (rest < 0) != (b < 0) {
        rest + b
    } else {
        rest
    })
}

fn float_mod(a: f64, b: f64) -> f64 {
    let rest = a % b;
    if rest == 0.0 {
        return 0.0_f64.copysign(b);
    }
    if (rest < 0.0) == (b < 0.0) {
        rest
    } else {
        rest + b
    }
}

/// Python raises on overflow and on zero to a negative power, and gives a
/// complex number for a fractional power of a negative one.
fn float_pow(a: f64, b: f64) -> Option<f64> {
    let fractional = a < 0.0 && a.is_finite() && b.is_finite() && b.fract() != 0.0;
    if fractional || (a == 0.0 && b < 0.0) {
        return None;
    }
    let value = a.powf(b);
    let overflowed = value.is_infinite() && a.is_finite() && b.is_finite();
    (!overflowed).then_some(value)
}

fn add(left: &FormulaValue, right: &FormulaValue) -> Option<FormulaValue> {
    match (left, right) {
        (Str(a), Str(b)) => Some(Str(format!("{a}{b}"))),
        (List(a), List(b)) => Some(List([a.as_slice(), b.as_slice()].concat())),
        (DateTime(date), Delta(micros)) | (Delta(micros), DateTime(date)) => {
            date.plus_micros(*micros).map(DateTime)
        }
        (Delta(a), Delta(b)) => a.checked_add(*b).map(Delta),
        _ => None,
    }
}

fn subtract(left: &FormulaValue, right: &FormulaValue) -> Option<FormulaValue> {
    match (left, right) {
        (DateTime(a), DateTime(b)) => a.micros_since(b).map(Delta),
        (DateTime(date), Delta(micros)) => date.plus_micros(micros.checked_neg()?).map(DateTime),
        (Delta(a), Delta(b)) => a.checked_sub(*b).map(Delta),
        _ => None,
    }
}

fn multiply(left: &FormulaValue, right: &FormulaValue) -> Option<FormulaValue> {
    let (value, count) = match (left.operand(), right.operand()) {
        (None, Some(count)) => (left, count),
        (Some(count), None) => (right, count),
        _ => return None,
    };
    if let Delta(micros) = value {
        return scale(*micros, count);
    }
    let Num::Int(count) = count else { return None };
    let count = usize::try_from(count.max(0)).ok()?;
    let fits = |len: usize| {
        len.checked_mul(count)
            .is_some_and(|total| total <= MAX_REPEATED)
    };
    match value {
        Str(text) if fits(text.len()) => Some(Str(text.repeat(count))),
        List(items) if fits(items.len()) => Some(List(
            std::iter::repeat_n(items, count)
                .flatten()
                .cloned()
                .collect(),
        )),
        _ => None,
    }
}

fn scale(micros: i64, factor: Num) -> Option<FormulaValue> {
    match factor {
        Num::Int(factor) => i128::from(micros)
            .checked_mul(factor)?
            .try_into()
            .ok()
            .map(Delta),
        Num::Float(factor) => rounded_micros(micros as f64 * factor),
    }
}

fn rounded_micros(value: f64) -> Option<FormulaValue> {
    (value.abs() < 9.2e18).then(|| Delta(value.round_ties_even() as i64))
}

fn divide(left: &FormulaValue, right: &FormulaValue) -> Option<FormulaValue> {
    let Delta(micros) = left else { return None };
    match right {
        Delta(0) => None,
        Delta(other) => Some(Float(*micros as f64 / *other as f64)),
        other => rounded_micros(*micros as f64 / other.operand()?.as_f64()),
    }
}

fn modulo(left: &FormulaValue, right: &FormulaValue) -> Option<FormulaValue> {
    match (left, right) {
        (Delta(a), Delta(b)) => floor_mod((*a).into(), (*b).into())?
            .try_into()
            .ok()
            .map(Delta),
        (Str(template), value) => percent_format(template, value).map(Str),
        _ => None,
    }
}

/// `"%s items" % value`, for the common conversions with a single value.
fn percent_format(template: &str, value: &FormulaValue) -> Option<String> {
    let mut out = String::new();
    let mut unused = Some(value);
    let mut rest = template;
    while let Some(at) = rest.find('%') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        if let Some(after) = rest.strip_prefix('%') {
            out.push('%');
            rest = after;
            continue;
        }
        let end = rest.find(|c: char| c.is_ascii_alphabetic())?;
        out.push_str(&convert(
            &rest[..end],
            rest.as_bytes()[end],
            unused.take()?,
        )?);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    // A leftover value is an error, except for a mapping or a list.
    let leftover_allowed = matches!(value, List(_) | FormulaValue::Dict(_));
    (unused.is_none() || leftover_allowed).then_some(out)
}

fn convert(spec: &str, kind: u8, value: &FormulaValue) -> Option<String> {
    let precision = match spec.strip_prefix('.') {
        Some(digits) => Some(
            digits
                .parse::<usize>()
                .ok()
                .filter(|digits| *digits <= 100)?,
        ),
        None if spec.is_empty() => None,
        None => return None,
    };
    match kind {
        b's' => {
            let text = value.py_str();
            Some(text.chars().take(precision.unwrap_or(usize::MAX)).collect())
        }
        b'd' | b'i' if precision.is_none() => match value.operand()? {
            Num::Int(number) => Some(number.to_string()),
            Num::Float(number) if number.is_finite() => Some(format!("{:.0}", number.trunc())),
            Num::Float(_) => None,
        },
        b'f' => Some(format!(
            "{:.*}",
            precision.unwrap_or(6),
            value.operand()?.as_f64()
        )),
        _ => None,
    }
}

pub(super) fn compare(op: CompareOp, left: &FormulaValue, right: &FormulaValue) -> Option<bool> {
    match op {
        CompareOp::Eq => return Some(equal(left, right)),
        CompareOp::Ne => return Some(!equal(left, right)),
        _ => {}
    }
    // Unordered numbers (NaN) compare false; other unordered types raise.
    if let (Some(a), Some(b)) = (left.operand(), right.operand()) {
        return Some(order_numbers(a, b).is_some_and(|order| holds(op, order)));
    }
    let order = match (left, right) {
        (Str(a), Str(b)) => a.cmp(b),
        (DateTime(a), DateTime(b)) => a.compare(b)?,
        (Delta(a), Delta(b)) => a.cmp(b),
        (List(a), List(b)) => return compare_lists(op, a, b),
        _ => return None,
    };
    Some(holds(op, order))
}

fn holds(op: CompareOp, order: Ordering) -> bool {
    match op {
        CompareOp::Eq => order.is_eq(),
        CompareOp::Ne => order.is_ne(),
        CompareOp::Lt => order.is_lt(),
        CompareOp::Le => order.is_le(),
        CompareOp::Gt => order.is_gt(),
        CompareOp::Ge => order.is_ge(),
    }
}

fn order_numbers(a: Num, b: Num) -> Option<Ordering> {
    match (a, b) {
        (Num::Int(a), Num::Int(b)) => Some(a.cmp(&b)),
        _ => a.as_f64().partial_cmp(&b.as_f64()),
    }
}

fn compare_lists(op: CompareOp, left: &[Value], right: &[Value]) -> Option<bool> {
    match left.iter().zip(right).find(|(a, b)| !py_eq(a, b)) {
        Some((a, b)) => compare(op, &a.into(), &b.into()),
        None => Some(holds(op, left.len().cmp(&right.len()))),
    }
}

fn equal(left: &FormulaValue, right: &FormulaValue) -> bool {
    if let (Some(a), Some(b)) = (left.operand(), right.operand()) {
        return order_numbers(a, b) == Some(Ordering::Equal);
    }
    match (left, right) {
        (List(a), List(b)) => a.len() == b.len() && a.iter().zip(b).all(|(x, y)| py_eq(x, y)),
        (DateTime(a), DateTime(b)) => a.compare(b) == Some(Ordering::Equal),
        _ => left == right,
    }
}
