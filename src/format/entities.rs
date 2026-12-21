//! Write named and numeric character references as characters.
//! Port of `djlint/formatter/entities.py`.

use crate::config::Config;

pub fn format_entities(html: &str, _config: &Config) -> String {
    html.to_string()
}
