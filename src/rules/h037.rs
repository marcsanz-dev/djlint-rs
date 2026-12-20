//! H037: Duplicate attribute found. Port of `djlint/rules/H037.py`.
//!
//! An attribute name is read as a whole run of name characters, never from
//! the middle of one. A name reached right after a template tag that
//! renders text has a template-generated prefix glued onto it, so it is not
//! a definite duplicate of a plain occurrence of the name.

use std::collections::HashMap;

use crate::engine::{Doc, LintError};
use crate::patterns::{Rule, module_re, profile_re};
use crate::re::Span;
use crate::text::char_before;

pub const PORTED: bool = true;

type Branches = Vec<(usize, usize)>;

/// `_exclusive`: whether two attributes are in different conditional branches.
fn exclusive(left: &Branches, right: &Branches) -> bool {
    let right_branches: HashMap<usize, usize> = right.iter().copied().collect();
    left.iter()
        .any(|(block, branch)| right_branches.get(block).is_some_and(|b| b != branch))
}

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let html = doc.html;
    let profile = &doc.config.profile;
    let event = module_re("H037", "_EVENT_PATTERN");
    let name_char = module_re("H037", "_NAME_CHAR_PATTERN");
    let comment = module_re("H037", "_HANDLEBARS_OR_GOLANG_COMMENT_PATTERN");
    let tag_unindent_line = profile_re(profile, "tag_unindent_line_ix_pattern");
    let template_unindent = profile_re(profile, "template_unindent_ix_pattern");
    let template_indent = profile_re(profile, "template_indent_ix_pattern");
    let attribute_group = event
        .group_index("attribute")
        .expect("H037 attribute group");
    let template_group = event.group_index("template").expect("H037 template group");

    let mut errors = Vec::new();

    for token in doc.markup_tags() {
        let span = Span {
            start: token.start,
            end: token.end,
        };
        if token.closing
            || token.declaration
            || token.name_end == token.attributes_end
            || doc.is_ignored(span, &rule.name)
        {
            continue;
        }

        let attributes = &html[token.name_end..token.attributes_end];
        let mut blocks: Vec<(usize, usize)> = Vec::new();
        // name.lower() -> occurrences, in first-seen order
        let mut order: Vec<String> = Vec::new();
        let mut occurrences: HashMap<String, Vec<(usize, &str, Branches)>> = HashMap::new();
        let mut next_block = 0usize;
        let mut prefixed_from: Option<usize> = None;

        for caps in event.captures_all(attributes) {
            if let Some(a) = caps.get(attribute_group).filter(|a| a.start < a.end) {
                if prefixed_from == Some(a.start) {
                    continue;
                }
                let name = &attributes[a.start..a.end];
                let key = name.to_lowercase();
                let list = occurrences.entry(key.clone()).or_insert_with(|| {
                    order.push(key);
                    Vec::new()
                });
                list.push((token.name_end + a.start, name, blocks.clone()));
                continue;
            }

            let Some(t) = caps.get(template_group).filter(|t| t.start < t.end) else {
                continue;
            };
            let template_tag = &attributes[t.start..t.end];
            let whole = caps.whole();
            prefixed_from = None;
            if tag_unindent_line.match_start(template_tag).is_some() {
                if let Some(last) = blocks.last_mut() {
                    last.1 += 1;
                }
            } else if template_unindent.match_start(template_tag).is_some() {
                blocks.pop();
                if whole.start > 0 {
                    if let Some((c, _)) = char_before(attributes, whole.start) {
                        let mut buf = [0u8; 4];
                        if name_char.match_start(c.encode_utf8(&mut buf)).is_some() {
                            prefixed_from = Some(whole.end);
                        }
                    }
                }
            } else if template_indent.match_start(template_tag).is_some() {
                blocks.push((next_block, 0));
                next_block += 1;
            } else if template_tag.starts_with("{{") && comment.match_start(template_tag).is_none()
            {
                prefixed_from = Some(whole.end);
            }
        }

        for key in &order {
            let repeated = &occurrences[key];
            for index in 0..repeated.len().saturating_sub(1) {
                let (start, name, branches) = &repeated[index];
                if repeated[index + 1..]
                    .iter()
                    .any(|(_, _, later)| !exclusive(branches, later))
                {
                    errors.push(LintError {
                        code: rule.name.clone(),
                        line: doc.pos(*start),
                        end: None,
                        match_text: name.to_string(),
                        message: rule.message.clone(),
                    });
                    break;
                }
            }
        }
    }

    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branches_exclusive() {
        assert!(exclusive(&vec![(0, 0)], &vec![(0, 1)]));
        assert!(!exclusive(&vec![(0, 0)], &vec![(0, 0)]));
        assert!(!exclusive(&vec![(0, 0)], &vec![(1, 1)]));
    }
}
