//! The css beautifier's options (`cssbeautifier/css/options.py`).

use crate::beautify::core::options::{OptionMap, Options, OptionsError, RawOptions};

/// Every option of cssbeautifier 2.0.3, with its defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CssOptions {
    pub base: Options,
    pub selector_separator_newline: bool,
    pub newline_between_rules: bool,
    /// `collapse` or `expand` (the only styles implemented for css).
    pub brace_style: String,
    pub space_around_combinator: bool,
}

impl Default for CssOptions {
    fn default() -> CssOptions {
        CssOptions::from_map(&OptionMap::new()).expect("the defaults are valid")
    }
}

impl CssOptions {
    /// Reads the options as `cssbeautifier.beautify(source, options)` reads
    /// a dict: the keys of a `css` table override the shared ones, `-` in
    /// names reads as `_`, and values are read the Python way.
    ///
    /// Fails where cssbeautifier raises: an invalid `brace_style` or
    /// `templating`, or a number option that is not a number, string or
    /// boolean.
    pub fn from_map(options: &OptionMap) -> Result<CssOptions, OptionsError> {
        let raw = RawOptions::merge(options, "css")?;
        let base = Options::from_raw(&raw)?;

        let selector_separator_newline = raw.boolean("selector_separator_newline", true);
        let newline_between_rules = raw.boolean("newline_between_rules", true);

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
        // Only collapse and expand are implemented for css: anything else
        // is collapse, and the last value wins.
        let mut brace_style = "collapse".to_string();
        for bs in brace_style_split {
            brace_style = if bs == "expand" {
                bs
            } else {
                "collapse".to_string()
            };
        }

        // The deprecated name is still accepted.
        let space_around_selector_separator = raw.boolean("space_around_selector_separator", false);
        let space_around_combinator =
            raw.boolean("space_around_combinator", false) || space_around_selector_separator;

        Ok(CssOptions {
            base,
            selector_separator_newline,
            newline_between_rules,
            brace_style,
            space_around_combinator,
        })
    }
}
