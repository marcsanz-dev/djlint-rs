//! D058: (Django) Template tag or comment spans lines, which Django reads as text. Port of `djlint/rules/D058.py`.
//!
//! NOT PORTED YET: reports nothing until this file is written.

use crate::engine::{Doc, LintError};
use crate::patterns::Rule;

pub const PORTED: bool = false;

pub fn run(_rule: &Rule, _doc: &Doc) -> Vec<LintError> {
    Vec::new()
}
