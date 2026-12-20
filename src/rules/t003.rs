//! T003: Endblock should have name. Port of `djlint/rules/T003.py`.

pub const PORTED: bool = true;

use crate::engine::{Doc, LintError};
use crate::patterns::{Rule, module_re};
use crate::re::Span;

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let html = doc.html;
    let re = module_re("T003", "_BLOCK_PATTERN");
    let mut errors = Vec::new();
    let mut open_blocks: Vec<Span> = Vec::new();
    for c in super::t027::CapsReader::new(re).captures_all(html) {
        let m = c.whole();
        if doc.is_ignored(m, &rule.name) {
            continue;
        }
        let name = c.named(re, html, "name").filter(|s| !s.is_empty());
        let closing = c.named(re, html, "closing").is_some_and(|s| !s.is_empty());
        if !closing {
            if name.is_some() {
                open_blocks.push(m);
            }
            continue;
        }
        if name.is_none() {
            if let Some(open) = open_blocks.pop() {
                if !html[open.end..m.start].contains('\n') {
                    continue;
                }
            }
            errors.push(doc.error(rule, m, doc.match_text(m)));
            continue;
        }
        open_blocks.pop();
    }
    errors
}

#[cfg(test)]
mod tests {
    use crate::rules::t027::lint_rule;

    #[test]
    fn endblock_name_across_lines() {
        assert!(lint_rule("{% block a %}x{% endblock %}", "django", "T003").is_empty());
        let found = lint_rule("{% block a %}\nx\n{% endblock %}", "django", "T003");
        assert_eq!(
            found,
            vec![("3:0".into(), "3:14".into(), "{% endblock %}".into())]
        );
        assert!(lint_rule("{% block a %}\nx\n{% endblock a %}", "django", "T003").is_empty());
    }

    #[test]
    fn orphan_unnamed_endblock() {
        assert_eq!(lint_rule("{% endblock %}", "django", "T003").len(), 1);
    }
}
