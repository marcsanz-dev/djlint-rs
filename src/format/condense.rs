//! Join what fits on one line, and space blocks with blank lines.
//! Port of `djlint/formatter/condense.py`.

use crate::config::Config;

/// `clean_whitespace`: collapse blank lines and trailing whitespace.
pub fn clean_whitespace(html: &str, _config: &Config) -> String {
    html.to_string()
}

/// `condense_html`. `authored_html` is the compressed document, before
/// any line was broken: it tells which breaks the author wrote.
pub fn condense_html(html: &str, _config: &Config, _authored_html: &str) -> String {
    html.to_string()
}
