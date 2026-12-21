//! `json5.loads` and `json5.dumps`, as the Python package `json5` that
//! djLint reads `{% set %}` values and function arguments with has them:
//! the same documents accepted, the same text written back.

use std::collections::HashMap;
use std::sync::LazyLock;

use crate::python::float_repr;
use crate::re::Re;

use super::pyliteral::{MAX_INT_DIGITS, decimal_from_radix};

/// A JSON5 value.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    /// An integer of any size, in decimal.
    Int(String),
    Float(f64),
    Str(String),
    Array(Vec<Value>),
    /// The members in order, each key once.
    Object(Vec<(String, Value)>),
}

/// How strings are quoted (`json5.lib.QuoteStyle`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuoteStyle {
    AlwaysDouble,
    AlwaysSingle,
    /// Double, unless the string holds more double quotes than single ones.
    PreferDouble,
    /// Single, unless the string holds more single quotes than double ones.
    PreferSingle,
}

/// The Python package descends once per nested value and stops at Python's
/// recursion limit of a thousand calls, of which each level takes this many.
/// Beyond it djLint reads the value as a Python literal instead.
const MAX_CALLS: usize = 940;
const CALLS_PER_ARRAY: usize = 16;
const CALLS_PER_OBJECT: usize = 22;
/// Every item but the first of an array or object takes these on top.
const CALLS_PER_LATER_ITEM: usize = 4;

/// `json5.loads(text)`. `None` stands for the errors it raises.
///
/// An escape of half a surrogate pair is an error here: Python keeps it, and
/// then cannot write the document.
pub fn loads(text: &str) -> Option<Value> {
    let mut parser = Parser {
        chars: text.chars().collect(),
        pos: 0,
    };
    parser.skip_space();
    let value = parser.value(0)?;
    parser.skip_space();
    (parser.pos == parser.chars.len()).then_some(value)
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
}

fn is_end_of_line(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

fn is_space(c: char) -> bool {
    if c.is_ascii() {
        return matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c');
    }
    static SPACE: LazyLock<Re> =
        LazyLock::new(|| Re::new(r"[\p{Zs}\x{2028}\x{2029}\x{feff}]", 0).expect("a valid pattern"));
    SPACE.is_match(c.encode_utf8(&mut [0; 4]))
}

fn starts_identifier(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphabetic() || matches!(c, '$' | '_');
    }
    static START: LazyLock<Re> =
        LazyLock::new(|| Re::new(r"[\p{L}\p{Nl}]", 0).expect("a valid pattern"));
    START.is_match(c.encode_utf8(&mut [0; 4]))
}

fn continues_identifier(c: char) -> bool {
    if c.is_ascii() {
        return starts_identifier(c) || c.is_ascii_digit();
    }
    static CONTINUE: LazyLock<Re> = LazyLock::new(|| {
        Re::new(r"[\p{L}\p{Nl}\p{Mn}\p{Mc}\p{Nd}\p{Pc}\x{200c}\x{200d}]", 0)
            .expect("a valid pattern")
    });
    CONTINUE.is_match(c.encode_utf8(&mut [0; 4]))
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    /// Take `c` if it comes next.
    fn take(&mut self, c: char) -> bool {
        let found = self.peek() == Some(c);
        self.pos += usize::from(found);
        found
    }

    fn take_word(&mut self, word: &str) -> bool {
        let found = word
            .chars()
            .enumerate()
            .all(|(i, c)| self.chars.get(self.pos + i) == Some(&c));
        if found {
            self.pos += word.chars().count();
        }
        found
    }

    fn take_while(&mut self, accepts: impl Fn(char) -> bool) -> String {
        let start = self.pos;
        while self.peek().is_some_and(&accepts) {
            self.pos += 1;
        }
        self.chars[start..self.pos].iter().collect()
    }

    /// Whitespace and comments; an unclosed `/*` is neither.
    fn skip_space(&mut self) {
        loop {
            match self.peek() {
                Some(c) if is_space(c) => self.pos += 1,
                Some('/') => match self.chars.get(self.pos + 1) {
                    Some('/') => {
                        while self.peek().is_some_and(|c| !is_end_of_line(c)) {
                            self.pos += 1;
                        }
                    }
                    Some('*') => {
                        let body = &self.chars[self.pos + 2..];
                        let Some(end) = body.windows(2).position(|pair| pair == ['*', '/']) else {
                            return;
                        };
                        self.pos += 2 + end + 2;
                    }
                    _ => return,
                },
                _ => return,
            }
        }
    }

    fn value(&mut self, calls: usize) -> Option<Value> {
        if calls > MAX_CALLS {
            return None;
        }
        match self.peek()? {
            '{' => self.object(calls),
            '[' => self.array(calls),
            '"' | '\'' => self.string().map(Value::Str),
            _ if self.take_word("null") => Some(Value::Null),
            _ if self.take_word("true") => Some(Value::Bool(true)),
            _ if self.take_word("false") => Some(Value::Bool(false)),
            _ => self.number(),
        }
    }

    /// The items between a bracket and `close`, with an optional last
    /// comma.
    fn items(
        &mut self,
        close: char,
        mut calls: usize,
        mut item: impl FnMut(&mut Parser, usize) -> Option<()>,
    ) -> Option<()> {
        self.pos += 1;
        self.skip_space();
        if self.take(close) {
            return Some(());
        }
        item(self, calls)?;
        calls += CALLS_PER_LATER_ITEM;
        loop {
            self.skip_space();
            if self.take(close) {
                return Some(());
            }
            if !self.take(',') {
                return None;
            }
            self.skip_space();
            if self.take(close) {
                return Some(());
            }
            item(self, calls)?;
        }
    }

    fn array(&mut self, calls: usize) -> Option<Value> {
        let mut out = Vec::new();
        self.items(']', calls + CALLS_PER_ARRAY, |parser, calls| {
            out.push(parser.value(calls)?);
            Some(())
        })?;
        Some(Value::Array(out))
    }

    fn object(&mut self, calls: usize) -> Option<Value> {
        let mut out: Vec<(String, Value)> = Vec::new();
        let mut places: HashMap<String, usize> = HashMap::new();
        self.items('}', calls + CALLS_PER_OBJECT, |parser, calls| {
            let key = match parser.peek()? {
                '"' | '\'' => parser.string()?,
                _ => parser.identifier()?,
            };
            parser.skip_space();
            if !parser.take(':') {
                return None;
            }
            parser.skip_space();
            let value = parser.value(calls)?;
            // A key given again keeps its place and takes the later value.
            match places.get(&key) {
                Some(&place) => out[place].1 = value,
                None => {
                    places.insert(key.clone(), out.len());
                    out.push((key, value));
                }
            }
            Some(())
        })?;
        Some(Value::Object(out))
    }

    fn identifier(&mut self) -> Option<String> {
        let mut name = String::new();
        loop {
            let accepts = if name.is_empty() {
                starts_identifier
            } else {
                continues_identifier
            };
            match self.peek() {
                Some(c) if accepts(c) => {
                    self.pos += 1;
                    name.push(c);
                }
                Some('\\') if self.chars.get(self.pos + 1) == Some(&'u') => {
                    self.pos += 2;
                    name.push(self.hex_escape(4)?);
                }
                _ => break,
            }
        }
        (!name.is_empty()).then_some(name)
    }

    /// The character that exactly `digits` hexadecimal digits name.
    fn hex_escape(&mut self, digits: usize) -> Option<char> {
        let mut code = 0;
        for _ in 0..digits {
            code = code * 16 + self.peek()?.to_digit(16)?;
            self.pos += 1;
        }
        char::from_u32(code)
    }

    fn string(&mut self) -> Option<String> {
        let quote = self.peek()?;
        self.pos += 1;
        let mut out = String::new();
        loop {
            let c = self.peek()?;
            self.pos += 1;
            match c {
                c if c == quote => return Some(out),
                '\n' | '\r' => return None,
                '\\' => self.escape(&mut out)?,
                c => out.push(c),
            }
        }
    }

    /// What follows a backslash in a string.
    fn escape(&mut self, out: &mut String) -> Option<()> {
        let c = self.peek()?;
        self.pos += 1;
        out.push(match c {
            'b' => '\x08',
            'f' => '\x0c',
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            'v' => '\x0b',
            '0' if !self.peek().is_some_and(|c| c.is_ascii_digit()) => '\0',
            '0'..='9' => return None,
            'x' => self.hex_escape(2)?,
            'u' => self.hex_escape(4)?,
            '\r' => {
                self.take('\n');
                return Some(());
            }
            c if is_end_of_line(c) => return Some(()),
            c => c,
        });
        Some(())
    }

    fn number(&mut self) -> Option<Value> {
        let negative = self.take('-');
        if !negative {
            self.take('+');
        }
        let sign = if negative { "-" } else { "" };
        let signed = |value: f64| Value::Float(if negative { -value } else { value });
        let integer = |digits: String| {
            Value::Int(if digits == "0" {
                digits
            } else {
                format!("{sign}{digits}")
            })
        };
        if self.take_word("0x") || self.take_word("0X") {
            let digits = self.take_while(|c| c.is_ascii_hexdigit());
            return decimal_from_radix(&digits, 16).map(integer);
        }
        if self.take_word("Infinity") {
            return Some(signed(f64::INFINITY));
        }
        if self.take_word("NaN") {
            return Some(Value::Float(f64::NAN));
        }
        let whole = self.take_while(|c| c.is_ascii_digit());
        if whole.len() > 1 && whole.starts_with('0') {
            return None;
        }
        let mut text = whole.clone();
        if self.take('.') {
            text.push('.');
            text += &self.take_while(|c| c.is_ascii_digit());
        }
        if !text.is_empty() && (self.take('e') || self.take('E')) {
            text.push('e');
            if let Some(sign @ ('+' | '-')) = self.peek() {
                self.pos += 1;
                text.push(sign);
            }
            text += &self.take_while(|c| c.is_ascii_digit());
        }
        if text != whole {
            return text.parse().ok().map(signed);
        }
        (!whole.is_empty() && whole.len() <= MAX_INT_DIGITS).then(|| integer(whole))
    }
}

/// `json5.dumps(value, trailing_commas=False, ensure_ascii=False,
/// quote_keys=True, quote_style=..., indent=...)`.
pub fn dumps(value: &Value, quote_style: QuoteStyle, indent: Option<i64>) -> String {
    let mut out = String::new();
    write_value(&mut out, value, quote_style, indent, 1);
    out
}

fn write_value(
    out: &mut String,
    value: &Value,
    quote_style: QuoteStyle,
    indent: Option<i64>,
    level: usize,
) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Int(digits) => out.push_str(digits),
        Value::Float(value) if value.is_nan() => out.push_str("NaN"),
        Value::Float(value) if value.is_infinite() => {
            out.push_str(if *value > 0.0 {
                "Infinity"
            } else {
                "-Infinity"
            });
        }
        Value::Float(value) => out.push_str(&float_repr(*value)),
        Value::Str(text) => out.push_str(&quote_string(text, quote_style)),
        Value::Array(items) => {
            write_items(out, ['[', ']'], items, indent, level, |out, item| {
                write_value(out, item, quote_style, indent, level + 1);
            });
        }
        Value::Object(members) => {
            write_items(
                out,
                ['{', '}'],
                members,
                indent,
                level,
                |out, (key, value)| {
                    out.push_str(&quote_string(key, quote_style));
                    out.push_str(": ");
                    write_value(out, value, quote_style, indent, level + 1);
                },
            );
        }
    }
}

fn write_items<T>(
    out: &mut String,
    [open, close]: [char; 2],
    items: &[T],
    indent: Option<i64>,
    level: usize,
    mut write: impl FnMut(&mut String, &T),
) {
    out.push(open);
    if !items.is_empty() {
        let line = |level: usize| match indent {
            Some(size) => format!("\n{}", " ".repeat(size.max(0) as usize * level)),
            None => String::new(),
        };
        let separator = match indent {
            Some(_) => format!(",{}", line(level)),
            None => ", ".to_string(),
        };
        out.push_str(&line(level));
        for (index, item) in items.iter().enumerate() {
            if index > 0 {
                out.push_str(&separator);
            }
            write(out, item);
        }
        out.push_str(&line(level - 1));
    }
    out.push(close);
}

/// A string as `dumps` writes it, with everything but control characters,
/// quotes and backslashes as it is.
pub fn quote_string(text: &str, quote_style: QuoteStyle) -> String {
    let quotes = |quote: char| text.matches(quote).count();
    let quote = match quote_style {
        QuoteStyle::AlwaysDouble => '"',
        QuoteStyle::AlwaysSingle => '\'',
        QuoteStyle::PreferDouble if quotes('"') > quotes('\'') => '\'',
        QuoteStyle::PreferDouble => '"',
        QuoteStyle::PreferSingle if quotes('\'') > quotes('"') => '"',
        QuoteStyle::PreferSingle => '\'',
    };
    let mut out = String::with_capacity(text.len() + 2);
    out.push(quote);
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\x0b' => out.push_str("\\v"),
            '\0' => out.push_str("\\0"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if c < ' ' || matches!(c, '\u{2028}' | '\u{2029}') => {
                out.push_str(&format!("\\u{:04x}", u32::from(c)));
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `loads` then `dumps` on one line, with double quotes preferred.
    fn round_trip(text: &str) -> Option<String> {
        loads(text).map(|value| dumps(&value, QuoteStyle::PreferDouble, None))
    }

    #[test]
    fn reads_json5() {
        let same = |text, expected| assert_eq!(round_trip(text).as_deref(), Some(expected));
        same("{a: 1, 'b': [1, 2,], a: 3}", r#"{"a": 3, "b": [1, 2]}"#);
        same(
            "/* a */ [ // b\n null, true , false]",
            "[null, true, false]",
        );
        same(r"'it\'s \x41\u00e9\q\0'", r#""it's Aéq\0""#);
        same("'a\\\r\nb'", r#""ab""#);
        same(r"{\u0061b$: '\v'}", r#"{"ab$": "\v"}"#);
        same("\u{a0}\u{feff}\u{2003}1\u{2028}", "1");
        same("[{}, []]", "[{}, []]");
    }

    #[test]
    fn reads_numbers() {
        let same = |text, expected| assert_eq!(round_trip(text).as_deref(), Some(expected));
        same("-0", "0");
        same("-0.0", "-0.0");
        same("+5", "5");
        same(".5", "0.5");
        same("5.", "5.0");
        same("1E3", "1000.0");
        same("1e400", "Infinity");
        same("-Infinity", "-Infinity");
        same("-NaN", "NaN");
        same("-0xFF", "-255");
        same("0xffffffffffffffffffff", "1208925819614629174706175");
        same(
            "123456789012345678901234567890",
            "123456789012345678901234567890",
        );
    }

    #[test]
    fn refuses_what_json5_refuses() {
        for text in [
            "",
            " ",
            ".",
            "1e",
            "01",
            "0x",
            "1x",
            "1 2",
            "[,]",
            "[1,,]",
            "{a}",
            "{1: 2}",
            "'a",
            "'a\nb'",
            r"'\1'",
            r"'\01'",
            r"'\x4'",
            "\"a\" \"b\"",
            "a",
            "None",
            "/* 1",
            "[1",
            "- 1",
            "(1, 2)",
        ] {
            assert_eq!(loads(text), None, "{text:?}");
        }
        assert!(loads(&"9".repeat(MAX_INT_DIGITS)).is_some());
        assert!(loads(&"9".repeat(MAX_INT_DIGITS + 1)).is_none());
    }

    #[test]
    fn stops_where_python_does() {
        let nested = |open: &str, close: &str, n| format!("{}1{}", open.repeat(n), close.repeat(n));
        assert!(loads(&nested("[", "]", 58)).is_some());
        assert!(loads(&nested("[", "]", 60)).is_none());
        assert!(loads(&nested("{a:", "}", 42)).is_some());
        assert!(loads(&nested("{a:", "}", 43)).is_none());
        assert!(loads(&nested("[1, ", "]", 47)).is_some());
        assert!(loads(&nested("[1, ", "]", 48)).is_none());
    }

    #[test]
    fn writes_with_indentation() {
        let value = loads("{a: [1, {}], b: []}").unwrap();
        assert_eq!(
            dumps(&value, QuoteStyle::AlwaysDouble, Some(2)),
            "{\n  \"a\": [\n    1,\n    {}\n  ],\n  \"b\": []\n}"
        );
        assert_eq!(
            dumps(&value, QuoteStyle::AlwaysSingle, Some(0)),
            "{\n'a': [\n1,\n{}\n],\n'b': []\n}"
        );
    }

    #[test]
    fn chooses_quotes() {
        let quoted = |style| quote_string(r#"'""#, style);
        assert_eq!(quoted(QuoteStyle::PreferDouble), r#""'\"""#);
        assert_eq!(quoted(QuoteStyle::PreferSingle), r#"'\'"'"#);
        assert_eq!(quote_string("\"", QuoteStyle::PreferDouble), "'\"'");
        assert_eq!(quote_string("'", QuoteStyle::PreferSingle), "\"'\"");
        assert_eq!(quote_string("\"", QuoteStyle::AlwaysDouble), r#""\"""#);
        assert_eq!(
            quote_string("é\u{2028}\u{1}\u{7f}", QuoteStyle::AlwaysDouble),
            "\"é\\u2028\\u0001\u{7f}\""
        );
    }
}
