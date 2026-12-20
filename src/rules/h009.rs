//! H009: Tag names should be lowercase. Port of `djlint/rules/H009.py`.
//!
//! The elements reported are the ones the formatter lowercases; an element
//! it does not know, such as the svg `clipPath`, is left alone.

use crate::engine::{Doc, LintError};
use crate::patterns::{Rule, const_set};
use crate::re::Span;
use crate::text::take_chars;

pub const PORTED: bool = true;

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let html = doc.html;
    let names = const_set("HTML_TAG_NAMES");
    let mut errors = Vec::new();
    for token in doc.markup_tags() {
        let name = token.name(html);
        let lower = name.to_lowercase();
        if name == lower || !names.contains(&lower) {
            continue;
        }
        let m = Span {
            start: token.start,
            end: token.end,
        };
        if doc.is_ignored(m, &rule.name) {
            continue;
        }
        let text = format!("{}{}", if token.closing { "/" } else { "" }, name);
        errors.push(LintError {
            code: rule.name.clone(),
            line: doc.pos(token.start + 1),
            end: None,
            match_text: take_chars(&text, 20).to_string(),
            message: rule.message.clone(),
        });
    }
    errors
}

#[cfg(test)]
mod tests {
    fn lint(html: &str) -> Vec<String> {
        super::super::h025::lint_with("H009", "html", html)
    }

    #[test]
    fn uppercase_known_tags() {
        let out = lint("<DIV></Div><clipPath></clipPath>");
        assert_eq!(out.len(), 2);
        assert!(out[0].starts_with("1:1 1:4 DIV"));
        assert!(out[1].contains("/Div"));
    }
}
