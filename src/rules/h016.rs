//! H016: Missing title tag in html. Port of `djlint/rules/H016.py`.
//!
//! Reported is the opening html tag of every document holding no title. A
//! title inside an svg names the graphic, so it does not count.

use crate::engine::{Doc, LintError};
use crate::patterns::Rule;
use crate::re::Span;
use crate::tokenizer::TagToken;

pub const PORTED: bool = true;

fn documents_without_a_title<'t>(html: &str, tokens: &'t [TagToken]) -> Vec<&'t TagToken> {
    let mut missing = Vec::new();
    let mut open_html: Option<&TagToken> = None;
    let mut has_title = false;
    let mut svg_depth: usize = 0;
    for token in tokens {
        let name = token.name(html).to_lowercase();
        if name == "svg" {
            if token.closing {
                svg_depth = svg_depth.saturating_sub(1);
            } else if !token.self_closing {
                svg_depth += 1;
            }
            continue;
        }
        if name == "html" {
            if token.closing {
                if let (Some(open), false) = (open_html, has_title) {
                    missing.push(open);
                }
                open_html = None;
            } else {
                open_html = Some(token);
            }
            has_title = false;
            continue;
        }
        if name == "title" && !token.closing && svg_depth == 0 {
            has_title = true;
        }
    }
    missing
}

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let mut errors = Vec::new();
    for token in documents_without_a_title(doc.html, doc.markup_tags()) {
        let m = Span {
            start: token.start,
            end: token.end,
        };
        if doc.is_ignored(m, &rule.name) {
            continue;
        }
        errors.push(doc.error(rule, m, doc.match_text(m)));
    }
    errors
}

#[cfg(test)]
mod tests {
    fn lint(html: &str) -> Vec<String> {
        super::super::h025::lint_with("H016", "html", html)
    }

    #[test]
    fn title_in_svg_does_not_count() {
        assert_eq!(lint("<html><svg><title>x</title></svg></html>").len(), 1);
        assert!(lint("<html><head><title>x</title></head></html>").is_empty());
        // a document never closed is not reported
        assert!(lint("<html><body></body>").is_empty());
    }
}
