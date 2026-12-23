//! Recursive-descent parser with Python's operator precedence.

use super::functions::Function;
use super::lexer::{Token, invalid, tokenize};
use super::value::FormulaValue;
use crate::error::{DomainError, DomainResult};

/// Deepest nesting accepted, so evaluation cannot exhaust the stack.
const MAX_DEPTH: usize = 200;
/// Longest chain of operators at one level, for the same reason.
const MAX_CHAIN: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum UnaryOp {
    Neg,
    Pos,
    Not,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CompareOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone)]
pub(super) enum Expr {
    Constant(FormulaValue),
    Name(String),
    Unary(UnaryOp, Box<Expr>),
    Binary(BinaryOp, Box<Expr>, Box<Expr>),
    And(Vec<Expr>),
    Or(Vec<Expr>),
    Compare(Box<Expr>, Vec<(CompareOp, Expr)>),
    If {
        test: Box<Expr>,
        then: Box<Expr>,
        otherwise: Box<Expr>,
    },
    /// `None` for a function that does not exist.
    Call(Option<Function>, Vec<Expr>),
}

impl Expr {
    pub(super) fn validate(&self) -> DomainResult<()> {
        match self {
            Self::Constant(_) => Ok(()),
            Self::Name(name) => Err(unsupported_name(name)),
            Self::Unary(_, operand) => operand.validate(),
            Self::Binary(_, left, right) => left.validate().and_then(|()| right.validate()),
            Self::And(items) | Self::Or(items) => items.iter().try_for_each(Self::validate),
            Self::Compare(first, rest) => {
                first.validate()?;
                rest.iter().try_for_each(|(_, item)| item.validate())
            }
            Self::If {
                test,
                then,
                otherwise,
            } => [test, then, otherwise]
                .into_iter()
                .try_for_each(|part| part.validate()),
            Self::Call(None, _) => Err(unsupported_call()),
            Self::Call(Some(_), arguments) => arguments.iter().try_for_each(Self::validate),
        }
    }
}

pub(super) fn unsupported_name(name: &str) -> DomainError {
    let name = crate::pyvalue::str_repr(name);
    DomainError::validation(format!("unsupported name in formula: {name}"))
}

pub(super) fn unsupported_call() -> DomainError {
    DomainError::validation("unsupported function call in formula")
}

pub(super) fn parse(source: &str) -> DomainResult<Expr> {
    let mut parser = Parser {
        tokens: tokenize(source)?,
        at: 0,
        depth: 0,
    };
    let expression = parser.ternary()?;
    if parser.at < parser.tokens.len() {
        return Err(invalid("invalid syntax"));
    }
    Ok(expression)
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    depth: usize,
}

type Level = fn(&mut Parser) -> DomainResult<Expr>;

impl Parser {
    fn accept(&mut self, op: &str) -> bool {
        let found = matches!(self.tokens.get(self.at), Some(Token::Op(next)) if *next == op);
        self.at += usize::from(found);
        found
    }

    fn accept_word(&mut self, word: &str) -> bool {
        let found = matches!(self.tokens.get(self.at), Some(Token::Name(next)) if next == word);
        self.at += usize::from(found);
        found
    }

    fn expect(&mut self, op: &str) -> DomainResult<()> {
        if self.accept(op) {
            Ok(())
        } else {
            Err(invalid("invalid syntax"))
        }
    }

    fn nested(&mut self, parse: Level) -> DomainResult<Expr> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(invalid("too many nested expressions"));
        }
        let expression = parse(self);
        self.depth -= 1;
        expression
    }

    fn ternary(&mut self) -> DomainResult<Expr> {
        let then = self.or()?;
        if !self.accept_word("if") {
            return Ok(then);
        }
        let test = self.or()?;
        if !self.accept_word("else") {
            return Err(invalid("expected 'else' after 'if' expression"));
        }
        let otherwise = self.nested(Self::ternary)?;
        Ok(Expr::If {
            test: Box::new(test),
            then: Box::new(then),
            otherwise: Box::new(otherwise),
        })
    }

    fn or(&mut self) -> DomainResult<Expr> {
        self.joined("or", Self::and, Expr::Or)
    }

    fn and(&mut self) -> DomainResult<Expr> {
        self.joined("and", Self::not, Expr::And)
    }

    fn joined(
        &mut self,
        word: &str,
        operand: Level,
        build: fn(Vec<Expr>) -> Expr,
    ) -> DomainResult<Expr> {
        let first = operand(self)?;
        let mut items = vec![first];
        while self.accept_word(word) {
            items.push(operand(self)?);
        }
        Ok(if items.len() == 1 {
            items.remove(0)
        } else {
            build(items)
        })
    }

    fn not(&mut self) -> DomainResult<Expr> {
        if self.accept_word("not") {
            let operand = self.nested(Self::not)?;
            return Ok(Expr::Unary(UnaryOp::Not, Box::new(operand)));
        }
        self.comparison()
    }

    fn comparison(&mut self) -> DomainResult<Expr> {
        let first = self.sum()?;
        let mut rest = Vec::new();
        while let Some(op) = self.compare_op() {
            rest.push((op, self.sum()?));
        }
        Ok(if rest.is_empty() {
            first
        } else {
            Expr::Compare(Box::new(first), rest)
        })
    }

    fn compare_op(&mut self) -> Option<CompareOp> {
        use CompareOp::{Eq, Ge, Gt, Le, Lt, Ne};
        let ops = [
            ("==", Eq),
            ("!=", Ne),
            ("<=", Le),
            (">=", Ge),
            ("<", Lt),
            (">", Gt),
        ];
        ops.into_iter()
            .find(|(text, _)| self.accept(text))
            .map(|(_, op)| op)
    }

    fn sum(&mut self) -> DomainResult<Expr> {
        self.binary(&[("+", BinaryOp::Add), ("-", BinaryOp::Sub)], Self::product)
    }

    fn product(&mut self) -> DomainResult<Expr> {
        let ops = [
            ("*", BinaryOp::Mul),
            ("/", BinaryOp::Div),
            ("%", BinaryOp::Mod),
        ];
        self.binary(&ops, Self::unary)
    }

    fn binary(&mut self, ops: &[(&str, BinaryOp)], operand: Level) -> DomainResult<Expr> {
        let mut left = operand(self)?;
        for _ in 0..MAX_CHAIN {
            let Some((_, op)) = ops.iter().find(|(text, _)| self.accept(text)) else {
                return Ok(left);
            };
            left = Expr::Binary(*op, Box::new(left), Box::new(operand(self)?));
        }
        Err(invalid("too many operators"))
    }

    fn unary(&mut self) -> DomainResult<Expr> {
        for (text, op) in [("-", UnaryOp::Neg), ("+", UnaryOp::Pos)] {
            if self.accept(text) {
                return Ok(Expr::Unary(op, Box::new(self.nested(Self::unary)?)));
            }
        }
        let base = self.call()?;
        if !self.accept("**") {
            return Ok(base);
        }
        let exponent = self.nested(Self::unary)?;
        Ok(Expr::Binary(
            BinaryOp::Pow,
            Box::new(base),
            Box::new(exponent),
        ))
    }

    fn call(&mut self) -> DomainResult<Expr> {
        let target = self.atom()?;
        if !self.accept("(") {
            return Ok(target);
        }
        let arguments = self.arguments()?;
        if self.accept("(") {
            return Err(unsupported_call()); // calling the result of a call
        }
        let Expr::Name(name) = target else {
            return Err(unsupported_call());
        };
        Ok(Expr::Call(Function::named(&name), arguments))
    }

    fn arguments(&mut self) -> DomainResult<Vec<Expr>> {
        let mut arguments = Vec::new();
        while !self.accept(")") {
            arguments.push(self.nested(Self::ternary)?);
            if self.accept("=") {
                return Err(DomainError::validation(
                    "keyword arguments are not supported in formulas",
                ));
            }
            if !self.accept(",") {
                self.expect(")")?;
                break;
            }
        }
        Ok(arguments)
    }

    fn atom(&mut self) -> DomainResult<Expr> {
        let token = self.tokens.get(self.at).cloned();
        self.at += 1;
        match token {
            Some(Token::Int(value)) => Ok(Expr::Constant(FormulaValue::Int(value))),
            Some(Token::Float(value)) => Ok(Expr::Constant(FormulaValue::Float(value))),
            Some(Token::Opaque) => Ok(Expr::Constant(FormulaValue::None)),
            Some(Token::Str(text)) => Ok(Expr::Constant(FormulaValue::Str(self.adjacent(text)))),
            Some(Token::Op("(")) => {
                let inner = self.nested(Self::ternary)?;
                self.expect(")")?;
                Ok(inner)
            }
            Some(Token::Name(name)) => self.name(name),
            _ => Err(invalid("invalid syntax")),
        }
    }

    /// Neighbouring string literals join into one.
    fn adjacent(&mut self, mut text: String) -> String {
        while let Some(Token::Str(next)) = self.tokens.get(self.at) {
            text.push_str(next);
            self.at += 1;
        }
        text
    }

    fn name(&self, name: String) -> DomainResult<Expr> {
        let before_call = matches!(self.tokens.get(self.at), Some(Token::Op("(")));
        match name.as_str() {
            "True" => Ok(Expr::Constant(FormulaValue::Bool(true))),
            "False" => Ok(Expr::Constant(FormulaValue::Bool(false))),
            "None" => Ok(Expr::Constant(FormulaValue::None)),
            "if" if before_call => Ok(Expr::Name(name)),
            _ if KEYWORDS.contains(&name.as_str()) => Err(invalid("invalid syntax")),
            _ => Ok(Expr::Name(name)),
        }
    }
}

const KEYWORDS: [&str; 32] = [
    "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif",
    "else", "except", "finally", "for", "from", "global", "if", "import", "in", "is", "lambda",
    "nonlocal", "not", "or", "pass", "raise", "return", "try", "while", "with", "yield",
];
