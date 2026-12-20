//! H051: Role ARIA does not define. Port of `djlint/rules/H051.py`.
//!
//! A value holding template syntax is unknowable and is left alone, and so
//! is a binding written by a framework, as in `:role` or `[attr.role]`.

use crate::engine::{Doc, LintError};
use crate::patterns::{Rule, const_set, module_re};
use crate::re::Span;
use crate::text::take_chars;

pub const PORTED: bool = true;

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let html = doc.html;
    let role = module_re("H051", "_ROLE_PATTERN");
    let template = module_re("H051", "_TEMPLATE_PATTERN");
    let known = const_set("HTML_ARIA_ROLE_NAMES");
    let mut errors = Vec::new();

    for token in doc.markup_tags() {
        if token.closing || token.declaration {
            continue;
        }

        let bounded = &html[..token.attributes_end];
        if role.find_at(bounded, token.name_end).is_none() {
            continue;
        }

        // `_ROLE_ATTRIBUTE_PATTERN.match(html, name_end, attributes_end)`
        let Some(caps) = module_re("H051", "_ROLE_ATTRIBUTE_PATTERN").match_at(
            html,
            token.name_end,
            token.attributes_end,
        ) else {
            continue;
        };
        if caps.whole().start != token.name_end {
            continue;
        }

        let Some(value) = [2, 3, 4].iter().find_map(|&g| caps.text(html, g)) else {
            continue;
        };
        if template.is_match(value) {
            continue;
        }

        let Some(unknown) = value
            .split(crate::text::py_isspace)
            .filter(|w| !w.is_empty())
            .find(|w| !known.contains(&w.to_lowercase()))
        else {
            continue;
        };

        let span = Span {
            start: token.start,
            end: token.end,
        };
        if doc.is_ignored(span, &rule.name) {
            continue;
        }

        let name = caps.get(1).expect("role group");
        errors.push(LintError {
            code: rule.name.clone(),
            line: doc.pos(name.start),
            end: Some(doc.pos(caps.whole().end)),
            match_text: take_chars(unknown, 20).to_string(),
            message: rule.message.clone(),
        });
    }

    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchored_pattern_starts_at_the_offset() {
        let text = r#"<div title="role=x" class="a">"#;
        // from the attribute area, the role= inside the title is a value
        let anchored = module_re("H051", "_ROLE_ATTRIBUTE_PATTERN");
        assert!(anchored.match_at(text, 4, text.len()).is_none());
        let text = r#"<div class="a" role="buton">"#;
        let caps = anchored.match_at(text, 4, text.len()).unwrap();
        assert_eq!(caps.text(text, 2), Some("buton"));
    }
}
