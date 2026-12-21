//! The configuration of a run, ported from djLint's `settings.py`.
//!
//! [`Config::new`] is a line-by-line port of djLint's `Config.__init__`: it
//! reads the command line options ([`Options`]) and the settings file of the
//! project, checks them with djLint's warnings and errors, in djLint's order,
//! picks the linter rules, and builds the patterns that depend on the
//! profile and on the `custom_blocks`, `custom_html` and `ignore_blocks`
//! settings. Every field keeps the name djLint gives the attribute, so code
//! ported from djLint reads `config.max_line_length` where djLint reads
//! `config.max_line_length`. Patterns that never change are reached through
//! accessor methods of the same names (`config.attribute_pattern()`).

mod editorconfig;
mod files;
mod tags;

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

pub use files::find_project_root;
pub use tags::TagPatterns;

use self::files::Settings;
use crate::format::{BlankLinePatterns, FormatPatterns};
use crate::gitignore::Gitignore;
use crate::patterns::{
    DATA_SET, Exclude, Rule, RuleKind, pattern_list, settings_re, settings_set, settings_str,
    settings_strings,
};
use crate::python::{PyDict, PyValue, json_string, str_repr};
use crate::re::{Re, flags};
use crate::term::warn_once;
use crate::text::{normalize_newlines, py_strip};

/// An error in the options or the settings: click's `UsageError`. djLint
/// prints it after the usage line and exits with 2.
#[derive(Debug, Clone, PartialEq)]
pub struct UsageError {
    pub message: String,
    /// The option at fault, which only the command line names.
    option: Option<&'static str>,
}

impl UsageError {
    pub fn new(message: impl Into<String>) -> UsageError {
        UsageError {
            message: message.into(),
            option: None,
        }
    }

    /// click's `BadParameter` with a `param_hint`, shown as
    /// `Invalid value for '--profile': ...`.
    fn bad_parameter(option: &'static str, message: String) -> UsageError {
        UsageError {
            message,
            option: Some(option),
        }
    }
}

impl std::fmt::Display for UsageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(option) = self.option {
            write!(f, "Invalid value for '{option}': ")?;
        }
        f.write_str(&self.message)
    }
}

/// The options of the command line, as djLint's `main` hands them to
/// `Config`: the keyword arguments of `Config.__init__`, with their
/// defaults. An empty string, `false` or `None` means "not given", so the
/// settings file decides.
#[derive(Clone, Debug, Default)]
pub struct Options {
    pub ignore: String,
    pub extension: String,
    pub indent: Option<i64>,
    pub quiet: bool,
    pub profile: Option<String>,
    pub require_pragma: bool,
    pub reformat: bool,
    pub check: bool,
    pub lint: bool,
    pub use_gitignore: bool,
    pub allow_empty_input: bool,
    pub warn: bool,
    pub preserve_leading_space: bool,
    pub preserve_blank_lines: bool,
    pub preserve_class_newlines: bool,
    pub format_css: bool,
    pub format_js: bool,
    pub configuration: Option<PathBuf>,
    pub prefer_configuration: bool,
    pub rules: Option<PathBuf>,
    pub statistics: bool,
    pub include: String,
    pub ignore_case: bool,
    pub ignore_blocks: String,
    pub custom_blocks: String,
    pub blank_line_after_tag: String,
    pub blank_line_before_tag: String,
    pub line_break_after_multiline_tag: bool,
    pub custom_html: String,
    pub exclude: String,
    pub extend_exclude: String,
    pub linter_output_format: String,
    pub max_line_length: Option<i64>,
    pub max_attribute_length: Option<i64>,
    pub format_attribute_template_tags: bool,
    pub single_attribute_per_line: bool,
    pub format_attribute_js_json: bool,
    pub format_attribute_js_json_pattern: String,
    pub format_attribute_js_json_min_props: Option<i64>,
    pub per_file_ignores: Vec<(String, String)>,
    pub indent_css: Option<i64>,
    pub indent_js: Option<i64>,
    pub close_void_tags: bool,
    pub no_line_after_yaml: bool,
    pub no_indent_inner_html: bool,
    pub sort_attributes: bool,
    pub sort_load_tags: bool,
    pub name_endblocks: bool,
    pub keep_br_inline: bool,
    pub no_entity_formatting: bool,
    pub no_function_formatting: bool,
    pub no_set_formatting: bool,
    pub quote_style: Option<String>,
    pub max_blank_lines: Option<i64>,
    pub github_output: bool,
    pub sarif: bool,
    /// Whether the source is stdin; `None` reads it from `src == "-"`.
    pub stdin: Option<bool>,
    pub stdin_filename: Option<String>,
    /// Leave out the custom rules that name a Python module, without a
    /// warning: `python_rules=False` of djLint's API.
    pub skip_python_rules: bool,
}

/// `split_option_list`: a comma separated option, without blank entries.
pub fn split_option_list(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(py_strip)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// `_as_comma_separated`: a list becomes a comma separated string; any
/// other value stays as it is.
fn as_comma_separated(value: &PyValue) -> PyValue {
    match value {
        PyValue::List(items) => PyValue::Str(
            items
                .iter()
                .map(|x| py_strip(&x.py_str()).to_string())
                .collect::<Vec<_>>()
                .join(","),
        ),
        other => other.clone(),
    }
}

/// `str(option or setting)`: the command line value when given, else the
/// setting's (as a comma separated list with `comma`), else `default`.
fn text_or(option: &str, setting: Option<&PyValue>, default: &str, comma: bool) -> String {
    if !option.is_empty() {
        return option.to_string();
    }
    match setting {
        Some(value) if comma => as_comma_separated(value).py_str(),
        Some(value) => value.py_str(),
        None => default.to_string(),
    }
}

/// `_split_patterns`: comma separated verbose regexes, without the entries
/// that hold no pattern. A comma inside `{1,2}` or `[,;]`, or escaped, stays
/// in its regex; a `#` comment ends at the next comma.
fn split_patterns(value: &str, split: bool) -> Vec<String> {
    let chars: Vec<char> = value.chars().collect();
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut braces = 0;
    let (mut in_class, mut in_comment, mut has_pattern) = (false, false, false);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if split && c == ',' && (in_comment || !(braces > 0 || in_class)) {
            if has_pattern {
                parts.push(strip_pattern(&current));
            }
            current.clear();
            braces = 0;
            in_comment = false;
            has_pattern = false;
            i += 1;
            continue;
        }
        if in_comment {
            in_comment = c != '\n';
        } else if c == '\\' && i + 1 < chars.len() {
            current.push(c);
            current.push(chars[i + 1]);
            has_pattern = true;
            i += 2;
            continue;
        } else if in_class {
            in_class = c != ']';
        } else if c == '#' {
            in_comment = true;
        } else if !crate::text::py_isspace(c) {
            has_pattern = true;
            if c == '[' {
                in_class = true;
            } else if c == '{' {
                braces += 1;
            } else if c == '}' && braces > 0 {
                braces -= 1;
            }
        }
        current.push(c);
        i += 1;
    }
    if has_pattern {
        parts.push(strip_pattern(&current));
    }
    parts
}

/// `_strip_pattern`: strip the whitespace around a verbose regex, but keep
/// a space escaped as `\ `.
fn strip_pattern(pattern: &str) -> String {
    let stripped = pattern.trim_end_matches(crate::text::py_isspace);
    let mut out = stripped.to_string();
    if stripped.len() < pattern.len() {
        let backslashes = stripped.len() - stripped.trim_end_matches('\\').len();
        if backslashes % 2 == 1 {
            out.extend(pattern[stripped.len()..].chars().next());
        }
    }
    out.trim_start_matches(crate::text::py_isspace).to_string()
}

/// `build_exclude`: a string is split at its commas; a list from a settings
/// file holds one regex per item, commas and all.
fn build_exclude(value: &PyValue) -> Option<Vec<String>> {
    match value {
        PyValue::Str(s) => Some(split_patterns(s, true)),
        PyValue::List(items) => Some(
            items
                .iter()
                .flat_map(|x| split_patterns(&x.py_str(), false))
                .collect(),
        ),
        _ => None,
    }
}

/// The text of the error Python's `regex` module gives for a pattern, from
/// PCRE2's. The common ones are worded as `regex` words them; the rest
/// keep PCRE2's wording.
fn regex_error_text(error: &anyhow::Error) -> String {
    // "compiling pattern "...": <message> at offset <n>"
    let error = format!("{error:#}");
    let (message, offset) = match error.rsplit_once(" at offset ") {
        Some((m, o)) => (m, o.trim()),
        None => (error.as_str(), "0"),
    };
    let message = message.rsplit_once(": ").map_or(message, |(_, m)| m).trim();
    let worded = match message {
        "quantifier does not follow a repeatable item" => "nothing to repeat",
        "missing closing parenthesis" => "missing )",
        "unmatched closing parenthesis" => "unbalanced parenthesis",
        "missing terminating ] for character class" => "unterminated character set",
        "range out of order in character class" => "bad character range",
        "numbers out of order in {} quantifier" => "min repeat greater than max repeat",
        "\\ at end of pattern" => "bad escape (end of pattern)",
        other => other,
    };
    format!("{worded} at position {offset}")
}

/// `_check_regex`: refuse a setting whose value is no regular expression,
/// such as the shell glob `*.min.html`.
fn check_regex(setting: &str, pattern: &str) -> Result<(), UsageError> {
    match Re::new(pattern, flags::X) {
        Ok(_) => Ok(()),
        Err(error) => Err(UsageError::new(format!(
            "Invalid {setting} {}: {}. It takes regular expressions, so *.min.html is written .*\\.min\\.html.",
            str_repr(pattern),
            regex_error_text(&error)
        ))),
    }
}

/// `_check_output_format`: refuse a `linter_output_format` that names a
/// field there is none of, which would fail at the first finding.
fn check_output_format(output_format: &str) -> Result<(), UsageError> {
    let fields = crate::pyformat::field_names(output_format).map_err(|error| {
        UsageError::new(format!(
            "Invalid linter_output_format {}: {error}.",
            str_repr(output_format)
        ))
    })?;
    let known: BTreeSet<&str> = settings_strings("_OUTPUT_FIELDS")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    let unknown: BTreeSet<&str> = fields
        .iter()
        .map(String::as_str)
        .filter(|f| !known.contains(f))
        .collect();
    if unknown.is_empty() {
        return Ok(());
    }
    let braces = |names: &BTreeSet<&str>| {
        names
            .iter()
            .map(|f| format!("{{{f}}}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    Err(UsageError::new(format!(
        "Invalid linter_output_format {}: {} is not one of {}.",
        str_repr(output_format),
        braces(&unknown),
        braces(&known)
    )))
}

/// `_check_settings`: warn about names in a settings file that are no
/// djLint setting, which would otherwise do nothing without a word.
fn check_settings(settings: &files::Settings, report: &mut dyn FnMut(&str)) {
    let known: Vec<&str> = settings_strings("_SETTINGS")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    for name in settings.values.keys() {
        if !known.contains(&name) {
            let close = crate::difflib::get_close_matches(name, known.iter().copied(), 1, 0.6);
            let hint = close
                .first()
                .map(|c| format!(" Did you mean {c}?"))
                .unwrap_or_default();
            report(&format!(
                "{} sets {name}, which is not a djLint setting.{hint}",
                settings.source(name)
            ));
        }
    }
}

/// `_check_codes`: warn about rule codes no rule has.
fn check_codes<'a>(
    option: &str,
    codes: impl IntoIterator<Item = &'a String>,
    known: &HashSet<String>,
    report: &mut dyn FnMut(&str),
) {
    for code in codes {
        if !known.contains(code) {
            let upper = code.to_uppercase();
            let hint = if known.contains(&upper) {
                format!(" Did you mean {upper}?")
            } else {
                String::new()
            };
            report(&format!(
                "{option} names {code}, which is not a linter rule.{hint}"
            ));
        }
    }
}

/// `build_flags`: the flags of a rule, written as `re.S|re.I` or a number.
fn build_flags(value: Option<&PyValue>, rule: &str) -> Result<u32, UsageError> {
    let text = match value {
        None => return Ok(flags::S),
        Some(PyValue::Int(n)) => return Ok(*n as u32),
        Some(PyValue::Bool(b)) => return Ok(u32::from(*b)),
        Some(other) => other.py_str(),
    };
    let mut combined = 0;
    for flag in text.split('|') {
        combined |= match py_strip(flag) {
            "re.I" | "re.IGNORECASE" => flags::I,
            "re.M" | "re.MULTILINE" => flags::M,
            "re.S" | "re.DOTALL" => flags::S,
            "re.X" | "re.VERBOSE" => flags::X,
            // ASCII and LOCALE change what \w matches; PCRE2 has neither.
            "re.A" | "re.ASCII" | "re.L" | "re.LOCALE" => 0,
            other => {
                return Err(UsageError::new(format!(
                    "Rule {rule} has the flag {}, which is not one of re.A, re.I, re.L, re.M, re.S and re.X.",
                    str_repr(other)
                )));
            }
        };
    }
    Ok(combined)
}

/// One rule of a rules file, as djLint reads its `rule` mapping.
fn custom_rule(entry: &PyDict) -> Result<Rule, UsageError> {
    let name = entry.get("name").map(PyValue::py_str).unwrap_or_default();
    let message = entry
        .get("message")
        .map(PyValue::py_str)
        .unwrap_or_default();
    let kind = if let Some(module) = entry.get("python_module") {
        RuleKind::Module(module.py_str())
    } else {
        let rule_flags = build_flags(entry.get("flags"), &name)?;
        let patterns: Vec<String> = match entry.get("patterns") {
            Some(PyValue::List(items)) => items.iter().map(PyValue::py_str).collect(),
            // Python iterates a string by its characters.
            Some(PyValue::Str(s)) => s.chars().map(String::from).collect(),
            Some(PyValue::Dict(d)) => d.keys().map(str::to_string).collect(),
            _ => Vec::new(),
        };
        let compiled = patterns
            .iter()
            .map(|p| {
                Re::new(p, rule_flags).map_err(|e| {
                    UsageError::new(format!(
                        "Rule {name} has the pattern {}, which is no regular expression: {}.",
                        str_repr(p),
                        regex_error_text(&e)
                    ))
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        RuleKind::Patterns(compiled)
    };
    let exclude = match entry.get("exclude") {
        None => Exclude::List(Vec::new()),
        Some(PyValue::List(items)) => Exclude::List(items.iter().map(PyValue::py_str).collect()),
        Some(PyValue::Dict(d)) => Exclude::List(d.keys().map(str::to_string).collect()),
        Some(other) => Exclude::Text(other.py_str()),
    };
    Ok(Rule {
        name,
        message,
        default: entry.get("default").is_none_or(PyValue::truthy),
        exclude,
        skip_in_attributes: entry.get("skip_in_attributes").is_some_and(PyValue::truthy),
        kind,
    })
}

/// The rules of a rules file that djLint would accept, with its warnings
/// (`validate_rules`), and those it would run as Python code djlint-rs
/// does not have.
fn read_custom_rules(
    entries: &[PyValue],
    skip_python_rules: bool,
    report: &mut dyn FnMut(&str),
) -> Result<(Vec<Arc<Rule>>, Vec<String>), UsageError> {
    let mut rules = Vec::new();
    let mut skipped = Vec::new();
    for entry in entries {
        // `x["rule"]`: an entry without a `rule` mapping stops djLint with
        // a traceback.
        let Some(rule) = entry
            .as_dict()
            .and_then(|e| e.get("rule"))
            .and_then(PyValue::as_dict)
        else {
            return Err(UsageError::new(format!(
                "Could not read the custom rules: {} is not a mapping with a rule in it.",
                entry.py_repr()
            )));
        };
        let name = rule
            .get("name")
            .map_or_else(|| "undefined".to_string(), PyValue::py_str);
        let mut problems = Vec::new();
        if !rule.contains_key("name") {
            problems.push("A rule is missing a name! 😢".to_string());
        }
        if !rule.contains_key("patterns") && !rule.contains_key("python_module") {
            problems.push(format!(
                "Rule {name} is missing a pattern or a python_module! 😢"
            ));
        }
        if !rule.contains_key("message") {
            problems.push(format!("Rule {name} is missing a message! 😢"));
        }
        for problem in &problems {
            report(problem);
        }
        if !problems.is_empty() {
            continue;
        }
        if skip_python_rules && rule.contains_key("python_module") {
            skipped.push(name);
            continue;
        }
        let built = custom_rule(rule)?;
        if let RuleKind::Module(module) = &built.kind
            && !crate::rules::exists(module)
        {
            report(&format!(
                "Rule {name} runs the Python module {module}, which djlint-rs cannot run, so it is skipped."
            ));
            skipped.push(name);
            continue;
        }
        rules.push(Arc::new(built));
    }
    Ok((rules, skipped))
}

/// A pattern Config compiles from strings it builds: a setting that does
/// not make a regular expression is reported, where djLint would stop with
/// a traceback.
pub fn compile_built(name: &str, pattern: &str, py_flags: u32) -> Result<Arc<Re>, UsageError> {
    Re::new(pattern, py_flags).map(Arc::new).map_err(|e| {
        UsageError::new(format!(
            "The {name} that the settings make is no regular expression: {}.",
            regex_error_text(&e)
        ))
    })
}

/// The patterns compiled from the strings of [`TagPatterns`].
#[derive(Clone)]
struct BuiltPatterns {
    template_indent_ix: Arc<Re>,
    template_indent_imx: Arc<Re>,
    template_unindent_ix: Arc<Re>,
    template_unindent_imx: Arc<Re>,
    tag_unindent_line_ix: Arc<Re>,
    optional_single_line_template: Option<Arc<Re>>,
}

/// The configuration of a run: djLint's `Config`.
#[derive(Clone)]
pub struct Config {
    /// The folder whose settings apply (`find_project_root`).
    pub project_root: PathBuf,
    pub reformat: bool,
    pub check: bool,
    pub lint: bool,
    pub warn: bool,
    pub github_output: bool,
    pub sarif: bool,
    pub statistics: bool,
    pub stdin_filename: Option<String>,
    pub extension: String,
    pub quiet: bool,
    pub require_pragma: bool,
    pub preserve_leading_space: bool,
    pub preserve_blank_lines: bool,
    pub preserve_class_newlines: bool,
    pub format_js: bool,
    pub format_css: bool,
    pub ignore_case: bool,
    pub close_void_tags: bool,
    pub no_line_after_yaml: bool,
    pub sort_attributes: bool,
    pub sort_load_tags: bool,
    pub name_endblocks: bool,
    pub no_set_formatting: bool,
    pub no_function_formatting: bool,
    pub no_entity_formatting: bool,
    pub keep_br_inline: bool,
    /// `double` or `single`.
    pub quote_style: String,
    pub format_attribute_template_tags: bool,
    pub single_attribute_per_line: bool,
    pub format_attribute_js_json: bool,
    pub format_attribute_js_json_min_props: i64,
    pub linter_output_format: String,
    /// Compiled `per_file_ignores` patterns (re.X), in the same order.
    per_file_ignore_patterns: Vec<(Arc<Re>, Vec<String>)>,
    /// Comma separated template tags; `None` when not set.
    pub blank_line_after_tag: Option<String>,
    pub blank_line_before_tag: Option<String>,
    pub line_break_after_multiline_tag: bool,
    /// The `js` settings for js-beautify, with `--indent-js`.
    pub js_config: PyDict,
    /// The `css` settings for css-beautify, with `--indent-css`.
    pub css_config: PyDict,
    /// The properties `.editorconfig` may still set: `indent_size` and
    /// `max_line_length`, unless the command line or the settings do.
    pub editorconfig_defaults: Vec<&'static str>,
    editorconfig_files: Arc<Mutex<HashMap<PathBuf, Arc<editorconfig::Files>>>>,
    pub indent_size: i64,
    /// `indent_size` spaces.
    pub indent: String,
    pub max_line_length: i64,
    pub max_attribute_length: i64,
    pub max_blank_lines: i64,
    exclude_pattern: Arc<Re>,
    /// The `files` setting, as the settings file gives it.
    pub files: Option<PyValue>,
    /// Whether the source is stdin.
    pub stdin: bool,
    pub use_gitignore: bool,
    gitignore: Option<Arc<Gitignore>>,
    pub allow_empty_input: bool,
    /// Whether a profile was chosen; without one the linter follows html.
    pub has_profile: bool,
    pub profile: String,
    entity_rule: Option<Arc<Rule>>,
    /// The rules that run, in djLint's order.
    pub linter_rules: Vec<Arc<Rule>>,
    format_attribute_js_json_pattern: Arc<Re>,
    /// The template tag patterns built from the profile and settings.
    pub tags: TagPatterns,
    built: BuiltPatterns,
    /// What the formatter compiles from these settings, when it first runs.
    format_patterns: Arc<OnceLock<FormatPatterns>>,
}

impl Config {
    /// `Config(src, **options)`, with djLint's warnings printed once each.
    pub fn new(src: &str, options: &Options) -> Result<Config, UsageError> {
        Config::with_reporter(src, options, &mut |message| warn_once(message))
    }

    /// `Config(src, on_warning=report, **options)`.
    pub fn with_reporter(
        src: &str,
        o: &Options,
        report: &mut dyn FnMut(&str),
    ) -> Result<Config, UsageError> {
        let start = if src != "-" {
            resolve(Path::new(src))
        } else {
            match &o.stdin_filename {
                None => std::env::current_dir().unwrap_or_default(),
                Some(name) => {
                    let resolved = resolve(Path::new(name));
                    resolved.parent().map(Path::to_path_buf).unwrap_or(resolved)
                }
            }
        };
        let project_root = find_project_root(&start);
        let settings = files::load_project_settings(
            &project_root,
            o.configuration.as_deref(),
            o.prefer_configuration,
            report,
        )?;
        if o.prefer_configuration && o.configuration.is_none() {
            report("--prefer-configuration has no effect without --configuration.");
        }
        check_settings(&settings, report);

        let get = |key: &str| settings.get(key);
        let setting_int = |key: &str, default: i64, report: &mut dyn FnMut(&str)| {
            let invalid = || {
                UsageError::new(format!(
                    "Invalid {} {key} value {}. It must be a whole number.",
                    settings.source(key),
                    settings.get(key).map(PyValue::py_str).unwrap_or_default()
                ))
            };
            match settings.get(key) {
                None => Ok(default),
                Some(PyValue::Int(n)) => Ok(*n),
                Some(PyValue::Float(f)) if f.fract() == 0.0 && f.is_finite() => Ok(*f as i64),
                Some(PyValue::Str(text)) => {
                    let number = crate::python::parse_int(text).ok_or_else(invalid)?;
                    report(&format!(
                        "{key} in {} should be the number {number}, not the text {}.",
                        settings.source(key),
                        json_string(text)
                    ));
                    Ok(number)
                }
                Some(_) => Err(invalid()),
            }
        };
        let setting_bool = |key: &str, report: &mut dyn FnMut(&str)| match settings.get(key) {
            None => Ok(false),
            Some(PyValue::Bool(b)) => Ok(*b),
            Some(PyValue::Str(value))
                if matches!(py_strip(value).to_lowercase().as_str(), "true" | "false") =>
            {
                let text = py_strip(value).to_lowercase();
                report(&format!(
                    "{key} in {} should be {text}, not the text {}.",
                    settings.source(key),
                    json_string(value)
                ));
                Ok(text == "true")
            }
            Some(other) => Err(UsageError::new(format!(
                "Invalid {} {key} value {}. It must be true or false.",
                settings.source(key),
                other.py_str()
            ))),
        };
        // `option or setting_bool(key)`: the setting is only read, and so
        // only checked, when the option is off.
        macro_rules! switch {
            ($option:expr, $key:literal) => {
                $option || setting_bool($key, report)?
            };
        }

        let extension = text_or(&o.extension, get("extension"), "html", false);
        let quiet = switch!(o.quiet, "quiet");
        let require_pragma = switch!(o.require_pragma, "require_pragma");
        let preserve_leading_space = switch!(o.preserve_leading_space, "preserve_leading_space");
        let preserve_blank_lines = switch!(o.preserve_blank_lines, "preserve_blank_lines");
        let preserve_class_newlines = switch!(o.preserve_class_newlines, "preserve_class_newlines");
        let format_js = switch!(o.format_js, "format_js");
        let format_css = switch!(o.format_css, "format_css");
        let ignore_case = switch!(o.ignore_case, "ignore_case");
        let close_void_tags = switch!(o.close_void_tags, "close_void_tags");
        let no_line_after_yaml = switch!(o.no_line_after_yaml, "no_line_after_yaml");
        let no_indent_inner_html = switch!(o.no_indent_inner_html, "no_indent_inner_html");
        let sort_attributes = switch!(o.sort_attributes, "sort_attributes");
        let sort_load_tags = switch!(o.sort_load_tags, "sort_load_tags");
        let name_endblocks = switch!(o.name_endblocks, "name_endblocks");
        let selected_profile = match o.profile.as_deref().filter(|p| !p.is_empty()) {
            Some(p) => p.to_string(),
            None => get("profile").map_or_else(String::new, PyValue::py_str),
        }
        .to_lowercase();
        // Askama's expressions are Rust, which the formatter would mangle.
        let expressions_are_rust = selected_profile == "askama";
        let no_set_formatting =
            switch!(o.no_set_formatting, "no_set_formatting") || expressions_are_rust;
        let no_function_formatting =
            switch!(o.no_function_formatting, "no_function_formatting") || expressions_are_rust;
        let no_entity_formatting = switch!(o.no_entity_formatting, "no_entity_formatting");
        let keep_br_inline = switch!(o.keep_br_inline, "keep_br_inline");
        let quote_style = match o.quote_style.as_deref().filter(|q| !q.is_empty()) {
            Some(q) => q.to_string(),
            None => get("quote_style").map_or_else(|| "double".into(), PyValue::py_str),
        }
        .to_lowercase();
        let mut quote_styles: Vec<&str> = settings_strings("_QUOTE_STYLES")
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        quote_styles.sort();
        if !quote_styles.contains(&quote_style.as_str()) {
            return Err(UsageError::bad_parameter(
                "--quote-style",
                format!(
                    "Invalid quote style {}. Choose from {}.",
                    str_repr(&quote_style),
                    quote_styles.join(", ")
                ),
            ));
        }
        let format_attribute_template_tags = switch!(
            o.format_attribute_template_tags,
            "format_attribute_template_tags"
        );
        let single_attribute_per_line =
            switch!(o.single_attribute_per_line, "single_attribute_per_line");
        let format_attribute_js_json =
            switch!(o.format_attribute_js_json, "format_attribute_js_json");
        let format_attribute_js_json_min_props = match o.format_attribute_js_json_min_props {
            Some(n) => n,
            None => setting_int("format_attribute_js_json_min_props", 2, report)?,
        };
        let linter_output_format = text_setting(
            &settings,
            "linter_output_format",
            &o.linter_output_format,
            false,
        )?
        .unwrap_or_else(|| "{code} {line} {message} {match}".to_string());
        check_output_format(&linter_output_format)?;

        // dict(...) of the options: a pattern given twice keeps its first
        // place and its last codes.
        let mut per_file = PyDict::new();
        if o.per_file_ignores.is_empty() {
            match get("per-file-ignores") {
                None => {}
                Some(PyValue::Dict(d)) => per_file = d.clone(),
                Some(_) => return Err(wrong_type(&settings, "per-file-ignores", "a table")),
            }
        } else {
            for (pattern, codes) in &o.per_file_ignores {
                per_file.insert(pattern.clone(), PyValue::Str(codes.clone()));
            }
        }
        let per_file_ignores: Vec<(String, String)> = per_file
            .iter()
            .map(|(pattern, codes)| (pattern.to_string(), as_comma_separated(codes).py_str()))
            .collect();
        for (pattern, _) in &per_file_ignores {
            check_regex("per-file-ignores", pattern)?;
        }

        // `None` for an empty one, too
        let tag_list = |option: &str, key: &str| {
            text_setting(&settings, key, option, true)
                .map(|tags| tags.filter(|tags| !tags.is_empty()))
        };
        let blank_line_after_tag = tag_list(&o.blank_line_after_tag, "blank_line_after_tag")?;
        let blank_line_before_tag = tag_list(&o.blank_line_before_tag, "blank_line_before_tag")?;
        let line_break_after_multiline_tag = switch!(
            o.line_break_after_multiline_tag,
            "line_break_after_multiline_tag"
        );
        let beautifier = |key: &str, indent_size: Option<i64>| {
            let mut configured = match get(key) {
                Some(PyValue::Dict(d)) => d.clone(),
                Some(value) if value.truthy() => {
                    return Err(wrong_type(&settings, key, "a table"));
                }
                _ => PyDict::new(),
            };
            if let Some(size) = indent_size.filter(|&s| s != 0) {
                configured.insert("indent_size".into(), PyValue::Int(size));
            }
            Ok(configured)
        };
        let js_config = beautifier("js", o.indent_js)?;
        let css_config = beautifier("css", o.indent_css)?;
        let truthy = |key: &str| get(key).is_some_and(PyValue::truthy);
        if !format_js && (o.indent_js.is_some() || truthy("js")) {
            report("--indent-js and the js settings have no effect without format_js.");
        }
        if !format_css && (o.indent_css.is_some() || truthy("css")) {
            report("--indent-css and the css settings have no effect without format_css.");
        }
        if !format_attribute_js_json {
            let unused: Vec<&str> = [
                (
                    "format_attribute_js_json_pattern",
                    !o.format_attribute_js_json_pattern.is_empty(),
                ),
                (
                    "format_attribute_js_json_min_props",
                    o.format_attribute_js_json_min_props.is_some(),
                ),
            ]
            .into_iter()
            .filter(|(name, given)| *given || settings.contains(name))
            .map(|(name, _)| name)
            .collect();
            if !unused.is_empty() {
                report(&format!(
                    "{} {} no effect without format_attribute_js_json.",
                    unused.join(" and "),
                    if unused.len() == 1 { "has" } else { "have" }
                ));
            }
        }

        // .editorconfig only fills in what neither the command line nor the
        // settings set. Each file gets its own (see for_file); this is for
        // a file of the configured extension in the folder checked.
        let mut editorconfig_defaults = Vec::new();
        if !(o.indent.is_some_and(|i| i != 0) || settings.contains("indent")) {
            editorconfig_defaults.push("indent_size");
        }
        if !(o.max_line_length.is_some_and(|i| i != 0) || settings.contains("max_line_length")) {
            editorconfig_defaults.push("max_line_length");
        }
        let editorconfig_files = Arc::new(Mutex::new(HashMap::new()));
        let folder = if start.is_dir() {
            start.clone()
        } else {
            start
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or(start.clone())
        };
        let found = editorconfig_lookup(
            &editorconfig_files,
            &project_root,
            &folder.join(format!("_.{extension}")),
        );
        let indent_size = match o.indent.filter(|&i| i != 0) {
            Some(i) => i,
            None => setting_int(
                "indent",
                found.get("indent_size").copied().unwrap_or(4),
                report,
            )?,
        };
        let indent = indent_text(indent_size)?;
        let max_line_length = match o.max_line_length.filter(|&i| i != 0) {
            Some(i) => i,
            None => setting_int(
                "max_line_length",
                found.get("max_line_length").copied().unwrap_or(120),
                report,
            )?,
        };
        let max_attribute_length = match o.max_attribute_length {
            Some(n) => n,
            None => setting_int("max_attribute_length", 70, report)?,
        };
        let max_blank_lines = match o.max_blank_lines {
            Some(n) => n,
            None => setting_int("max_blank_lines", 0, report)?,
        };
        if preserve_blank_lines && max_blank_lines > 0 {
            report("max_blank_lines has no effect with preserve_blank_lines.");
        }

        let patterns = |key: &str, option: &str, default: &str| match get(key) {
            Some(setting) if option.is_empty() => {
                build_exclude(setting).ok_or_else(|| wrong_type(&settings, key, "text or a list"))
            }
            _ if option.is_empty() => Ok(split_patterns(default, true)),
            _ => Ok(split_patterns(option, true)),
        };
        let excludes = patterns("exclude", &o.exclude, settings_str("_DEFAULT_EXCLUDE"))?;
        let extensions = patterns("extend_exclude", &o.extend_exclude, "")?;
        for (setting, patterns) in [("exclude", &excludes), ("extend_exclude", &extensions)] {
            for pattern in patterns {
                check_regex(setting, pattern)?;
            }
        }
        let all_excludes: Vec<&String> = excludes.iter().chain(&extensions).collect();
        // The patterns are verbose, so each gets a group and a line of its
        // own: a `#` comment in one ends with it. Nothing to exclude matches
        // no path.
        let alternatives = if all_excludes.is_empty() {
            "(?!)".to_string()
        } else {
            all_excludes
                .iter()
                .map(|p| format!("(?:{p}\n)"))
                .collect::<Vec<_>>()
                .join("|")
        };
        let exclude_pattern = compile_built(
            "exclude",
            &format!("(?:^|/)(?:{alternatives})(?=$|/|(?<=/))"),
            flags::X,
        )?;

        let files = get("files").cloned();
        let files_set = files.as_ref().is_some_and(PyValue::truthy);
        let stdin = o.stdin.unwrap_or(src == "-") && (!files_set || o.stdin_filename.is_some());
        let use_gitignore =
            switch!(o.use_gitignore, "use_gitignore") && (!stdin || o.stdin_filename.is_some());
        let gitignore = use_gitignore
            .then(|| load_gitignore(&project_root).map(Arc::new))
            .transpose()?;
        let allow_empty_input = switch!(o.allow_empty_input, "allow_empty_input");

        let has_profile = !selected_profile.is_empty();
        let profile = if has_profile {
            selected_profile.clone()
        } else {
            "all".to_string()
        };
        let data = &*DATA_SET;
        if !data.profiles.contains(&profile) {
            let mut names = data.profiles.clone();
            names.sort();
            return Err(UsageError::bad_parameter(
                "--profile",
                format!(
                    "Invalid profile {}. Choose from {}.",
                    str_repr(&profile),
                    names.join(", ")
                ),
            ));
        }
        // With no profile the formatter reads every template language, as
        // under "all", and the linter picks the rules html does.
        let lint_profile = if has_profile {
            selected_profile.as_str()
        } else {
            "html"
        };
        let profile_codes: Vec<String> = data
            .codes_excluded_by_profile
            .get(lint_profile)
            .cloned()
            .unwrap_or_default();
        let ignore = text_or(&o.ignore, get("ignore"), "", true);
        let include = text_or(&o.include, get("include"), "", true);
        let custom_entries = files::load_custom_rules(
            o.rules
                .clone()
                .or_else(|| files::find_djlint_rules(&project_root))
                .as_deref(),
        )?;
        let (custom_rules, skipped_rules) =
            read_custom_rules(&custom_entries, o.skip_python_rules, report)?;
        let rule_set: Vec<Arc<Rule>> = data.rules.iter().cloned().chain(custom_rules).collect();
        let mut ignored_codes: HashSet<String> = split_option_list(&ignore).into_iter().collect();
        let included_codes: HashSet<String> = split_option_list(&include).into_iter().collect();
        // dict: a later rule of the same name takes its place
        let mut rules_by_code: HashMap<&str, &Rule> = HashMap::new();
        for rule in &rule_set {
            rules_by_code.insert(&rule.name, rule);
        }
        let known_codes: HashSet<String> = rules_by_code
            .keys()
            .map(|k| k.to_string())
            .chain(skipped_rules.iter().cloned())
            .collect();
        let sorted = |codes: &HashSet<String>| {
            let mut v: Vec<String> = codes.iter().cloned().collect();
            v.sort();
            v
        };
        check_codes("ignore", &sorted(&ignored_codes), &known_codes, report);
        check_codes("include", &sorted(&included_codes), &known_codes, report);
        for (_, codes) in &per_file_ignores {
            check_codes(
                "per-file-ignores",
                &split_option_list(codes),
                &known_codes,
                report,
            );
        }
        let both: HashSet<String> = ignored_codes
            .intersection(&included_codes)
            .cloned()
            .collect();
        for code in sorted(&both) {
            report(&format!(
                "{code} is in both ignore and include, so it stays off."
            ));
        }
        if ignore_case {
            ignored_codes.extend(["H009".to_string(), "H010".to_string()]);
        }
        // the formatter writes `<img />` under it, which H018 rejects
        if close_void_tags {
            ignored_codes.insert("H018".into());
        }

        // Whether a rule runs under the profile in force. A profile that
        // names the rule, in the rule's own exclude or by its full code,
        // always drops it. A rule named in include runs under any other
        // profile. Otherwise "all", being every template language at once,
        // drops a rule excluded for any one of them.
        let rule_applies = |rule: &Rule| -> bool {
            let name = &rule.name;
            if rule.exclude.contains(lint_profile) || profile_codes.contains(name) {
                return false;
            }
            if included_codes.contains(name) {
                return true;
            }
            if !rule.exclude.is_empty() && lint_profile == "all" {
                return false;
            }
            !profile_codes
                .iter()
                .any(|code| name.starts_with(code.as_str()))
        };
        // With no profile set, naming html would read as if one were.
        let profile_name = if has_profile {
            format!("the {lint_profile} profile")
        } else {
            "no profile, where the linter follows html".to_string()
        };
        let mut included_known: Vec<&String> = included_codes
            .iter()
            .filter(|c| rules_by_code.contains_key(c.as_str()))
            .collect();
        included_known.sort();
        for code in included_known {
            let rule = rules_by_code[code.as_str()];
            if rule.exclude.contains(lint_profile) || profile_codes.contains(code) {
                report(&format!(
                    "include names {code}, which never runs under {profile_name}."
                ));
            }
        }

        let entity_rule = rule_set
            .iter()
            .find(|r| r.name == "H023" && matches!(r.kind, RuleKind::Patterns(_)))
            .cloned();
        let linter_rules: Vec<Arc<Rule>> = rule_set
            .iter()
            .filter(|r| {
                !ignored_codes.contains(&r.name)
                    && rule_applies(r)
                    && (r.default || included_codes.contains(&r.name))
            })
            .cloned()
            .collect();
        if o.lint {
            let enabled: HashSet<&str> = linter_rules.iter().map(|r| r.name.as_str()).collect();
            if enabled.contains("H017") && enabled.contains("H018") {
                report(
                    "H017 and H018 enforce opposite void tag styles. Enable only one convention. 😢",
                );
            }
        }

        // the one list of names that djLint makes text of, whatever it is
        let custom_blocks = match get("custom_blocks").map(as_comma_separated) {
            Some(value) if o.custom_blocks.is_empty() && value.truthy() => value.py_str(),
            _ => o.custom_blocks.clone(),
        };
        let custom_html =
            text_setting(&settings, "custom_html", &o.custom_html, true)?.unwrap_or_default();
        let ignore_blocks =
            text_setting(&settings, "ignore_blocks", &o.ignore_blocks, true)?.unwrap_or_default();
        let tags = TagPatterns::build(&tags::TagSettings {
            profile: &profile,
            custom_blocks: &custom_blocks,
            custom_html: &custom_html,
            ignore_blocks: &ignore_blocks,
            no_indent_inner_html,
        });
        let js_json_pattern = text_setting(
            &settings,
            "format_attribute_js_json_pattern",
            &o.format_attribute_js_json_pattern,
            false,
        )?
        .unwrap_or_else(|| settings_str("_DEFAULT_JS_JSON_PATTERN").to_string());
        let format_attribute_js_json_pattern = compile_built(
            "format_attribute_js_json_pattern",
            &js_json_pattern,
            flags::I | flags::X,
        )?;

        let ix = flags::I | flags::X;
        let imx = flags::I | flags::M | flags::X;
        let built = BuiltPatterns {
            template_indent_ix: compile_built("template_indent", &tags.template_indent, ix)?,
            template_indent_imx: compile_built("template_indent", &tags.template_indent, imx)?,
            template_unindent_ix: compile_built("template_unindent", &tags.template_unindent, ix)?,
            template_unindent_imx: compile_built(
                "template_unindent",
                &tags.template_unindent,
                imx,
            )?,
            tag_unindent_line_ix: compile_built("tag_unindent_line", &tags.tag_unindent_line, ix)?,
            optional_single_line_template: match &tags.optional_single_line_template_pattern {
                Some((pattern, py_flags)) => Some(compile_built(
                    "optional_single_line_template_pattern",
                    pattern,
                    *py_flags,
                )?),
                None => None,
            },
        };
        let per_file_ignore_patterns = per_file_ignores
            .iter()
            .map(|(pattern, codes)| {
                let re = compile_built("per-file-ignores", pattern, flags::X)?;
                Ok((
                    re,
                    codes.split(',').map(|c| py_strip(c).to_string()).collect(),
                ))
            })
            .collect::<Result<Vec<_>, UsageError>>()?;

        let config = Config {
            project_root,
            reformat: o.reformat,
            check: o.check,
            lint: o.lint,
            warn: o.warn,
            github_output: o.github_output,
            sarif: o.sarif,
            statistics: o.statistics,
            stdin_filename: o.stdin_filename.clone(),
            extension,
            quiet,
            require_pragma,
            preserve_leading_space,
            preserve_blank_lines,
            preserve_class_newlines,
            format_js,
            format_css,
            ignore_case,
            close_void_tags,
            no_line_after_yaml,
            sort_attributes,
            sort_load_tags,
            name_endblocks,
            no_set_formatting,
            no_function_formatting,
            no_entity_formatting,
            keep_br_inline,
            quote_style,
            format_attribute_template_tags,
            single_attribute_per_line,
            format_attribute_js_json,
            format_attribute_js_json_min_props,
            linter_output_format,
            per_file_ignore_patterns,
            blank_line_after_tag,
            blank_line_before_tag,
            line_break_after_multiline_tag,
            js_config,
            css_config,
            editorconfig_defaults,
            editorconfig_files,
            indent_size,
            indent,
            max_line_length,
            max_attribute_length,
            max_blank_lines,
            exclude_pattern,
            files,
            stdin,
            use_gitignore,
            gitignore,
            allow_empty_input,
            has_profile,
            profile,
            entity_rule,
            linter_rules,
            format_attribute_js_json_pattern,
            tags,
            built,
            format_patterns: Arc::default(),
        };
        if config.reformat || config.check {
            config.check_format_settings()?;
        }
        Ok(config)
    }

    /// This configuration with the `.editorconfig` of a file, where it
    /// applies (`for_file`). Only what the command line and the settings
    /// leave to `.editorconfig` changes.
    pub fn for_file(&self, file: &Path) -> Result<Cow<'_, Config>, UsageError> {
        if self.editorconfig_defaults.is_empty() {
            return Ok(Cow::Borrowed(self));
        }
        let file = if file.is_absolute() {
            crate::discover::normalize(file)
        } else {
            resolve(file)
        };
        let found = editorconfig_lookup(&self.editorconfig_files, &self.project_root, &file);
        let indent_size = if self.editorconfig_defaults.contains(&"indent_size") {
            found.get("indent_size").copied().unwrap_or(4)
        } else {
            self.indent_size
        };
        let max_line_length = if self.editorconfig_defaults.contains(&"max_line_length") {
            found.get("max_line_length").copied().unwrap_or(120)
        } else {
            self.max_line_length
        };
        if (indent_size, max_line_length) == (self.indent_size, self.max_line_length) {
            return Ok(Cow::Borrowed(self));
        }
        let mut config = self.clone();
        config.indent_size = indent_size;
        config.indent = indent_text(indent_size)?;
        config.max_line_length = max_line_length;
        Ok(Cow::Owned(config))
    }

    /// The paths to skip: `(?:^|/)(?:exclude...)(?=$|/|(?<=/))`, re.X.
    pub fn exclude_pattern(&self) -> &Re {
        &self.exclude_pattern
    }

    /// The `.gitignore` of the project root, with `use_gitignore`.
    pub fn gitignore(&self) -> Option<&Gitignore> {
        self.gitignore.as_deref()
    }

    /// The codes `per_file_ignores` skips in a file, by its posix path.
    pub fn per_file_ignored_codes(&self, filepath: &str) -> HashSet<&str> {
        let mut codes = HashSet::new();
        for (pattern, names) in &self.per_file_ignore_patterns {
            if pattern.is_match(filepath) {
                codes.extend(names.iter().map(String::as_str));
            }
        }
        codes
    }

    /// The message of each rule that runs, by code; a later rule of the
    /// same code wins, as in djLint's dict.
    pub fn rule_messages(&self) -> HashMap<&str, &str> {
        self.linter_rules
            .iter()
            .map(|r| (r.name.as_str(), r.message.as_str()))
            .collect()
    }

    // The patterns built from the profile and the settings.

    /// `entity_pattern`: H023's pattern, for the formatter's entities.
    pub fn entity_pattern(&self) -> Option<&Re> {
        match &self.entity_rule.as_deref()?.kind {
            RuleKind::Patterns(patterns) => patterns.first(),
            RuleKind::Module(_) => None,
        }
    }

    pub fn format_attribute_js_json_pattern(&self) -> &Re {
        &self.format_attribute_js_json_pattern
    }

    pub fn template_indent_ix_pattern(&self) -> &Re {
        &self.built.template_indent_ix
    }

    pub fn template_indent_imx_pattern(&self) -> &Re {
        &self.built.template_indent_imx
    }

    pub fn template_unindent_ix_pattern(&self) -> &Re {
        &self.built.template_unindent_ix
    }

    pub fn template_unindent_imx_pattern(&self) -> &Re {
        &self.built.template_unindent_imx
    }

    pub fn tag_unindent_line_ix_pattern(&self) -> &Re {
        &self.built.tag_unindent_line_ix
    }

    /// `optional_single_line_template_pattern`: the profile's own one under
    /// mako and the profiles with block tags of their own.
    pub fn optional_single_line_template_pattern(&self) -> &Re {
        match &self.built.optional_single_line_template {
            Some(pattern) => pattern,
            None => settings_re("_OPTIONAL_SINGLE_LINE_TEMPLATE_PATTERN"),
        }
    }

    /// What the formatter builds from the profile and the settings. It
    /// panics where djLint raises, on settings that `check_format_settings`
    /// would have refused.
    pub fn format_patterns(&self) -> &FormatPatterns {
        self.format_patterns
            .get_or_init(|| FormatPatterns::new(self))
    }

    /// Refuse the settings that hold regular expressions only the formatter
    /// uses, if they do not compile.
    fn check_format_settings(&self) -> Result<(), UsageError> {
        let custom_html = &self.tags.custom_html;
        if !custom_html.is_empty() {
            compile_built("custom_html", custom_html, flags::I | flags::X)?;
        }
        BlankLinePatterns::new(self).map(|_| ())
    }

    // The patterns and pieces every Config shares.

    pub fn attribute_pattern(&self) -> &'static Re {
        settings_re("_ATTRIBUTE_X_PATTERN")
    }

    pub fn template_tags(&self) -> &'static str {
        settings_str("_TEMPLATE_TAGS")
    }

    pub fn template_tags_imx_pattern(&self) -> &'static Re {
        settings_re("_TEMPLATE_TAGS_IMX_PATTERN")
    }

    pub fn ignored_attributes(&self) -> &'static HashSet<String> {
        settings_set("_IGNORED_ATTRIBUTES")
    }

    pub fn ignored_inline_blocks(&self) -> &'static str {
        settings_str("_IGNORED_INLINE_BLOCKS")
    }

    pub fn optional_single_line_html_tags(&self) -> &'static str {
        settings_str("_OPTIONAL_SINGLE_LINE_HTML_TAGS")
    }

    pub fn format_attribute_js_json_object_pattern(&self) -> &'static Re {
        settings_re("_JS_JSON_OBJECT_PATTERN")
    }

    pub fn format_attribute_js_json_string_pattern(&self) -> &'static Re {
        settings_re("_JS_JSON_STRING_PATTERN")
    }

    pub fn format_attribute_js_json_property_pattern(&self) -> &'static Re {
        settings_re("_JS_JSON_PROPERTY_PATTERN")
    }

    pub fn raw_text_opening_pattern(&self) -> &'static Re {
        settings_re("_RAW_TEXT_OPENING_PATTERN")
    }

    pub fn raw_text_closing_pattern(&self) -> &'static Re {
        settings_re("_RAW_TEXT_CLOSING_PATTERN")
    }

    pub fn raw_text_inline_imsx_pattern(&self) -> &'static Re {
        settings_re("_RAW_TEXT_INLINE_IMSX_PATTERN")
    }

    pub fn raw_text_inline_ix_pattern(&self) -> &'static Re {
        settings_re("_RAW_TEXT_INLINE_IX_PATTERN")
    }

    pub fn ignored_block_opening_pattern(&self) -> &'static Re {
        settings_re("_IGNORED_BLOCK_OPENING_PATTERN")
    }

    pub fn ignored_block_closing_pattern(&self) -> &'static Re {
        settings_re("_IGNORED_BLOCK_CLOSING_PATTERN")
    }

    pub fn ignored_block_closing_at_start_pattern(&self) -> &'static Re {
        settings_re("_IGNORED_BLOCK_CLOSING_AT_START_PATTERN")
    }

    pub fn ignored_block_closing_anywhere_pattern(&self) -> &'static Re {
        settings_re("_IGNORED_BLOCK_CLOSING_ANYWHERE_PATTERN")
    }

    pub fn ignored_blocks_pattern(&self) -> &'static Re {
        settings_re("_IGNORED_BLOCKS_PATTERN")
    }

    pub fn lint_ignored_blocks_pattern(&self) -> &'static Re {
        settings_re("_LINT_IGNORED_BLOCKS_PATTERN")
    }

    pub fn ignored_blocks_inline_pattern(&self) -> &'static Re {
        settings_re("_IGNORED_BLOCKS_INLINE_PATTERN")
    }

    pub fn ignored_inline_blocks_ix_pattern(&self) -> &'static Re {
        settings_re("_IGNORED_INLINE_BLOCKS_IX_PATTERN")
    }

    pub fn lint_ignored_inline_blocks_ix_pattern(&self) -> &'static Re {
        settings_re("_LINT_IGNORED_INLINE_BLOCKS_IX_PATTERN")
    }

    pub fn ignored_linter_blocks_pattern(&self) -> &'static Re {
        settings_re("_IGNORED_LINTER_BLOCKS_PATTERN")
    }

    pub fn ignored_trans_blocks_pattern(&self) -> &'static Re {
        settings_re("_IGNORED_TRANS_BLOCKS_PATTERN")
    }

    pub fn ignored_trans_blocks_closing_pattern(&self) -> &'static Re {
        settings_re("_IGNORED_TRANS_BLOCKS_CLOSING_PATTERN")
    }

    pub fn trans_trimmed_blocks_pattern(&self) -> &'static Re {
        settings_re("_TRANS_TRIMMED_BLOCKS_PATTERN")
    }

    pub fn safe_closing_block_pattern(&self) -> &'static Re {
        settings_re("_SAFE_CLOSING_BLOCK_PATTERN")
    }

    pub fn safe_closing_tag_pattern(&self) -> &'static Re {
        settings_re("_SAFE_CLOSING_TAG_PATTERN")
    }

    pub fn template_blocks_pattern(&self) -> &'static Re {
        settings_re("_TEMPLATE_BLOCKS_PATTERN")
    }

    pub fn unformatted_blocks_coarse_pattern(&self) -> &'static Re {
        settings_re("_UNFORMATTED_BLOCKS_COARSE_PATTERN")
    }

    pub fn unformatted_blocks_pattern(&self) -> &'static Re {
        settings_re("_UNFORMATTED_BLOCKS_PATTERN")
    }

    pub fn ignored_rule_patterns(&self) -> &'static [Re] {
        pattern_list("settings", "_IGNORED_RULE_PATTERNS")
    }

    pub fn optional_single_line_html_pattern(&self) -> &'static Re {
        settings_re("_OPTIONAL_SINGLE_LINE_HTML_PATTERN")
    }

    /// `_PRAGMA_PATTERNS[profile]` of src.py: the comments that opt a file
    /// in under `require_pragma`.
    pub fn pragma_patterns(&self) -> &'static [Re] {
        pattern_list("src", &format!("_PRAGMA_PATTERNS[{}]", self.profile))
    }
}

/// The text of a setting: the option of the command line when given, else
/// the setting, which can be a list if `lists`. `None` without either. Any
/// other value is refused, as djLint fails on it.
fn text_setting(
    settings: &Settings,
    key: &str,
    option: &str,
    lists: bool,
) -> Result<Option<String>, UsageError> {
    if !option.is_empty() {
        return Ok(Some(option.to_string()));
    }
    match settings.get(key) {
        None => Ok(None),
        Some(PyValue::Str(value)) => Ok(Some(value.clone())),
        Some(list @ PyValue::List(_)) if lists => Ok(Some(as_comma_separated(list).py_str())),
        Some(_) if lists => Err(wrong_type(settings, key, "text or a list")),
        Some(_) => Err(wrong_type(settings, key, "text")),
    }
}

fn wrong_type(settings: &Settings, key: &str, expected: &str) -> UsageError {
    UsageError::new(format!(
        "Invalid {} {key} value {}. It must be {expected}.",
        settings.source(key),
        settings.get(key).map(PyValue::py_str).unwrap_or_default()
    ))
}

/// `Path.resolve()`: absolute, with symlinks resolved where the path exists.
pub fn resolve(path: &Path) -> PathBuf {
    // Python's `Path("")` is the current folder
    let path = if path.as_os_str().is_empty() {
        Path::new(".")
    } else {
        path
    };
    match std::fs::canonicalize(path) {
        Ok(p) => crate::discover::strip_verbatim(p),
        Err(_) => crate::discover::normalize(path),
    }
}

/// `Config._editorconfig_for`: the `.editorconfig` values for a file, with
/// the files of each folder read once.
fn editorconfig_lookup(
    cache: &Mutex<HashMap<PathBuf, Arc<editorconfig::Files>>>,
    project_root: &Path,
    file: &Path,
) -> HashMap<&'static str, i64> {
    let folder = file.parent().unwrap_or(file).to_path_buf();
    let files = {
        let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
        cache
            .entry(folder.clone())
            .or_insert_with(|| Arc::new(editorconfig::editorconfig_files(&folder, project_root)))
            .clone()
    };
    editorconfig::editorconfig_for(file, &files)
}

/// `indent_size` spaces. djLint fails on a size its memory cannot hold.
fn indent_text(indent_size: i64) -> Result<String, UsageError> {
    const LARGEST: i64 = 1_000_000;
    if indent_size > LARGEST {
        return Err(UsageError::new(format!(
            "An indent of {indent_size} is too large. The largest is {LARGEST}."
        )));
    }
    Ok(" ".repeat(indent_size.max(0) as usize))
}

/// djLint's `load_gitignore`: the `.gitignore` in the project root, if any.
fn load_gitignore(root: &Path) -> Result<Gitignore, UsageError> {
    let file = root.join(".gitignore");
    let text = if file.is_file() {
        files::read_text(&file)
    } else {
        Ok(String::new())
    };
    text.and_then(|text| Gitignore::parse(&normalize_newlines(text)))
        .map_err(|reason| UsageError::new(format!("Could not parse {}: {reason}", file.display())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_exclude_is_one_pattern() {
        let parts = split_patterns(settings_str("_DEFAULT_EXCLUDE"), true);
        assert_eq!(parts.len(), 1);
    }

    #[test]
    fn comma_inside_braces_stays() {
        assert_eq!(split_patterns(r"a{1,2}, b", true), vec![r"a{1,2}", "b"]);
        assert_eq!(split_patterns(r"a\ , b", true), vec![r"a\ ", "b"]);
        assert_eq!(split_patterns("# only a comment, x", true), vec!["x"]);
    }

    #[test]
    fn regex_errors_read_like_python() {
        let error = check_regex("exclude", "*.min.html").unwrap_err();
        assert_eq!(
            error.message,
            "Invalid exclude '*.min.html': nothing to repeat at position 0. It takes regular expressions, so *.min.html is written .*\\.min\\.html."
        );
    }

    #[test]
    fn output_format_is_checked() {
        assert!(check_output_format("{code} {line}").is_ok());
        assert_eq!(
            check_output_format("{foo}").unwrap_err().message,
            "Invalid linter_output_format '{foo}': {foo} is not one of {code}, {end}, {filename}, {line}, {match}, {message}."
        );
    }
}
