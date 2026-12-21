//! `json.loads` as CPython runs it, for `.djlintrc`.
//!
//! djLint reads `.djlintrc` with Python's json module and reports a file it
//! cannot read with the decoder's own message, such as `Expecting property
//! name enclosed in double quotes: line 1 column 2 (char 1)`. This is a port
//! of that decoder (the C scanner of `_json.c`, which CPython uses), so the
//! same documents are accepted, with the same values, and the same errors
//! read the same. It also accepts what Python accepts beyond the JSON
//! standard: `NaN`, `Infinity` and `-Infinity`, and repeated keys, the last
//! of which wins.

use std::cell::Cell;
use std::fmt::Write as _;

use crate::python::{PyDict, PyValue, float_repr, push_json_char};

/// A document `json.loads` refuses, with the text of its `JSONDecodeError`.
#[derive(Debug)]
pub struct JsonError(pub String);

impl std::fmt::Display for JsonError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// `json.loads(data)` of the bytes of a file: the encoding is detected as
/// `json.detect_encoding` does (UTF-8, with or without a BOM, or UTF-16).
pub fn loads_bytes(data: &[u8]) -> Result<PyValue, JsonError> {
    let text = decode(data)?;
    loads(&text)
}

fn decode(data: &[u8]) -> Result<String, JsonError> {
    let utf16 = |big_endian: bool, skip: usize| -> Result<String, JsonError> {
        let units: Vec<u16> = data[skip..]
            .chunks(2)
            .map(|pair| {
                let pair = [pair[0], *pair.get(1).unwrap_or(&0)];
                if big_endian {
                    u16::from_be_bytes(pair)
                } else {
                    u16::from_le_bytes(pair)
                }
            })
            .collect();
        String::from_utf16(&units)
            .map_err(|_| JsonError("'utf-16' codec can't decode the document".into()))
    };
    if data.starts_with(&[0xff, 0xfe]) && !data.starts_with(&[0xff, 0xfe, 0, 0]) {
        return utf16(false, 2);
    }
    if data.starts_with(&[0xfe, 0xff]) {
        return utf16(true, 2);
    }
    let body = data.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(data);
    if body.len() == data.len() && data.len() >= 4 {
        if data[0] == 0 && data[1] != 0 {
            return utf16(true, 0);
        }
        if data[1] == 0 && (data[2] != 0 || data[3] != 0) {
            return utf16(false, 0);
        }
    } else if data.len() == 2 {
        if data[0] == 0 {
            return utf16(true, 0);
        }
        if data[1] == 0 {
            return utf16(false, 0);
        }
    }
    std::str::from_utf8(body)
        .map(str::to_string)
        .map_err(|e| JsonError(crate::python::utf8_error_message(body, &e)))
}

/// `json.loads(text)`.
pub fn loads(text: &str) -> Result<PyValue, JsonError> {
    load(text, false)
}

/// `json.loads(text)` for writing the document back: every scalar and every
/// key is the text `json.dumps` writes for it, a `PyValue::Str`. That keeps
/// what the other values cannot hold: integers beyond 64 bits and lone
/// surrogates.
pub fn loads_dumped(text: &str) -> Result<PyValue, JsonError> {
    load(text, true)
}

/// `json.dumps(value, indent=indent)` of what `loads_dumped` read. Without
/// an indent the document is written on one line.
pub fn dumps_dumped(value: &PyValue, indent: Option<&str>) -> String {
    let mut out = String::new();
    write_dumped(value, indent, 0, &mut out);
    out
}

fn write_dumped(value: &PyValue, indent: Option<&str>, depth: usize, out: &mut String) {
    let break_line = |depth: usize, out: &mut String| {
        if let Some(indent) = indent {
            out.push('\n');
            out.extend(std::iter::repeat_n(indent, depth));
        }
    };
    let separate = |i: usize, out: &mut String| {
        if i > 0 {
            out.push_str(if indent.is_some() { "," } else { ", " });
        }
        break_line(depth + 1, out);
    };
    match value {
        PyValue::List(items) if items.is_empty() => out.push_str("[]"),
        PyValue::List(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                separate(i, out);
                write_dumped(item, indent, depth + 1, out);
            }
            break_line(depth, out);
            out.push(']');
        }
        PyValue::Dict(dict) if dict.is_empty() => out.push_str("{}"),
        PyValue::Dict(dict) => {
            out.push('{');
            for (i, (key, item)) in dict.iter().enumerate() {
                separate(i, out);
                out.push_str(key);
                out.push_str(": ");
                write_dumped(item, indent, depth + 1, out);
            }
            break_line(depth, out);
            out.push('}');
        }
        scalar => out.push_str(scalar.as_str().expect("loads_dumped reads scalars as text")),
    }
}

fn load(text: &str, dumped: bool) -> Result<PyValue, JsonError> {
    let chars: Vec<char> = text.chars().collect();
    if chars.first() == Some(&'\u{feff}') {
        return Err(error(
            &chars,
            "Unexpected UTF-8 BOM (decode using utf-8-sig)",
            0,
        ));
    }
    let scanner = Scanner {
        s: &chars,
        depth: Cell::new(0),
        dumped,
    };
    let start = scanner.skip_whitespace(0);
    let (value, end) = match scanner.scan_once(start) {
        Ok(found) => found,
        Err(Failure::Stop(at)) => return Err(error(&chars, "Expecting value", at)),
        Err(Failure::Error(e)) => return Err(e),
    };
    let end = scanner.skip_whitespace(end);
    if end != chars.len() {
        return Err(error(&chars, "Extra data", end));
    }
    Ok(value)
}

/// `JSONDecodeError(msg, doc, pos)`.
fn error(s: &[char], msg: &str, pos: usize) -> JsonError {
    let before = &s[..pos.min(s.len())];
    let lineno = before.iter().filter(|&&c| c == '\n').count() + 1;
    let colno = match before.iter().rposition(|&c| c == '\n') {
        Some(newline) => pos - newline,
        None => pos + 1,
    };
    JsonError(format!("{msg}: line {lineno} column {colno} (char {pos})"))
}

/// Why a term could not be read: no term starts here (Python's
/// `StopIteration`, reported as "Expecting value"), or a malformed one.
enum Failure {
    Stop(usize),
    Error(JsonError),
}

impl From<JsonError> for Failure {
    fn from(e: JsonError) -> Failure {
        Failure::Error(e)
    }
}

/// How deep Python 3.12 reads lists and objects before it gives up.
const MAX_DEPTH: usize = 2997;

struct Scanner<'s> {
    s: &'s [char],
    /// The lists and objects open at this point.
    depth: Cell<usize>,
    /// Read scalars as the text `json.dumps` writes for them.
    dumped: bool,
}

fn is_whitespace(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

impl Scanner<'_> {
    fn at(&self, i: usize) -> Option<char> {
        self.s.get(i).copied()
    }

    fn skip_whitespace(&self, mut i: usize) -> usize {
        while self.at(i).is_some_and(is_whitespace) {
            i += 1;
        }
        i
    }

    fn starts_with(&self, i: usize, word: &str) -> bool {
        word.chars()
            .enumerate()
            .all(|(k, c)| self.at(i + k) == Some(c))
    }

    fn fail(&self, msg: &str, pos: usize) -> Failure {
        Failure::Error(error(self.s, msg, pos))
    }

    /// `scan_once_unicode`.
    fn scan_once(&self, idx: usize) -> Result<(PyValue, usize), Failure> {
        let Some(c) = self.at(idx) else {
            return Err(Failure::Stop(idx));
        };
        match c {
            '"' => {
                let (text, end) = self.scan_string(idx + 1)?;
                return Ok((PyValue::Str(text), end));
            }
            '{' | '[' => {
                if self.depth.get() == MAX_DEPTH {
                    return Err(self.fail("Nested too deeply", idx));
                }
                self.depth.set(self.depth.get() + 1);
                let found = if c == '{' {
                    self.parse_object(idx + 1)
                } else {
                    self.parse_array(idx + 1)
                };
                self.depth.set(self.depth.get() - 1);
                return found;
            }
            _ => {}
        }
        let constants = [
            ("null", PyValue::None),
            ("true", PyValue::Bool(true)),
            ("false", PyValue::Bool(false)),
            ("NaN", PyValue::Float(f64::NAN)),
            ("Infinity", PyValue::Float(f64::INFINITY)),
            ("-Infinity", PyValue::Float(f64::NEG_INFINITY)),
        ];
        for (word, value) in constants {
            if self.starts_with(idx, word) {
                let value = if self.dumped {
                    PyValue::Str(word.to_string())
                } else {
                    value
                };
                return Ok((value, idx + word.len()));
            }
        }
        self.match_number(idx)
    }

    /// Add a character to the value of a string.
    fn push(&self, out: &mut String, c: char) {
        if self.dumped {
            push_json_char(out, c);
        } else {
            out.push(c);
        }
    }

    /// `_match_number_unicode`.
    fn match_number(&self, start: usize) -> Result<(PyValue, usize), Failure> {
        let digit = |i: usize| self.at(i).is_some_and(|c| c.is_ascii_digit());
        let mut idx = start;
        if self.at(idx) == Some('-') {
            idx += 1;
        }
        match self.at(idx) {
            Some('1'..='9') => {
                idx += 1;
                while digit(idx) {
                    idx += 1;
                }
            }
            Some('0') => idx += 1,
            _ => return Err(Failure::Stop(start)),
        }
        let mut is_float = false;
        if self.at(idx) == Some('.') && digit(idx + 1) {
            is_float = true;
            idx += 2;
            while digit(idx) {
                idx += 1;
            }
        }
        if matches!(self.at(idx), Some('e' | 'E')) {
            let exponent_start = idx;
            idx += 1;
            if matches!(self.at(idx), Some('-' | '+')) {
                idx += 1;
            }
            if digit(idx) {
                is_float = true;
                while digit(idx) {
                    idx += 1;
                }
            } else {
                idx = exponent_start;
            }
        }
        let text: String = self.s[start..idx].iter().collect();
        if self.dumped {
            return Ok((PyValue::Str(dumped_number(text, is_float)), idx));
        }
        let value = if is_float {
            PyValue::Float(text.parse().unwrap_or(f64::NAN))
        } else {
            match text.parse::<i64>() {
                Ok(n) => PyValue::Int(n),
                // Beyond 64 bits Python keeps the exact integer; a float is
                // the closest djlint-rs holds.
                Err(_) => PyValue::Float(text.parse().unwrap_or(f64::NAN)),
            }
        };
        Ok((value, idx))
    }

    /// `scanstring_unicode`, from just after the opening quote.
    fn scan_string(&self, end: usize) -> Result<(String, usize), Failure> {
        let begin = end - 1;
        let len = self.s.len();
        let mut out = String::new();
        if self.dumped {
            out.push('"');
        }
        let mut end = end;
        loop {
            let mut next = end;
            let mut c = '\0';
            while next < len {
                c = self.s[next];
                if c == '"' || c == '\\' {
                    break;
                }
                if (c as u32) <= 0x1f {
                    return Err(self.fail("Invalid control character at", next));
                }
                next += 1;
            }
            if next >= len {
                return Err(self.fail("Unterminated string starting at", begin));
            }
            for &raw in &self.s[end..next] {
                self.push(&mut out, raw);
            }
            next += 1;
            if c == '"' {
                if self.dumped {
                    out.push('"');
                }
                return Ok((out, next));
            }
            if next == len {
                return Err(self.fail("Unterminated string starting at", begin));
            }
            let escape = self.s[next];
            if escape != 'u' {
                end = next + 1;
                let decoded = match escape {
                    '"' => '"',
                    '\\' => '\\',
                    '/' => '/',
                    'b' => '\u{8}',
                    'f' => '\u{c}',
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    _ => return Err(self.fail("Invalid \\escape", end - 2)),
                };
                self.push(&mut out, decoded);
                continue;
            }
            next += 1;
            end = next + 4;
            if end >= len {
                return Err(self.fail("Invalid \\uXXXX escape", next - 1));
            }
            let mut code = self
                .hex4(next)
                .ok_or_else(|| self.fail("Invalid \\uXXXX escape", end - 5))?;
            next = end;
            if (0xd800..=0xdbff).contains(&code)
                && end + 6 < len
                && self.s[next] == '\\'
                && self.s[next + 1] == 'u'
            {
                let low_end = end + 6;
                let low = self
                    .hex4(next + 2)
                    .ok_or_else(|| self.fail("Invalid \\uXXXX escape", low_end - 5))?;
                if (0xdc00..=0xdfff).contains(&low) {
                    code = 0x10000 + (((code - 0xd800) << 10) | (low - 0xdc00));
                    end = low_end;
                }
            }
            match char::from_u32(code) {
                Some(c) => self.push(&mut out, c),
                None if self.dumped => {
                    let _ = write!(out, "\\u{code:04x}");
                }
                // A lone surrogate, which Python keeps, has no `char`; it
                // becomes the replacement character.
                None => out.push('\u{fffd}'),
            }
        }
    }

    fn hex4(&self, at: usize) -> Option<u32> {
        let mut code = 0;
        for i in at..at + 4 {
            code = code * 16 + self.at(i)?.to_digit(16)?;
        }
        Some(code)
    }

    /// `_parse_object_unicode`, from just after the `{`.
    fn parse_object(&self, idx: usize) -> Result<(PyValue, usize), Failure> {
        let mut dict = PyDict::new();
        let mut idx = self.skip_whitespace(idx);
        if self.at(idx) != Some('}') {
            loop {
                if self.at(idx) != Some('"') {
                    return Err(self.fail("Expecting property name enclosed in double quotes", idx));
                }
                let (key, next) = self.scan_string(idx + 1)?;
                idx = self.skip_whitespace(next);
                if self.at(idx) != Some(':') {
                    return Err(self.fail("Expecting ':' delimiter", idx));
                }
                idx = self.skip_whitespace(idx + 1);
                let (value, next) = self.scan_once(idx)?;
                dict.insert(key, value);
                idx = self.skip_whitespace(next);
                if self.at(idx) == Some('}') {
                    break;
                }
                if self.at(idx) != Some(',') {
                    return Err(self.fail("Expecting ',' delimiter", idx));
                }
                idx = self.skip_whitespace(idx + 1);
            }
        }
        Ok((PyValue::Dict(dict), idx + 1))
    }

    /// `_parse_array_unicode`, from just after the `[`.
    fn parse_array(&self, idx: usize) -> Result<(PyValue, usize), Failure> {
        let mut items = Vec::new();
        let mut idx = self.skip_whitespace(idx);
        if self.at(idx) != Some(']') {
            loop {
                let (value, next) = self.scan_once(idx)?;
                items.push(value);
                idx = self.skip_whitespace(next);
                if self.at(idx) == Some(']') {
                    break;
                }
                if self.at(idx) != Some(',') {
                    return Err(self.fail("Expecting ',' delimiter", idx));
                }
                idx = self.skip_whitespace(idx + 1);
            }
        }
        Ok((PyValue::List(items), idx + 1))
    }
}

/// `json.dumps` of what a JSON number reads as.
fn dumped_number(text: String, is_float: bool) -> String {
    if !is_float {
        return if text == "-0" { "0".into() } else { text };
    }
    let number: f64 = text.parse().expect("a JSON number is a float");
    if number.is_infinite() {
        let sign = if number < 0.0 { "-" } else { "" };
        return format!("{sign}Infinity");
    }
    float_repr(number)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dumped_documents() {
        let dumps = |text: &str, indent| dumps_dumped(&loads_dumped(text).unwrap(), indent);
        assert_eq!(
            dumps(
                r#"{"a": 1, "\u0061": [1e2, -0, 1e999, NaN], "b": {}}"#,
                Some("  ")
            ),
            "{\n  \"a\": [\n    100.0,\n    0,\n    Infinity,\n    NaN\n  ],\n  \"b\": {}\n}"
        );
        assert_eq!(
            dumps(
                "{\"n\": 12345678901234567890123, \"s\": \"é\\ud800\\ud83d\\ude00\\/\u{7f}\"}",
                None
            ),
            r#"{"n": 12345678901234567890123, "s": "\u00e9\ud800\ud83d\ude00/\u007f"}"#
        );
        assert!(loads_dumped("{a: 1}").is_err());
    }

    fn err(text: &str) -> String {
        loads(text).unwrap_err().0
    }

    #[test]
    fn values() {
        let v = loads(r#"{"a": [1, 2.5, "x\u00e9", true, null], "a": 3}"#).unwrap();
        assert_eq!(v.py_str(), "{'a': 3}");
        let v = loads(r#"{"b": [1, 2.5, "x\u00e9", true, null]}"#).unwrap();
        assert_eq!(v.py_str(), "{'b': [1, 2.5, 'xé', True, None]}");
    }

    #[test]
    fn errors_read_as_in_python() {
        assert_eq!(
            err("{indent: 2}"),
            "Expecting property name enclosed in double quotes: line 1 column 2 (char 1)"
        );
        assert_eq!(err(""), "Expecting value: line 1 column 1 (char 0)");
        assert_eq!(err("{} x"), "Extra data: line 1 column 4 (char 3)");
        assert_eq!(
            err("{\"a\" 1}"),
            "Expecting ':' delimiter: line 1 column 6 (char 5)"
        );
        assert_eq!(
            err("[1 2]"),
            "Expecting ',' delimiter: line 1 column 4 (char 3)"
        );
        assert_eq!(
            err("{\n\"a\": \"b"),
            "Unterminated string starting at: line 2 column 6 (char 7)"
        );
    }
}
