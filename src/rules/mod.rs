//! Rules that djLint writes as Python modules rather than patterns.
//!
//! Each one is ported to its own file, named after its code. A file whose
//! `PORTED` is false still reports nothing, and is listed by
//! `djlint-rs --list-unported`. See docs/PORTING.md.

use crate::engine::{Doc, LintError};
use crate::patterns::Rule;

mod d058;
mod d059;
mod h009;
mod h012;
mod h014;
mod h016;
mod h022;
mod h025;
mod h036;
mod h037;
mod h041;
mod h042;
mod h044;
mod h047;
mod h048;
mod h051;
mod h053;
mod h054;
mod h057;
mod t001;
mod t002;
mod t003;
mod t027;
mod t038;
mod t039;
mod t041;
mod t042;
mod t043;
mod t044;
mod t045;

type RuleFn = fn(&Rule, &Doc) -> Vec<LintError>;

/// The rule function and whether it is ported, by djLint module name.
fn lookup(module: &str) -> Option<(RuleFn, bool)> {
    let name = module.rsplit('.').next().unwrap_or(module);
    Some(match name {
        "D058" => (d058::run as RuleFn, d058::PORTED),
        "D059" => (d059::run, d059::PORTED),
        "H009" => (h009::run, h009::PORTED),
        "H012" => (h012::run, h012::PORTED),
        "H014" => (h014::run, h014::PORTED),
        "H016" => (h016::run, h016::PORTED),
        "H022" => (h022::run, h022::PORTED),
        "H025" => (h025::run, h025::PORTED),
        "H036" => (h036::run, h036::PORTED),
        "H037" => (h037::run, h037::PORTED),
        "H041" => (h041::run, h041::PORTED),
        "H042" => (h042::run, h042::PORTED),
        "H044" => (h044::run, h044::PORTED),
        "H047" => (h047::run, h047::PORTED),
        "H048" => (h048::run, h048::PORTED),
        "H051" => (h051::run, h051::PORTED),
        "H053" => (h053::run, h053::PORTED),
        "H054" => (h054::run, h054::PORTED),
        "H057" => (h057::run, h057::PORTED),
        "T001" => (t001::run, t001::PORTED),
        "T002" => (t002::run, t002::PORTED),
        "T003" => (t003::run, t003::PORTED),
        "T027" => (t027::run, t027::PORTED),
        "T038" => (t038::run, t038::PORTED),
        "T039" => (t039::run, t039::PORTED),
        "T041" => (t041::run, t041::PORTED),
        "T042" => (t042::run, t042::PORTED),
        "T043" => (t043::run, t043::PORTED),
        "T044" => (t044::run, t044::PORTED),
        "T045" => (t045::run, t045::PORTED),
        _ => return None,
    })
}

pub fn run(module: &str, rule: &Rule, doc: &Doc) -> Vec<LintError> {
    match lookup(module) {
        Some((f, _)) => f(rule, doc),
        None => Vec::new(),
    }
}

pub fn is_ported(module: &str) -> bool {
    lookup(module).is_some_and(|(_, ported)| ported)
}
