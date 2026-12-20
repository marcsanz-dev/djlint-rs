//! D059: (Django) Consecutive {# #} comment lines should be one {% comment %} block. Port of `djlint/rules/D059.py`.
//!
//! NOT PORTED YET: reports nothing until this file is written.

use crate::engine::{Doc, LintError};
use crate::patterns::Rule;

pub const PORTED: bool = false;

pub fn run(_rule: &Rule, _doc: &Doc) -> Vec<LintError> {
    Vec::new()
}
