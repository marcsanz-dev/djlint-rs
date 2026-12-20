//! T027: Unclosed string found in template syntax. Port of `djlint/rules/T027.py`.
//!
//! The scans read the document byte by byte. Every delimiter and quote they
//! look for is ASCII, and the bytes of a multi-byte character never equal an
//! ASCII byte, so stepping over a character one byte at a time reads it as
//! Python does reading it whole.

pub const PORTED: bool = true;

use crate::engine::{Doc, LintError};
use crate::patterns::Rule;
use crate::re::{Caps, Re, Span};

/// Reads the groups of matches with one set of capture locations, reused
/// from match to match. `Re::captures_at` builds new ones per call, and each
/// set reserves its own JIT stack, which costs far more than the match in a
/// loop over every tag of a document. Used by the rules of this group.
pub(crate) struct CapsReader<'r> {
    re: &'r Re,
    locs: pcre2::bytes::CaptureLocations,
}

impl<'r> CapsReader<'r> {
    pub(crate) fn new(re: &'r Re) -> CapsReader<'r> {
        CapsReader {
            re,
            locs: re.raw().capture_locations(),
        }
    }

    /// `pattern.search(text, pos)` with all groups.
    pub(crate) fn captures_at(&mut self, text: &str, start: usize) -> Option<Caps> {
        self.re
            .raw()
            .captures_read_at(&mut self.locs, text.as_bytes(), start)
            .ok()
            .flatten()?;
        let spans = (0..self.locs.len())
            .map(|i| self.locs.get(i).map(|(s, e)| Span { start: s, end: e }))
            .collect();
        Some(Caps { spans })
    }

    /// `pattern.match(text)` with all groups.
    pub(crate) fn match_start(&mut self, text: &str) -> Option<Caps> {
        // a failed search costs no capture read; only a match at 0 is read
        self.re.match_start(text)?;
        self.captures_at(text, 0).filter(|c| c.whole().start == 0)
    }

    /// `pattern.finditer(text)` with all groups, as `Re::captures_all`.
    pub(crate) fn captures_all(&mut self, text: &str) -> Vec<Caps> {
        let mut out = Vec::new();
        let mut last_end = 0;
        let mut last_match: Option<usize> = None;
        while last_end <= text.len() {
            let Some(c) = self.captures_at(text, last_end) else {
                break;
            };
            let whole = c.whole();
            if whole.start == whole.end {
                last_end =
                    whole.end + crate::text::char_at(text, whole.end).map_or(1, char::len_utf8);
                if Some(whole.end) == last_match {
                    continue;
                }
            } else {
                last_end = whole.end;
            }
            last_match = Some(whole.end);
            out.push(c);
        }
        out
    }
}

/// Handlebars raw blocks open with "{{{{", the longest brace run of any
/// template language.
const LONGEST_BRACE_RUN: usize = 4;

/// `html.startswith(s, pos)` on bytes.
#[inline]
pub(crate) fn starts_at(html: &[u8], pos: usize, s: &[u8]) -> bool {
    html.len() >= pos + s.len() && &html[pos..pos + s.len()] == s
}

/// `html.find(s, start)` on bytes, or -1.
pub(crate) fn find_from(html: &str, s: &str, start: usize) -> isize {
    if start > html.len() {
        return -1;
    }
    match memfind(&html.as_bytes()[start..], s.as_bytes()) {
        Some(i) => (i + start) as isize,
        None => -1,
    }
}

fn memfind(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

fn starts_with_opener(html: &[u8], pos: usize) -> bool {
    starts_at(html, pos, b"{{") || starts_at(html, pos, b"{%")
}

fn is_comment_tag(html: &str, start: usize) -> bool {
    let b = html.as_bytes();
    let mut pos = start + 2;
    if pos < b.len() && b[pos] == b'-' {
        pos += 1;
    }
    while let Some(c) = crate::text::char_at(html, pos) {
        if !crate::text::py_isspace(c) {
            break;
        }
        pos += c.len_utf8();
    }
    starts_at(b, pos, b"!") || starts_at(b, pos, b"/*")
}

/// `_close_past_strings`: the index of the closing delimiter, skipping over
/// quoted strings. `Some(-1)` when a string runs to the end of the file,
/// `None` when another tag opens first and no delimiter was seen.
pub(crate) fn close_past_strings(html: &str, start: usize, close: &str) -> Option<isize> {
    let b = html.as_bytes();
    let close = close.as_bytes();
    let mut quote = 0u8;
    let mut depth: i64 = 0;
    let mut first_close: Option<usize> = None;
    let mut pos = start + 2;
    while pos < start + LONGEST_BRACE_RUN && starts_at(b, pos, b"{") {
        pos += 1;
    }
    let length = b.len();
    while pos < length {
        let ch = b[pos];
        if quote != 0 {
            if ch == b'\\' {
                pos += 2;
                continue;
            }
            if ch == quote {
                quote = 0;
            }
        } else if ch == b'\'' || ch == b'"' {
            quote = ch;
        } else if starts_at(b, pos, close) {
            if depth == 0 {
                return Some(pos as isize);
            }
            if first_close.is_none() {
                first_close = Some(pos);
            }
            if ch == b'}' {
                depth -= 1;
            }
        } else if starts_with_opener(b, pos) {
            return first_close.map(|x| x as isize);
        } else if ch == b'{' {
            depth += 1;
        } else if ch == b'}' && depth != 0 {
            depth -= 1;
        }
        pos += 1;
    }
    Some(first_close.map_or(-1, |x| x as isize))
}

/// `_iter_template_tags`: the span of every `{{ }}` and `{% %}` tag.
fn iter_template_tags(html: &str) -> Vec<Span> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    let mut block_start = find_from(html, "{%", 0);
    let mut variable_start = find_from(html, "{{", 0);
    loop {
        if 0 <= block_start && (block_start as usize) < pos {
            block_start = find_from(html, "{%", pos);
        }
        if 0 <= variable_start && (variable_start as usize) < pos {
            variable_start = find_from(html, "{{", pos);
        }
        if block_start == -1 && variable_start == -1 {
            break;
        }
        let (start, close) =
            if variable_start != -1 && (block_start == -1 || variable_start < block_start) {
                (variable_start as usize, "}}")
            } else {
                (block_start as usize, "%}")
            };
        let mut end = close_past_strings(html, start, close);
        if end == Some(-1) {
            end = Some(find_from(html, close, start + 2));
        }
        let end = match end {
            None | Some(-1) => {
                pos = start + 2;
                continue;
            }
            Some(e) => e as usize + 2,
        };
        if close == "%}" || !is_comment_tag(html, start) {
            out.push(Span { start, end });
        }
        pos = end;
    }
    out
}

fn has_unclosed_string(html: &[u8], start: usize, end: usize) -> bool {
    let mut quote = 0u8;
    let mut pos = start + 2;
    let end = end - 2;
    while pos < end {
        let ch = html[pos];
        if quote != 0 {
            if ch == b'\\' {
                pos += 2;
                continue;
            }
            if ch == quote {
                quote = 0;
            }
        } else if ch == b'\'' || ch == b'"' {
            quote = ch;
        }
        pos += 1;
    }
    quote != 0
}

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let html = doc.html;
    let mut errors = Vec::new();
    for m in iter_template_tags(html) {
        if !has_unclosed_string(html.as_bytes(), m.start, m.end) {
            continue;
        }
        if doc.is_ignored(m, &rule.name) {
            continue;
        }
        errors.push(doc.error(rule, m, doc.match_text(m)));
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spans(html: &str) -> Vec<(usize, usize)> {
        iter_template_tags(html)
            .into_iter()
            .map(|s| (s.start, s.end))
            .collect()
    }

    #[test]
    fn nested_braces_close_last() {
        let html = r#"{{ f({"a": {"b": 1}}) }}"#;
        assert_eq!(spans(html), vec![(0, html.len())]);
    }

    #[test]
    fn unterminated_string_falls_back_to_first_close() {
        let html = "{{ 'abc }} x";
        assert_eq!(close_past_strings(html, 0, "}}"), Some(-1));
        assert_eq!(spans(html), vec![(0, 10)]);
        assert!(has_unclosed_string(html.as_bytes(), 0, 10));
    }

    #[test]
    fn reopened_tag_is_skipped() {
        assert_eq!(close_past_strings("{{ a {{ b }}", 0, "}}"), None);
    }

    #[test]
    fn comment_tags_are_skipped() {
        assert!(spans("{{!-- 'x --}}").is_empty());
        assert!(spans("{{- /* 'x */}}").is_empty());
    }

    #[test]
    fn escaped_multibyte_character() {
        let html = "{{ 'a\\é' }}";
        assert!(!has_unclosed_string(html.as_bytes(), 0, html.len()));
    }
}

/// Lint a document with one rule turned on, for the unit tests of the
/// rules in this group: (start, end, match) of each finding.
#[cfg(test)]
pub(crate) fn lint_rule(html: &str, profile: &str, code: &str) -> Vec<(String, String, String)> {
    let cli = crate::config::CliOptions {
        profile: Some(profile.to_string()),
        include: Some(code.to_string()),
        ..Default::default()
    };
    let config =
        crate::config::Config::load(&std::env::temp_dir().join("x.html"), &cli).expect("config");
    crate::engine::lint(html, "x.html", &config)
        .into_iter()
        .filter(|e| e.code == code)
        .map(|e| {
            (
                e.line.to_string(),
                e.end.map(|p| p.to_string()).unwrap_or_default(),
                e.match_text,
            )
        })
        .collect()
}
