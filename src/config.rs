//! Settings, read the way djLint's `settings.py` reads them: command line
//! first, then `[tool.djlint]` in pyproject.toml, `djlint.toml`,
//! `.djlint.toml` or `.djlintrc`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use serde_json::Value;

use crate::patterns::{DATA_SET, Rule};
use crate::re::{Re, flags};

const DJLINT_TOML_CONFIG_FILES: [&str; 2] = ["djlint.toml", ".djlint.toml"];

const DEFAULT_EXCLUDE: &str = r"
    __pypackages__
    | _build
    | _site
    | \.bzr
    | \.direnv
    | \.eggs
    | \.git
    | \.git-rewrite
    | \.hg
    | \.nox
    | \.svn
    | \.tox
    | \.venv
    | build
    | dist
    | htmlcov
    | node_modules
    | site-packages
    | venv
";

/// What the command line sets. `None` means "not given", so the
/// configuration file's value applies.
#[derive(Default, Debug, Clone)]
pub struct CliOptions {
    pub profile: Option<String>,
    pub ignore: Option<String>,
    pub include: Option<String>,
    pub extension: Option<String>,
    pub exclude: Option<String>,
    pub extend_exclude: Option<String>,
    pub linter_output_format: Option<String>,
    pub per_file_ignores: Vec<(String, String)>,
    pub configuration: Option<PathBuf>,
    pub use_gitignore: bool,
    pub preserve_blank_lines: bool,
    pub max_blank_lines: Option<i64>,
    pub quote_style: Option<String>,
    pub ignore_case: bool,
    pub close_void_tags: bool,
    pub quiet: bool,
    pub warn: bool,
    pub statistics: bool,
    pub custom_blocks: Option<String>,
    pub custom_html: Option<String>,
}

pub struct Config {
    pub project_root: PathBuf,
    pub profile: String,
    pub lint_profile: String,
    pub extension: String,
    pub exclude_pattern: Re,
    pub use_gitignore: bool,
    pub linter_output_format: String,
    pub per_file_ignores: Vec<(Re, Vec<String>)>,
    pub linter_rules: Vec<Arc<Rule>>,
    pub preserve_blank_lines: bool,
    pub max_blank_lines: i64,
    pub quote_style: String,
    pub custom_blocks: String,
    pub custom_html: String,
    pub quiet: bool,
    pub warn: bool,
    pub statistics: bool,
}

fn sets_djlint(pyproject: &Path) -> bool {
    match load_pyproject(pyproject) {
        Ok(Value::Object(map)) => !map.is_empty(),
        Ok(_) => true,
        Err(_) => true,
    }
}

/// `find_project_root`.
pub fn find_project_root(src: &Path) -> PathBuf {
    let mut settingless: Option<PathBuf> = None;
    for directory in src.ancestors() {
        let named = DJLINT_TOML_CONFIG_FILES
            .iter()
            .chain([".djlintrc", ".djlint_rules.yaml"].iter());
        if named.clone().any(|name| directory.join(name).is_file()) {
            return directory.to_path_buf();
        }
        let pyproject = directory.join("pyproject.toml");
        if pyproject.is_file() {
            if sets_djlint(&pyproject) {
                return directory.to_path_buf();
            }
            settingless.get_or_insert_with(|| directory.to_path_buf());
        }
        if directory.join(".git").exists() || directory.join(".hg").is_dir() {
            return directory.to_path_buf();
        }
    }
    settingless.unwrap_or_else(|| {
        if src.is_dir() {
            src.to_path_buf()
        } else {
            src.parent().unwrap_or(src).to_path_buf()
        }
    })
}

fn toml_to_json(value: toml::Value) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

fn load_pyproject(path: &Path) -> Result<Value> {
    let text = std::fs::read_to_string(path)?;
    let data: toml::Table = toml::from_str(&text)?;
    let djlint = data
        .get("tool")
        .and_then(|t| t.get("djlint"))
        .cloned()
        .unwrap_or(toml::Value::Table(toml::Table::new()));
    Ok(toml_to_json(djlint))
}

fn load_config_file(path: &Path) -> Result<Value> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if name == "pyproject.toml" {
        return load_pyproject(path);
    }
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("Could not read {}", path.display()))?;
    if path.extension().is_some_and(|e| e == "toml") {
        let table: toml::Table =
            toml::from_str(&text).with_context(|| format!("Could not read {}", path.display()))?;
        return Ok(toml_to_json(toml::Value::Table(table)));
    }
    serde_json::from_str(&text).with_context(|| format!("Could not read {}", path.display()))
}

/// `_project_settings`: the first file in the project root that holds any.
fn project_settings(root: &Path) -> Result<Value> {
    let pyproject = root.join("pyproject.toml");
    if pyproject.is_file() {
        let v = load_pyproject(&pyproject)
            .with_context(|| "Could not read pyproject.toml".to_string())?;
        if v.as_object().is_some_and(|m| !m.is_empty()) {
            return Ok(v);
        }
    }
    for name in DJLINT_TOML_CONFIG_FILES {
        let p = root.join(name);
        if p.is_file() {
            return load_config_file(&p);
        }
    }
    let rc = root.join(".djlintrc");
    if rc.is_file() {
        return load_config_file(&rc);
    }
    Ok(Value::Object(Default::default()))
}

/// `_as_comma_separated`: a list setting becomes a comma separated string.
fn as_comma_separated(v: &Value) -> Option<String> {
    match v {
        Value::Array(items) => Some(
            items
                .iter()
                .map(|x| match x {
                    Value::String(s) => s.trim().to_string(),
                    other => other.to_string(),
                })
                .collect::<Vec<_>>()
                .join(","),
        ),
        Value::String(s) => Some(s.clone()),
        Value::Null => None,
        other => Some(other.to_string()),
    }
}

/// `split_option_list`.
pub fn split_option_list(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn setting_bool(settings: &Value, key: &str) -> Result<bool> {
    match settings.get(key) {
        None => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(Value::String(s)) if matches!(s.trim().to_lowercase().as_str(), "true" | "false") => {
            Ok(s.trim().eq_ignore_ascii_case("true"))
        }
        Some(other) => bail!("Invalid {key} value {other}. It must be true or false."),
    }
}

fn setting_int(settings: &Value, key: &str, default: i64) -> Result<i64> {
    match settings.get(key) {
        None => Ok(default),
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64))
            .with_context(|| format!("Invalid {key} value {n}. It must be a whole number.")),
        Some(Value::String(s)) => s
            .trim()
            .parse()
            .with_context(|| format!("Invalid {key} value {s}. It must be a whole number.")),
        Some(other) => bail!("Invalid {key} value {other}. It must be a whole number."),
    }
}

fn setting_str(settings: &Value, key: &str) -> Option<String> {
    settings.get(key).and_then(as_comma_separated)
}

/// `_split_patterns`: comma separated verbose regexes.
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
        } else if !c.is_whitespace() {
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

fn strip_pattern(pattern: &str) -> String {
    let stripped = pattern.trim_end();
    let mut out = stripped.to_string();
    if stripped.len() < pattern.len() {
        let backslashes = stripped.len() - stripped.trim_end_matches('\\').len();
        if backslashes % 2 == 1 {
            out.push(pattern[stripped.len()..].chars().next().unwrap());
        }
    }
    out.trim_start().to_string()
}

fn build_exclude(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) => items
            .iter()
            .flat_map(|x| {
                let s = match x {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                split_patterns(&s, false)
            })
            .collect(),
        Value::String(s) => split_patterns(s, true),
        _ => Vec::new(),
    }
}

impl Config {
    pub fn load(first_src: &Path, cli: &CliOptions) -> Result<Config> {
        let start = std::path::absolute(first_src).unwrap_or_else(|_| first_src.to_path_buf());
        let project_root = find_project_root(&start);
        let settings = match &cli.configuration {
            Some(path) => load_config_file(path)?,
            None => project_settings(&project_root)?,
        };
        if !settings.is_object() {
            bail!(
                "Could not read the configuration: its djLint settings are not a table of names and values."
            );
        }

        let selected_profile = cli
            .profile
            .clone()
            .or_else(|| setting_str(&settings, "profile"))
            .unwrap_or_default()
            .to_lowercase();
        let data = &*DATA_SET;
        let profile = if selected_profile.is_empty() {
            "all".to_string()
        } else {
            selected_profile.clone()
        };
        if !data.profiles.contains(&profile) {
            let mut names = data.profiles.clone();
            names.sort();
            bail!(
                "Invalid profile '{profile}'. Choose from {}.",
                names.join(", ")
            );
        }
        let lint_profile = if selected_profile.is_empty() {
            "html".to_string()
        } else {
            selected_profile.clone()
        };
        let profile_codes: Vec<String> = data
            .codes_excluded_by_profile
            .get(&lint_profile)
            .cloned()
            .unwrap_or_default();

        let ignore = cli
            .ignore
            .clone()
            .or_else(|| setting_str(&settings, "ignore"))
            .unwrap_or_default();
        let include = cli
            .include
            .clone()
            .or_else(|| setting_str(&settings, "include"))
            .unwrap_or_default();
        let mut ignored_codes: std::collections::HashSet<String> =
            split_option_list(&ignore).into_iter().collect();
        let included_codes: std::collections::HashSet<String> =
            split_option_list(&include).into_iter().collect();

        let ignore_case = cli.ignore_case || setting_bool(&settings, "ignore_case")?;
        let close_void_tags = cli.close_void_tags || setting_bool(&settings, "close_void_tags")?;
        if ignore_case {
            ignored_codes.insert("H009".into());
            ignored_codes.insert("H010".into());
        }
        if close_void_tags {
            ignored_codes.insert("H018".into());
        }

        let rule_applies = |rule: &Rule| -> bool {
            let name = &rule.name;
            if rule.exclude.contains(&lint_profile) || profile_codes.contains(name) {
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

        let linter_rules = data
            .rules
            .iter()
            .filter(|r| !ignored_codes.contains(&r.name))
            .filter(|r| rule_applies(r))
            .filter(|r| r.default || included_codes.contains(&r.name))
            .cloned()
            .collect();

        let extension = cli
            .extension
            .clone()
            .or_else(|| setting_str(&settings, "extension"))
            .unwrap_or_else(|| "html".to_string());

        let excludes = match &cli.exclude {
            Some(s) => build_exclude(&Value::String(s.clone())),
            None => build_exclude(
                settings
                    .get("exclude")
                    .unwrap_or(&Value::String(DEFAULT_EXCLUDE.to_string())),
            ),
        };
        let extensions = match &cli.extend_exclude {
            Some(s) => build_exclude(&Value::String(s.clone())),
            None => build_exclude(
                settings
                    .get("extend_exclude")
                    .unwrap_or(&Value::String(String::new())),
            ),
        };
        let all: Vec<String> = excludes.into_iter().chain(extensions).collect();
        let alternatives = if all.is_empty() {
            "(?!)".to_string()
        } else {
            all.iter()
                .map(|p| format!("(?:{p}\n)"))
                .collect::<Vec<_>>()
                .join("|")
        };
        let exclude_pattern = Re::new(
            &format!("(?:^|/)(?:{alternatives})(?=$|/|(?<=/))"),
            flags::X,
        )?;

        let per_file_raw: Vec<(String, String)> = if !cli.per_file_ignores.is_empty() {
            cli.per_file_ignores.clone()
        } else {
            settings
                .get("per-file-ignores")
                .and_then(Value::as_object)
                .map(|m| {
                    m.iter()
                        .map(|(k, v)| (k.clone(), as_comma_separated(v).unwrap_or_default()))
                        .collect()
                })
                .unwrap_or_default()
        };
        let per_file_ignores = per_file_raw
            .into_iter()
            .map(|(pattern, codes)| {
                let re = Re::new(&pattern, flags::X)
                    .with_context(|| format!("Invalid per-file-ignores pattern {pattern:?}"))?;
                Ok((re, codes.split(',').map(|x| x.trim().to_string()).collect()))
            })
            .collect::<Result<Vec<_>>>()?;

        let quote_style = cli
            .quote_style
            .clone()
            .or_else(|| setting_str(&settings, "quote_style"))
            .unwrap_or_else(|| "double".into())
            .to_lowercase();
        if quote_style != "double" && quote_style != "single" {
            bail!("Invalid quote style '{quote_style}'. Choose from double, single.");
        }

        let custom_blocks = cli
            .custom_blocks
            .clone()
            .or_else(|| setting_str(&settings, "custom_blocks"))
            .unwrap_or_default();
        let custom_html = cli
            .custom_html
            .clone()
            .or_else(|| setting_str(&settings, "custom_html"))
            .unwrap_or_default();

        Ok(Config {
            project_root,
            profile,
            lint_profile,
            extension,
            exclude_pattern,
            use_gitignore: cli.use_gitignore || setting_bool(&settings, "use_gitignore")?,
            linter_output_format: cli
                .linter_output_format
                .clone()
                .or_else(|| setting_str(&settings, "linter_output_format"))
                .unwrap_or_else(|| "{code} {line} {message} {match}".to_string()),
            per_file_ignores,
            linter_rules,
            preserve_blank_lines: cli.preserve_blank_lines
                || setting_bool(&settings, "preserve_blank_lines")?,
            max_blank_lines: match cli.max_blank_lines {
                Some(n) => n,
                None => setting_int(&settings, "max_blank_lines", 0)?,
            },
            quote_style,
            custom_blocks,
            custom_html,
            quiet: cli.quiet || setting_bool(&settings, "quiet")?,
            warn: cli.warn || setting_bool(&settings, "warn")?,
            statistics: cli.statistics || setting_bool(&settings, "statistics")?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_exclude_is_one_pattern() {
        let parts = split_patterns(DEFAULT_EXCLUDE, true);
        assert_eq!(parts.len(), 1);
    }

    #[test]
    fn comma_inside_braces_stays() {
        assert_eq!(split_patterns(r"a{1,2}, b", true), vec![r"a{1,2}", "b"]);
    }
}
