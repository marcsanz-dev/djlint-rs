//! `yaml.safe_load` as PyYAML runs it, for `.djlint_rules.yaml`.
//!
//! The YAML text is parsed by `yaml-rust2`; the values are built the way
//! PyYAML's SafeLoader builds them, which follows YAML 1.1 rather than
//! 1.2. A plain `yes`, `no`, `on` or `off` is a boolean, `0777` an octal
//! number, `1:30` a sexagesimal one, and `<<` merges a mapping. The
//! patterns that decide the type of a plain scalar are PyYAML's own,
//! exported to `data/djlint_patterns.json`.

use std::collections::HashMap;

use yaml_rust2::parser::{Event, MarkedEventReceiver, Parser, Tag};
use yaml_rust2::scanner::{Marker, TScalarStyle};

use crate::python::{PyDict, PyValue};

const STR: &str = "tag:yaml.org,2002:str";
const INT: &str = "tag:yaml.org,2002:int";
const FLOAT: &str = "tag:yaml.org,2002:float";
const BOOL: &str = "tag:yaml.org,2002:bool";
const NULL: &str = "tag:yaml.org,2002:null";
const MERGE: &str = "tag:yaml.org,2002:merge";
const TIMESTAMP: &str = "tag:yaml.org,2002:timestamp";
const SEQ: &str = "tag:yaml.org,2002:seq";
const MAP: &str = "tag:yaml.org,2002:map";

/// `yaml.safe_load(text)`: `None` for a stream with no document.
pub fn safe_load(text: &str) -> Result<PyValue, String> {
    let mut builder = Builder::default();
    Parser::new_from_str(text)
        .load(&mut builder, true)
        .map_err(|e| e.to_string())?;
    if let Some(error) = builder.error {
        return Err(error);
    }
    if builder.documents > 1 {
        return Err("expected a single document in the stream but found another document".into());
    }
    Ok(builder.root.unwrap_or(PyValue::None))
}

/// A node being built: a sequence, or a mapping with the key waiting for
/// its value. A merge key is remembered so that its value is merged in.
enum Open {
    Seq(Vec<PyValue>, usize),
    Map {
        dict: PyDict,
        merges: Vec<PyValue>,
        key: Option<Key>,
        anchor: usize,
    },
}

enum Key {
    Name(String),
    Merge,
}

#[derive(Default)]
struct Builder {
    stack: Vec<Open>,
    anchors: HashMap<usize, PyValue>,
    root: Option<PyValue>,
    documents: usize,
    error: Option<String>,
}

fn full_tag(tag: &Tag) -> String {
    if tag.handle == "!!" {
        format!("tag:yaml.org,2002:{}", tag.suffix)
    } else {
        format!("{}{}", tag.handle, tag.suffix)
    }
}

/// The tag PyYAML's resolver gives a plain scalar.
fn resolve(value: &str) -> &'static str {
    let first = value.chars().next().map(String::from).unwrap_or_default();
    let resolvers = crate::patterns::yaml_resolvers();
    for (tag, re) in resolvers.get(&first).into_iter().flatten() {
        if re.match_start(value).is_some() {
            return tag;
        }
    }
    STR
}

/// `construct_yaml_int`.
fn construct_int(text: &str) -> Option<PyValue> {
    let mut value = text.replace('_', "");
    let mut sign = 1i64;
    if let Some(rest) = value.strip_prefix('-') {
        sign = -1;
        value = rest.to_string();
    } else if let Some(rest) = value.strip_prefix('+') {
        value = rest.to_string();
    }
    let parsed = if value == "0" {
        0
    } else if let Some(bin) = value.strip_prefix("0b") {
        i64::from_str_radix(bin, 2).ok()?
    } else if let Some(hex) = value.strip_prefix("0x") {
        i64::from_str_radix(hex, 16).ok()?
    } else if value.starts_with('0') {
        i64::from_str_radix(&value, 8).ok()?
    } else if value.contains(':') {
        let mut total = 0i64;
        for part in value.split(':') {
            total = total * 60 + part.parse::<i64>().ok()?;
        }
        total
    } else {
        value.parse().ok()?
    };
    Some(PyValue::Int(sign * parsed))
}

/// `construct_yaml_float`.
fn construct_float(text: &str) -> Option<PyValue> {
    let mut value = text.replace('_', "").to_lowercase();
    let mut sign = 1.0;
    if let Some(rest) = value.strip_prefix('-') {
        sign = -1.0;
        value = rest.to_string();
    } else if let Some(rest) = value.strip_prefix('+') {
        value = rest.to_string();
    }
    let parsed = if value == ".inf" {
        f64::INFINITY
    } else if value == ".nan" {
        return Some(PyValue::Float(f64::NAN));
    } else if value.contains(':') {
        let mut total = 0.0;
        for part in value.split(':') {
            total = total * 60.0 + part.parse::<f64>().ok()?;
        }
        total
    } else {
        value.parse().ok()?
    };
    Some(PyValue::Float(sign * parsed))
}

fn construct_scalar(
    value: String,
    style: TScalarStyle,
    tag: Option<&Tag>,
) -> Result<PyValue, String> {
    let tag = match tag {
        Some(tag) => full_tag(tag),
        None if style == TScalarStyle::Plain => resolve(&value).to_string(),
        None => STR.to_string(),
    };
    let bad = || format!("could not read {value:?} as {tag}");
    match tag.as_str() {
        STR => Ok(PyValue::Str(value)),
        NULL => Ok(PyValue::None),
        BOOL => match value.to_lowercase().as_str() {
            "yes" | "true" | "on" => Ok(PyValue::Bool(true)),
            "no" | "false" | "off" => Ok(PyValue::Bool(false)),
            _ => Err(bad()),
        },
        INT => construct_int(&value).ok_or_else(bad),
        FLOAT => construct_float(&value).ok_or_else(bad),
        TIMESTAMP => Ok(PyValue::Datetime(value)),
        MERGE => Ok(PyValue::Str(value)),
        other => Err(format!(
            "could not determine a constructor for the tag {}",
            crate::python::str_repr(other)
        )),
    }
}

impl Builder {
    /// Add a finished value to the node it belongs to.
    fn push(&mut self, value: PyValue, anchor: usize) {
        if anchor > 0 {
            self.anchors.insert(anchor, value.clone());
        }
        match self.stack.last_mut() {
            None => self.root = Some(value),
            Some(Open::Seq(items, _)) => items.push(value),
            Some(Open::Map {
                dict, merges, key, ..
            }) => match key.take() {
                None => {
                    *key = Some(match value {
                        PyValue::Str(s) => Key::Name(s),
                        other => Key::Name(other.py_str()),
                    });
                }
                Some(Key::Name(name)) => dict.insert(name, value),
                Some(Key::Merge) => merges.push(value),
            },
        }
    }

    fn fail(&mut self, message: String) {
        self.error.get_or_insert(message);
    }

    /// `flatten_mapping`: keys merged in with `<<` come first, and the
    /// mapping's own keys win over them.
    fn close_map(dict: PyDict, merges: Vec<PyValue>) -> Result<PyDict, String> {
        if merges.is_empty() {
            return Ok(dict);
        }
        let mut merged = PyDict::new();
        for merge in merges {
            let sources = match merge {
                PyValue::Dict(d) => vec![d],
                PyValue::List(items) => {
                    let mut dicts = Vec::new();
                    for item in items.into_iter().rev() {
                        match item {
                            PyValue::Dict(d) => dicts.push(d),
                            _ => return Err("expected a mapping for merging".into()),
                        }
                    }
                    dicts
                }
                _ => return Err("expected a mapping or list of mappings for merging".into()),
            };
            for source in sources {
                for (k, v) in source.0 {
                    if !merged.contains_key(&k) {
                        merged.insert(k, v);
                    }
                }
            }
        }
        Ok(merged.merged(&dict))
    }
}

impl MarkedEventReceiver for Builder {
    fn on_event(&mut self, event: Event, _mark: Marker) {
        if self.error.is_some() {
            return;
        }
        match event {
            Event::DocumentStart => self.documents += 1,
            Event::Alias(id) => match self.anchors.get(&id).cloned() {
                Some(value) => self.push(value, 0),
                None => self.fail("found undefined alias".into()),
            },
            Event::Scalar(value, style, anchor, tag) => {
                let is_merge = tag.is_none()
                    && style == TScalarStyle::Plain
                    && resolve(&value) == MERGE
                    && matches!(self.stack.last(), Some(Open::Map { key: None, .. }));
                if is_merge {
                    if let Some(Open::Map { key, .. }) = self.stack.last_mut() {
                        *key = Some(Key::Merge);
                    }
                    return;
                }
                match construct_scalar(value, style, tag.as_ref()) {
                    Ok(v) => self.push(v, anchor),
                    Err(e) => self.fail(e),
                }
            }
            Event::SequenceStart(anchor, tag) => {
                if let Some(tag) = tag.filter(|t| full_tag(t) != SEQ) {
                    self.fail(format!(
                        "could not determine a constructor for the tag {}",
                        crate::python::str_repr(&full_tag(&tag))
                    ));
                }
                self.stack.push(Open::Seq(Vec::new(), anchor));
            }
            Event::SequenceEnd => {
                if let Some(Open::Seq(items, anchor)) = self.stack.pop() {
                    self.push(PyValue::List(items), anchor);
                }
            }
            Event::MappingStart(anchor, tag) => {
                if let Some(tag) = tag.filter(|t| full_tag(t) != MAP) {
                    self.fail(format!(
                        "could not determine a constructor for the tag {}",
                        crate::python::str_repr(&full_tag(&tag))
                    ));
                }
                self.stack.push(Open::Map {
                    dict: PyDict::new(),
                    merges: Vec::new(),
                    key: None,
                    anchor,
                });
            }
            Event::MappingEnd => {
                if let Some(Open::Map {
                    dict,
                    merges,
                    anchor,
                    ..
                }) = self.stack.pop()
                {
                    match Builder::close_map(dict, merges) {
                        Ok(dict) => self.push(PyValue::Dict(dict), anchor),
                        Err(e) => self.fail(e),
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yaml_1_1_scalars() {
        let v = safe_load("a: yes\nb: 'yes'\nc: 0777\nd: 1:30\ne: ~\nf: 1_000\ng: .5\nh: Off\n")
            .unwrap();
        assert_eq!(
            v.py_str(),
            "{'a': True, 'b': 'yes', 'c': 511, 'd': 90, 'e': None, 'f': 1000, 'g': 0.5, 'h': False}"
        );
    }

    #[test]
    fn rules_file() {
        let v = safe_load(
            "- rule:\n    name: T001\n    message: Find Trichotillomania\n    flags: re.DOTALL|re.I\n    patterns:\n    - Trichotillomania\n",
        )
        .unwrap();
        assert_eq!(
            v.py_str(),
            "[{'rule': {'name': 'T001', 'message': 'Find Trichotillomania', 'flags': 're.DOTALL|re.I', 'patterns': ['Trichotillomania']}}]"
        );
    }

    #[test]
    fn merges_and_aliases() {
        let v = safe_load("base: &b {x: 1, y: 2}\nother:\n  <<: *b\n  y: 3\n").unwrap();
        assert_eq!(
            v.py_str(),
            "{'base': {'x': 1, 'y': 2}, 'other': {'x': 1, 'y': 3}}"
        );
    }

    #[test]
    fn empty_and_broken() {
        assert_eq!(safe_load("").unwrap(), PyValue::None);
        assert!(safe_load("- rule: [\n").is_err());
    }
}
