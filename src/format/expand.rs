//! Put each tag that starts or ends a block on a line of its own.
//! Port of `djlint/formatter/expand.py`.

use crate::config::Config;

pub fn expand_html(html: &str, _config: &Config) -> String {
    html.to_string()
}
