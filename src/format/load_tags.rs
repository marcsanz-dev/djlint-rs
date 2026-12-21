//! Merge and sort `{% load %}` tags.
//! Port of `djlint/formatter/load_tags.py`.

use crate::config::Config;

pub fn sort_load_tags(html: &str, _config: &Config) -> String {
    html.to_string()
}
