//! Safe, bounded evaluator for formula properties (collections-formula spec).
//!
//! A formula is a small expression over a row's other properties, such as
//! `prop("Price") * prop("Qty")` or `if(prop("Done"), "yes", "no")`. The syntax
//! is a subset of Python expressions. Only literals, operators and a fixed set
//! of functions exist, so a formula cannot run code.

mod eval;
mod functions;
mod lexer;
mod ops;
mod parser;
mod value;

pub use value::FormulaValue;

use crate::error::DomainResult;
use chrono::{DateTime, Utc};

/// Supplies the value behind `prop("Name")`.
pub type Resolver<'a> = &'a dyn Fn(&str) -> FormulaValue;

/// Checks syntax and allowed constructs.
pub fn validate_formula(source: &str) -> DomainResult<()> {
    parser::parse(source)?.validate()
}

/// Evaluates a formula. An evaluation error yields `FormulaValue::None`, so the
/// cell shows blank; only an unsupported construct is reported as an error.
pub fn evaluate_formula(
    source: &str,
    resolver: Resolver<'_>,
    now: DateTime<Utc>,
) -> DomainResult<FormulaValue> {
    let expression = parser::parse(source)?;
    match eval::evaluate(&expression, &eval::Context { resolver, now }) {
        Ok(value) => Ok(value),
        Err(eval::Failure::Blank) => Ok(FormulaValue::None),
        Err(eval::Failure::Unsupported(error)) => Err(error),
    }
}
