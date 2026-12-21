//! Rewrites of attribute values that change nothing the page renders.
//! Port of `djlint/formatter/attribute_values.py`.

use crate::config::Config;

pub fn format_attribute_values(html: &str, _config: &Config) -> String {
    html.to_string()
}
