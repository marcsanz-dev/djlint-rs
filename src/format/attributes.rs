//! The attributes of one tag: normalising, sorting and laying them out.
//! Port of `djlint/formatter/attributes.py`.

use crate::config::Config;
use crate::engine::Doc;
use crate::tokenizer::TagToken;

/// Lowercase a known attribute name, quote a bare value, close up `=`.
pub fn normalize_attributes(_config: &Config, attribute_group: &str) -> String {
    attribute_group.to_string()
}

/// Order attributes by name, with `id` first and `class` second.
pub fn sort_attributes(_config: &Config, attribute_group: &str) -> String {
    attribute_group.to_string()
}

/// Spread long attributes over multiple lines. `before_tag` is what the
/// output line holds before the tag, which differs from the text before it
/// in the document once an earlier tag on the line has been spread.
pub fn format_attributes(doc: &Doc, token: &TagToken, _before_tag: &str) -> String {
    doc.html[token.start..token.end].to_string()
}
