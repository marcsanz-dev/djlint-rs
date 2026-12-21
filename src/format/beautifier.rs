//! Beautify the contents of raw text elements, with their template tags
//! held aside: what css.rs and js.rs share. Port of
//! `djlint/formatter/beautifier.py`.

use crate::beautify::{OptionMap, OptionsError};
use crate::config::Config;
use crate::engine::Doc;
use crate::format::blocks::{Masked, mask_template_tags, restore_template_tags};
use crate::format::mako::holds_mako;
use crate::helpers::mask_raw_text_bodies;
use crate::python::{PyDict, PyValue};
use crate::re::{Caps, Re};
use crate::text::{py_rstrip, py_splitlines, py_strip};

/// How many more runs a beautifier gets to settle on a layout of its own.
const MAX_SETTLING_RUNS: usize = 3;

/// An exception djLint does not catch, as Python prints it: its type and
/// its message. It unwinds out of the formatter with
/// `std::panic::resume_unwind`, for the command line to report as a crash.
pub struct Exception(pub String);

/// Stop as djLint does when the beautifier refuses its settings.
pub fn refuse(error: OptionsError) -> ! {
    let OptionsError(message) = error;
    let kind = if message.starts_with("int()") {
        "TypeError"
    } else {
        "ValueError"
    };
    std::panic::resume_unwind(Box::new(Exception(format!("{kind}: {message}"))))
}

/// The settings of a beautifier at an indent level.
pub fn beautifier_options(config: &PyDict, indent_level: i64) -> OptionMap {
    fn json(value: &PyValue) -> serde_json::Value {
        match value {
            PyValue::None => serde_json::Value::Null,
            PyValue::Bool(b) => (*b).into(),
            PyValue::Int(i) => (*i).into(),
            PyValue::Float(f) => (*f).into(),
            PyValue::Str(s) | PyValue::Datetime(s) => s.as_str().into(),
            PyValue::List(items) => items.iter().map(json).collect(),
            PyValue::Dict(d) => d.iter().map(|(k, v)| (k.to_string(), json(v))).collect(),
        }
    }
    let mut options: OptionMap = config
        .iter()
        .map(|(key, value)| (key.to_string(), json(value)))
        .collect();
    options.insert("indent_level".to_string(), indent_level.into());
    options
}

/// `_beautify_indented`: the source laid out below the tag it was written
/// in, where `beautify` takes the source and an indent level.
///
/// The beautifier options cannot express a fixed leading indent, so the
/// source is laid out twice at different indent levels; the lines that move
/// are the ones the beautifier owns, and only those take `indent`. A
/// `wrap_line_length` narrow enough to wrap differently at the two levels
/// leaves the runs with nothing to compare, and there every line is taken
/// as the beautifier's.
///
/// The beautifier does not always reach its own layout in one run: a
/// ternary written over lines comes out one way, and that way again comes
/// out another. It is run until it leaves its output alone, so formatting
/// the file a second time changes nothing.
fn beautify_indented(source: &str, beautify: &dyn Fn(&str, i64) -> String, indent: &str) -> String {
    let mut laid_out = beautify(source, 1);
    for _ in 0..MAX_SETTLING_RUNS {
        let again = beautify(&laid_out, 1);
        if again == laid_out {
            break;
        }
        laid_out = again;
    }
    let lines = py_splitlines(&laid_out);

    let shifted = if indent.is_empty() {
        String::new()
    } else {
        beautify(&laid_out, 2)
    };
    let shifted = py_splitlines(&shifted);
    let comparable = lines.len() == shifted.len();

    let mut output = String::with_capacity(laid_out.len() + lines.len() * indent.len() + 1);
    for (index, line) in lines.iter().enumerate() {
        output.push('\n');
        if !(comparable && *line == shifted[index]) {
            output.push_str(indent);
        }
        output.push_str(line);
    }
    output
}

/// Drop the blank line the beautifier writes before a comment that stands
/// in for a template tag alone on its line.
fn without_blank_lines_before_tags(beautified: &str, replacements: &Masked) -> String {
    if replacements.is_empty() {
        return beautified.to_string();
    }
    let blank = [' ', '\t'];
    let markers: std::collections::HashSet<&str> = replacements
        .iter()
        .map(|(marker, _)| marker.as_str())
        .collect();
    let is_tag = |line: &str| {
        line.trim_matches(blank)
            .strip_prefix("/*")
            .and_then(|line| line.strip_suffix("*/"))
            .is_some_and(|marker| markers.contains(marker))
    };
    let mut lines = beautified.split('\n').peekable();
    let mut output = String::with_capacity(beautified.len());
    // nothing precedes the first line, so it is not a line break to drop
    output.push_str(lines.next().unwrap_or(""));
    while let Some(line) = lines.next() {
        if line.trim_matches(blank).is_empty() && lines.peek().is_some_and(|next| is_tag(next)) {
            continue;
        }
        output.push('\n');
        output.push_str(line);
    }
    output
}

/// `format_blocks`: beautify the contents of every block the pattern
/// matches.
///
/// `holds_code` says from the opening tag whether the beautifier can read
/// the contents.
///
/// The blocks are looked for with the bodies of the raw text elements and
/// the comments blanked, so a `<style` written in a javascript string, as
/// in `new RegExp("<style(.*?)>")`, or a `<script>` in a comment starts no
/// block.
pub fn format_blocks(
    html: &str,
    config: &Config,
    pattern: &Re,
    beautify: &dyn Fn(&str, i64) -> String,
    holds_code: &dyn Fn(&str) -> bool,
) -> String {
    let doc = Doc::new(html, "", config);
    let format_block = |block: &Caps| {
        let m = block.whole();
        let group = |index| block.text(html, index).unwrap_or("");
        let (leading, opening_tag, source) = (group(1), group(2), group(3));
        if py_strip(source).is_empty()
            || holds_mako(&config.profile, source)
            || !holds_code(opening_tag)
            || doc.child_of_unformatted_block(m)
        {
            return html[m.start..m.end].to_string();
        }

        // The contents go below the line the tag is on, also when the tag
        // follows other markup there, as in `<span>a</span><script>`.
        let tag_start = m.start + leading.len();
        let line_start = html[..tag_start].rfind('\n').map_or(0, |i| i + 1);
        let before_tag = &html[line_start..tag_start];
        let indent = &before_tag[..before_tag.len() - before_tag.trim_start_matches(' ').len()];
        let (masked, replacements) = mask_template_tags(source);
        let beautified = beautify_indented(&masked, beautify, indent);
        let beautified = without_blank_lines_before_tags(&beautified, &replacements);
        let beautified = restore_template_tags(&beautified, &replacements);
        format!("{leading}{opening_tag}{}\n{indent}", py_rstrip(&beautified))
    };

    let mut output = String::with_capacity(html.len());
    let mut previous_end = 0;
    // blanking keeps the length, so the offsets are those of the document
    pattern.captures_each(&mask_raw_text_bodies(html, true), |block| {
        output.push_str(&html[previous_end..block.whole().start]);
        output.push_str(&format_block(&block));
        previous_end = block.whole().end;
        true
    });
    output.push_str(&html[previous_end..]);
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_blank_line_goes_before_a_masked_tag() {
        let replacements = vec![("M0__".to_string(), String::new())];
        let clean = |text| without_blank_lines_before_tags(text, &replacements);
        assert_eq!(clean("\na\n \n  /*M0__*/ \nb"), "\na\n  /*M0__*/ \nb");
        assert_eq!(clean("\na\n\n\n/*M0__*/"), "\na\n\n/*M0__*/");
        assert_eq!(
            clean("\na\n\n/*M0__*/ b\n\n/*M1__*/"),
            "\na\n\n/*M0__*/ b\n\n/*M1__*/"
        );
        // the text starts on the line of the tag before it
        assert_eq!(clean(" \n/*M0__*/"), " \n/*M0__*/");
    }

    #[test]
    fn lines_the_beautifier_does_not_own_keep_their_indent() {
        let beautify = |source: &str, level: i64| {
            source
                .lines()
                .map(|line| match line.trim_start() {
                    "own" => format!("{}own", " ".repeat(level as usize)),
                    _ => line.to_string(),
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        assert_eq!(
            beautify_indented("own\n text", &beautify, "  "),
            "\n   own\n text"
        );
        assert_eq!(
            beautify_indented("own\n text", &beautify, ""),
            "\n own\n text"
        );
    }
}
