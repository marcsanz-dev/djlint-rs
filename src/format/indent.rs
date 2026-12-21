//! Indent every line, and lay out the template tags on it.
//! Port of `djlint/formatter/indent.py`.

use crate::config::Config;

pub fn indent_html(html: &str, _config: &Config) -> String {
    html.to_string()
}
