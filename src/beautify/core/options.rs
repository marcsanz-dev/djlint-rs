//! The options common to both beautifiers (`jsbeautifier/core/options.py`).
//!
//! Options arrive as a JSON-like map, the way djLint passes its `[js]` and
//! `[css]` settings to the Python packages as a dict. Each value is read
//! the way Python reads it: booleans by truthiness, numbers with `int()`,
//! strings only if they are strings, lists from a list or a delimited
//! string. Where Python raises an exception the options are refused with
//! an [`OptionsError`].

use std::fmt;

use serde_json::{Map, Value};

use super::chars::{digit_value, py_strip};
use crate::python::str_repr;

/// The options as djLint hands them over: a map of option names to values.
pub type OptionMap = Map<String, Value>;

/// Options the Python packages would refuse with an exception.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OptionsError(pub String);

impl fmt::Display for OptionsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for OptionsError {}

/// Python's hard keywords, which `namedtuple` refuses as field names.
const PYTHON_KEYWORDS: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue",
    "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if", "import",
    "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while",
    "with", "yield",
];

/// Python's truthiness of a value.
pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// A short rendering of a value for error messages, close to Python's `str()`.
fn py_str(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => "None".to_string(),
        Some(Value::Bool(true)) => "True".to_string(),
        Some(Value::Bool(false)) => "False".to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

/// Python's `int()` of a string: surrounding whitespace, an optional sign,
/// then decimal digits (any script) with single underscores between them.
fn parse_py_int(s: &str) -> Option<i64> {
    let s = py_strip(s);
    let (negative, digits) = match s.chars().next()? {
        '-' => (true, &s[1..]),
        '+' => (false, &s[1..]),
        _ => (false, s),
    };
    let mut value: i64 = 0;
    let mut seen_digit = false;
    let mut last_underscore = false;
    for c in digits.chars() {
        if c == '_' {
            if !seen_digit || last_underscore {
                return None;
            }
            last_underscore = true;
            continue;
        }
        let d = digit_value(c)?;
        value = value.saturating_mul(10).saturating_add(d as i64);
        seen_digit = true;
        last_underscore = false;
    }
    if !seen_digit || last_underscore {
        return None;
    }
    Some(if negative { -value } else { value })
}

/// Whether a key can be a `namedtuple` field name.
fn is_field_name(key: &str) -> bool {
    let mut chars = key.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_alphabetic() || first == '_')
        && chars.all(|c| c.is_alphanumeric() || c == '_')
        && !key.starts_with('_')
        && !PYTHON_KEYWORDS.contains(&key)
}

/// The option values a beautifier reads, after `_mergeOpts`.
pub struct RawOptions {
    map: OptionMap,
}

impl RawOptions {
    /// Normalizes `-` in names to `_` and lifts the keys of the language's
    /// own table (`js` or `css`) over the shared ones (`_mergeOpts`).
    pub fn merge(options: &OptionMap, child_field: &str) -> Result<RawOptions, OptionsError> {
        let mut map = options.clone();
        for key in options.keys() {
            if key.contains('-') {
                map.remove(key);
                map.insert(key.replace('-', "_"), options[key].clone());
            }
        }
        if let Some(local) = map.get(child_field).cloned()
            && truthy(&local)
        {
            let Value::Object(local) = local else {
                return Err(OptionsError(format!(
                    "The '{child_field}' option must be a table of options."
                )));
            };
            map.remove(child_field);
            for (key, value) in local {
                map.insert(key, value);
            }
        }
        // Python builds a namedtuple of the options, which refuses names
        // that are not identifiers.
        if let Some(key) = map.keys().find(|k| !is_field_name(k)) {
            return Err(OptionsError(format!(
                "Type names and field names must be valid identifiers: '{key}'"
            )));
        }
        Ok(RawOptions { map })
    }

    pub fn get(&self, name: &str) -> Option<&Value> {
        self.map.get(name)
    }

    pub fn set(&mut self, name: &str, value: Value) {
        self.map.insert(name.to_string(), value);
    }

    /// `_get_boolean`: the truthiness of the value.
    pub fn boolean(&self, name: &str, default: bool) -> bool {
        self.get(name).map_or(default, truthy)
    }

    /// `_get_characters`: a string with `\r`, `\n` and `\t` escapes decoded;
    /// anything but a string reads as empty.
    pub fn characters(&self, name: &str, default: &str) -> String {
        let decode = |s: &str| {
            s.replace("\\r", "\r")
                .replace("\\n", "\n")
                .replace("\\t", "\t")
        };
        match self.get(name) {
            None => decode(default),
            Some(Value::String(s)) => decode(s),
            Some(_) => String::new(),
        }
    }

    /// `_get_number`: Python's `int()` of the value; 0 where `int()`
    /// raises a `ValueError`, an error where it raises a `TypeError`.
    pub fn number(&self, name: &str, default: i64) -> Result<i64, OptionsError> {
        let Some(value) = self.get(name) else {
            return Ok(default);
        };
        match value {
            Value::Bool(b) => Ok(*b as i64),
            Value::Number(n) => Ok(match (n.as_i64(), n.as_u64(), n.as_f64()) {
                (Some(i), _, _) => i,
                (None, Some(_), _) => i64::MAX,
                (None, None, Some(f)) => f.trunc() as i64,
                _ => 0,
            }),
            Value::String(s) => Ok(parse_py_int(s).unwrap_or(0)),
            other => Err(OptionsError(format!(
                "int() argument must be a string, a bytes-like object or a real number, \
                 not '{}' (option '{name}')",
                match other {
                    Value::Null => "NoneType",
                    Value::Array(_) => "list",
                    _ => "dict",
                }
            ))),
        }
    }

    /// `_get_array`: a list as it is, or a string split on anything but
    /// letters, digits, `_`, `/` and `-`. `None` stands for a value that is
    /// not a string (it never equals a valid selection).
    fn array(&self, name: &str, default: &[&str]) -> Vec<Option<String>> {
        match self.get(name) {
            None => default.iter().map(|s| Some(s.to_string())).collect(),
            Some(Value::Array(items)) => items
                .iter()
                .map(|v| v.as_str().map(str::to_string))
                .collect(),
            Some(Value::String(s)) => {
                let keep = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '/' | '-');
                let mut parts = Vec::new();
                let mut current = String::new();
                let mut chars = s.chars().peekable();
                while let Some(c) = chars.next() {
                    if keep(c) {
                        current.push(c);
                    } else {
                        while chars.peek().is_some_and(|&c| !keep(c)) {
                            chars.next();
                        }
                        parts.push(Some(std::mem::take(&mut current)));
                    }
                }
                parts.push(Some(current));
                parts
            }
            Some(_) => Vec::new(),
        }
    }

    /// `_get_selection_list`: every value must be one of `selection_list`.
    pub fn selection_list(
        &self,
        name: &str,
        selection_list: &[&str],
        default: Option<&[&str]>,
    ) -> Result<Vec<String>, OptionsError> {
        let default = default.unwrap_or(&selection_list[..1]);
        let result = self.array(name, default);
        let valid = !result.is_empty()
            && result
                .iter()
                .all(|item| item.as_deref().is_some_and(|s| selection_list.contains(&s)));
        if !valid {
            return Err(OptionsError(format!(
                "Invalid Option Value: The option '{name}' can contain only the following \
                 values:\n{}\nYou passed in: '{}'",
                list_repr(selection_list),
                py_str(self.get(name))
            )));
        }
        Ok(result.into_iter().flatten().collect())
    }

    /// `_get_selection`: exactly one value of `selection_list`.
    pub fn selection(
        &self,
        name: &str,
        selection_list: &[&str],
        default: Option<&[&str]>,
    ) -> Result<String, OptionsError> {
        let mut result = self.selection_list(name, selection_list, default)?;
        if result.len() != 1 {
            return Err(OptionsError(format!(
                "Invalid Option Value: The option '{name}' can only be one of the following \
                 values:\n{}\nYou passed in: '{}'",
                list_repr(selection_list),
                py_str(self.get(name))
            )));
        }
        Ok(result.remove(0))
    }
}

/// Python's text of a list of names.
fn list_repr(names: &[&str]) -> String {
    let names: Vec<String> = names.iter().map(|name| str_repr(name)).collect();
    format!("[{}]", names.join(", "))
}

/// The options both beautifiers share, with Python's defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    /// Return the source unchanged.
    pub disabled: bool,
    /// The line ending of the output; `auto` takes the first one of the input.
    pub eol: String,
    pub end_with_newline: bool,
    pub indent_size: i64,
    pub indent_char: String,
    /// The indent of the whole output, in indents.
    pub indent_level: i64,
    pub preserve_newlines: bool,
    pub max_preserve_newlines: i64,
    pub indent_with_tabs: bool,
    pub wrap_line_length: i64,
    pub indent_empty_lines: bool,
    /// The templating languages to recognize (`auto` recognizes none in
    /// javascript and css).
    pub templating: Vec<String>,
}

pub const LARGEST_INDENT: i64 = 1_000_000;

impl Options {
    pub fn from_raw(raw: &RawOptions) -> Result<Options, OptionsError> {
        let disabled = raw.boolean("disabled", false);
        let eol = raw.characters("eol", "auto");
        let end_with_newline = raw.boolean("end_with_newline", false);
        let mut indent_size = raw.number("indent_size", 4)?;
        let mut indent_char = raw.characters("indent_char", " ");
        let indent_level = raw.number("indent_level", 0)?;
        for (name, value) in [("indent_size", indent_size), ("indent_level", indent_level)] {
            // jsbeautifier runs out of memory instead
            if value > LARGEST_INDENT {
                return Err(OptionsError(format!(
                    "The value of '{name}' is too large.\nThe largest is {LARGEST_INDENT}."
                )));
            }
        }

        let preserve_newlines = raw.boolean("preserve_newlines", true);
        let mut max_preserve_newlines = raw.number("max_preserve_newlines", 32786)?;
        if !preserve_newlines {
            max_preserve_newlines = 0;
        }

        let indent_with_tabs = raw.boolean("indent_with_tabs", indent_char == "\t");
        if indent_with_tabs {
            indent_char = "\t".to_string();
            // indent_size used to be set to 1 for indent_with_tabs; a size
            // of 1 now means the default of 4.
            if indent_size == 1 {
                indent_size = 4;
            }
        }

        // Backwards compatibility with 1.3.x.
        let max_char = raw.number("max_char", 0)?;
        let wrap_line_length = raw.number("wrap_line_length", max_char)?;

        let indent_empty_lines = raw.boolean("indent_empty_lines", false);

        let templating = raw.selection_list(
            "templating",
            &[
                "auto",
                "none",
                "angular",
                "django",
                "erb",
                "handlebars",
                "php",
                "smarty",
            ],
            Some(&["auto"]),
        )?;

        Ok(Options {
            disabled,
            eol,
            end_with_newline,
            indent_size,
            indent_char,
            indent_level,
            preserve_newlines,
            max_preserve_newlines,
            indent_with_tabs,
            wrap_line_length,
            indent_empty_lines,
            templating,
        })
    }
}
