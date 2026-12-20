//! T045: Template tag inside an html comment still runs; use a template comment to disable it. Port of `djlint/rules/T045.py`.
//!
//! NOT PORTED YET: reports nothing until this file is written.

use crate::engine::{Doc, LintError};
use crate::patterns::Rule;

pub const PORTED: bool = false;

pub fn run(_rule: &Rule, _doc: &Doc) -> Vec<LintError> {
    Vec::new()
}
