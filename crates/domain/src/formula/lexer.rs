//! Tokens of the Python expression subset.

use crate::error::{DomainError, DomainResult};

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Token {
    Name(String),
    Int(i128),
    Float(f64),
    Str(String),
    /// A valid literal with no formula meaning (bytes, imaginary numbers, `...`).
    Opaque,
    Op(&'static str),
}

const OPERATORS: [&str; 16] = [
    "**", "==", "!=", "<=", ">=", "+", "-", "*", "/", "%", "<", ">", "(", ")", ",", "=",
];

pub(super) fn invalid(reason: &str) -> DomainError {
    DomainError::validation(format!("invalid formula: {reason}"))
}

pub(super) fn tokenize(source: &str) -> DomainResult<Vec<Token>> {
    let mut lexer = Lexer {
        chars: source.chars().collect(),
        at: 0,
        depth: 0,
    };
    let mut tokens = Vec::new();
    while let Some(token) = lexer.next_token()? {
        tokens.push(token);
    }
    Ok(tokens)
}

struct Lexer {
    chars: Vec<char>,
    at: usize,
    depth: usize,
}

impl Lexer {
    fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.at + ahead).copied()
    }

    fn starts_with(&self, text: &str) -> bool {
        text.chars()
            .enumerate()
            .all(|(index, c)| self.peek(index) == Some(c))
    }

    fn take_while(&mut self, accept: impl Fn(char) -> bool) -> String {
        let start = self.at;
        while self.peek(0).is_some_and(&accept) {
            self.at += 1;
        }
        self.chars[start..self.at].iter().collect()
    }

    fn next_token(&mut self) -> DomainResult<Option<Token>> {
        self.skip_blank()?;
        let Some(c) = self.peek(0) else {
            return Ok(None);
        };
        if c.is_ascii_digit() || (c == '.' && self.peek(1).is_some_and(|d| d.is_ascii_digit())) {
            return self.number().map(Some);
        }
        if let Some(prefix) = self.string_prefix() {
            return self.string(prefix).map(Some);
        }
        if c.is_alphabetic() || c == '_' {
            return Ok(Some(Token::Name(
                self.take_while(|c| c.is_alphanumeric() || c == '_'),
            )));
        }
        self.operator().map(Some)
    }

    /// Skips spaces and comments. A line break ends the formula unless it is
    /// inside parentheses.
    fn skip_blank(&mut self) -> DomainResult<()> {
        while let Some(c) = self.peek(0) {
            match c {
                ' ' | '\t' | '\u{c}' => self.at += 1,
                '#' => {
                    self.take_while(|c| c != '\n');
                }
                '\\' if self.peek(1) == Some('\n') => self.at += 2,
                '\n' | '\r' => {
                    self.at += 1;
                    if self.depth == 0 && !self.only_blank_left() {
                        return Err(invalid("invalid syntax"));
                    }
                }
                _ => break,
            }
        }
        Ok(())
    }

    fn only_blank_left(&self) -> bool {
        let rest: String = self.chars[self.at..].iter().collect();
        rest.lines()
            .all(|line| line.trim().is_empty() || line.trim().starts_with('#'))
    }

    fn operator(&mut self) -> DomainResult<Token> {
        if self.starts_with("...") {
            self.at += 3;
            return Ok(Token::Opaque);
        }
        if self.starts_with("//") {
            return Err(DomainError::validation(
                "unsupported expression in formula: FloorDiv",
            ));
        }
        let found = OPERATORS.into_iter().find(|op| self.starts_with(op));
        let op = found.ok_or_else(|| invalid("invalid syntax"))?;
        self.at += op.len();
        match op {
            "(" => self.depth += 1,
            ")" => self.depth = self.depth.saturating_sub(1),
            _ => {}
        }
        Ok(Token::Op(op))
    }

    fn number(&mut self) -> DomainResult<Token> {
        let radix = match (self.peek(0), self.peek(1).map(|c| c.to_ascii_lowercase())) {
            (Some('0'), Some('x')) => 16,
            (Some('0'), Some('o')) => 8,
            (Some('0'), Some('b')) => 2,
            _ => return self.decimal(),
        };
        self.at += 2;
        let text = self.take_while(|c| c.is_ascii_alphanumeric() || c == '_');
        let text = strip_underscores(text.strip_prefix('_').unwrap_or(&text))?;
        i128::from_str_radix(&text, radix)
            .map(Token::Int)
            .map_err(|_| invalid("invalid number literal"))
    }

    fn decimal(&mut self) -> DomainResult<Token> {
        let digit = |c: char| c.is_ascii_digit() || c == '_';
        let mut text = strip_underscores(&self.take_while(digit))?;
        let whole = text.clone();
        let mut float = false;
        if self.peek(0) == Some('.') {
            float = true;
            self.at += 1;
            text = format!("{text}.{}", strip_underscores(&self.take_while(digit))?);
        }
        if let Some(sign_len) = self.exponent() {
            float = true;
            let sign = if sign_len == 1 { self.peek(1) } else { None };
            self.at += 1 + sign_len;
            let exponent = strip_underscores(&self.take_while(digit))?;
            text = format!(
                "{text}e{}{exponent}",
                sign.map(String::from).unwrap_or_default()
            );
        }
        if self.peek(0).is_some_and(|c| c.eq_ignore_ascii_case(&'j')) {
            self.at += 1;
            return Ok(Token::Opaque);
        }
        if self
            .peek(0)
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
            && !self.at_keyword()
        {
            return Err(invalid("invalid decimal literal"));
        }
        if !float {
            return integer(&whole);
        }
        text.parse()
            .map(Token::Float)
            .map_err(|_| invalid("invalid decimal literal"))
    }

    /// Length of the exponent's sign when an exponent follows.
    fn exponent(&self) -> Option<usize> {
        self.peek(0).filter(|c| c.eq_ignore_ascii_case(&'e'))?;
        let signed = matches!(self.peek(1), Some('+' | '-'));
        let sign_len = usize::from(signed);
        self.peek(1 + sign_len)
            .filter(char::is_ascii_digit)
            .map(|_| sign_len)
    }

    /// Python still accepts a keyword straight after a number, as in `1if x`.
    fn at_keyword(&self) -> bool {
        ["and", "or", "if", "else"].iter().any(|word| {
            self.starts_with(word)
                && !self
                    .peek(word.len())
                    .is_some_and(|c| c.is_alphanumeric() || c == '_')
        })
    }

    fn string_prefix(&self) -> Option<usize> {
        let length = (0..=2).find(|at| !self.peek(*at).is_some_and(|c| c.is_ascii_alphabetic()))?;
        matches!(self.peek(length), Some('"' | '\'')).then_some(length)
    }

    fn string(&mut self, prefix_len: usize) -> DomainResult<Token> {
        let prefix: String = self
            .take_while(|c| c.is_ascii_alphabetic())
            .to_ascii_lowercase();
        debug_assert_eq!(prefix.len(), prefix_len);
        let (raw, bytes) = match prefix.as_str() {
            "" | "u" => (false, false),
            "r" => (true, false),
            "b" => (false, true),
            "rb" | "br" => (true, true),
            _ => {
                return Err(DomainError::validation(
                    "unsupported expression in formula: JoinedStr",
                ));
            }
        };
        let quote = self.peek(0).unwrap_or('"');
        let triple = [quote; 3].iter().collect::<String>();
        let end = if self.starts_with(&triple) {
            triple
        } else {
            quote.to_string()
        };
        self.at += end.len();
        let text = self.string_body(&end, raw)?;
        if !bytes {
            return Ok(Token::Str(text));
        }
        if text.is_ascii() {
            Ok(Token::Opaque)
        } else {
            Err(invalid("bytes can only be ASCII"))
        }
    }

    fn string_body(&mut self, end: &str, raw: bool) -> DomainResult<String> {
        let mut out = String::new();
        while !self.starts_with(end) {
            let c = self
                .peek(0)
                .ok_or_else(|| invalid("unterminated string literal"))?;
            self.at += 1;
            match c {
                '\n' if end.len() == 1 => return Err(invalid("unterminated string literal")),
                '\\' if raw => {
                    out.push(c);
                    out.extend(self.peek(0));
                    self.at += 1;
                }
                '\\' => self.escape(&mut out)?,
                _ => out.push(c),
            }
        }
        self.at += end.len();
        Ok(out)
    }

    fn escape(&mut self, out: &mut String) -> DomainResult<()> {
        let c = self
            .peek(0)
            .ok_or_else(|| invalid("unterminated string literal"))?;
        self.at += 1;
        let simple = match c {
            '\n' => return Ok(()),
            '\\' | '\'' | '"' => c,
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            'a' => '\u{7}',
            'b' => '\u{8}',
            'f' => '\u{c}',
            'v' => '\u{b}',
            'x' => self.code_point(2, 16)?,
            'u' => self.code_point(4, 16)?,
            'U' => self.code_point(8, 16)?,
            '0'..='7' => {
                self.at -= 1;
                let octal = (0..3).take_while(|i| matches!(self.peek(*i), Some('0'..='7')));
                self.code_point(octal.count(), 8)?
            }
            'N' => return Err(invalid("named characters are not supported")),
            other => {
                out.push('\\');
                other
            }
        };
        out.push(simple);
        Ok(())
    }

    fn code_point(&mut self, len: usize, radix: u32) -> DomainResult<char> {
        let digits: String = (0..len).filter_map(|index| self.peek(index)).collect();
        self.at += len;
        let valid = digits.chars().count() == len && digits.chars().all(|c| c.is_digit(radix));
        valid
            .then(|| {
                u32::from_str_radix(&digits, radix)
                    .ok()
                    .and_then(char::from_u32)
            })
            .flatten()
            .ok_or_else(|| invalid("invalid character escape"))
    }
}

fn integer(text: &str) -> DomainResult<Token> {
    if text.len() > 1 && text.starts_with('0') && text.bytes().any(|b| b != b'0') {
        return Err(invalid(
            "leading zeros in decimal integer literals are not permitted",
        ));
    }
    // An integer beyond 128 bits is kept as a float, which is all JSON clients see.
    let parsed = text.parse().map(Token::Int);
    parsed
        .or_else(|_| text.parse().map(Token::Float))
        .map_err(|_| invalid("invalid decimal literal"))
}

fn strip_underscores(text: &str) -> DomainResult<String> {
    if text.starts_with('_') || text.ends_with('_') || text.contains("__") {
        return Err(invalid("invalid decimal literal"));
    }
    Ok(text.replace('_', ""))
}
