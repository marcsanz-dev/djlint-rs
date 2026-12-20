//! D058: (Django) Template tag or comment spans lines. Port of `djlint/rules/D058.py`.

pub const PORTED: bool = true;

use super::t039::scan_tag;
use crate::engine::{Doc, LintError};
use crate::patterns::Rule;
use crate::re::Span;

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let html = doc.html;
    let mut errors = Vec::new();
    let mut reported_to = 0usize;
    for &(start, closing) in &doc.django_template().stray_openers {
        if start < reported_to {
            continue;
        }
        let kind = html.as_bytes()[start + 1];
        let end: isize = if kind == b'#' {
            if closing >= 0 { closing + 2 } else { -1 }
        } else {
            scan_tag(html, start + 2, if kind == b'%' { "%}" } else { "}}" }).end
        };
        if end < 0 {
            continue;
        }
        let tag = Span {
            start,
            end: end as usize,
        };
        reported_to = tag.end;
        if doc.inside_ignored_rule(tag, &rule.name) || doc.inside_ignored_linter_block(tag) {
            continue;
        }
        errors.push(doc.error(rule, tag, doc.match_text(tag)));
    }
    errors
}

#[cfg(test)]
mod tests {
    use crate::rules::t027::lint_rule;

    #[test]
    fn tag_over_two_lines() {
        let found = lint_rule(
            "{{ a\n }} {# b\n #} {% if x %}{% endif %}",
            "django",
            "D058",
        );
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].0, "1:0");
        assert_eq!(found[1].2, "{# b\n #}");
    }

    #[test]
    fn one_report_per_tag() {
        // an opener inside the tag is part of the text it makes
        let found = lint_rule("{% if a\n and '{{' %}{% endif %}", "django", "D058");
        assert_eq!(found.len(), 1);
        // a tag T039 reports as unclosed is left to it
        assert!(lint_rule("{% if a\n {{ b }} %}", "django", "D058").is_empty());
    }
}
