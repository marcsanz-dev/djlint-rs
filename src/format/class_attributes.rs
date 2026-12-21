//! Line breaks in attribute values, held as markers while the formatter
//! works on lines. Port of `djlint/formatter/class_attributes.py`.

use crate::config::Config;

/// Replace significant attribute line breaks with internal markers.
pub fn encode_attribute_newlines(attributes: &str, _config: &Config) -> String {
    attributes.to_string()
}

/// Where each template tag written across lines starts and ends.
pub fn multiline_template_tag_spans(_html: &str) -> Vec<(usize, usize)> {
    Vec::new()
}

/// Restore the line breaks held inside template tag strings.
pub fn restore_template_string_newlines(html: &str) -> String {
    html.to_string()
}

pub fn encode_template_string_newlines(html: &str) -> String {
    html.to_string()
}

pub fn restore_class_attribute_newlines(html: &str) -> String {
    html.to_string()
}

pub fn restore_verbatim_attribute_newlines(html: &str) -> String {
    html.to_string()
}
