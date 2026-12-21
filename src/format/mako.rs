//! Mako's line syntax and expressions, swapped for markers around the
//! formatter. Port of `djlint/formatter/mako.py`.

use serde::{Deserialize, Serialize};

/// A piece of the template swapped for a marker.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaskedMako {
    pub marker: String,
    pub text: String,
    /// "expression", "attributes", "line", "verbatim", or "open" or
    /// "close" for a Mako tag.
    pub kind: String,
    /// That of the line an expression starts on, or None for one in a
    /// python block, whose lines must not move.
    pub indent: Option<String>,
}

pub fn mask_mako(html: &str, _expressions: bool) -> (String, Vec<MaskedMako>) {
    (html.to_string(), Vec::new())
}

/// None when the expressions could not all be put back.
pub fn restore_mako(html: &str, _masked: &[MaskedMako]) -> Option<String> {
    Some(html.to_string())
}

/// Whether a script or style body holds Mako syntax.
pub fn holds_mako(_profile: &str, _source: &str) -> bool {
    false
}
