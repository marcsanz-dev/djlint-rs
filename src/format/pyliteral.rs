//! `ast.literal_eval` and `str()` of what it returns, for the arguments of
//! function calls that are no JSON5.
//!
//! Only literals evaluate, so the parser reads those alone: anything else is
//! an error to Python too, whether a syntax error or a "malformed node".
//! What it does not cover is `\N{NAME}`, for which it holds no names of
//! characters: such a string is taken for an error, which leaves the text as
//! it is written.

use std::collections::HashMap;

use crate::python::{code_points_repr, float_repr};

/// The most digits Python converts between `int` and `str`.
pub const MAX_INT_DIGITS: usize = 4300;
/// The most brackets Python's tokenizer lets nest.
pub const MAX_NESTING: usize = 200;

/// A Python literal.
#[derive(Clone, Debug, PartialEq)]
pub enum Literal {
    None,
    Ellipsis,
    Bool(bool),
    /// An integer of any size, in decimal.
    Int(String),
    Float(f64),
    Complex(f64, f64),
    /// The code points of a `str`, which may be lone surrogates.
    Str(Vec<u32>),
    Bytes(Vec<u8>),
    Tuple(Vec<Literal>),
    List(Vec<Literal>),
    /// The distinct items, in the order they are written.
    Set(Vec<Literal>),
    /// The items, each key once.
    Dict(Vec<(Literal, Literal)>),
}

/// `ast.literal_eval(source)`. `None` stands for the errors it raises, and
/// for a number too long for `str()`.
pub fn literal_eval(source: &str) -> Option<Literal> {
    if source.contains('\0') {
        return None;
    }
    let source = source.trim_start_matches([' ', '\t']);
    let source = source.replace("\r\n", "\n").replace('\r', "\n");
    let mut parser = Parser {
        chars: source.chars().collect(),
        pos: 0,
        nesting: 0,
    };
    parser.skip_blank_lines()?;
    let literal = parser.expressions()?;
    // Only blank lines may follow the line of the expression.
    parser.skip_space()?;
    parser.skip_comment();
    if parser.peek().is_some() {
        if !parser.take('\n') {
            return None;
        }
        parser.skip_blank_lines()?;
        if parser.peek().is_some() {
            return None;
        }
    }
    Some(literal)
}

/// How an expression is written, which decides where it may stand: a sign
/// goes before a bare number only, and `+` between a number and a bare
/// imaginary one.
#[derive(Clone, Copy, PartialEq)]
enum Form {
    Constant,
    Signed,
    Other,
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
    /// How many brackets are open. Inside one, a line break is a space.
    nesting: usize,
}

fn is_identifier_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || !c.is_ascii()
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.chars.get(self.pos + offset).copied()
    }

    /// Take `c` if it comes next.
    fn take(&mut self, c: char) -> bool {
        let found = self.peek() == Some(c);
        self.pos += usize::from(found);
        found
    }

    fn take_while(&mut self, accepts: impl Fn(char) -> bool) -> String {
        let start = self.pos;
        while self.peek().is_some_and(&accepts) {
            self.pos += 1;
        }
        self.chars[start..self.pos].iter().collect()
    }

    fn skip_comment(&mut self) {
        if self.peek() == Some('#') {
            while self.peek().is_some_and(|c| c != '\n') {
                self.pos += 1;
            }
        }
    }

    /// A backslash that joins the next line to this one. Nothing following
    /// it is an error.
    fn continue_line(&mut self) -> Option<()> {
        self.pos += 1;
        (self.take('\n') && self.peek().is_some()).then_some(())
    }

    /// The lines before the expression, or after it. One with anything on it
    /// must not be indented.
    fn skip_blank_lines(&mut self) -> Option<()> {
        loop {
            let mut column = 0;
            let mut continued_column = 0;
            loop {
                match self.peek() {
                    Some(' ' | '\t') => column += 1,
                    Some('\x0c') => column = 0,
                    Some('\\') => {
                        if continued_column == 0 {
                            continued_column = column;
                        }
                        self.continue_line()?;
                        continue;
                    }
                    _ => break,
                }
                self.pos += 1;
            }
            let is_comment = self.peek() == Some('#');
            self.skip_comment();
            if !self.take('\n') {
                let is_indented = column > 0 || continued_column > 0;
                return (is_comment || !is_indented).then_some(());
            }
        }
    }

    /// The space between tokens.
    fn skip_space(&mut self) -> Option<()> {
        loop {
            match self.peek() {
                Some(' ' | '\t' | '\x0c') => self.pos += 1,
                Some('\n') if self.nesting > 0 => self.pos += 1,
                Some('#') if self.nesting > 0 => self.skip_comment(),
                Some('\\') => self.continue_line()?,
                _ => return Some(()),
            }
        }
    }

    /// The whole source: one expression, or several making a tuple.
    fn expressions(&mut self) -> Option<Literal> {
        let first = self.expression()?.0;
        self.skip_space()?;
        if self.peek() != Some(',') {
            return Some(first);
        }
        let mut items = vec![first];
        while self.take(',') {
            self.skip_space()?;
            if matches!(self.peek(), None | Some('\n' | '#')) {
                break;
            }
            items.push(self.expression()?.0);
            self.skip_space()?;
        }
        Some(Literal::Tuple(items))
    }

    /// A literal, with the sum that makes a complex number.
    fn expression(&mut self) -> Option<(Literal, Form)> {
        let (mut left, mut form) = self.signed()?;
        loop {
            self.skip_space()?;
            let sign = match self.peek() {
                Some('+') => 1.0,
                Some('-') => -1.0,
                _ => return Some((left, form)),
            };
            self.pos += 1;
            let (right, right_form) = self.signed()?;
            let Literal::Complex(real, imaginary) = right else {
                return None;
            };
            if form == Form::Other || right_form != Form::Constant {
                return None;
            }
            left = Literal::Complex(as_float(&left)? + sign * real, 0.0 + sign * imaginary);
            form = Form::Other;
        }
    }

    /// An atom with an optional sign before it.
    fn signed(&mut self) -> Option<(Literal, Form)> {
        self.skip_space()?;
        let negative = match self.peek()? {
            '-' => true,
            '+' => false,
            _ => return self.atom(),
        };
        self.pos += 1;
        self.skip_space()?;
        let (literal, form) = self.atom()?;
        if form != Form::Constant {
            return None;
        }
        let literal = match literal {
            Literal::Int(digits) if negative && digits != "0" => Literal::Int(format!("-{digits}")),
            Literal::Int(digits) => Literal::Int(digits),
            Literal::Float(value) => Literal::Float(if negative { -value } else { value }),
            Literal::Complex(real, imaginary) if negative => Literal::Complex(-real, -imaginary),
            Literal::Complex(real, imaginary) => Literal::Complex(real, imaginary),
            _ => return None,
        };
        Some((literal, Form::Signed))
    }

    fn atom(&mut self) -> Option<(Literal, Form)> {
        let other = |literal| Some((literal, Form::Other));
        match self.peek()? {
            '(' => self.parenthesized(),
            '[' => {
                let mut items = Vec::new();
                self.items(']', |parser| {
                    items.push(parser.expression()?.0);
                    Some(())
                })?;
                other(Literal::List(items))
            }
            '{' => self.braced().and_then(other),
            '"' | '\'' => self.strings().and_then(other),
            '.' if self.peek_at(1) == Some('.') && self.peek_at(2) == Some('.') => {
                self.pos += 3;
                other(Literal::Ellipsis)
            }
            '.' | '0'..='9' => self.number().map(|number| (number, Form::Constant)),
            c if is_identifier_char(c) => self.word().and_then(other),
            _ => None,
        }
    }

    /// The items between a bracket and `close`, with an optional last
    /// comma. Says whether a comma follows the last item.
    fn items(
        &mut self,
        close: char,
        mut item: impl FnMut(&mut Parser) -> Option<()>,
    ) -> Option<bool> {
        self.pos += 1;
        self.nesting += 1;
        if self.nesting > MAX_NESTING {
            return None;
        }
        let mut ends_with_comma = false;
        let mut first = true;
        loop {
            self.skip_space()?;
            if self.take(close) {
                self.nesting -= 1;
                return Some(ends_with_comma);
            }
            if !first && !ends_with_comma {
                return None;
            }
            item(self)?;
            first = false;
            self.skip_space()?;
            ends_with_comma = self.take(',');
        }
    }

    /// A tuple, or an expression in parentheses, which count for nothing.
    fn parenthesized(&mut self) -> Option<(Literal, Form)> {
        let mut items = Vec::new();
        let ends_with_comma = self.items(')', |parser| {
            items.push(parser.expression()?);
            Some(())
        })?;
        if items.len() == 1 && !ends_with_comma {
            return items.pop();
        }
        let items = items.into_iter().map(|(item, _)| item).collect();
        Some((Literal::Tuple(items), Form::Other))
    }

    /// A dict or a set. The first item says which: every one of a dict has a
    /// value, and none of a set does.
    fn braced(&mut self) -> Option<Literal> {
        let mut is_dict = None;
        let mut keys = Vec::new();
        let mut values = Vec::new();
        self.items('}', |parser| {
            keys.push(parser.expression()?.0);
            parser.skip_space()?;
            let has_value = parser.take(':');
            if has_value {
                values.push(parser.expression()?.0);
            }
            (*is_dict.get_or_insert(has_value) == has_value).then_some(())
        })?;
        let mut places = HashMap::new();
        if is_dict == Some(false) {
            let mut items = Vec::new();
            for item in keys {
                if places.insert(equality_key(&item)?, items.len()).is_none() {
                    items.push(item);
                }
            }
            return Some(Literal::Set(items));
        }
        let mut items: Vec<(Literal, Literal)> = Vec::new();
        for (key, value) in keys.into_iter().zip(values) {
            // A key given again keeps its place and takes the later value.
            let place = *places.entry(equality_key(&key)?).or_insert(items.len());
            match items.get_mut(place) {
                Some(item) => item.1 = value,
                None => items.push((key, value)),
            }
        }
        Some(Literal::Dict(items))
    }

    /// A name, or a string with a prefix.
    fn word(&mut self) -> Option<Literal> {
        let start = self.pos;
        let word = self.take_while(is_identifier_char);
        match word.as_str() {
            "None" => Some(Literal::None),
            "True" => Some(Literal::Bool(true)),
            "False" => Some(Literal::Bool(false)),
            "set" => {
                self.skip_space()?;
                if self.peek() != Some('(') {
                    return None;
                }
                self.items(')', |_| None)?;
                Some(Literal::Set(Vec::new()))
            }
            _ if matches!(self.peek(), Some('"' | '\'')) => {
                self.pos = start;
                self.strings()
            }
            _ => None,
        }
    }

    /// Strings one after another, which make one.
    fn strings(&mut self) -> Option<Literal> {
        let mut whole = self.string()?;
        loop {
            self.skip_space()?;
            let start = self.pos;
            let prefix = self.take_while(is_identifier_char);
            let is_string = matches!(self.peek(), Some('"' | '\''));
            self.pos = start;
            if !is_string {
                // A name after a string is an error wherever it stands.
                return prefix.is_empty().then_some(whole);
            }
            match (&mut whole, self.string()?) {
                (Literal::Str(whole), Literal::Str(part)) => whole.extend(part),
                (Literal::Bytes(whole), Literal::Bytes(part)) => whole.extend(part),
                _ => return None,
            }
        }
    }

    fn string(&mut self) -> Option<Literal> {
        let prefix = self.take_while(is_identifier_char).to_ascii_lowercase();
        let (raw, bytes) = match prefix.as_str() {
            "" | "u" => (false, false),
            "r" => (true, false),
            "b" => (false, true),
            "br" | "rb" => (true, true),
            _ => return None,
        };
        let quote = self.peek()?;
        let triple = self.peek_at(1) == Some(quote) && self.peek_at(2) == Some(quote);
        self.pos += if triple { 3 } else { 1 };
        let mut points = Vec::new();
        loop {
            let c = self.peek()?;
            if c == quote
                && (!triple || (self.peek_at(1) == Some(quote) && self.peek_at(2) == Some(quote)))
            {
                self.pos += if triple { 3 } else { 1 };
                break;
            }
            if (c == '\n' && !triple) || (bytes && !c.is_ascii()) {
                return None;
            }
            self.pos += 1;
            if c != '\\' {
                points.push(u32::from(c));
            } else if raw {
                points.push(u32::from(c));
                let next = self.peek()?;
                if bytes && !next.is_ascii() {
                    return None;
                }
                points.push(u32::from(next));
                self.pos += 1;
            } else {
                self.escape(bytes, &mut points)?;
            }
        }
        Some(if bytes {
            Literal::Bytes(points.into_iter().map(|point| point as u8).collect())
        } else {
            Literal::Str(points)
        })
    }

    /// What follows a backslash in a string that is not raw. An escape
    /// Python does not know stays as it is written.
    fn escape(&mut self, bytes: bool, points: &mut Vec<u32>) -> Option<()> {
        let c = self.peek()?;
        self.pos += 1;
        let point = match c {
            '\n' => return Some(()),
            '\\' | '\'' | '"' => u32::from(c),
            'a' => 0x07,
            'b' => 0x08,
            'f' => 0x0c,
            'n' => 0x0a,
            'r' => 0x0d,
            't' => 0x09,
            'v' => 0x0b,
            '0'..='7' => {
                let mut code = c.to_digit(8)?;
                for _ in 0..2 {
                    let Some(digit) = self.peek().and_then(|c| c.to_digit(8)) else {
                        break;
                    };
                    code = code * 8 + digit;
                    self.pos += 1;
                }
                code
            }
            'x' => self.hex_escape(2)?,
            'u' if !bytes => self.hex_escape(4)?,
            'U' if !bytes => self.hex_escape(8)?,
            'N' if !bytes => return None,
            c if bytes && !c.is_ascii() => return None,
            c => {
                points.push(u32::from('\\'));
                u32::from(c)
            }
        };
        points.push(point);
        Some(())
    }

    fn hex_escape(&mut self, digits: usize) -> Option<u32> {
        let mut code = 0u32;
        for _ in 0..digits {
            code = code.checked_mul(16)? + self.peek()?.to_digit(16)?;
            self.pos += 1;
        }
        (code <= u32::from(char::MAX)).then_some(code)
    }

    /// Digits that single underscores may separate, without them.
    fn digits(&mut self, radix: u32) -> Option<String> {
        let mut out = String::new();
        loop {
            let run = self.take_while(|c| c.is_digit(radix));
            if run.is_empty() {
                return None;
            }
            out += &run;
            if !self.take('_') {
                return Some(out);
            }
        }
    }

    fn number(&mut self) -> Option<Literal> {
        if self.peek() == Some('0') {
            let radix = match self.peek_at(1) {
                Some('x' | 'X') => 16,
                Some('o' | 'O') => 8,
                Some('b' | 'B') => 2,
                _ => 10,
            };
            if radix != 10 {
                self.pos += 2;
                // One underscore may follow the letter.
                self.take('_');
                let digits = self.digits(radix)?;
                if self.peek().is_some_and(is_identifier_char) {
                    return None;
                }
                return decimal_from_radix(&digits, radix).map(Literal::Int);
            }
        }
        let whole = match self.peek()? {
            '.' => String::new(),
            _ => self.digits(10)?,
        };
        let mut text = whole.clone();
        if self.take('.') {
            text.push('.');
            if self.peek().is_some_and(|c| c.is_ascii_digit()) {
                text += &self.digits(10)?;
            }
        }
        if self.take('e') || self.take('E') {
            text.push('e');
            if let Some(sign @ ('+' | '-')) = self.peek() {
                self.pos += 1;
                text.push(sign);
            }
            text += &self.digits(10)?;
        }
        let imaginary = self.take('j') || self.take('J');
        // A name may not follow, not even a keyword where a literal is due.
        if self.peek().is_some_and(is_identifier_char) {
            return None;
        }
        if imaginary {
            return text.parse().ok().map(|value| Literal::Complex(0.0, value));
        }
        if text != whole {
            return text.parse().ok().map(Literal::Float);
        }
        let is_zero = whole.bytes().all(|digit| digit == b'0');
        if (whole.starts_with('0') && !is_zero) || whole.len() > MAX_INT_DIGITS {
            return None;
        }
        Some(Literal::Int(if is_zero { "0".to_string() } else { whole }))
    }
}

/// An integer written in another base, in decimal. `None` when it has no
/// digits, or more than Python converts to a string.
pub fn decimal_from_radix(digits: &str, radix: u32) -> Option<String> {
    const LIMB: u64 = 1_000_000_000;
    if digits.is_empty() {
        return None;
    }
    let mut limbs: Vec<u64> = vec![0];
    for c in digits.chars() {
        let mut carry = u64::from(c.to_digit(radix)?);
        for limb in &mut limbs {
            let value = *limb * u64::from(radix) + carry;
            *limb = value % LIMB;
            carry = value / LIMB;
        }
        if carry > 0 {
            limbs.push(carry);
        }
        if limbs.len() > MAX_INT_DIGITS / 9 + 1 {
            return None;
        }
    }
    let mut out = limbs.pop()?.to_string();
    for limb in limbs.iter().rev() {
        out += &format!("{limb:09}");
    }
    (out.len() <= MAX_INT_DIGITS).then_some(out)
}

/// A real number as a `float`. `None` for one too large, as for any other
/// value.
fn as_float(literal: &Literal) -> Option<f64> {
    match literal {
        Literal::Int(digits) => digits.parse().ok().filter(|value: &f64| value.is_finite()),
        Literal::Float(value) => Some(*value),
        _ => None,
    }
}

/// What two values have in common exactly when Python finds them equal, as
/// `1`, `1.0` and `True`. `None` for what no set or dict key can be.
fn equality_key(literal: &Literal) -> Option<String> {
    let number = |value: f64| {
        if value == 0.0 {
            "0".to_string()
        } else if value.is_finite() && value.fract() == 0.0 {
            format!("{value:.0}")
        } else {
            format!("f{value:e}")
        }
    };
    Some(match literal {
        Literal::None => "None".to_string(),
        Literal::Ellipsis => "...".to_string(),
        Literal::Bool(value) => u8::from(*value).to_string(),
        Literal::Int(digits) => digits.clone(),
        Literal::Float(value) => number(*value),
        Literal::Complex(real, 0.0) => number(*real),
        Literal::Complex(real, imaginary) => format!("c{} {}", number(*real), number(*imaginary)),
        Literal::Str(points) => format!("s{points:?}"),
        Literal::Bytes(bytes) => format!("b{bytes:?}"),
        Literal::Tuple(items) => {
            let keys: Option<Vec<String>> = items.iter().map(equality_key).collect();
            format!("({})", keys?.join(","))
        }
        Literal::List(_) | Literal::Set(_) | Literal::Dict(_) => return None,
    })
}

impl Literal {
    /// `str(value)`, but for a string, which is its own text.
    pub fn repr(&self) -> String {
        match self {
            Literal::None => "None".to_string(),
            Literal::Ellipsis => "Ellipsis".to_string(),
            Literal::Bool(true) => "True".to_string(),
            Literal::Bool(false) => "False".to_string(),
            Literal::Int(digits) => digits.clone(),
            Literal::Float(value) => float_repr(*value),
            Literal::Complex(real, imaginary) => complex_repr(*real, *imaginary),
            Literal::Str(points) => code_points_repr(points.iter().copied()),
            Literal::Bytes(bytes) => bytes_repr(bytes),
            Literal::Tuple(items) => match items.as_slice() {
                [only] => format!("({},)", only.repr()),
                _ => format!("({})", joined_reprs(items)),
            },
            Literal::List(items) => format!("[{}]", joined_reprs(items)),
            Literal::Set(items) if items.is_empty() => "set()".to_string(),
            Literal::Set(items) => {
                let ordered = super::pyset::iteration_order(items);
                format!("{{{}}}", joined_reprs(ordered))
            }
            Literal::Dict(items) => {
                let items: Vec<String> = items
                    .iter()
                    .map(|(key, value)| format!("{}: {}", key.repr(), value.repr()))
                    .collect();
                format!("{{{}}}", items.join(", "))
            }
        }
    }
}

fn joined_reprs<'a>(items: impl IntoIterator<Item = &'a Literal>) -> String {
    let reprs: Vec<String> = items.into_iter().map(Literal::repr).collect();
    reprs.join(", ")
}

/// `repr` of a `complex`, whose parts drop a `.0`.
fn complex_repr(real: f64, imaginary: f64) -> String {
    let part = |value: f64| {
        let text = float_repr(value);
        text.strip_suffix(".0").map(str::to_string).unwrap_or(text)
    };
    if real == 0.0 && real.is_sign_positive() {
        return format!("{}j", part(imaginary));
    }
    let sign = if imaginary.is_sign_negative() {
        ""
    } else {
        "+"
    };
    format!("({}{sign}{}j)", part(real), part(imaginary))
}

fn bytes_repr(bytes: &[u8]) -> String {
    let quote = if bytes.contains(&b'\'') && !bytes.contains(&b'"') {
        '"'
    } else {
        '\''
    };
    let mut out = format!("b{quote}");
    for &byte in bytes {
        match byte {
            b'\\' => out.push_str("\\\\"),
            b'\t' => out.push_str("\\t"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b' '..=b'~' => {
                if char::from(byte) == quote {
                    out.push('\\');
                }
                out.push(char::from(byte));
            }
            _ => out.push_str(&format!("\\x{byte:02x}")),
        }
    }
    out.push(quote);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn str_of(source: &str) -> Option<String> {
        literal_eval(source).map(|literal| literal.repr())
    }

    #[track_caller]
    fn same(source: &str, expected: &str) {
        assert_eq!(str_of(source).as_deref(), Some(expected), "{source:?}");
    }

    #[test]
    fn evaluates_literals() {
        same("'a', 1, None, True", "('a', 1, None, True)");
        same("(1)", "1");
        same("(1,)", "(1,)");
        same("()", "()");
        same("1,", "(1,)");
        same("[1, (2, [3]),]", "[1, (2, [3])]");
        same("{'a': 1, \"b\": {}, 'a': 2}", "{'a': 2, 'b': {}}");
        same("{1: 1, 1.0: 2, True: 3}", "{1: 3}");
        same("{1,}", "{1}");
        same("set( )", "set()");
        same("...", "Ellipsis");
        same("\"it's\" 'a', u'b' r'\\n'", "(\"it'sa\", 'b\\\\n')");
        same("b'a' rb'\\x' Br'\"'", "b'a\\\\x\"'");
        same("'''a\n'b'''", "\"a\\n'b\"");
    }

    #[test]
    fn evaluates_numbers() {
        same("0x_ff", "255");
        same("0b11, 0O17, 00, 0_0", "(3, 15, 0, 0)");
        same("1_000.5e-1_0", "1.0005e-07");
        same("012.5", "12.5");
        same("1e999", "inf");
        same("- 5", "-5");
        same("-(5), +0", "(-5, 0)");
        assert_eq!(str_of(&"9".repeat(MAX_INT_DIGITS + 1)), None);
    }

    #[test]
    fn evaluates_complex_numbers() {
        same("1j", "1j");
        same("-1j", "(-0-1j)");
        same("1-0j", "(1+0j)");
        same("-0.0+0j", "0j");
        same("(-1.5)+(1e16j)", "(-1.5+1e+16j)");
    }

    #[test]
    fn evaluates_escapes() {
        same(r"'\x41\u00e9\101\q\a\0',", r"('AéA\\q\x07\x00',)");
        same(r"'\ud83d',", r"('\ud83d',)");
        same("'a\\\nb',", "('ab',)");
    }

    #[test]
    fn refuses_what_python_refuses() {
        for source in [
            "",
            "a",
            "1 2",
            "1; 2",
            "(,)",
            "{1, 2: 3}",
            "{1: 2, 3}",
            "{[]: 1}",
            "{[1]}",
            "f'a'",
            "ub'a'",
            "'a' b'b'",
            "b'é'",
            "'a",
            "'a\nb'",
            "'\\x4'",
            "'\\U00110000'",
            "0777",
            "1__0",
            "1_",
            "1e",
            "0x",
            "0b2",
            "1._5",
            "1a",
            "--1",
            "-True",
            "-'a'",
            "1+2",
            "2j+1",
            "1+-2j",
            "1j+2j",
            "1+2j+3j",
            "'a' if 1 else 2",
            "[*a]",
            "{**a}",
            "a=1",
            "'a'.b",
            "\0",
            "\u{a0}1",
            "1 \\",
            "1 \\\n",
            "[1",
            "None1",
        ] {
            assert_eq!(str_of(source), None, "{source:?}");
        }
    }

    #[test]
    fn follows_python_over_lines() {
        same("  1", "1");
        same("\n1", "1");
        same("\n \x0c1\n", "1");
        same("[1,\n  # two\n 2]", "[1, 2]");
        same("1 # one\n   # two\n\n", "1");
        same("1\\\n , 2", "(1, 2)");
        for source in ["\n 1", "1\n ", "'a',\n'b'", "\\\n 1", "1\n2"] {
            assert_eq!(str_of(source), None, "{source:?}");
        }
    }
}
