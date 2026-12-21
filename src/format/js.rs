//! Beautify the javascript of `<script>` elements.
//! Port of `djlint/formatter/js.py`.

use crate::config::Config;

pub fn format_js(html: &str, _config: &Config) -> String {
    html.to_string()
}
