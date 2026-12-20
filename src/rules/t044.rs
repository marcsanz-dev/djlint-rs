//! T044: Statement keyword written inside an output tag. Port of
//! `djlint/rules/T044.py`.
//!
//! `{{ if x }}`, `{{ url 'home' }}` and `{{ endif }}` are statements in the
//! wrong delimiters. Raw and verbatim bodies (named ones included) and the
//! quoted arguments of block tags are left alone.

use crate::engine::{Doc, LintError};
use crate::patterns::{Rule, module_re};
use crate::re::Span;

pub const PORTED: bool = true;

/// Where a `{% raw %}` or `{% verbatim %}` block holds the document.
fn raw_block_spans(html: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut open: Option<(usize, String)> = None;
    for c in super::t043::captures_all(module_re("T044", "_RAW_TAG_PATTERN"), html) {
        let name = c.text(html, 2).unwrap_or("").to_lowercase();
        let is_end = c.text(html, 1).is_some_and(|s| !s.is_empty());
        match &open {
            None => {
                if !is_end {
                    open = Some((c.whole().start, name));
                }
            }
            Some((start, open_name)) => {
                if is_end && name == *open_name {
                    spans.push((*start, c.whole().end));
                    open = None;
                }
            }
        }
    }
    spans
}

/// Where a block tag holds a quoted string.
fn quoted_argument_spans(html: &str) -> Vec<(usize, usize)> {
    let quoted = module_re("T044", "_QUOTED_PATTERN");
    let mut spans = Vec::new();
    for tag in module_re("T044", "_BLOCK_TAG_PATTERN").find_iter(html) {
        for q in quoted.find_iter(&html[tag.start..tag.end]) {
            spans.push((tag.start + q.start, tag.start + q.end));
        }
    }
    spans
}

/// Whether one of the sorted, non overlapping spans holds the match.
fn covered_by(spans: &[(usize, usize)], m: Span) -> bool {
    let index = spans.partition_point(|&(s, _)| s <= m.start);
    if index == 0 {
        return false;
    }
    let (s, e) = spans[index - 1];
    s <= m.start && m.end <= e
}

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let html = doc.html;
    let mut matches: Vec<Span> = module_re("T044", "_STATEMENT_PATTERN")
        .find_iter(html)
        .chain(module_re("T044", "_KEYWORD_ONLY_PATTERN").find_iter(html))
        .collect();
    if matches.is_empty() {
        return Vec::new();
    }
    matches.sort_by_key(|m| m.start);
    let raw_blocks = raw_block_spans(html);
    let quoted_arguments = quoted_argument_spans(html);
    let mut errors = Vec::new();
    for m in matches {
        if !covered_by(&raw_blocks, m)
            && !covered_by(&quoted_arguments, m)
            && !doc.is_ignored(m, &rule.name)
        {
            errors.push(doc.error(rule, m, doc.match_text(m)));
        }
    }
    errors
}

#[cfg(test)]
mod tests {
    fn lint(html: &str) -> Vec<String> {
        super::super::h025::lint_with("T044", "django", html)
    }

    #[test]
    fn statements_in_output_tags() {
        assert_eq!(lint("{{ if x }}{{ endif }}").len(), 2);
        assert!(lint("{{ url }}{{ url ~ \"/x\" }}").is_empty());
        assert!(lint("{% verbatim vue %}{{ if x }}{% endverbatim vue %}").is_empty());
        assert!(lint("{% trans \"Write {{ if x }} instead\" %}").is_empty());
    }
}
