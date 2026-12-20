//! T002: Double quotes should be used in tags. Port of `djlint/rules/T002.py`.

pub const PORTED: bool = true;

use std::sync::LazyLock;

use crate::engine::{Doc, LintError};
use crate::patterns::{Rule, module_str};
use crate::re::{Re, flags};

/// `_WRONGLY_QUOTED_TAG_PATTERNS[style]`, built from `_QUOTED_TAG_TEMPLATE`.
fn wrongly_quoted(quote: &str, wanted: &str) -> Re {
    let pattern = module_str("T002", "_QUOTED_TAG_TEMPLATE")
        .replace("QUOTE", quote)
        .replace("WANTED", wanted);
    Re::new(&pattern, flags::S).expect("T002 pattern compiles")
}

static DOUBLE: LazyLock<Re> = LazyLock::new(|| wrongly_quoted("'", "\""));
static SINGLE: LazyLock<Re> = LazyLock::new(|| wrongly_quoted("\"", "'"));

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let single = doc.config.quote_style == "single";
    let message = if single {
        module_str("T002", "SINGLE_QUOTE_MESSAGE").to_string()
    } else {
        rule.message.clone()
    };
    let pattern: &Re = if single { &SINGLE } else { &DOUBLE };
    let mut errors = Vec::new();
    for m in pattern.find_iter(doc.html) {
        if doc.inside_html_attribute(m) || doc.is_ignored(m, &rule.name) {
            continue;
        }
        let mut e = doc.error(rule, m, doc.match_text(m));
        e.message = message.clone();
        errors.push(e);
    }
    errors
}

#[cfg(test)]
mod tests {
    use crate::rules::t027::lint_rule;

    #[test]
    fn single_quoted_include() {
        let found = lint_rule(
            "{% include 'a.html' %}\n{% include \"b.html\" %}",
            "django",
            "T002",
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "1:0");
    }

    #[test]
    fn string_holding_the_wanted_quote_is_left_alone() {
        assert!(lint_rule("{% trans 'say \"hi\"' %}", "django", "T002").is_empty());
    }
}
