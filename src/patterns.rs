//! djLint's rules, patterns and settings pieces, loaded from the JSON that
//! `tools/export_patterns.py` writes, so they are the exact strings djLint
//! compiles.
//!
//! Patterns are compiled the first time they are used, so a run pays only
//! for the rules and settings it uses.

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

/// What a Python module defines at its top level.
#[derive(Deserialize, Default)]
struct RawModule {
    #[serde(default)]
    patterns: HashMap<String, RawPattern>,
    #[serde(default)]
    pattern_lists: HashMap<String, Vec<RawPattern>>,
    #[serde(default)]
    strings: HashMap<String, Value>,
    #[serde(default)]
    dicts: HashMap<String, serde_json::Map<String, Value>>,
}

#[derive(Deserialize)]
struct RawResolver {
    tag: String,
    pattern: String,
    flags: u32,
}

#[derive(Deserialize)]
struct RawData {
    djlint_version: String,
    rules: Vec<RawRule>,
    profiles: Vec<String>,
    modules: HashMap<String, RawModule>,
    rule_modules: HashMap<String, RawModule>,
    config_literals: HashMap<String, Vec<String>>,
    cli: Value,
    yaml_resolvers: HashMap<String, Vec<RawResolver>>,
}

pub enum RuleKind {
    Patterns(Vec<Re>),
    /// The name of the rule's module, such as `djlint.rules.H014`.
    Module(String),
}

/// The profiles a rule leaves out. A rules file can give a string instead
/// of a list, which Python's `in` then reads as a substring test.
#[derive(Clone, Debug)]
pub enum Exclude {
    List(Vec<String>),
    Text(String),
}

impl Exclude {
    /// `profile in rule.get("exclude", ())`.
    pub fn contains(&self, profile: &str) -> bool {
        match self {
            Exclude::List(items) => items.iter().any(|p| p == profile),
            Exclude::Text(text) => text.contains(profile),
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            Exclude::List(items) => items.is_empty(),
            Exclude::Text(text) => text.is_empty(),
        }
    }
}

pub struct Rule {
    pub name: String,
    pub message: String,
    pub default: bool,
    pub exclude: Exclude,
    pub skip_in_attributes: bool,
    pub kind: RuleKind,
}

pub struct Data {
    pub djlint_version: String,
    /// The rules of djLint's rules.yaml, in its order.
    pub rules: Vec<Arc<Rule>>,
    pub codes_excluded_by_profile: HashMap<String, Vec<String>>,
    pub profiles: Vec<String>,
}

fn compile(p: &RawPattern) -> Re {
    Re::new(&p.pattern, p.flags)
        .unwrap_or_else(|e| panic!("djLint pattern does not compile: {e:#}"))
}

static RAW: LazyLock<RawData> =
    LazyLock::new(|| serde_json::from_str(DATA).expect("embedded djLint data is valid JSON"));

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
                exclude: Exclude::List(r.exclude.clone()),
                skip_in_attributes: r.skip_in_attributes,
                kind,
            })
        })
        .collect(),
    codes_excluded_by_profile: settings_dict("_CODES_EXCLUDED_BY_PROFILE")
        .iter()
        .map(|(k, v)| (k.clone(), strings_of(v)))
        .collect(),
    profiles: RAW.profiles.clone(),
});

fn strings_of(v: &Value) -> Vec<String> {
    match v {
        Value::Array(items) => items
            .iter()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect(),
        Value::String(s) => vec![s.clone()],
        _ => Vec::new(),
    }
}

fn module(name: &str) -> &'static RawModule {
    RAW.modules
        .get(name)
        .unwrap_or_else(|| panic!("no djLint module named {name}"))
}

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
    for (module_name, module) in &RAW.modules {
        for (name, raw) in &module.patterns {
            add(format!("{module_name}/{name}"), raw);
        }
    }
    LazyPatterns { slots }
});

/// A list of patterns as exported, and its compiled form once used.
type LazyList = (&'static [RawPattern], OnceLock<Vec<Re>>);

/// Lists of patterns (`_IGNORED_RULE_PATTERNS`, the pragma patterns of
/// src.py), compiled on first use.
static LAZY_LISTS: LazyLock<HashMap<String, LazyList>> = LazyLock::new(|| {
    let mut out = HashMap::new();
    for (module_name, module) in &RAW.modules {
        for (name, raw) in &module.pattern_lists {
            out.insert(
                format!("{module_name}/{name}"),
                (raw.as_slice(), OnceLock::new()),
            );
        }
    }
    out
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

/// A compiled pattern defined at the top of djLint's `settings.py`, such as
/// `settings_re("_ATTRIBUTE_X_PATTERN")`.
pub fn settings_re(name: &str) -> &'static Re {
    LAZY.get(&format!("settings/{name}"))
}

/// A compiled pattern from another of djLint's modules, such as
/// `python_re("output", "_OUTPUT_WHITESPACE_PATTERN")`.
pub fn python_re(module: &str, name: &str) -> &'static Re {
    LAZY.get(&format!("{module}/{name}"))
}

/// A tuple of compiled patterns, such as
/// `pattern_list("settings", "_IGNORED_RULE_PATTERNS")`, or an entry of a
/// mapping of them, such as `pattern_list("src", "_PRAGMA_PATTERNS[django]")`.
pub fn pattern_list(module: &str, name: &str) -> &'static [Re] {
    let key = format!("{module}/{name}");
    let (raw, cell) = LAZY_LISTS
        .get(&key)
        .unwrap_or_else(|| panic!("no djLint pattern list named {key}"));
    cell.get_or_init(|| raw.iter().map(compile).collect())
}

/// A string defined at the top of `settings.py`, such as
/// `settings_str("_INDENT_TEMPLATE_TAGS")`.
pub fn settings_str(name: &str) -> &'static str {
    module("settings")
        .strings
        .get(name)
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("no settings.py string named {name}"))
}

/// A collection of strings defined at the top of `settings.py`, such as
/// `settings_strings("_SETTINGS")`; a set comes sorted.
pub fn settings_strings(name: &str) -> &'static [Value] {
    module("settings")
        .strings
        .get(name)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_else(|| panic!("no settings.py collection named {name}"))
}

/// A mapping of strings defined at the top of `settings.py`, such as
/// `settings_dict("_PROFILE_ONLY_BLOCKS")`.
pub fn settings_dict(name: &str) -> &'static serde_json::Map<String, Value> {
    module("settings")
        .dicts
        .get(name)
        .unwrap_or_else(|| panic!("no settings.py mapping named {name}"))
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
    for (module_name, module) in &RAW.modules {
        for (name, v) in &module.strings {
            add(format!("{module_name}/{name}"), v);
        }
    }
    out
});

fn string_set(key: &str) -> &'static HashSet<String> {
    STRING_SETS
        .get(key)
        .unwrap_or_else(|| panic!("no djLint string set named {key}"))
}

/// A set of strings a rule module defines, such as
/// `module_set("H047", "_ALWAYS_FOCUSABLE")`.
pub fn module_set(rule: &str, name: &str) -> &'static HashSet<String> {
    string_set(&format!("{rule}/{name}"))
}

/// A set of strings from `const.py`, such as `const_set("HTML_VOID_ELEMENTS")`.
pub fn const_set(name: &str) -> &'static HashSet<String> {
    string_set(&format!("const/{name}"))
}

/// A set of strings from `settings.py`, such as `settings_set("_IGNORED_ATTRIBUTES")`.
#[allow(dead_code)] // part of the porting API (docs/PORTING.md)
pub fn settings_set(name: &str) -> &'static HashSet<String> {
    string_set(&format!("settings/{name}"))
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
    module("const")
        .strings
        .get(name)
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("no djLint constant named {name}"))
}

/// A string defined at the top of any module, such as
/// `python_str("formatter/class_attributes", "TEMPLATE_STRING_NEWLINE")`.
#[allow(dead_code)] // part of the porting API (docs/PORTING.md)
pub fn python_str(module_name: &str, name: &str) -> &'static str {
    module(module_name)
        .strings
        .get(name)
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("no djLint string named {module_name}/{name}"))
}

/// A set of strings defined at the top of any module, such as
/// `python_set("formatter/js", "_CODE_TYPES")`.
#[allow(dead_code)] // part of the porting API (docs/PORTING.md)
pub fn python_set(module_name: &str, name: &str) -> &'static HashSet<String> {
    string_set(&format!("{module_name}/{name}"))
}

/// A mapping defined at the top of any module, such as
/// `python_dict("formatter/expand", "_TEMPLATE_END_TAG_NAMES")`.
pub fn python_dict(module_name: &str, name: &str) -> &'static serde_json::Map<String, Value> {
    module(module_name)
        .dicts
        .get(name)
        .unwrap_or_else(|| panic!("no djLint mapping named {module_name}/{name}"))
}

/// The `index`th string literal of an assignment in djLint's
/// `Config.__init__`, such as `config_literal("self.template_indent", 0)`:
/// the inline pieces Config joins its patterns with.
pub fn config_literal(target: &str, index: usize) -> &'static str {
    RAW.config_literals
        .get(target)
        .and_then(|literals| literals.get(index))
        .map(String::as_str)
        .unwrap_or_else(|| panic!("no literal {index} in Config's {target}"))
}

/// djLint's command line as click declares it (see `src/cli.rs`).
pub fn cli_table() -> &'static Value {
    &RAW.cli
}

/// PyYAML's implicit resolvers: for each first character of a plain
/// scalar, the tags to try in order, with their patterns.
pub fn yaml_resolvers() -> &'static HashMap<String, Vec<(&'static str, Re)>> {
    static RESOLVERS: LazyLock<HashMap<String, Vec<(&'static str, Re)>>> = LazyLock::new(|| {
        RAW.yaml_resolvers
            .iter()
            .map(|(first, list)| {
                let compiled = list
                    .iter()
                    .map(|r| {
                        let re = Re::new(&r.pattern, r.flags).expect("PyYAML pattern compiles");
                        (r.tag.as_str(), re)
                    })
                    .collect();
                (first.clone(), compiled)
            })
            .collect()
    });
    &RESOLVERS
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ignored-block closing patterns, whose `{% endcomment %}`
    /// lookbehind `re::fix_pattern` rewrites, against djLint's spans.
    #[test]
    fn endcomment_lookbehind_matches_djlint() {
        let cases = [
            "{% endcomment %}",
            "djlint:off {% endcomment %}",
            "djlint:off\n\n  {%  endcomment  %}",
            "x djlint:of {% endcomment %}",
            "{# djlint:off #}{% endcomment %} {% endcomment %}",
            "{% endcomment %}{% endraw %}</pre>-->",
            "djlint:off{%endcomment%}",
        ];
        let spans = |name: &str| -> Vec<Vec<(usize, usize)>> {
            let re = settings_re(name);
            cases
                .iter()
                .map(|c| re.find_iter(c).map(|m| (m.start, m.end)).collect())
                .collect()
        };
        assert_eq!(
            spans("_IGNORED_BLOCK_CLOSING_PATTERN"),
            [
                vec![(0, 16)],
                vec![],
                vec![],
                vec![(12, 28)],
                vec![(16, 32), (33, 49)],
                vec![(0, 37)],
                vec![]
            ]
        );
        assert_eq!(
            spans("_IGNORED_BLOCK_CLOSING_ANYWHERE_PATTERN"),
            [
                vec![(0, 16)],
                vec![],
                vec![],
                vec![(12, 28)],
                vec![(16, 32), (33, 49)],
                vec![(0, 16), (28, 33)],
                vec![]
            ]
        );
    }

    #[test]
    fn every_pattern_compiles() {
        assert_eq!(DATA_SET.rules.len(), 65);
        let mut failures = Vec::new();
        for (key, (raw, _)) in &LAZY.slots {
            if let Err(e) = Re::new(&raw.pattern, raw.flags) {
                failures.push(format!("{key}: {e:#}"));
            }
        }
        for (key, (raw, _)) in LAZY_LISTS.iter() {
            for p in raw.iter() {
                if let Err(e) = Re::new(&p.pattern, p.flags) {
                    failures.push(format!("{key}: {e:#}"));
                }
            }
        }
        assert!(
            failures.is_empty(),
            "patterns that do not compile:\n{}",
            failures.join("\n")
        );
        assert!(!yaml_resolvers().is_empty());
    }

    #[test]
    fn constants_load() {
        assert!(const_set("HTML_VOID_ELEMENTS").contains("br"));
        assert!(!module_set("H047", "_ALWAYS_FOCUSABLE").is_empty());
        assert!(settings_str("_INDENT_TEMPLATE_TAGS").contains("ifchanged"));
        assert_eq!(pattern_list("settings", "_IGNORED_RULE_PATTERNS").len(), 5);
        assert!(!pattern_list("src", "_PRAGMA_PATTERNS[all]").is_empty());
    }
}
