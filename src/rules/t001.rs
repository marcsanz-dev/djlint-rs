//! T001: Variables should be wrapped in a whitespace. Port of `djlint/rules/T001.py`.

pub const PORTED: bool = true;

use super::t027::{close_past_strings, find_from};
use crate::engine::{Doc, LintError};
use crate::patterns::Rule;
use crate::re::Span;
use crate::text::{char_at, char_before, py_isspace, py_strip};

const DELIMITERS: [(&str, &str); 2] = [("{{", "}}"), ("{%", "%}")];

fn is_marker(b: u8) -> bool {
    b == b'-' || b == b'+'
}

/// `_iter_tags`: the span of every template tag.
fn iter_tags(html: &str) -> Vec<Span> {
    let length = html.len();
    let mut out = Vec::new();
    let mut pos = 0usize;
    let mut found: [isize; 2] = [
        find_from(html, DELIMITERS[0].0, 0),
        find_from(html, DELIMITERS[1].0, 0),
    ];
    while pos < length {
        for (index, (open, _)) in DELIMITERS.iter().enumerate() {
            if 0 <= found[index] && (found[index] as usize) < pos {
                found[index] = find_from(html, open, pos);
            }
        }
        // min over (start, close) tuples; starts never tie
        let mut best: Option<(usize, &str)> = None;
        for (index, (_, close)) in DELIMITERS.iter().enumerate() {
            if found[index] == -1 {
                continue;
            }
            let start = found[index] as usize;
            if best.is_none_or(|(s, c)| (start, *close) < (s, c)) {
                best = Some((start, close));
            }
        }
        let Some((start, close)) = best else {
            return out;
        };

        match close_past_strings(html, start, close) {
            None | Some(-1) => {
                pos = start + 2;
            }
            Some(close_start) => {
                let end = close_start as usize + 2;
                out.push(Span { start, end });
                pos = end;
            }
        }
    }
    out
}

/// `_is_padded`: whether the tag's contents are separated from both
/// delimiters.
fn is_padded(html: &str, start: usize, end: usize) -> bool {
    let b = html.as_bytes();
    let mut open_end = start + 2;
    if open_end < end && is_marker(b[open_end]) {
        open_end += 1;
    }
    let mut close_start = end - 2;
    if close_start > open_end && is_marker(b[close_start - 1]) {
        close_start -= 1;
    }
    let contents = if close_start > open_end {
        &html[open_end..close_start]
    } else {
        ""
    };
    if py_strip(contents).is_empty() {
        return true;
    }
    let first = char_at(contents, 0).expect("contents are not empty");
    let last = char_before(contents, contents.len())
        .expect("contents are not empty")
        .0;
    py_isspace(first) && py_isspace(last)
}

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let html = doc.html;
    let mut errors = Vec::new();
    for m in iter_tags(html) {
        if is_padded(html, m.start, m.end) {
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

    #[test]
    fn padding() {
        assert!(is_padded("{{ x }}", 0, 7));
        assert!(!is_padded("{{x }}", 0, 6));
        assert!(is_padded("{%- x -%}", 0, 9));
        assert!(!is_padded("{%-x -%}", 0, 8));
        assert!(is_padded("{{-}}", 0, 5));
        assert!(is_padded("{{}}", 0, 4));
    }

    #[test]
    fn delimiter_in_string() {
        let html = "{{ x|default('}}') }}";
        assert_eq!(
            iter_tags(html),
            vec![Span {
                start: 0,
                end: html.len()
            }]
        );
    }
}
