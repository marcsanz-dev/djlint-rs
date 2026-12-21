//! The settings an editor sends, turned into djLint's options.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::LazyLock;

use crate::config::Options;
use crate::difflib::get_close_matches;
use crate::python::{PyDict, PyValue};

/// Options of the command line that are not about a template.
const NOT_SETTINGS: [&str; 15] = [
    "_click_default_help",
    "allow_empty_input",
    "check",
    "github_output",
    "lint",
    "lsp",
    "prefer_configuration",
    "quiet",
    "reformat",
    "sarif",
    "src",
    "statistics",
    "stdin_filename",
    "version",
    "warn",
];

/// The profile that goes with a language identifier of an editor.
pub fn profile_of_language(language: &str) -> Option<&'static str> {
    Some(match language {
        "angular" | "htmlangular" => "angular",
        "askama" | "askama-html" => "askama",
        "django" | "django-html" | "django-txt" | "htmldjango" => "django",
        "go-template" | "go-tmpl" | "gohtml" | "GoHTML" | "gohtmltmpl" | "GoTemplate"
        | "gotemplate" | "gotmpl" | "hugo-html" => "golang",
        "handlebars" | "hbs" | "html.handlebars" | "htmlmustache" | "mustache" | "spacebars" => {
            "handlebars"
        }
        "html-hubl" | "hubl-html" | "jinja" | "jinja-html" | "jinja.html" | "jinja2" => "jinja",
        "html-nunjucks" | "njk" | "nunjucks" | "twig" => "nunjucks",
        "jekyll" | "liquid" | "pos-liquid" => "liquid",
        "mako" => "mako",
        "tera" | "tera-html" => "tera",
        _ => return None,
    })
}

/// `_setting_name`: `maxLineLength` and `max-line-length` are
/// `max_line_length`.
pub fn setting_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    let mut after_lower = false;
    for c in name.chars() {
        if after_lower && c.is_ascii_uppercase() {
            out.push('_');
        }
        after_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        if c == '-' {
            out.push('_');
        } else {
            out.extend(c.to_lowercase());
        }
    }
    out
}

pub fn is_path_setting(name: &str) -> bool {
    matches!(name, "configuration" | "rules")
}

/// The names an editor can set.
fn known_settings() -> &'static BTreeSet<&'static str> {
    static KNOWN: LazyLock<BTreeSet<&'static str>> = LazyLock::new(|| {
        crate::patterns::cli_table()["params"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|param| param["name"].as_str())
            .filter(|name| !NOT_SETTINGS.contains(name))
            .chain(["python_rules", "use_editor_indentation"])
            .collect()
    });
    &KNOWN
}

/// Whether any of the names is a setting of djLint.
pub fn names_a_setting(settings: &PyDict) -> bool {
    settings
        .keys()
        .any(|name| known_settings().contains(setting_name(name).as_str()))
}

/// Whether the editor's own indentation wins over djLint's.
pub fn uses_editor_indentation(settings: &PyDict) -> bool {
    settings
        .iter()
        .any(|(name, value)| value.truthy() && setting_name(name) == "use_editor_indentation")
}

/// `_options`: the options that the settings give. `resolve` makes the path
/// of a file named in them absolute, and `warn` hears of names djLint does
/// not have.
pub fn read_options(
    settings: &PyDict,
    resolve: impl Fn(&str) -> PathBuf,
    mut warn: impl FnMut(String),
) -> Result<Options, String> {
    let mut options = Options::default();
    for (name, value) in settings.iter() {
        let option = setting_name(name);
        if option == "use_editor_indentation" {
            continue;
        }
        if !known_settings().contains(option.as_str()) {
            let close = get_close_matches(&option, known_settings().iter().copied(), 1, 0.6);
            let hint = close
                .first()
                .map(|name| format!(" Did you mean {name}?"))
                .unwrap_or_default();
            warn(format!(
                "the editor sets {name}, which is not a djLint setting.{hint}"
            ));
        } else if is_path_setting(&option) {
            if value.truthy() {
                let path = Some(resolve(&value.py_str()));
                if option == "rules" {
                    options.rules = path;
                } else {
                    options.configuration = path;
                }
            }
        } else if option == "python_rules" {
            options.skip_python_rules = *value == PyValue::Bool(false);
        } else if !is_unset(value) {
            set(&mut options, &option, value).map_err(|expected| {
                let value = value.py_repr();
                format!("the editor sets {name} to {value}, which is not {expected}.")
            })?;
        }
    }
    Ok(options)
}

/// A value that leaves the setting to the project.
fn is_unset(value: &PyValue) -> bool {
    match value {
        PyValue::None => true,
        PyValue::Str(s) => s.is_empty(),
        PyValue::List(items) => items.is_empty(),
        _ => false,
    }
}

/// A list in the form of the command line: separated by commas.
fn comma_separated(items: &[PyValue]) -> String {
    let items: Vec<String> = items.iter().map(PyValue::py_str).collect();
    items.join(",")
}

/// Set one option by its name, or say what its value should have been.
fn set(o: &mut Options, name: &str, value: &PyValue) -> Result<(), &'static str> {
    let text = || match value {
        PyValue::Str(text) => Ok(text.clone()),
        PyValue::List(items) => Ok(comma_separated(items)),
        _ => Err("text or a list"),
    };
    let int = || match value {
        PyValue::Int(n) => Ok(*n),
        // numbers to Python
        PyValue::Bool(b) => Ok(i64::from(*b)),
        _ => Err("a whole number"),
    };
    let flag = || match value {
        PyValue::Bool(b) => Ok(*b),
        _ => Err("true or false"),
    };
    match name {
        "blank_line_after_tag" => o.blank_line_after_tag = text()?,
        "blank_line_before_tag" => o.blank_line_before_tag = text()?,
        "custom_blocks" => o.custom_blocks = text()?,
        "custom_html" => o.custom_html = text()?,
        "exclude" => o.exclude = text()?,
        "extend_exclude" => o.extend_exclude = text()?,
        "extension" => o.extension = text()?,
        "format_attribute_js_json_pattern" => o.format_attribute_js_json_pattern = text()?,
        "ignore" => o.ignore = text()?,
        "ignore_blocks" => o.ignore_blocks = text()?,
        "include" => o.include = text()?,
        "linter_output_format" => o.linter_output_format = text()?,
        "profile" => o.profile = Some(text()?),
        "quote_style" => o.quote_style = Some(text()?),

        "format_attribute_js_json_min_props" => {
            o.format_attribute_js_json_min_props = Some(int()?);
        }
        "indent" => o.indent = Some(int()?),
        "indent_css" => o.indent_css = Some(int()?),
        "indent_js" => o.indent_js = Some(int()?),
        "max_attribute_length" => o.max_attribute_length = Some(int()?),
        "max_blank_lines" => o.max_blank_lines = Some(int()?),
        "max_line_length" => o.max_line_length = Some(int()?),

        "close_void_tags" => o.close_void_tags = flag()?,
        "format_attribute_js_json" => o.format_attribute_js_json = flag()?,
        "format_attribute_template_tags" => o.format_attribute_template_tags = flag()?,
        "format_css" => o.format_css = flag()?,
        "format_js" => o.format_js = flag()?,
        "ignore_case" => o.ignore_case = flag()?,
        "keep_br_inline" => o.keep_br_inline = flag()?,
        "line_break_after_multiline_tag" => o.line_break_after_multiline_tag = flag()?,
        "name_endblocks" => o.name_endblocks = flag()?,
        "no_entity_formatting" => o.no_entity_formatting = flag()?,
        "no_function_formatting" => o.no_function_formatting = flag()?,
        "no_indent_inner_html" => o.no_indent_inner_html = flag()?,
        "no_line_after_yaml" => o.no_line_after_yaml = flag()?,
        "no_set_formatting" => o.no_set_formatting = flag()?,
        "preserve_blank_lines" => o.preserve_blank_lines = flag()?,
        "preserve_class_newlines" => o.preserve_class_newlines = flag()?,
        "preserve_leading_space" => o.preserve_leading_space = flag()?,
        "require_pragma" => o.require_pragma = flag()?,
        "single_attribute_per_line" => o.single_attribute_per_line = flag()?,
        "sort_attributes" => o.sort_attributes = flag()?,
        "sort_load_tags" => o.sort_load_tags = flag()?,
        "use_gitignore" => o.use_gitignore = flag()?,

        "per_file_ignores" => {
            o.per_file_ignores = value
                .as_dict()
                .ok_or("an object")?
                .iter()
                .map(|(pattern, codes)| {
                    let codes = match codes {
                        PyValue::List(codes) => comma_separated(codes),
                        code => code.py_str(),
                    };
                    (pattern.to_string(), codes)
                })
                .collect();
        }
        _ => return Err("a setting of djlint-rs"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(json: &str) -> (Result<Options, String>, Vec<String>) {
        let Ok(PyValue::Dict(settings)) = crate::pyjson::loads(json) else {
            panic!("not an object: {json}");
        };
        let mut warnings = Vec::new();
        let options = read_options(
            &settings,
            |value| PathBuf::from(value),
            |w| warnings.push(w),
        );
        (options, warnings)
    }

    #[test]
    fn names_in_any_case() {
        for name in ["maxLineLength", "max-line-length", "max_line_length"] {
            assert_eq!(setting_name(name), "max_line_length");
        }
        assert_eq!(setting_name("indentCSS"), "indent_css");
    }

    /// Catches a setting that a later djLint adds and `set` does not know.
    #[test]
    fn every_setting_can_be_set() {
        for name in known_settings() {
            let fits = |value: &&str| {
                let (options, warnings) = read(&format!("{{\"{name}\": {value}}}"));
                options.is_ok() && warnings.is_empty()
            };
            let values = ["12", "true", r#""a""#, r#"{"a": ["H001", "H002"]}"#];
            assert!(values.iter().any(fits), "{name}");
        }
    }

    #[test]
    fn values_take_the_form_of_the_command_line() {
        let (options, _) = read(
            r#"{"ignore": ["H013", "H006"], "include": [], "profile": null, "formatCss": true,
                "perFileIgnores": {"a.html": ["H001", "H002"]}, "rules": "r.yaml",
                "pythonRules": false}"#,
        );
        let options = options.unwrap();
        assert_eq!(options.ignore, "H013,H006");
        assert_eq!(options.include, "");
        assert_eq!(options.profile, None);
        assert!(options.format_css && options.skip_python_rules);
        let ignores = ("a.html".to_string(), "H001,H002".to_string());
        assert_eq!(options.per_file_ignores, [ignores]);
        assert_eq!(options.rules, Some(PathBuf::from("r.yaml")));
    }

    #[test]
    fn unknown_names_get_a_hint() {
        let warning = "the editor sets maxLineLenght, which is not a djLint setting. \
                       Did you mean max_line_length?";
        assert_eq!(read(r#"{"maxLineLenght": 1}"#).1, [warning]);
    }

    #[test]
    fn values_of_another_type_are_refused() {
        for (settings, error) in [
            (
                r#"{"indent": "2"}"#,
                "indent to '2', which is not a whole number",
            ),
            (
                r#"{"formatJs": 1}"#,
                "formatJs to 1, which is not true or false",
            ),
            (
                r#"{"ignore": 5}"#,
                "ignore to 5, which is not text or a list",
            ),
        ] {
            let error = format!("the editor sets {error}.");
            assert_eq!(read(settings).0.unwrap_err(), error);
        }
    }
}
