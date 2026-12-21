//! Beautify the css of `<style>` elements.
//! Port of `djlint/formatter/css.py`.

use std::cell::OnceCell;

use super::beautifier::{beautifier_options, format_blocks, refuse};
use crate::beautify::{CssOptions, beautify_css};
use crate::config::Config;
use crate::patterns::python_re;

/// `format_css`: format css inside `<style>` tags.
pub fn format_css(html: &str, config: &Config) -> String {
    let options = [const { OnceCell::new() }; 2];
    let beautify = |source: &str, level: i64| {
        let options = options[level as usize - 1].get_or_init(|| {
            CssOptions::from_map(&beautifier_options(&config.css_config, level))
                .unwrap_or_else(|error| refuse(error))
        });
        beautify_css(source, options)
    };
    format_blocks(
        html,
        config,
        python_re("formatter/css", "_STYLE_BLOCK_PATTERN"),
        &beautify,
        &|_opening_tag| true,
    )
}
