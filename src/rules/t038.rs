//! T038: Block tag has no matching end tag. Port of `djlint/rules/T038.py`.

pub const PORTED: bool = true;

use std::collections::HashSet;

use super::t027::CapsReader;
use crate::engine::{Doc, LintError};
use crate::patterns::{Rule, module_re, module_str, profile_re};
use crate::re::Span;

fn error(rule: &Rule, doc: &Doc, m: Span, message: &str) -> LintError {
    let mut e = doc.error(rule, m, doc.match_text(m));
    e.message = message.to_string();
    e
}

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let html = doc.html;
    let profile = &doc.config.profile;
    let unindent = profile_re(profile, "template_unindent_ix_pattern");
    let indent = profile_re(profile, "template_indent_ix_pattern");
    let mut end_name_re = CapsReader::new(module_re("T038", "_END_NAME_PATTERN"));
    let mut open_name_re = CapsReader::new(module_re("T038", "_OPEN_NAME_PATTERN"));
    let mut label_re = CapsReader::new(module_re("T038", "_BLOCK_LABEL_PATTERN"));
    let orphan = module_str("T038", "ORPHAN_END_MESSAGE");
    let mismatch = module_str("T038", "MISMATCH_MESSAGE");

    let mut errors = Vec::new();
    let mut open_tags: Vec<(String, Span)> = Vec::new();
    let mut opened_names: HashSet<String> = HashSet::new();

    for m in module_re("T038", "_TEMPLATE_TAG_PATTERN").find_iter(html) {
        let tag = &html[m.start..m.end];
        if tag.starts_with("{{{{") || tag.starts_with("{{!") {
            continue;
        }

        if unindent.match_start(tag).is_some() {
            let Some(end_name) = end_name_re.match_start(tag) else {
                continue;
            };
            if doc.is_ignored(m, &rule.name) {
                continue;
            }
            let name = end_name
                .text(tag, 1)
                .filter(|s| !s.is_empty())
                .or_else(|| end_name.text(tag, 2));
            let Some(name) = name.filter(|s| !s.is_empty()) else {
                if open_tags.pop().is_none() {
                    errors.push(error(rule, doc, m, orphan));
                }
                continue;
            };
            match open_tags.iter().rposition(|(n, _)| n == name) {
                Some(index) => {
                    for (_, open_match) in &open_tags[index + 1..] {
                        errors.push(error(rule, doc, *open_match, &rule.message));
                    }
                    let open_match = open_tags[index].1;
                    open_tags.truncate(index);
                    if name == "block" {
                        let close_label = label_re.match_start(tag);
                        let open_tag = &html[open_match.start..open_match.end];
                        let open_label = label_re.match_start(open_tag);
                        if let (Some(cl), Some(ol)) = (close_label, open_label) {
                            if cl.text(tag, 1) != ol.text(open_tag, 1) {
                                errors.push(error(rule, doc, m, mismatch));
                            }
                        }
                    }
                }
                None => {
                    if !opened_names.contains(name) {
                        errors.push(error(rule, doc, m, orphan));
                    }
                }
            }
        } else if indent.match_start(tag).is_some()
            || tag.starts_with("{{#")
            || tag.starts_with("{{^")
        {
            let Some(open_name) = open_name_re.match_start(tag) else {
                continue;
            };
            if doc.is_ignored(m, &rule.name) {
                continue;
            }
            let name = open_name.text(tag, 1).unwrap_or("").to_string();
            opened_names.insert(name.clone());
            open_tags.push((name, m));
        } else if let Some(open_name) = open_name_re.match_start(tag) {
            opened_names.insert(open_name.text(tag, 1).unwrap_or("").to_string());
        }
    }

    for (_, open_match) in &open_tags {
        errors.push(error(rule, doc, *open_match, &rule.message));
    }
    errors
}

#[cfg(test)]
mod tests {
    use crate::rules::t027::lint_rule;

    #[test]
    fn unclosed_and_orphan() {
        let found = lint_rule(
            "{% if a %}{% for b in c %}{% endif %}{% endwith %}",
            "django",
            "T038",
        );
        assert_eq!(found.len(), 2);
    }

    #[test]
    fn custom_closer_after_custom_opener() {
        assert!(lint_rule("{% mytag %}x{% endmytag %}", "django", "T038").is_empty());
    }

    #[test]
    fn block_name_mismatch() {
        let found = lint_rule("{% block a %}{% endblock b %}", "django", "T038");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].2, "{% endblock b %}");
    }
}
