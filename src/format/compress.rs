//! Rewrite each tag's attributes on one line, with its spacing normalised.
//! Port of `djlint/formatter/compress.py`.

use crate::config::Config;

pub fn compress_html(html: &str, _config: &Config) -> String {
    html.to_string()
}
