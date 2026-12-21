//! H042: Label `for` attribute matches no id in the file. Port of
//! `djlint/rules/H042.py`.
//!
//! The rule can only report a missing id when the file is the whole story.
//! Anything that can emit an id this file never shows makes it unsound and
//! silences it: `{{ }}` outputs, `{% include %}`/`{% extends %}`, unknown
//! custom tags and ids built by a template tag.

use std::collections::HashSet;

use crate::engine::{Doc, LintError};
use crate::html_unescape::unescape;
use crate::patterns::{Rule, module_re, module_set};
use crate::re::Span;
use crate::tokenizer::{TagToken, tokenize_tags};

pub const PORTED: bool = true;

const TEMPLATE_SYNTAX: [&str; 3] = ["{{", "{%", "{#"];

fn has_template_syntax(value: &str) -> bool {
    TEMPLATE_SYNTAX.iter().any(|m| value.contains(m))
}

/// `_can_check`: whether every template construct is unable to emit an id.
fn can_check(masked: &str) -> bool {
    if masked.contains("{{") {
        return false;
    }
    let tags = module_set("H042", "_TAGS_THAT_CANNOT_RENDER_AN_ID");
    let re = module_re("H042", "_TAG_NAME");
    re.captures_iter(masked, 1)
        .all(|(_, g)| g.is_some_and(|g| tags.contains(&masked[g.start..g.end])))
}

/// `_holds_the_labelled_control`.
fn holds_the_labelled_control(html: &str, tokens: &[TagToken]) -> bool {
    let labelable = module_set("H042", "_LABELABLE_ELEMENTS");
    tokens
        .iter()
        .any(|t| !t.closing && labelable.contains(&t.name(html).to_lowercase()))
}

/// `_attributes`: the id/for attribute names (lowercased) and unescaped
/// values of a tag.
fn attributes(masked: &str, token: &TagToken) -> Vec<(String, String)> {
    let re = module_re("H042", "_ATTR_PATTERN");
    let name_group = re.group_index("name").expect("H042 name group");
    let dq = re.group_index("dq").expect("H042 dq group");
    let sq = re.group_index("sq").expect("H042 sq group");
    let uq = re.group_index("uq").expect("H042 uq group");
    let area = &masked[token.name_end..token.attributes_end];
    let mut out = Vec::new();
    for caps in re.captures_all(area) {
        let Some(name) = caps.text(area, name_group).filter(|n| !n.is_empty()) else {
            continue;
        };
        // `dq or sq or uq or ""`: an empty group falls through to the next
        let value = [dq, sq, uq]
            .iter()
            .filter_map(|&g| caps.text(area, g))
            .find(|v| !v.is_empty())
            .unwrap_or("");
        out.push((name.to_lowercase(), unescape(value)));
    }
    out
}

/// `_masked`: blank the lint-ignored regions.
fn masked(doc: &Doc) -> String {
    let html = doc.html;
    let mut out = String::with_capacity(html.len());
    let mut cursor = 0;
    for &(start, end) in doc.lint_ignored_block_spans() {
        out.push_str(&html[cursor..start]);
        out.extend(std::iter::repeat_n(' ', end - start));
        cursor = end;
    }
    out.push_str(&html[cursor..]);
    out
}

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let html = doc.html;
    if !holds_the_labelled_control(html, doc.tags()) {
        return Vec::new();
    }

    let masked = masked(doc);
    if !can_check(&masked) {
        return Vec::new();
    }

    let mut ids: HashSet<String> = HashSet::new();
    let mut labels: Vec<(TagToken, String)> = Vec::new();

    for token in tokenize_tags(&masked) {
        if token.closing || token.declaration {
            continue;
        }
        for (name, value) in attributes(&masked, &token) {
            if name == "id" {
                if has_template_syntax(&value) {
                    return Vec::new();
                }
                if !value.is_empty() {
                    ids.insert(value);
                }
            } else if token.name(&masked).to_lowercase() == "label" {
                labels.push((token.clone(), value));
            }
        }
    }

    labels
        .iter()
        .filter(|(token, value)| {
            let span = Span {
                start: token.start,
                end: token.end,
            };
            !ids.contains(value) && !has_template_syntax(value) && !doc.is_ignored(span, &rule.name)
        })
        .map(|(token, _)| {
            let span = Span {
                start: token.start,
                end: token.end,
            };
            doc.error(rule, span, doc.match_text(span))
        })
        .collect()
}
