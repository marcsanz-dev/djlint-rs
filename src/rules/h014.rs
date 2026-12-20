//! H014: Found extra blank lines. Port of `djlint/rules/H014.py`.

pub const PORTED: bool = true;

use crate::engine::{Doc, LintError};
use crate::patterns::{Rule, module_re};

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let config = doc.config;
    if config.preserve_blank_lines {
        return Vec::new();
    }
    let keep = config.max_blank_lines.max(1) as usize;
    let mut errors = Vec::new();
    for m in module_re("H014", "_BLANK_LINES_PATTERN").find_iter(doc.html) {
        if doc.html[m.start..m.end].matches('\n').count() <= keep {
            continue;
        }
        if doc.is_ignored(m, &rule.name) {
            continue;
        }
        errors.push(doc.error(rule, m, String::new()));
    }
    errors
}
