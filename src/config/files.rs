//! Finding the project and reading its settings files, as djLint's
//! `settings.py` does: `find_project_root`, `load_project_settings` and the
//! loaders of `pyproject.toml`, `djlint.toml`, `.djlint.toml` and
//! `.djlintrc`.

use std::path::{Path, PathBuf};

use super::UsageError;
use crate::python::{PyDict, PyValue};

/// `DJLINT_TOML_CONFIG_FILES`.
fn djlint_toml_names() -> Vec<&'static str> {
    crate::patterns::settings_strings("DJLINT_TOML_CONFIG_FILES")
        .iter()
        .filter_map(|v| v.as_str())
        .collect()
}

/// `_sets_djlint`: whether a pyproject.toml has djLint settings. One that
/// cannot be read, or whose `[tool.djlint]` is no table, counts, so that its
/// error is what the run reports.
fn sets_djlint(pyproject: &Path) -> bool {
    match load_pyproject(pyproject) {
        Ok(PyValue::Dict(d)) => !d.is_empty(),
        _ => true,
    }
}

/// `find_project_root`: the first folder upward with a djLint settings
/// file, a `.djlint_rules.yaml` or a pyproject.toml with djLint settings,
/// or the root of a repository, which the search never passes.
pub fn find_project_root(src: &Path) -> PathBuf {
    let mut settingless: Option<PathBuf> = None;
    let names: Vec<&str> = djlint_toml_names()
        .into_iter()
        .chain([".djlintrc", ".djlint_rules.yaml"])
        .collect();
    for directory in src.ancestors() {
        if names.iter().any(|name| directory.join(name).is_file()) {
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

/// Python's text of an `OSError` reading a file, such as
/// `[Errno 2] No such file or directory: 'x.toml'`.
fn os_error_text(error: &std::io::Error, path: &Path) -> String {
    let (errno, text) = match error.kind() {
        std::io::ErrorKind::NotFound => (2, "No such file or directory"),
        std::io::ErrorKind::PermissionDenied => (13, "Permission denied"),
        std::io::ErrorKind::IsADirectory => (21, "Is a directory"),
        _ => return error.to_string(),
    };
    format!(
        "[Errno {errno}] {text}: {}",
        crate::python::str_repr(&path.to_string_lossy())
    )
}

pub fn read_text(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| os_error_text(&e, path))?;
    String::from_utf8(bytes.clone())
        .map_err(|e| crate::python::utf8_error_message(&bytes, &e.utf8_error()))
}

/// A TOML value as Python's `tomllib` gives it.
fn toml_to_py(value: toml::Value) -> PyValue {
    match value {
        toml::Value::String(s) => PyValue::Str(s),
        toml::Value::Integer(i) => PyValue::Int(i),
        toml::Value::Float(f) => PyValue::Float(f),
        toml::Value::Boolean(b) => PyValue::Bool(b),
        // str() of a datetime separates the date and time with a space.
        toml::Value::Datetime(d) => PyValue::Datetime(d.to_string().replacen('T', " ", 1)),
        toml::Value::Array(items) => PyValue::List(items.into_iter().map(toml_to_py).collect()),
        toml::Value::Table(table) => PyValue::Dict(PyDict(
            table.into_iter().map(|(k, v)| (k, toml_to_py(v))).collect(),
        )),
    }
}

/// `tomllib.loads(text)`. The reason a document is refused is the `toml`
/// crate's, on one line; tomllib words its errors differently.
fn load_toml(path: &Path) -> Result<PyValue, String> {
    let text = read_text(path)?;
    // The `toml` crate skips a byte order mark; tomllib refuses it.
    if text.starts_with('\u{feff}') {
        return Err("Invalid statement (at line 1, column 1)".to_string());
    }
    let table: toml::Table = toml::from_str(&text).map_err(|e| {
        let message = e.message().to_string();
        match e.span() {
            Some(span) => {
                let before = &text[..span.start.min(text.len())];
                let line = before.matches('\n').count() + 1;
                let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
                format!("{message} (at line {line}, column {column})")
            }
            None => message,
        }
    })?;
    Ok(toml_to_py(toml::Value::Table(table)))
}

/// `load_pyproject_config`: `[tool.djlint]`, whatever it holds.
pub fn load_pyproject(path: &Path) -> Result<PyValue, String> {
    let data = load_toml(path)?;
    let tool = data.as_dict().and_then(|d| d.get("tool"));
    match tool {
        None => Ok(PyValue::Dict(PyDict::new())),
        Some(PyValue::Dict(tool)) => Ok(tool
            .get("djlint")
            .cloned()
            .unwrap_or(PyValue::Dict(PyDict::new()))),
        // `data.get("tool", {}).get(...)` on a non-table
        Some(other) => Err(format!(
            "'{}' object has no attribute 'get'",
            other.type_name()
        )),
    }
}

/// `load_djlintrc_config`: `json.loads` of the file's bytes.
fn load_djlintrc(path: &Path) -> Result<PyValue, String> {
    let bytes = std::fs::read(path).map_err(|e| os_error_text(&e, path))?;
    crate::pyjson::loads_bytes(&bytes).map_err(|e| e.to_string())
}

/// `load_config_file`: by name for pyproject.toml, by suffix for the rest.
fn load_config_file(path: &Path) -> Result<PyValue, String> {
    if path.file_name().is_some_and(|n| n == "pyproject.toml") {
        load_pyproject(path)
    } else if path.extension().is_some_and(|e| e == "toml") {
        load_toml(path)
    } else {
        load_djlintrc(path)
    }
}

/// `_unreadable_config`: the reason is kept on one line.
fn unreadable(path: &str, reason: &str) -> UsageError {
    let reason = reason.split_whitespace().collect::<Vec<_>>().join(" ");
    UsageError::new(format!("Could not read {path}: {reason}"))
}

/// `_settings_table`: the settings have to map names to values.
fn settings_table(content: PyValue, path: &str) -> Result<PyDict, UsageError> {
    match content {
        PyValue::Dict(d) => Ok(d),
        _ => Err(UsageError::new(format!(
            "Could not read {path}: its djLint settings are not a table of names and values."
        ))),
    }
}

/// `_named_settings`: settings from the file `--configuration` names.
fn named_settings(config: Option<&Path>) -> Result<PyDict, UsageError> {
    let Some(config) = config else {
        return Ok(PyDict::new());
    };
    let shown = config.to_string_lossy();
    let content = load_config_file(config).map_err(|e| unreadable(&shown, &e))?;
    settings_table(content, &shown)
}

/// `_project_settings`: settings from the project's own file, the first one
/// that holds any, with that file's name.
fn project_settings(
    root: &Path,
    warn: &mut dyn FnMut(&str),
) -> Result<(PyDict, String), UsageError> {
    let mut candidates: Vec<&str> = djlint_toml_names();
    candidates.push(".djlintrc");
    let others: Vec<&str> = candidates
        .into_iter()
        .filter(|name| root.join(name).is_file())
        .collect();

    let pyproject = root.join("pyproject.toml");
    if pyproject.is_file() {
        let content = load_pyproject(&pyproject).map_err(|e| unreadable("pyproject.toml", &e))?;
        let settings = settings_table(content, "pyproject.toml")?;
        if !settings.is_empty() {
            for other in &others {
                warn(&format!(
                    "{other} is not read, as [tool.djlint] in pyproject.toml comes first."
                ));
            }
            return Ok((settings, "pyproject.toml".into()));
        }
    }

    for name in djlint_toml_names() {
        let path = root.join(name);
        if path.is_file() {
            let content = load_toml(&path).map_err(|e| unreadable(name, &e))?;
            let position = others.iter().position(|o| *o == name).unwrap_or(0);
            for other in &others[position + 1..] {
                warn(&format!("{other} is not read, as {name} comes first."));
            }
            return Ok((settings_table(content, name)?, name.to_string()));
        }
    }

    let rc = root.join(".djlintrc");
    if rc.is_file() {
        let content = load_djlintrc(&rc).map_err(|e| unreadable(".djlintrc", &e))?;
        return Ok((settings_table(content, ".djlintrc")?, ".djlintrc".into()));
    }
    Ok((PyDict::new(), String::new()))
}

/// The settings in force, and the file each one was read from.
pub struct Settings {
    pub values: PyDict,
    sources: Vec<(String, String)>,
}

impl Settings {
    pub fn get(&self, key: &str) -> Option<&PyValue> {
        self.values.get(key)
    }

    pub fn contains(&self, key: &str) -> bool {
        self.values.contains_key(key)
    }

    /// The file a setting was read from, as messages name it.
    pub fn source(&self, key: &str) -> &str {
        self.sources
            .iter()
            .find(|(k, _)| k == key)
            .map_or("", |(_, v)| v.as_str())
    }
}

/// `load_project_settings`. `--configuration` names a global file, so the
/// project's own file wins where both set something, unless
/// `--prefer-configuration` turns that around.
pub fn load_project_settings(
    root: &Path,
    config: Option<&Path>,
    prefer_configuration: bool,
    warn: &mut dyn FnMut(&str),
) -> Result<Settings, UsageError> {
    let named = named_settings(config)?;
    let (project, project_file) = project_settings(root, warn)?;
    let named_source = config
        .map(|c| c.to_string_lossy().into_owned())
        .unwrap_or_default();
    let sources_of = |d: &PyDict, source: &str| -> PyDict {
        PyDict(
            d.keys()
                .map(|k| (k.to_string(), PyValue::Str(source.to_string())))
                .collect(),
        )
    };
    let named_sources = sources_of(&named, &named_source);
    let project_sources = sources_of(&project, &project_file);
    let (values, sources) = if prefer_configuration {
        (
            project.merged(&named),
            project_sources.merged(&named_sources),
        )
    } else {
        (
            named.merged(&project),
            named_sources.merged(&project_sources),
        )
    };
    Ok(Settings {
        values,
        sources: sources
            .0
            .into_iter()
            .map(|(k, v)| (k, v.py_str()))
            .collect(),
    })
}

/// `find_djlint_rules`.
pub fn find_djlint_rules(root: &Path) -> Option<PathBuf> {
    let rules = root.join(".djlint_rules.yaml");
    rules.is_file().then_some(rules)
}

/// `load_custom_rules`: an empty file holds no rules.
pub fn load_custom_rules(rules_file: Option<&Path>) -> Result<Vec<PyValue>, UsageError> {
    let Some(path) = rules_file else {
        return Ok(Vec::new());
    };
    let shown = path.to_string_lossy();
    let text = read_text(path).map_err(|e| unreadable(&shown, &e))?;
    let rules = crate::yaml::safe_load(&text).map_err(|e| unreadable(&shown, &e))?;
    match rules {
        PyValue::None => Ok(Vec::new()),
        PyValue::List(items) => Ok(items),
        _ => Err(UsageError::new(format!(
            "Could not read {shown}: it does not hold a list of rules."
        ))),
    }
}
