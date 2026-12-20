//! The report, in djLint's three layouts: the console (`output.py`),
//! GitHub Actions annotations (`github_output.py`) and SARIF
//! (`sarif_output.py`).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use crate::config::Config;
use crate::engine::LintError;
use crate::python::{PyDict, PyValue};
use crate::term::{Color, Printer, fg, style};

/// The findings for one file, under the name djLint keys them by: the
/// file's path, or the name stdin stands for.
pub struct FileResult {
    pub filename: String,
    pub errors: Vec<LintError>,
}

/// A file that could not be linted, and why.
pub struct Unreadable {
    pub path: String,
    pub reason: String,
}

/// `report_on_stderr`: in stdin mode with --reformat or --check, stdout
/// carries the file back, so the report keeps off it.
fn report_on_stderr(config: &Config) -> bool {
    config.stdin && (config.reformat || config.check)
}

/// `build_relative_path`: a path inside the project, relative to its root.
pub fn build_relative_path(url: &str, project_root: &Path) -> String {
    let path = Path::new(url);
    if path != project_root
        && path.parent().is_some()
        && let Ok(relative) = path.strip_prefix(project_root)
        && !relative.as_os_str().is_empty()
    {
        return relative.to_string_lossy().into_owned();
    }
    url.to_string()
}

/// The results in djLint's order: by file name, then by position.
fn sorted(results: &[FileResult]) -> Vec<(&str, Vec<&LintError>)> {
    let mut files: Vec<(&str, Vec<&LintError>)> = results
        .iter()
        .map(|r| {
            let mut errors: Vec<&LintError> = r.errors.iter().collect();
            errors.sort_by_key(|e| e.line);
            (r.filename.as_str(), errors)
        })
        .collect();
    files.sort_by(|a, b| a.0.cmp(b.0));
    files
}

/// `_OUTPUT_WHITESPACE_PATTERN.sub(" ", text)`: a match on one line.
fn squash_whitespace(text: &str) -> String {
    let pattern = crate::patterns::python_re("output", "_OUTPUT_WHITESPACE_PATTERN");
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for m in pattern.find_iter(text) {
        out.push_str(&text[last..m.start]);
        out.push(' ');
        last = m.end;
    }
    out.push_str(&text[last..]);
    out
}

/// "1 file", "3 files".
fn build_quantity(size: usize) -> String {
    format!("{size} file{}", if size == 1 { "" } else { "s" })
}

/// A rule of the console width, as djLint draws one under a heading.
fn rule_line(width: usize) -> String {
    style(&"─".repeat(width), None, false, true)
}

/// `print_output`: the console report. Gives how many findings it holds,
/// or the exception Python raises filling in `linter_output_format` (which
/// djLint reports as a crash), once the lines before it are out.
pub fn print_output(
    config: &Config,
    results: &[FileResult],
    file_count: usize,
    unreadable: &[Unreadable],
    out: &mut Printer,
) -> Result<usize, String> {
    let print_blanks = !config.stdin && !config.quiet;
    if print_blanks {
        out.echo("", false);
    }
    let mut lint_error_count = 0;
    for (filename, errors) in sorted(results) {
        lint_error_count += build_output(config, filename, &errors, out)?;
    }
    if config.statistics && config.lint {
        build_stats_output(config, results, out);
    }
    let error_case = if lint_error_count == 1 {
        "error"
    } else {
        "errors"
    };
    let lint_success_message = format!(
        "Linted {}, found {lint_error_count} {error_case}.",
        build_quantity(file_count)
    );
    if print_blanks {
        out.echo("", false);
    }
    if config.lint && !config.quiet {
        let found = lint_error_count > 0;
        out.echo(
            &style(
                &lint_success_message,
                Some(if found { Color::Red } else { Color::Blue }),
                found,
                false,
            ),
            report_on_stderr(config),
        );
    }
    if print_blanks {
        out.echo("", false);
    }
    print_unreadable(config, unreadable, out);
    Ok(lint_error_count)
}

/// `print_unreadable`: the files that could not be checked, last.
pub fn print_unreadable(config: &Config, unreadable: &[Unreadable], out: &mut Printer) {
    for u in unreadable {
        let filename = build_relative_path(&u.path, &config.project_root);
        out.echo(
            &style(
                &format!("Error: {filename}: {}", u.reason),
                Some(Color::Red),
                true,
                false,
            ),
            true,
        );
    }
}

/// `build_output`: the findings of one file.
fn build_output(
    config: &Config,
    filename: &str,
    errors: &[&LintError],
    out: &mut Printer,
) -> Result<usize, String> {
    if errors.is_empty() {
        return Ok(0);
    }
    let err = report_on_stderr(config);
    let filename = build_relative_path(filename, &config.project_root);
    if !config.linter_output_format.contains("{filename}") && !config.stdin {
        let width = crate::cli::terminal_columns();
        out.echo(
            &format!(
                "{}{}",
                style(&format!("\n{filename}\n"), Some(Color::Green), true, false),
                rule_line(width.saturating_sub(1))
            ),
            false,
        );
    }
    for e in errors {
        let code_color = if e.code.starts_with('E') {
            Color::Red
        } else {
            Color::Yellow
        };
        let fields = [
            ("filename", filename.clone()),
            ("line", fg(&e.line.to_string(), Color::Blue)),
            (
                "end",
                fg(
                    &e.end.map(|p| p.to_string()).unwrap_or_default(),
                    Color::Blue,
                ),
            ),
            ("code", fg(&e.code, code_color)),
            ("message", e.message.clone()),
            ("match", fg(&squash_whitespace(&e.match_text), Color::Blue)),
        ];
        out.echo(
            &crate::pyformat::format(&config.linter_output_format, &fields)?,
            err,
        );
    }
    Ok(errors.len())
}

/// `build_stats_output`: how many times each code was found.
fn build_stats_output(config: &Config, results: &[FileResult], out: &mut Printer) {
    if results.is_empty() {
        return;
    }
    let err = report_on_stderr(config);
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for r in results {
        for e in &r.errors {
            *counts.entry(e.code.as_str()).or_default() += 1;
        }
    }
    let messages = config.rule_messages();
    out.echo("", err);
    let width = crate::cli::terminal_columns();
    out.echo(
        &format!(
            "{}\n{}",
            style("Statistics", Some(Color::Green), true, false),
            rule_line(width)
        ),
        err,
    );
    if counts.is_empty() {
        return;
    }
    let code_width = counts.keys().map(|c| c.chars().count()).max().unwrap_or(0);
    let count_width = counts.values().max().map_or(1, |n| n.to_string().len());
    for (code, count) in counts {
        let line = format!(
            "{}{} {}",
            fg(&format!("{code:<code_width$}"), Color::Yellow),
            fg(&format!(" {count:<count_width$}"), Color::Blue),
            messages.get(code).copied().unwrap_or("")
        );
        out.echo(line.trim_end(), err);
    }
}

/// `escape_data`: a GitHub workflow command's message.
fn escape_data(data: &str) -> String {
    data.replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

/// `escape_property`: a GitHub workflow command's property.
fn escape_property(data: &str) -> String {
    escape_data(data).replace(':', "%3A").replace(',', "%2C")
}

/// `print_github_output`: one annotation per finding. djLint counts
/// columns from zero and GitHub from one.
pub fn print_github_output(
    config: &Config,
    results: &[FileResult],
    unreadable: &[Unreadable],
    out: &mut Printer,
) -> usize {
    let mut count = 0;
    let err = report_on_stderr(config);
    for (filename, errors) in sorted(results) {
        if errors.is_empty() {
            continue;
        }
        let file_property = if config.stdin {
            String::new()
        } else {
            format!(
                "file={},",
                escape_property(&build_relative_path(filename, &config.project_root))
            )
        };
        for e in &errors {
            let (line, column) = (e.line.line, e.line.column);
            let end = e.end.unwrap_or(e.line);
            let mut end_property = format!(",endLine={}", end.line);
            if end.line == line {
                end_property.push_str(&format!(",endColumn={}", end.column.max(column + 1)));
            }
            let level = if e.code.starts_with('E') {
                "error"
            } else {
                "warning"
            };
            let message = escape_data(&format!("{} {}", e.code, e.message));
            out.echo(
                &format!(
                    "::{level} {file_property}line={line},col={}{end_property}::{message}",
                    column + 1
                ),
                err,
            );
        }
        count += errors.len();
    }
    if config.statistics && config.lint {
        build_stats_output(config, results, out);
    }
    for u in unreadable {
        let filename = escape_property(&build_relative_path(&u.path, &config.project_root));
        out.echo(
            &format!("::error file={filename}::{}", escape_data(&u.reason)),
            false,
        );
    }
    count
}

fn dict(entries: Vec<(&str, PyValue)>) -> PyValue {
    PyValue::Dict(PyDict(
        entries
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
    ))
}

fn text(s: &str) -> PyValue {
    PyValue::Str(s.to_string())
}

/// `_artifact`: where a finding is, for SARIF.
fn artifact(filename: &str, config: &Config) -> PyValue {
    if config.stdin {
        return dict(vec![("uri", text("stdin"))]);
    }
    let relative = build_relative_path(filename, &config.project_root);
    dict(vec![("uri", text(&relative.replace('\\', "/")))])
}

/// `print_sarif_output`: the findings as a SARIF 2.1.0 document.
pub fn print_sarif_output(
    config: &Config,
    results: &[FileResult],
    unreadable: &[Unreadable],
    out: &mut Printer,
) -> usize {
    let mut rules = Vec::new();
    let mut rule_index: HashMap<&str, i64> = HashMap::new();
    for rule in &config.linter_rules {
        rule_index.insert(&rule.name, rules.len() as i64);
        rules.push(dict(vec![
            ("id", text(&rule.name)),
            (
                "shortDescription",
                dict(vec![("text", text(&rule.message))]),
            ),
            (
                "helpUri",
                text(&format!(
                    "https://djlint.com/docs/linter/#{}",
                    rule.name.to_lowercase()
                )),
            ),
        ]));
    }
    let mut found = Vec::new();
    for (filename, errors) in sorted(results) {
        let location = artifact(filename, config);
        for e in errors {
            let end = e.end.unwrap_or(e.line);
            let level = if e.code.starts_with('E') {
                "error"
            } else {
                "warning"
            };
            found.push(dict(vec![
                ("ruleId", text(&e.code)),
                (
                    "ruleIndex",
                    PyValue::Int(rule_index.get(e.code.as_str()).copied().unwrap_or(0)),
                ),
                ("level", text(level)),
                ("message", dict(vec![("text", text(&e.message))])),
                (
                    "locations",
                    PyValue::List(vec![dict(vec![(
                        "physicalLocation",
                        dict(vec![
                            ("artifactLocation", location.clone()),
                            (
                                "region",
                                dict(vec![
                                    ("startLine", PyValue::Int(e.line.line as i64)),
                                    ("startColumn", PyValue::Int(e.line.column as i64 + 1)),
                                    ("endLine", PyValue::Int(end.line as i64)),
                                    ("endColumn", PyValue::Int(end.column as i64 + 1)),
                                ]),
                            ),
                        ]),
                    )])]),
                ),
            ]));
        }
    }
    let count = found.len();
    let mut invocation = vec![("executionSuccessful", PyValue::Bool(unreadable.is_empty()))];
    if !unreadable.is_empty() {
        invocation.push((
            "toolExecutionNotifications",
            PyValue::List(
                unreadable
                    .iter()
                    .map(|u| {
                        dict(vec![
                            ("level", text("error")),
                            ("message", dict(vec![("text", text(&u.reason))])),
                            (
                                "locations",
                                PyValue::List(vec![dict(vec![(
                                    "physicalLocation",
                                    dict(vec![("artifactLocation", artifact(&u.path, config))]),
                                )])]),
                            ),
                        ])
                    })
                    .collect(),
            ),
        ));
    }
    let document = dict(vec![
        (
            "$schema",
            text("https://json.schemastore.org/sarif-2.1.0.json"),
        ),
        ("version", text("2.1.0")),
        (
            "runs",
            PyValue::List(vec![dict(vec![
                (
                    "tool",
                    dict(vec![(
                        "driver",
                        dict(vec![
                            ("name", text("djLint")),
                            ("version", text(&crate::patterns::DATA_SET.djlint_version)),
                            ("informationUri", text("https://djlint.com")),
                            ("rules", PyValue::List(rules)),
                        ]),
                    )]),
                ),
                ("invocations", PyValue::List(vec![dict(invocation)])),
                ("results", PyValue::List(found)),
            ])]),
        ),
    ]);
    out.echo(
        &crate::python::json_dumps_indented(&document),
        report_on_stderr(config),
    );
    print_unreadable(config, unreadable, out);
    count
}

/// `print_no_files_to_check`: on stderr, never on stdout, where formatted
/// code goes.
pub fn print_no_files_to_check(excluded: bool, out: &mut Printer) {
    let mut message = "No files to check! 😢".to_string();
    if excluded {
        message.push_str(" Everything that matched was skipped by the configuration.");
    }
    out.echo(&fg(&message, Color::Blue), true);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitespace_is_squashed_like_djlint() {
        assert_eq!(squash_whitespace("a  b\nc d"), "a b c d");
        assert_eq!(squash_whitespace("a\tb"), "a\tb");
    }

    #[test]
    fn github_escapes() {
        assert_eq!(escape_property("a:b,c%"), "a%3Ab%2Cc%25");
        assert_eq!(escape_data("a\r\nb"), "a%0D%0Ab");
    }
}
