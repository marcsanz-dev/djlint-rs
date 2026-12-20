//! djLint's rules and patterns, loaded from the JSON that
//! `tools/export_patterns.py` writes, so they are the exact strings djLint
//! compiles.
//!
//! Patterns are compiled the first time they are used, so a run pays only
//! for the rules it has on.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, OnceLock};

use serde::Deserialize;
use serde_json::Value;

use crate::re::Re;

const DATA: &str = include_str!("../data/djlint_patterns.json");

#[derive(Deserialize, Clone)]
struct RawPattern {
    pattern: String,
    flags: u32,
}

#[derive(Deserialize)]
struct RawRule {
    name: String,
    message: String,
    default: bool,
    exclude: Vec<String>,
    skip_in_attributes: bool,
    python_module: Option<String>,
    flags: Option<u32>,
    patterns: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct RawModule {
    patterns: HashMap<String, RawPattern>,
    strings: HashMap<String, Value>,
}

#[derive(Deserialize)]
struct RawData {
    djlint_version: String,
    rules: Vec<RawRule>,
    codes_excluded_by_profile: HashMap<String, Vec<String>>,
    profiles: Vec<String>,
    engine: HashMap<String, Value>,
    profile_patterns: HashMap<String, HashMap<String, RawPattern>>,
    helper_patterns: HashMap<String, RawPattern>,
    rule_modules: HashMap<String, RawModule>,
    constants: HashMap<String, Value>,
}

pub enum RuleKind {
    Patterns(Vec<Re>),
    /// The name of the rule's module, such as `djlint.rules.H014`.
    Module(String),
}

pub struct Rule {
    pub name: String,
    pub message: String,
    pub default: bool,
    pub exclude: Vec<String>,
    pub skip_in_attributes: bool,
    pub kind: RuleKind,
}

pub struct EnginePatterns {
    pub lint_ignored_blocks: Re,
    pub lint_ignored_inline_blocks: Re,
    pub ignored_linter_blocks: Re,
    pub template_blocks: Re,
    pub ignored_rules: Vec<Re>,
}

pub struct Data {
    pub djlint_version: String,
    pub rules: Vec<Arc<Rule>>,
    pub codes_excluded_by_profile: HashMap<String, Vec<String>>,
    pub profiles: Vec<String>,
}

fn compile(p: &RawPattern) -> Re {
    Re::new(&p.pattern, p.flags)
        .unwrap_or_else(|e| panic!("djLint pattern does not compile: {e:#}"))
}

fn raw_pattern(v: &Value) -> RawPattern {
    serde_json::from_value(v.clone()).expect("engine pattern entry")
}

static RAW: LazyLock<RawData> =
    LazyLock::new(|| serde_json::from_str(DATA).expect("embedded djLint data is valid JSON"));

pub static ENGINE: LazyLock<EnginePatterns> = LazyLock::new(|| {
    let e = &RAW.engine;
    EnginePatterns {
        lint_ignored_blocks: compile(&raw_pattern(&e["lint_ignored_blocks"])),
        lint_ignored_inline_blocks: compile(&raw_pattern(&e["lint_ignored_inline_blocks"])),
        ignored_linter_blocks: compile(&raw_pattern(&e["ignored_linter_blocks"])),
        template_blocks: compile(&raw_pattern(&e["template_blocks"])),
        ignored_rules: e["ignored_rules"]
            .as_array()
            .expect("ignored_rules is a list")
            .iter()
            .map(|v| compile(&raw_pattern(v)))
            .collect(),
    }
});

pub static DATA_SET: LazyLock<Data> = LazyLock::new(|| Data {
    djlint_version: RAW.djlint_version.clone(),
    rules: RAW
        .rules
        .iter()
        .map(|r| {
            let kind = match (&r.python_module, &r.patterns) {
                (Some(module), _) => RuleKind::Module(module.clone()),
                (None, Some(patterns)) => RuleKind::Patterns(
                    patterns
                        .iter()
                        .map(|p| {
                            Re::new(p, r.flags.unwrap_or(crate::re::flags::S))
                                .expect("rule pattern compiles")
                        })
                        .collect(),
                ),
                (None, None) => RuleKind::Patterns(Vec::new()),
            };
            Arc::new(Rule {
                name: r.name.clone(),
                message: r.message.clone(),
                default: r.default,
                exclude: r.exclude.clone(),
                skip_in_attributes: r.skip_in_attributes,
                kind,
            })
        })
        .collect(),
    codes_excluded_by_profile: RAW.codes_excluded_by_profile.clone(),
    profiles: RAW.profiles.clone(),
});

/// A cache of lazily compiled patterns, keyed by a path such as
/// `"H014/_BLANK_LINES_PATTERN"`.
struct LazyPatterns {
    slots: HashMap<String, (RawPattern, OnceLock<Re>)>,
}

impl LazyPatterns {
    fn get(&self, key: &str) -> &Re {
        let (raw, cell) = self
            .slots
            .get(key)
            .unwrap_or_else(|| panic!("no djLint pattern named {key}"));
        cell.get_or_init(|| compile(raw))
    }
}

static LAZY: LazyLock<LazyPatterns> = LazyLock::new(|| {
    let mut slots = HashMap::new();
    let mut add = |key: String, raw: &RawPattern| {
        slots.insert(key, (raw.clone(), OnceLock::new()));
    };
    for (rule, module) in &RAW.rule_modules {
        for (name, raw) in &module.patterns {
            add(format!("{rule}/{name}"), raw);
        }
    }
    for (name, raw) in &RAW.helper_patterns {
        add(format!("helpers/{name}"), raw);
    }
    for (profile, patterns) in &RAW.profile_patterns {
        for (name, raw) in patterns {
            add(format!("profile:{profile}/{name}"), raw);
        }
    }
    for (name, v) in &RAW.engine {
        if v.is_object() {
            add(format!("engine/{name}"), &raw_pattern(v));
        }
    }
    LazyPatterns { slots }
});

/// A compiled pattern a rule module defines, such as
/// `module_re("H014", "_BLANK_LINES_PATTERN")`.
pub fn module_re(rule: &str, name: &str) -> &'static Re {
    LAZY.get(&format!("{rule}/{name}"))
}

/// A compiled pattern defined in djLint's `helpers.py`.
pub fn helper_re(name: &str) -> &'static Re {
    LAZY.get(&format!("helpers/{name}"))
}

/// A pattern a Config builds for a profile, such as
/// `profile_re("django", "template_indent_ix_pattern")`.
pub fn profile_re(profile: &str, name: &str) -> &'static Re {
    LAZY.get(&format!("profile:{profile}/{name}"))
}

/// One of the engine's span patterns, such as `engine_re("ignored_blocks")`.
pub fn engine_re(name: &str) -> &'static Re {
    LAZY.get(&format!("engine/{name}"))
}

static STRING_SETS: LazyLock<HashMap<String, HashSet<String>>> = LazyLock::new(|| {
    let mut out = HashMap::new();
    let mut add = |key: String, v: &Value| {
        if let Value::Array(items) = v {
            out.insert(
                key,
                items
                    .iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect(),
            );
        }
    };
    for (rule, module) in &RAW.rule_modules {
        for (name, v) in &module.strings {
            add(format!("{rule}/{name}"), v);
        }
    }
    for (name, v) in &RAW.constants {
        add(format!("const/{name}"), v);
    }
    out
});

/// A set of strings a rule module defines, such as
/// `module_set("H047", "_ALWAYS_FOCUSABLE")`.
pub fn module_set(rule: &str, name: &str) -> &'static HashSet<String> {
    let key = format!("{rule}/{name}");
    STRING_SETS
        .get(&key)
        .unwrap_or_else(|| panic!("no djLint string set named {key}"))
}

/// A set of strings from `const.py`, such as `const_set("HTML_VOID_ELEMENTS")`.
pub fn const_set(name: &str) -> &'static HashSet<String> {
    let key = format!("const/{name}");
    STRING_SETS
        .get(&key)
        .unwrap_or_else(|| panic!("no djLint constant named {key}"))
}

/// A string a rule module defines, such as `module_str("T002", "SINGLE_QUOTE_MESSAGE")`.
pub fn module_str(rule: &str, name: &str) -> &'static str {
    RAW.rule_modules
        .get(rule)
        .and_then(|m| m.strings.get(name))
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("no djLint string named {rule}/{name}"))
}

/// A string from `const.py`, such as `const_str("SKIP_TEMPLATE_TAG")`.
#[allow(dead_code)] // part of the porting API (docs/PORTING.md)
pub fn const_str(name: &str) -> &'static str {
    RAW.constants
        .get(name)
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("no djLint constant named {name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pattern_compiles() {
        assert_eq!(DATA_SET.rules.len(), 65);
        let _ = &ENGINE.lint_ignored_blocks;
        let mut failures = Vec::new();
        for (key, (raw, _)) in &LAZY.slots {
            if let Err(e) = Re::new(&raw.pattern, raw.flags) {
                failures.push(format!("{key}: {e:#}"));
            }
        }
        assert!(
            failures.is_empty(),
            "patterns that do not compile:\n{}",
            failures.join("\n")
        );
    }

    #[test]
    fn constants_load() {
        assert!(const_set("HTML_VOID_ELEMENTS").contains("br"));
        assert!(module_set("H047", "_ALWAYS_FOCUSABLE").len() > 0);
    }
}
