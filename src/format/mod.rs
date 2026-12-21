//! The formatter behind `--reformat` and `--check`, ported from djLint's
//! `reformat.py` and `formatter/`.
//!
//! It is a pipeline of passes over the whole document, each in the module
//! named after djLint's: hold aside what must not change, normalise
//! attributes, put every block tag on its own line, indent, join what fits
//! back on one line, and put back what was held aside.

mod attribute_values;
mod attributes;
mod beautifier;
mod blocks;
mod class_attributes;
mod compress;
mod condense;
mod css;
#[cfg(feature = "debug-stages")]
pub mod debug;
mod endblocks;
mod entities;
mod expand;
mod indent;
mod js;
mod json5;
mod load_tags;
mod mako;
mod pyliteral;
mod pyset;
mod pytokenize;

pub use condense::BlankLinePatterns;

use crate::config::Config;

/// An exception djLint does not catch, as Python prints it: its type and
/// its message. It unwinds out of `format` with
/// `std::panic::resume_unwind`, for the command line to report as a crash.
pub struct Exception(pub String);

/// The patterns the stages build from the profile and the settings,
/// compiled once for each `Config`.
pub struct FormatPatterns {
    blank_lines: BlankLinePatterns,
    condense: condense::CondensePatterns,
    expand: expand::ExpandPatterns,
    indent: indent::IndentPatterns,
}

impl FormatPatterns {
    pub fn new(config: &Config) -> FormatPatterns {
        FormatPatterns {
            blank_lines: BlankLinePatterns::new(config).unwrap_or_else(|e| panic!("{e}")),
            condense: condense::CondensePatterns::new(config),
            expand: expand::ExpandPatterns::new(config),
            indent: indent::IndentPatterns::new(config),
        }
    }
}

/// `formatter`: the document as djLint formats it.
pub fn format(config: &Config, raw: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }
    let normalized = crate::text::normalize_newlines(raw.to_string());
    let html = normalized.strip_suffix('\n').unwrap_or(&normalized);

    let profile = config.profile.as_str();
    let (html, masked_mako) = if matches!(profile, "mako" | "all") {
        mako::mask_mako(html, profile == "mako")
    } else {
        (html.to_string(), Vec::new())
    };
    let (html, unformatted_blocks) = blocks::mask_unformatted_blocks(&html);

    let html = entities::format_entities(&html, config);
    let html = load_tags::sort_load_tags(&html, config);
    let html = attribute_values::format_attribute_values(&html, config);
    let compressed = compress::compress_html(&html, config);

    let html = class_attributes::encode_template_string_newlines(&compressed);
    let html = expand::expand_html(&html, config);
    let html = condense::clean_whitespace(&html, config);
    let html = indent::indent_html(&html, config);
    let html = condense::condense_html(&html, config, &compressed);
    let mut html = endblocks::name_endblocks(&html, config);

    if config.format_css {
        html = css::format_css(&html, config);
    }
    if config.format_js {
        html = js::format_js(&html, config);
    }
    if config.preserve_class_newlines {
        html = class_attributes::restore_class_attribute_newlines(&html);
    }
    let html = class_attributes::restore_verbatim_attribute_newlines(&html);
    let html = blocks::restore_unformatted_blocks(&html, &unformatted_blocks);

    match mako::restore_mako(&html, &masked_mako) {
        Some(formatted) => match_source_line_endings(formatted, raw),
        None => raw.to_string(),
    }
}

/// Write CRLF back when the source's first line ending used one.
fn match_source_line_endings(formatted: String, raw: &str) -> String {
    let first_line_ends_in_cr = raw
        .find('\n')
        .is_some_and(|newline| raw[..newline].ends_with('\r'));
    if !first_line_ends_in_cr {
        return formatted;
    }
    formatted.replace('\r', "").replace('\n', "\r\n")
}

#[cfg(test)]
mod test_config {
    use crate::config::{Config, Options};

    /// A Config for the unit tests of the stages, with djLint's defaults
    /// but for what `set` changes.
    pub fn config(set: impl FnOnce(&mut Options)) -> Config {
        let mut options = Options::default();
        set(&mut options);
        Config::new("dummy/source.html", &options).unwrap_or_else(|e| panic!("{}", e.message))
    }
}
