//! H042: Label for attribute has no matching element id in this file. Port of `djlint/rules/H042.py`.
//!
//! NOT PORTED YET: reports nothing until this file is written.

use crate::engine::{Doc, LintError};
use crate::patterns::Rule;

pub const PORTED: bool = false;

pub fn run(_rule: &Rule, _doc: &Doc) -> Vec<LintError> {
    Vec::new()
}
