//! The javascript beautifier's options (`jsbeautifier/javascript/options.py`).

use serde_json::Value;

use crate::beautify::core::options::{OptionMap, Options, OptionsError, RawOptions};

/// Where a line break goes around a binary operator.
pub const OPERATOR_POSITION: &[&str] = &["before-newline", "after-newline", "preserve-newline"];

/// Every option of jsbeautifier 2.0.3, with its defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsOptions {
    pub base: Options,
    /// `collapse`, `expand`, `end-expand` or `none`.
    pub brace_style: String,
    /// `preserve-inline` was given with the brace style.
    pub brace_preserve_inline: bool,
    pub unindent_chained_methods: bool,
    pub break_chained_methods: bool,
    pub space_in_paren: bool,
    pub space_in_empty_paren: bool,
    pub jslint_happy: bool,
    pub space_after_anon_function: bool,
    pub space_after_named_function: bool,
    pub keep_array_indentation: bool,
    pub space_before_conditional: bool,
    pub unescape_strings: bool,
    pub e4x: bool,
    pub comma_first: bool,
    pub operator_position: String,
}

impl Default for JsOptions {
    fn default() -> JsOptions {
        JsOptions::from_map(&OptionMap::new()).expect("the defaults are valid")
    }
}

impl JsOptions {
    /// Reads the options as `jsbeautifier.beautify(source, options)` reads
    /// a dict: the keys of a `js` table override the shared ones, `-` in
    /// names reads as `_`, and values are read the Python way.
    ///
    /// Fails where jsbeautifier raises: an invalid `brace_style`,
    /// `operator_position` or `templating`, a number option that is not a
    /// number, string or boolean, and `templating` with `smarty` (which
    /// jsbeautifier 2.0.3 cannot run: its tokenizer fails with an
    /// `AttributeError`).
    pub fn from_map(options: &OptionMap) -> Result<JsOptions, OptionsError> {
        let mut raw = RawOptions::merge(options, "js")?;
        let base = Options::from_raw(&raw)?;
        // Graceful handling of deprecated values.
        match raw.get("brace_style").and_then(Value::as_str) {
            Some("expand-strict") => raw.set("brace_style", Value::from("expand")),
            Some("collapse-preserve-inline") => {
                raw.set("brace_style", Value::from("collapse,preserve-inline"))
            }
            _ => {}
        }

        // preserve-inline in the delimited list sets brace_preserve_inline;
        // of the other values, the last one is the brace style.
        let brace_style_split = raw.selection_list(
            "brace_style",
            &[
                "collapse",
                "expand",
                "end-expand",
                "none",
                "preserve-inline",
            ],
            None,
        )?;
        let mut brace_preserve_inline = false;
        let mut brace_style = "collapse".to_string();
        for bs in brace_style_split {
            if bs == "preserve-inline" {
                brace_preserve_inline = true;
            } else {
                brace_style = bs;
            }
        }

        let unindent_chained_methods = raw.boolean("unindent_chained_methods", false);
        let break_chained_methods = raw.boolean("break_chained_methods", false);
        let space_in_paren = raw.boolean("space_in_paren", false);
        let space_in_empty_paren = raw.boolean("space_in_empty_paren", false);
        let jslint_happy = raw.boolean("jslint_happy", false);
        let mut space_after_anon_function = raw.boolean("space_after_anon_function", false);
        let space_after_named_function = raw.boolean("space_after_named_function", false);
        let keep_array_indentation = raw.boolean("keep_array_indentation", false);
        let space_before_conditional = raw.boolean("space_before_conditional", true);
        let unescape_strings = raw.boolean("unescape_strings", false);
        let e4x = raw.boolean("e4x", false);
        let comma_first = raw.boolean("comma_first", false);
        let operator_position = raw.selection("operator_position", OPERATOR_POSITION, None)?;

        // jslint_happy implies space_after_anon_function.
        if jslint_happy {
            space_after_anon_function = true;
        }

        // The tokenizer would fail on smarty; a disabled beautifier never
        // builds one.
        if !base.disabled && base.templating.iter().any(|t| t == "smarty") {
            return Err(OptionsError(
                "jsbeautifier cannot format javascript with smarty templating \
                 ('TemplatePatterns' object has no attribute 'smarty')"
                    .to_string(),
            ));
        }

        Ok(JsOptions {
            base,
            brace_style,
            brace_preserve_inline,
            unindent_chained_methods,
            break_chained_methods,
            space_in_paren,
            space_in_empty_paren,
            jslint_happy,
            space_after_anon_function,
            space_after_named_function,
            keep_array_indentation,
            space_before_conditional,
            unescape_strings,
            e4x,
            comma_first,
            operator_position,
        })
    }
}
