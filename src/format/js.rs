//! Beautify the javascript of `<script>` elements.
//! Port of `djlint/formatter/js.py`.

use std::cell::OnceCell;

use super::beautifier::{beautifier_options, format_blocks, refuse};
use crate::beautify::{JsOptions, beautify_js};
use crate::config::Config;
use crate::patterns::{python_re, python_set};
use crate::text::py_strip;
use crate::tokenizer::tokenize_tags;

/// `_holds_code`: whether the script's type is one the beautifier can read.
/// Any type a browser does not run or read as json makes the element a data
/// block, such as a client side template written in html, which the
/// beautifier would take apart as javascript.
///
/// A browser reads the first type written. One a template tag writes may be
/// anything, so the script is left alone.
fn holds_code(config: &Config, opening_tag: &str) -> bool {
    let tokens = tokenize_tags(opening_tag);
    let Some(token) = tokens.first() else {
        return false;
    };
    let mut holds_code = true;
    let area = &opening_tag[..token.attributes_end];
    config
        .attribute_pattern()
        .captures_each_from(area, token.name_end, |attribute| {
            if attribute
                .text(area, 1)
                .is_none_or(|name| name.to_lowercase() != "type")
            {
                return true;
            }
            let value = attribute.text(area, 2).unwrap_or("");
            let script_type = py_strip(value.trim_matches(['"', '\''])).to_lowercase();
            holds_code = !script_type.contains('{')
                && (python_set("formatter/js", "_CODE_TYPES").contains(&script_type)
                    || script_type.ends_with("+json"));
            false
        });
    holds_code
}

/// `format_js`: format javascript inside `<script>` tags.
pub fn format_js(html: &str, config: &Config) -> String {
    let options = [const { OnceCell::new() }; 2];
    let beautify = |source: &str, level: i64| {
        let options = options[level as usize - 1].get_or_init(|| {
            JsOptions::from_map(&beautifier_options(&config.js_config, level))
                .unwrap_or_else(|error| refuse(error))
        });
        beautify_js(source, options)
    };
    format_blocks(
        html,
        config,
        python_re("formatter/js", "_SCRIPT_BLOCK_PATTERN"),
        &beautify,
        &|opening_tag| holds_code(config, opening_tag),
    )
}
