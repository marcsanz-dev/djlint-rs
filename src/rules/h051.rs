//! H051: Role ARIA does not define. Port of `djlint/rules/H051.py`.
//!
//! A value holding template syntax is unknowable and is left alone, and so
//! is a binding written by a framework, as in `:role` or `[attr.role]`.

use std::sync::LazyLock;

use crate::engine::{Doc, LintError};
use crate::patterns::{Rule, const_set, module_re};
use crate::re::{Re, Span};
use crate::text::take_chars;

pub const PORTED: bool = true;

/// `_ROLE_ATTRIBUTE_PATTERN.match(html, pos, endpos)` needs a match that
/// starts exactly at `pos`. Searching and checking the start would retry
/// from every later offset when the match fails there, which is quadratic,
/// so the exported pattern is compiled once more behind `\G`, which PCRE2
/// reads as anchored at the starting offset.
static ROLE_ATTRIBUTE_ANCHORED: LazyLock<Re> = LazyLock::new(|| {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../data/djlint_patterns.json")).expect("djLint data");
    let raw = &data["rule_modules"]["H051"]["patterns"]["_ROLE_ATTRIBUTE_PATTERN"];
    let pattern = raw["pattern"].as_str().expect("H051 pattern string");
    let flags = raw["flags"].as_u64().expect("H051 pattern flags") as u32;
    // a newline would end a trailing comment, but only in verbose mode
    let close = if flags & crate::re::flags::X != 0 {
        "\n)"
    } else {
        ")"
    };
    Re::new(&format!("\\G(?:{pattern}{close}"), flags).expect("anchored H051 pattern compiles")
});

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

        let Some(caps) = ROLE_ATTRIBUTE_ANCHORED.captures_at(bounded, token.name_end) else {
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
        assert!(ROLE_ATTRIBUTE_ANCHORED.captures_at(text, 4).is_none());
        let text = r#"<div class="a" role="buton">"#;
        let caps = ROLE_ATTRIBUTE_ANCHORED.captures_at(text, 4).unwrap();
        assert_eq!(caps.text(text, 2), Some("buton"));
    }
}
