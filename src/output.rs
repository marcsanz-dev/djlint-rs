//! Console output in djLint's layout (`output.py`).

use std::collections::BTreeMap;
use std::io::{IsTerminal, Write};

use crate::config::Config;
use crate::engine::LintError;

pub struct Style {
    color: bool,
}

impl Style {
    pub fn detect() -> Style {
        Style {
            color: std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none(),
        }
    }

    fn paint(&self, text: &str, code: &str) -> String {
        if self.color && !text.is_empty() {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.to_string()
        }
    }
}

fn terminal_width() -> usize {
    std::env::var("COLUMNS")
        .ok()
        .and_then(|c| c.parse().ok())
        .unwrap_or(80)
}

/// `\s{2,}|\n` becomes one space, as djLint shows a match.
fn squash_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            let mut j = i;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if j - i >= 2 || chars[i] == '\n' {
                // a run of 2+ whitespace, or a lone newline
                if j - i >= 2 {
                    out.push(' ');
                } else {
                    out.push(' ');
                }
            } else {
                out.push(chars[i]);
            }
            i = j;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

/// Fill a Python `str.format` template with named fields.
fn format_fields(template: &str, fields: &[(&str, String)]) -> String {
    let mut out = String::new();
    let bytes = template.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'{' {
            if bytes.get(i + 1) == Some(&b'{') {
                out.push('{');
                i += 2;
                continue;
            }
            if let Some(close) = template[i..].find('}') {
                let name = &template[i + 1..i + close];
                if let Some((_, v)) = fields.iter().find(|(n, _)| *n == name) {
                    out.push_str(v);
                    i += close + 1;
                    continue;
                }
            }
        } else if c == b'}' && bytes.get(i + 1) == Some(&b'}') {
            out.push('}');
            i += 2;
            continue;
        }
        let ch = template[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Print the report; returns how many errors were found.
pub fn print_output(
    config: &Config,
    results: &BTreeMap<String, Vec<LintError>>,
    file_count: usize,
    out: &mut impl Write,
) -> std::io::Result<usize> {
    let style = Style::detect();
    let print_blanks = !config.quiet;
    if print_blanks {
        writeln!(out)?;
    }
    let mut total = 0;
    for (filename, errors) in results {
        if errors.is_empty() {
            continue;
        }
        let mut errors = errors.clone();
        errors.sort_by_key(|e| e.line);
        if !config.linter_output_format.contains("{filename}") {
            let width = terminal_width();
            writeln!(
                out,
                "{}{}",
                style.paint(&format!("\n{filename}\n"), "1;32"),
                style.paint(&"─".repeat(width.saturating_sub(1)), "2")
            )?;
        }
        for e in &errors {
            let code_color = if e.code.starts_with('E') { "31" } else { "33" };
            let line = format_fields(
                &config.linter_output_format,
                &[
                    ("filename", filename.clone()),
                    ("line", style.paint(&e.line.to_string(), "34")),
                    (
                        "end",
                        style.paint(&e.end.map(|p| p.to_string()).unwrap_or_default(), "34"),
                    ),
                    ("code", style.paint(&e.code, code_color)),
                    ("message", e.message.clone()),
                    (
                        "match",
                        style.paint(&squash_whitespace(&e.match_text), "34"),
                    ),
                ],
            );
            writeln!(out, "{line}")?;
        }
        total += errors.len();
    }

    if config.statistics {
        print_statistics(config, results, out, &style)?;
    }

    if print_blanks {
        writeln!(out)?;
    }
    if !config.quiet {
        let files = if file_count == 1 {
            "1 file".to_string()
        } else {
            format!("{file_count} files")
        };
        let noun = if total == 1 { "error" } else { "errors" };
        let msg = format!("Linted {files}, found {total} {noun}.");
        writeln!(
            out,
            "{}",
            style.paint(&msg, if total > 0 { "1;31" } else { "34" })
        )?;
    }
    if print_blanks {
        writeln!(out)?;
    }
    Ok(total)
}

fn print_statistics(
    config: &Config,
    results: &BTreeMap<String, Vec<LintError>>,
    out: &mut impl Write,
    style: &Style,
) -> std::io::Result<()> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for errors in results.values() {
        for e in errors {
            *counts.entry(e.code.as_str()).or_default() += 1;
        }
    }
    let width = terminal_width();
    writeln!(out)?;
    writeln!(
        out,
        "{}\n{}",
        style.paint("Statistics", "1;32"),
        style.paint(&"─".repeat(width), "2")
    )?;
    if counts.is_empty() {
        return Ok(());
    }
    let code_width = counts.keys().map(|c| c.len()).max().unwrap_or(0);
    let count_width = counts
        .values()
        .max()
        .map(|n| n.to_string().len())
        .unwrap_or(1);
    for (code, count) in counts {
        let message = config
            .linter_rules
            .iter()
            .find(|r| r.name == code)
            .map(|r| r.message.as_str())
            .unwrap_or("");
        let line = format!(
            "{}{} {message}",
            style.paint(&format!("{code:<code_width$}"), "33"),
            style.paint(&format!(" {count:<count_width$}"), "34"),
        );
        writeln!(out, "{}", line.trim_end())?;
    }
    Ok(())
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
    fn python_format() {
        let s = format_fields(
            "{code}:{line} {{x}}",
            &[("code", "H001".into()), ("line", "1:2".into())],
        );
        assert_eq!(s, "H001:1:2 {x}");
    }
}
