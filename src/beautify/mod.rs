//! A Rust port of jsbeautifier 2.0.3 and cssbeautifier 2.0.3, the Python
//! packages of js-beautify that djLint calls to format the contents of
//! `<script>` and `<style>` elements.
//!
//! Ported from js-beautify (<https://github.com/beautifier/js-beautify>),
//! Copyright (c) 2007-2018 Einar Lielmanis, Liam Newman, and contributors,
//! released under the MIT license (see `LICENSE-js-beautify` in this
//! directory). The acorn identifier tables come from acorn by Marijn
//! Haverbeke (MIT), via Esprima by Ariya Hidayat.
//!
//! The port follows the Python packages module by module and statement by
//! statement, so that its output is byte for byte theirs for every option:
//!
//! - `core`: the input scanner, patterns, tokens, the output builder and
//!   the options both beautifiers share (`jsbeautifier/core`);
//! - `js`: the javascript tokenizer and beautifier, acorn's identifier
//!   classes and the unpackers run before beautifying
//!   (`jsbeautifier/javascript`, `jsbeautifier/unpackers`);
//! - `css`: the css beautifier (`cssbeautifier/css`).
//!
//! Python works on code points, so does the port: the source is scanned as
//! a `Vec<char>` and every length that drives the layout (line width,
//! indents) counts code points. Python's `\w`, `\d` and `\s` are matched
//! with tables generated from Python's own Unicode database
//! (`tools/gen_beautify_tables.py`).
//!
//! Parity is checked by replaying every call of the packages' own test
//! suites (`tools/beautify_cases.py`, `cargo test beautify`) and by
//! comparing both on real code (`tools/compare_beautify.py`). The port
//! differs only where Python cannot produce a result:
//!
//! - Template literals nested about 500 deep make Python's recursive
//!   string reader exceed its recursion limit (`RecursionError`); the port
//!   reads them with a loop and beautifies them.
//! - With `unescape_strings`, an escaped lone surrogate (`"\ud800"`)
//!   becomes a character Python cannot encode as UTF-8, so djLint fails to
//!   write the file (and prints it as `\ud800` with `backslashreplace`); a
//!   Rust string cannot hold it, so the port writes `\ud800`.
//! - Options Python rejects with an exception (an unknown `brace_style`,
//!   `templating = "smarty"`, which jsbeautifier 2.0.3 crashes on, a list
//!   where a number belongs) are an `OptionsError` from `from_map`.

pub mod core;
pub mod css;
pub mod js;

#[allow(unused_imports)] // the public API, for the formatter
pub use self::core::options::{OptionMap, OptionsError};
pub use self::css::options::CssOptions;
pub use self::js::options::JsOptions;

/// Beautifies javascript as `jsbeautifier.beautify(source, options)` does.
pub fn beautify_js(source: &str, options: &JsOptions) -> String {
    js::beautifier::beautify(source, options)
}

/// Beautifies css as `cssbeautifier.beautify(source, options)` does.
pub fn beautify_css(source: &str, options: &CssOptions) -> String {
    css::beautifier::beautify(source, options)
}

#[cfg(test)]
mod tests;
