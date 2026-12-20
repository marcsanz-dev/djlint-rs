//! H048: aria attribute the specification does not define. Port of
//! `djlint/rules/H048.py`.
//!
//! Only a plain `aria-` name is judged, so a binding written by a
//! framework, as in `:aria-label` or `[attr.aria-label]`, is left alone.

use crate::engine::{Doc, LintError};
use crate::patterns::{Rule, const_set, module_re};
use crate::re::Span;
use crate::text::take_chars;

pub const PORTED: bool = true;

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let html = doc.html;
    let aria_name = module_re("H048", "_ARIA_NAME_PATTERN");
    let known = const_set("HTML_ARIA_ATTRIBUTE_NAMES");
    let mut errors = Vec::new();

    for token in doc.markup_tags() {
        if token.closing || token.declaration {
            continue;
        }

        // _ARIA_NAME_PATTERN.search(html, name_end, attributes_end)
        if aria_name
            .find_at(&html[..token.attributes_end], token.name_end)
            .is_none()
        {
            continue;
        }

        let group = &html[token.name_end..token.attributes_end];
        let mut ignored: Option<bool> = None;
        for caps in super::h054::attribute_captures(&doc.config.profile, group) {
            let Some(name_span) = caps.get(1).filter(|s| s.start < s.end) else {
                continue;
            };
            let name = &group[name_span.start..name_span.end];
            let lowered = name.to_lowercase();
            if !lowered.starts_with("aria-") || known.contains(&lowered) {
                continue;
            }

            let is_ignored = *ignored.get_or_insert_with(|| {
                doc.is_ignored(
                    Span {
                        start: token.start,
                        end: token.end,
                    },
                    &rule.name,
                )
            });
            if is_ignored {
                break;
            }

            errors.push(LintError {
                code: rule.name.clone(),
                line: doc.pos(token.name_end + name_span.start),
                end: Some(doc.pos(token.name_end + name_span.end)),
                match_text: take_chars(name, 20).to_string(),
                message: rule.message.clone(),
            });
        }
    }

    errors
}
