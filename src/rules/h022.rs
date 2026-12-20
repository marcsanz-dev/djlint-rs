//! H022: Use HTTPS for external links. Port of `djlint/rules/H022.py`.
//!
//! NOT PORTED YET: reports nothing until this file is written.

use crate::engine::{Doc, LintError};
use crate::patterns::Rule;

pub const PORTED: bool = false;

pub fn run(_rule: &Rule, _doc: &Doc) -> Vec<LintError> {
    Vec::new()
}
