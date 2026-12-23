use super::Resolver;
use super::ops;
use super::parser::{Expr, unsupported_call, unsupported_name};
use super::value::FormulaValue;
use crate::error::DomainError;
use chrono::{DateTime, Utc};

pub(super) struct Context<'a> {
    pub(super) resolver: Resolver<'a>,
    pub(super) now: DateTime<Utc>,
}

/// Why an evaluation stopped.
pub(super) enum Failure {
    /// Bad input for an operator or function: the cell shows blank.
    Blank,
    Unsupported(DomainError),
}

pub(super) type Outcome = Result<FormulaValue, Failure>;

/// `None` from an operation means Python would have raised.
pub(super) fn or_blank(value: Option<FormulaValue>) -> Outcome {
    value.ok_or(Failure::Blank)
}

pub(super) fn evaluate(expression: &Expr, context: &Context<'_>) -> Outcome {
    match expression {
        Expr::Constant(value) => Ok(value.clone()),
        Expr::Name(name) => Err(Failure::Unsupported(unsupported_name(name))),
        Expr::Unary(op, operand) => or_blank(ops::unary(*op, &evaluate(operand, context)?)),
        Expr::Binary(op, left, right) => {
            let left = evaluate(left, context)?;
            or_blank(ops::binary(*op, &left, &evaluate(right, context)?))
        }
        Expr::And(items) => first_where(items, context, |value| !value.truthy()),
        Expr::Or(items) => first_where(items, context, FormulaValue::truthy),
        Expr::Compare(first, rest) => {
            let mut left = evaluate(first, context)?;
            for (op, item) in rest {
                let right = evaluate(item, context)?;
                if !ops::compare(*op, &left, &right).ok_or(Failure::Blank)? {
                    return Ok(FormulaValue::Bool(false));
                }
                left = right;
            }
            Ok(FormulaValue::Bool(true))
        }
        Expr::If {
            test,
            then,
            otherwise,
        } => {
            let branch = if evaluate(test, context)?.truthy() {
                then
            } else {
                otherwise
            };
            evaluate(branch, context)
        }
        Expr::Call(None, _) => Err(Failure::Unsupported(unsupported_call())),
        Expr::Call(Some(function), arguments) => {
            let values: Result<Vec<_>, _> = arguments
                .iter()
                .map(|argument| evaluate(argument, context))
                .collect();
            or_blank(function.call(&values?, context))
        }
    }
}

/// The first operand that decides the result, else the last one.
fn first_where(
    items: &[Expr],
    context: &Context<'_>,
    decides: impl Fn(&FormulaValue) -> bool,
) -> Outcome {
    let mut value = FormulaValue::None;
    for item in items {
        value = evaluate(item, context)?;
        if decides(&value) {
            break;
        }
    }
    Ok(value)
}
