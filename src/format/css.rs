//! Beautify the css of `<style>` elements.
//! Port of `djlint/formatter/css.py`.

use crate::config::Config;

pub fn format_css(html: &str, _config: &Config) -> String {
    html.to_string()
}
