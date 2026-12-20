//! H047: aria-hidden on a focusable element. Port of `djlint/rules/H047.py`.
//!
//! Only the element's own focusability is judged, which is the part a
//! template says for certain.

use std::collections::HashMap;

use crate::engine::{Doc, LintError};
use crate::patterns::{Rule, module_re, module_set};
use crate::re::{Re, Span};
use crate::tokenizer::TagToken;

pub const PORTED: bool = true;

/// `pattern.search(text, pos, endpos)`: the text ends at `endpos`, while a
/// lookbehind still sees what comes before `pos`.
fn search_bounded(re: &Re, text: &str, pos: usize, endpos: usize) -> Option<Span> {
    re.find_at(&text[..endpos], pos)
}

/// Python's `str.isdigit` (non-empty, every character a digit).
fn is_digits(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_digit() || (!c.is_ascii() && c.is_numeric()))
}

/// `_attributes`: the tag's attribute names, lowercased, with their
/// unquoted values.
fn attributes(doc: &Doc, token: &TagToken) -> HashMap<String, String> {
    let group = &doc.html[token.name_end..token.attributes_end];
    let mut found = HashMap::new();
    for caps in super::h054::attribute_captures(&doc.config.profile, group) {
        let Some(name) = caps.text(group, 1).filter(|n| !n.is_empty()) else {
            continue;
        };
        let value = caps.text(group, 2).unwrap_or("");
        let value = crate::text::py_strip(value.trim_matches(['"', '\'']));
        found.insert(name.to_lowercase(), value.to_string());
    }
    found
}

/// `_is_focusable`: whether the element takes focus by itself.
fn is_focusable(name: &str, attributes: &HashMap<String, String>) -> bool {
    if let Some(tabindex) = attributes.get("tabindex") {
        if is_digits(tabindex.trim_start_matches('+')) {
            return true;
        }
        if let Some(rest) = tabindex.strip_prefix('-') {
            if is_digits(rest) {
                return false;
            }
        }
    }

    if attributes.contains_key("disabled") {
        return false;
    }
    if module_set("H047", "_ALWAYS_FOCUSABLE").contains(name) {
        return true;
    }
    if module_set("H047", "_FOCUSABLE_WITH_HREF").contains(name) {
        return attributes.contains_key("href");
    }
    if name == "input" {
        return attributes.get("type").map(|t| t.to_lowercase()).as_deref() != Some("hidden");
    }
    if module_set("H047", "_FOCUSABLE_WITH_CONTROLS").contains(name) {
        return attributes.contains_key("controls");
    }
    attributes
        .get("contenteditable")
        .is_some_and(|e| e.to_lowercase() != "false")
}

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let html = doc.html;
    let aria_hidden = module_re("H047", "_ARIA_HIDDEN_PATTERN");
    let mut errors = Vec::new();

    for token in doc.markup_tags() {
        if token.closing || token.declaration {
            continue;
        }

        if search_bounded(aria_hidden, html, token.name_end, token.attributes_end).is_none() {
            continue;
        }

        let attributes = attributes(doc, token);
        if attributes
            .get("aria-hidden")
            .map(|v| v.to_lowercase())
            .as_deref()
            != Some("true")
        {
            continue;
        }

        if !is_focusable(&token.name(html).to_lowercase(), &attributes) {
            continue;
        }

        let span = Span {
            start: token.start,
            end: token.end,
        };
        if doc.is_ignored(span, &rule.name) {
            continue;
        }

        errors.push(doc.error(rule, span, doc.match_text(span)));
    }

    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attrs(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn tabindex_decides() {
        assert!(is_focusable("div", &attrs(&[("tabindex", "+0")])));
        assert!(!is_focusable("button", &attrs(&[("tabindex", "-1")])));
        // a template-written tabindex says nothing either way
        assert!(is_focusable("button", &attrs(&[("tabindex", "{{ t }}")])));
        assert!(!is_focusable("input", &attrs(&[("type", "HIDDEN")])));
        assert!(is_focusable("div", &attrs(&[("contenteditable", "")])));
    }
}
