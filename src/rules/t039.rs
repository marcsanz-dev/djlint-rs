//! T039: Unclosed template tag found. Port of `djlint/rules/T039.py`.
//!
//! Like T027, the scan reads bytes: everything it looks for is ASCII.

pub const PORTED: bool = true;

use super::t027::{find_from, starts_at};
use crate::engine::{Doc, LintError};
use crate::patterns::Rule;
use crate::re::Span;

/// `TagScan`: how far a template tag reads, each position -1 where it has
/// none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TagScan {
    /// past the closing delimiter
    pub end: isize,
    /// past a `}%` typo, which is T034's
    pub typo_end: isize,
    /// past a closing delimiter that only an unterminated string holds
    pub quoted_end: isize,
    /// where the read stopped
    pub stop: usize,
}

/// `scan_tag`: read a tag from past its opener up to its closing delimiter.
pub(crate) fn scan_tag(html: &str, mut scan: usize, close: &str) -> TagScan {
    let b = html.as_bytes();
    let close_b = close.as_bytes();
    let block = close == "%}";
    let length = b.len();
    let mut quote = 0u8;
    let mut end: isize = -1;
    let mut quoted_end: isize = -1;
    let mut typo_end: isize = -1;
    let mut depth: i64 = 0;
    while scan < length {
        let ch = b[scan];
        if quote != 0 {
            if ch == b'\\' {
                scan += 2;
                continue;
            }
            if ch == quote {
                quote = 0;
            } else if quoted_end == -1 && starts_at(b, scan, close_b) {
                quoted_end = (scan + 2) as isize;
            }
        } else if ch == b'\'' || ch == b'"' {
            quote = ch;
        } else if starts_at(b, scan, close_b) {
            end = (scan + 2) as isize;
            break;
        } else if block && starts_at(b, scan, b"}%") {
            typo_end = (scan + 2) as isize;
            break;
        } else if block && ch == b'{' && !(starts_at(b, scan, b"{%") || starts_at(b, scan, b"{{")) {
            depth += 1;
        } else if block && ch == b'}' && depth != 0 {
            depth -= 1;
        } else if starts_at(b, scan, b"{%")
            || starts_at(b, scan, b"{{")
            || (block && starts_at(b, scan, b"}}"))
        {
            break;
        }
        scan += 1;
    }
    TagScan {
        end,
        typo_end,
        quoted_end,
        stop: scan,
    }
}

/// `_iter_unclosed_tags`: template tags that never reach their closing
/// delimiter.
fn iter_unclosed_tags(html: &str) -> Vec<Span> {
    let b = html.as_bytes();
    let length = b.len();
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
            return out;
        }
        let (start, close) =
            if variable_start != -1 && (block_start == -1 || variable_start < block_start) {
                (variable_start as usize, "}}")
            } else {
                (block_start as usize, "%}")
            };

        let scan = start + 2;
        if close == "}}" {
            if starts_at(b, start, b"{{{{") {
                let raw_end = find_from(html, "}}}}", start + 4);
                pos = if raw_end == -1 {
                    start + 4
                } else {
                    raw_end as usize + 4
                };
                continue;
            }
            let content_start = if starts_at(b, scan, b"-") {
                scan + 1
            } else {
                scan
            };
            if starts_at(b, content_start, b"!--") {
                let comment_end = find_from(html, "--}}", content_start + 3);
                pos = if comment_end == -1 {
                    start + 2
                } else {
                    comment_end as usize + 4
                };
                continue;
            }
            if starts_at(b, content_start, b"!") || starts_at(b, content_start, b"/*") {
                let comment_end = find_from(html, "}}", content_start + 1);
                pos = if comment_end == -1 {
                    start + 2
                } else {
                    comment_end as usize + 2
                };
                continue;
            }
        }

        let s = scan_tag(html, scan, close);
        if s.end != -1 {
            pos = s.end as usize;
        } else if s.typo_end != -1 {
            pos = s.typo_end as usize;
        } else if s.quoted_end != -1 {
            pos = s.quoted_end as usize;
        } else {
            out.push(Span {
                start,
                end: (s.stop + 2).min(length),
            });
            pos = start + 2;
        }
    }
}

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let mut errors = Vec::new();
    for m in iter_unclosed_tags(doc.html) {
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
        iter_unclosed_tags(html)
            .into_iter()
            .map(|s| (s.start, s.end))
            .collect()
    }

    #[test]
    fn closed_tags() {
        assert!(spans(r#"{% set a = {"x": {"y": 1}} %}{{ a }}"#).is_empty());
        assert!(spans("{{{{raw}}}} {{ x }} {{{{/raw}}}}").is_empty());
        assert!(spans("{% if x }% y").is_empty());
        assert!(spans("{{ 'a }} b").is_empty());
    }

    #[test]
    fn unclosed_stops_at_next_opener() {
        assert_eq!(spans("{% if x {{ y }}"), vec![(0, 10)]);
        assert_eq!(spans("{{ x"), vec![(0, 4)]);
    }

    #[test]
    fn stray_variable_close_stops_a_block_tag() {
        let s = scan_tag("{% if x }} y", 2, "%}");
        assert_eq!(s.end, -1);
        assert_eq!(s.stop, 8);
    }
}
