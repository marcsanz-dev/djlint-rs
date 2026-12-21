//! `.editorconfig` support, as djLint's `settings.py` reads it.
//!
//! djLint takes two properties from `.editorconfig`, `indent_size` and
//! `max_line_length`, and only where neither the command line nor the
//! configuration sets them. Each file gets the values of the sections that
//! match its own path, the nearest `.editorconfig` winning.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::gitignore::push_literal;
use crate::re::Re;

/// `_closing_bracket`: the index of the `]` closing the `[` at `start`.
fn closing_bracket(glob: &[char], start: usize) -> Option<usize> {
    let mut i = start + 1;
    while i < glob.len() {
        if glob[i] == '\\' {
            i += 2;
            continue;
        }
        if glob[i] == ']' && i > start + 1 {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// `_brace`: the index of the `}` closing the `{` at `start`, and whether
/// a `,` of its own makes it a list of alternatives.
fn brace(glob: &[char], start: usize) -> (Option<usize>, bool) {
    let mut depth = 0;
    let mut alternatives = false;
    let mut i = start;
    while i < glob.len() {
        let c = glob[i];
        if c == '\\' {
            i += 2;
            continue;
        }
        if c == '['
            && let Some(close) = closing_bracket(glob, i)
        {
            i = close + 1;
            continue;
        }
        if c == '{' {
            depth += 1;
        } else if c == '}' {
            depth -= 1;
            if depth == 0 {
                return (Some(i), alternatives);
            }
        } else if c == ',' && depth == 1 {
            alternatives = true;
        }
        i += 1;
    }
    (None, false)
}

/// `re.escape`, near enough: PCRE2 reads any escaped ASCII punctuation as
/// itself. A `/` stays as it is, as [`Glob::new`] looks for one at the start.
fn escape(text: &[char]) -> String {
    let mut out = String::new();
    for &c in text {
        match c {
            '/' => out.push('/'),
            _ => push_literal(c, &mut out),
        }
    }
    out
}

/// `_character_class`: the regex of a `[...]` class.
fn character_class(body: &[char]) -> String {
    let negated = matches!(body.first(), Some('!' | '^'));
    let mut members = String::from(if negated { "^" } else { "" });
    let mut i = usize::from(negated);
    while i < body.len() {
        if body[i] == '\\' && i + 1 < body.len() {
            members.push_str(&escape(&body[i + 1..i + 2]));
            i += 2;
            continue;
        }
        if body[i] == '-' {
            members.push('-');
        } else {
            members.push_str(&escape(&body[i..i + 1]));
        }
        i += 1;
    }
    format!("[{members}]")
}

/// A `{low..high}` number range.
fn number_range(span: &[char]) -> Option<(i64, i64)> {
    let text: String = span.iter().collect();
    let (low, high) = text.split_once("..")?;
    let number = |s: &str| -> Option<i64> {
        let digits = s.strip_prefix(['+', '-']).unwrap_or(s);
        if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        s.parse().ok()
    };
    let (a, b) = (number(low)?, number(high)?);
    Some((a.min(b), a.max(b)))
}

/// `_EditorConfigGlob`: a section glob, as the EditorConfig specification
/// reads it.
pub struct Glob {
    pattern: Option<Re>,
    ranges: Vec<(i64, i64)>,
}

impl Glob {
    pub fn new(glob: &str) -> Glob {
        let g: Vec<char> = glob.chars().collect();
        let mut out = String::new();
        let mut ranges = Vec::new();
        let mut braces: Vec<bool> = Vec::new();
        let mut i = 0;
        while i < g.len() {
            let c = g[i];
            if c == '\\' && i + 1 < g.len() {
                out.push_str(&escape(&g[i + 1..i + 2]));
                i += 2;
                continue;
            }
            if c == '*' {
                let starts = |s: &str| g[i..].iter().collect::<String>().starts_with(s);
                if starts("**/") && (i == 0 || g[i - 1] == '/') {
                    out.push_str("(?:.*/)?");
                    i += 3;
                    continue;
                }
                if starts("**") {
                    out.push_str(".*");
                    i += 2;
                    continue;
                }
                out.push_str("[^/]*");
            } else if c == '?' {
                out.push_str("[^/]");
            } else if let Some(close) = (c == '[').then(|| closing_bracket(&g, i)).flatten() {
                let body = &g[i + 1..close];
                out.push_str(&if body.contains(&'/') {
                    escape(&g[i..=close])
                } else {
                    character_class(body)
                });
                i = close + 1;
                continue;
            } else if c == '{' {
                let (close, alternatives) = brace(&g, i);
                let span = close.map_or(&[][..], |close| &g[i + 1..close]);
                if let (Some(close), Some(range)) = (close, number_range(span)) {
                    ranges.push(range);
                    out.push_str("([+-]?(?:0|[1-9][0-9]*))");
                    i = close + 1;
                    continue;
                }
                braces.push(alternatives);
                out.push_str(if alternatives { "(?:" } else { "\\{" });
            } else if c == '}' && !braces.is_empty() {
                out.push_str(if braces.pop() == Some(true) {
                    ")"
                } else {
                    "\\}"
                });
            } else if c == ',' && braces.last() == Some(&true) {
                out.push('|');
            } else {
                out.push_str(&escape(&[c]));
            }
            i += 1;
        }
        let pattern = if glob.contains('/') {
            out.strip_prefix('/').map(str::to_string).unwrap_or(out)
        } else {
            format!("(?:.*/)?{out}")
        };
        Glob {
            // fullmatch; a glob that makes no regex matches nothing
            pattern: Re::new(&format!("\\A(?:{pattern})\\z"), 0).ok(),
            ranges,
        }
    }

    /// Whether the glob takes a path, relative to its `.editorconfig`.
    pub fn matches(&self, path: &str) -> bool {
        let Some(pattern) = &self.pattern else {
            return false;
        };
        let Some(caps) = pattern.captures_at(path, 0) else {
            return false;
        };
        self.ranges.iter().enumerate().all(|(k, &(low, high))| {
            caps.text(path, k + 1)
                .is_none_or(|n| n.parse::<i64>().is_ok_and(|n| low <= n && n <= high))
        })
    }
}

/// `str.splitlines()`: lines end at any of Python's line boundaries.
fn py_splitlines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let boundary = matches!(
            c,
            '\n' | '\r'
                | '\u{b}'
                | '\u{c}'
                | '\u{1c}'
                | '\u{1d}'
                | '\u{1e}'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        );
        if boundary {
            lines.push(&text[start..i]);
            let mut end = i + c.len_utf8();
            if c == '\r' && chars.peek().is_some_and(|&(_, n)| n == '\n') {
                chars.next();
                end += 1;
            }
            start = end;
        }
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// The properties of one section: a value, or `None` for `unset`.
type Section = (Glob, Vec<(&'static str, Option<i64>)>);

/// `_read_editorconfig`: the sections with djLint's properties, and the
/// `root` flag.
fn read_editorconfig(path: &Path) -> std::io::Result<(Vec<Section>, bool)> {
    let bytes = std::fs::read(path)?;
    let text = String::from_utf8_lossy(&bytes).replace('\u{fffd}', "");
    let mut sections: Vec<Section> = Vec::new();
    let mut is_root = false;
    for raw in py_splitlines(&text) {
        let line = crate::text::py_strip(raw);
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') && line.len() >= 2 {
            sections.push((Glob::new(&line[1..line.len() - 1]), Vec::new()));
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = crate::text::py_strip(key).to_lowercase();
        let value = crate::text::py_strip(value);
        if sections.is_empty() && key == "root" {
            is_root = value.to_lowercase() == "true";
        } else if let Some(section) = sections.last_mut() {
            let name = match key.as_str() {
                "indent_size" => "indent_size",
                "max_line_length" => "max_line_length",
                _ => continue,
            };
            let parsed = if !value.is_empty() && value.chars().all(|c| c.is_ascii_digit()) {
                value.parse().ok().map(Some)
            } else if value.to_lowercase() == "unset" {
                Some(None)
            } else {
                None
            };
            if let Some(parsed) = parsed {
                section.1.retain(|(k, _)| *k != name);
                section.1.push((name, parsed));
            }
        }
    }
    Ok((sections, is_root))
}

/// The `.editorconfig` files over a folder, nearest first.
pub type Files = Vec<(PathBuf, Vec<Section>)>;

/// `editorconfig_files`: the search ends at one with `root = true`, and
/// goes no higher than the project root.
pub fn editorconfig_files(folder: &Path, root: &Path) -> Files {
    let folders: Vec<&Path> = folder.ancestors().collect();
    let root_buf;
    let root = if folders.contains(&root) {
        root
    } else {
        // A file outside the project of the run searches up to its own
        // project's root.
        root_buf = super::files::find_project_root(folder);
        &root_buf
    };
    let last = folders
        .iter()
        .position(|f| *f == root)
        .unwrap_or(folders.len() - 1);
    let mut found = Vec::new();
    for directory in &folders[..=last] {
        let path = directory.join(".editorconfig");
        if path.is_file() {
            let Ok((sections, is_root)) = read_editorconfig(&path) else {
                continue;
            };
            found.push((directory.to_path_buf(), sections));
            if is_root {
                break;
            }
        }
    }
    found
}

/// `editorconfig_for`: indent_size and max_line_length for a file. The
/// nearest file wins, the ones above fill in what it leaves out, and in one
/// file a later section wins over an earlier one.
pub fn editorconfig_for(file: &Path, files: &Files) -> HashMap<&'static str, i64> {
    let mut result: Vec<(&'static str, Option<i64>)> = Vec::new();
    for (directory, sections) in files {
        let Ok(relative) = file.strip_prefix(directory) else {
            continue;
        };
        let relative = relative.to_string_lossy().replace('\\', "/");
        let mut own: Vec<(&'static str, Option<i64>)> = Vec::new();
        for (glob, values) in sections {
            if glob.matches(&relative) {
                for &(k, v) in values {
                    own.retain(|(o, _)| *o != k);
                    own.push((k, v));
                }
            }
        }
        // {**own, **result}: what a nearer file set stays
        for (k, v) in own {
            if !result.iter().any(|(r, _)| *r == k) {
                result.push((k, v));
            }
        }
    }
    result
        .into_iter()
        .filter_map(|(k, v)| v.map(|v| (k, v)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_follow_the_specification() {
        assert!(Glob::new("*.html").matches("a/b.html"));
        assert!(!Glob::new("*.html").matches("a/b.htm"));
        assert!(Glob::new("pages/**/*.html").matches("pages/index.html"));
        assert!(Glob::new("pages/**/*.html").matches("pages/x/y/index.html"));
        assert!(Glob::new("{a,b}.html").matches("b.html"));
        assert!(Glob::new("[!x]*.html").matches("a.html"));
        assert!(!Glob::new("[!x]*.html").matches("x.html"));
        assert!(Glob::new("file{1..5}.html").matches("file3.html"));
        assert!(!Glob::new("file{1..5}.html").matches("file7.html"));
        assert!(!Glob::new("file{1..5}.html").matches("file03.html"));
        assert!(Glob::new("{literal}.html").matches("{literal}.html"));
        // from the folder of the `.editorconfig`
        assert!(Glob::new("/s/*.html").matches("s/a.html"));
        assert!(!Glob::new("/*.html").matches("s/a.html"));
    }
}
