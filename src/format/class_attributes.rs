//! Significant line breaks of attribute values and template strings, held
//! behind markers while the formatter works on lines. Port of
//! `djlint/formatter/class_attributes.py`.
//!
//! An attribute value reaches the page as it stands, so joining its lines
//! changes the document: a `title` tooltip loses a line, hyperscript (`_`)
//! loses a command separator, and a `data-` value read by script comes back
//! different. Only values holding a token list or css are joined; every
//! other value keeps its breaks behind an internal marker until formatting
//! is done. A string written across lines inside a template tag is held the
//! same way: the whitespace after its line breaks is part of its value.

use std::borrow::Cow;

use crate::config::Config;
use crate::helpers::mask_raw_text_bodies;
use crate::patterns::{const_str, python_re, python_str};
use crate::re::{Caps, Re};
use crate::text::{char_len, py_splitlines, py_strip};

const MIN_MULTILINE_CLASS_LINES: usize = 2;

fn module_re(name: &str) -> &'static Re {
    python_re("formatter/class_attributes", name)
}

/// `CLASS_ATTRIBUTE_NEWLINE`: a line break kept between the classes of a
/// `class` value.
pub fn class_attribute_newline() -> &'static str {
    python_str("formatter/class_attributes", "CLASS_ATTRIBUTE_NEWLINE")
}

/// `VERBATIM_ATTRIBUTE_NEWLINE`: a line break of any other value.
pub fn verbatim_attribute_newline() -> &'static str {
    python_str("formatter/class_attributes", "VERBATIM_ATTRIBUTE_NEWLINE")
}

/// `TEMPLATE_STRING_NEWLINE`: a line break in a string of a template tag.
fn template_string_newline() -> &'static str {
    python_str("formatter/class_attributes", "TEMPLATE_STRING_NEWLINE")
}

/// `_sub_outside_template_tags` with a space as the replacement: rewrite a
/// value's own text, leaving each template tag in it as written.
///
/// A template tag in a value is code, and its strings mean what they say:
/// collapsing the spaces of `class="x {{ "a  b" }}"` changed the string. Its
/// line breaks are held behind the marker, as the value's would be, so that
/// flattening the tag's attributes does not join them either.
fn collapse_outside_template_tags(pattern: &Re, value: &str) -> String {
    let collapse = |text: &str| pattern.sub(text, |_| " ".to_string());
    if !value.contains('{') {
        return collapse(value);
    }
    let mut out = String::with_capacity(value.len());
    let mut last_end = 0;
    for tag in module_re("_TEMPLATE_TAG_WHOLE_PATTERN").find_iter(value) {
        out.push_str(&collapse(&value[last_end..tag.start]));
        out.push_str(&hold_line_breaks(&value[tag.start..tag.end]));
        last_end = tag.end;
    }
    out.push_str(&collapse(&value[last_end..]));
    out
}

fn hold_line_breaks(text: &str) -> String {
    text.replace('\n', verbatim_attribute_newline())
}

/// `split_outside_template_tags`: split a value at a separator written
/// outside its template tags.
pub fn split_outside_template_tags<'a>(value: &'a str, separator: &str) -> Vec<&'a str> {
    if !value.contains('{') {
        return value.split(separator).collect();
    }
    let masked = mask_template_code(value);
    let mut parts = Vec::new();
    let mut start = 0;
    for (position, _) in masked.match_indices(separator) {
        parts.push(&value[start..position]);
        start = position + separator.len();
    }
    parts.push(&value[start..]);
    parts
}

/// `split_css_list`: split a css value at an (ASCII) separator between its
/// entries.
///
/// A separator inside a template tag, string, comment, parentheses or braces
/// belongs to an entry, as the comma of `max(1vw, 2px)`, the semicolon of
/// `url(data:image/png;base64,...)` or the comma of Mako's `${x | n,h}`
/// does: css itself has no braces in these values, so they hold template
/// code. A closer only closes the opener it matches, so the `}` of
/// `url(/a}b;c.png)` stays inside the url. A character reference is read as
/// the one character it names, so the semicolon ending `&quot;` ends no
/// declaration, and `&quot;` or `&#92;` opens a string or escapes as `"` or a
/// backslash does. Past a string, comment, parenthesis or brace left open,
/// the value is not split any further.
pub fn split_css_list(value: &str, separator: u8) -> Vec<&str> {
    let masked = if value.contains('{') {
        Cow::Owned(mask_template_code(value))
    } else {
        Cow::Borrowed(value)
    };
    let (masked, starts) = read_references(&masked);
    let bytes = masked.as_bytes();
    let start_of = |position: usize| starts.as_ref().map_or(position, |starts| starts[position]);

    let mut parts = Vec::new();
    let mut start = 0;
    let mut closers: Vec<u8> = Vec::new();
    let mut quote: Option<u8> = None;
    let mut position = 0;
    while position < bytes.len() {
        let byte = bytes[position];
        if byte == b'\\' {
            // Skipping one byte of a longer character is as good as skipping
            // it whole: the rest of it matches nothing below.
            position += 1;
        } else if let Some(open) = quote {
            if byte == open {
                quote = None;
            }
        } else if matches!(byte, b'"' | b'\'') {
            quote = Some(byte);
        } else if bytes[position..].starts_with(b"/*") {
            match masked.get(position + 2..).and_then(|rest| rest.find("*/")) {
                Some(end) => position += 2 + end + 1,
                None => break,
            }
        } else if byte == b'(' {
            closers.push(b')');
        } else if byte == b'{' {
            closers.push(b'}');
        } else if closers.last() == Some(&byte) {
            closers.pop();
        } else if byte == separator && closers.is_empty() {
            parts.push(&value[start..start_of(position)]);
            start = start_of(position) + 1;
        }
        position += 1;
    }
    parts.push(&value[start..]);
    parts
}

/// `_read_references`: read each character reference as one character, and
/// say where each byte of the result starts in the value (`None` when it is
/// the value itself).
///
/// A reference to a quote or backslash reads as that character, any other
/// as "_".
fn read_references(value: &str) -> (Cow<'_, str>, Option<Vec<usize>>) {
    if !value.contains('&') {
        return (Cow::Borrowed(value), None);
    }
    let mut text = String::with_capacity(value.len());
    let mut starts = Vec::with_capacity(value.len());
    let mut position = 0;
    for reference in module_re("_CHARACTER_REFERENCE_PATTERN").captures_all(value) {
        let whole = reference.whole();
        text.push_str(&value[position..whole.start]);
        text.push(referenced_character(&reference));
        starts.extend(position..=whole.start);
        position = whole.end;
    }
    text.push_str(&value[position..]);
    starts.extend(position..value.len());
    (Cow::Owned(text), Some(starts))
}

fn referenced_character(reference: &Caps) -> char {
    if reference.get(1).is_some() {
        '"'
    } else if reference.get(2).is_some() {
        '\''
    } else if reference.get(3).is_some() {
        '\\'
    } else {
        '_'
    }
}

/// `_mask_template_tags`: template tags and mako expressions as runs of "_"
/// of the same (byte) length.
fn mask_template_code(value: &str) -> String {
    module_re("_TEMPLATE_CODE_PATTERN").sub(value, |tag| {
        let tag = tag.whole();
        "_".repeat(tag.end - tag.start)
    })
}

/// `encode_attribute_newlines`: replace significant attribute line breaks
/// with internal markers.
///
/// A `class` value is normalized here too: it is a list of tokens, so the
/// whitespace between them and at its edges says nothing.
pub fn encode_attribute_newlines(attributes: &str, config: &Config) -> String {
    if !attributes.contains('\n') && !module_re("_CLASS_ATTRIBUTE_PATTERN").is_match(attributes) {
        return attributes.to_string();
    }

    let collapsible_whitespace: Vec<char> = const_str("COLLAPSIBLE_WHITESPACE").chars().collect();
    let mut out = String::with_capacity(attributes.len());
    let mut last_end = 0;

    config.attribute_pattern().captures_each(attributes, |m| {
        let (Some(name), Some(value)) = (m.text(attributes, 1), m.text(attributes, 2)) else {
            return true;
        };
        let lowered = name.to_lowercase();
        let Some(quote) = value.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
            return true;
        };
        if !value.ends_with(quote) || (!value.contains('\n') && lowered != "class") {
            return true;
        }
        let content = value.get(1..value.len() - 1).unwrap_or("");

        let encoded_value = if lowered == "class" && config.preserve_class_newlines {
            let class_lines: Vec<&str> = py_splitlines(content)
                .into_iter()
                .map(py_strip)
                .filter(|line| !line.is_empty())
                .collect();
            if class_lines.len() < MIN_MULTILINE_CLASS_LINES {
                class_lines.join(" ")
            } else {
                class_lines.join(class_attribute_newline())
            }
        } else if config.format_attribute_js_json
            && config
                .format_attribute_js_json_pattern()
                .match_start(name)
                .is_some()
        {
            // The js/json formatter lays the value out.
            return true;
        } else {
            match lowered.as_str() {
                "class" => {
                    collapse_outside_template_tags(module_re("_COLLAPSIBLE_RUN_PATTERN"), content)
                        .trim_matches(collapsible_whitespace.as_slice())
                        .to_string()
                }
                "style" => {
                    collapse_outside_template_tags(module_re("_LINE_BREAK_RUN_PATTERN"), content)
                        .trim_matches(collapsible_whitespace.as_slice())
                        .to_string()
                }
                "srcset" | "data-srcset" | "sizes" => {
                    // Its own line breaks are layout, but not those in a
                    // template string, as in srcset="{{ f("a
                    //   b") }} 2x".
                    let held = module_re("_TEMPLATE_TAG_WHOLE_PATTERN").sub(content, |tag| {
                        let tag = tag.whole();
                        hold_line_breaks(&content[tag.start..tag.end])
                    });
                    if held == content {
                        return true;
                    }
                    held
                }
                _ => hold_line_breaks(content),
            }
        };

        let whole = m.whole();
        out.push_str(&attributes[last_end..whole.start]);
        out.push_str(name);
        out.push('=');
        out.push(quote);
        out.push_str(&encoded_value);
        out.push(quote);
        last_end = whole.end;
        true
    });

    out.push_str(&attributes[last_end..]);
    out
}

/// `multiline_template_tag_spans`: where each template tag written across
/// lines starts and ends.
///
/// Read as strings across lines are found, so a closer in a string does not
/// end the tag, and comments and raw text bodies are left out. A mako
/// `${...}` expression counts too, up to the brace that balances its own.
pub fn multiline_template_tag_spans(html: &str) -> Vec<(usize, usize)> {
    if !html.contains('\n') || !["{{", "{%", "${"].iter().any(|open| html.contains(open)) {
        return Vec::new();
    }
    let scanned = mask_raw_text_bodies(html, false);
    let mut spans = multiline_tags(&scanned);
    if scanned.contains("${") {
        spans.extend(
            module_re("_MAKO_EXPRESSION_PATTERN")
                .find_iter(&scanned)
                .filter(|expression| scanned[expression.start..expression.end].contains('\n'))
                .map(|expression| (expression.start, expression.end)),
        );
    }
    spans
}

/// The template tags written across lines, comments left out.
fn multiline_tags(scanned: &str) -> Vec<(usize, usize)> {
    let pattern = module_re("_TEMPLATE_TAG_PATTERN");
    let mut tags = Vec::new();
    pattern.captures_each(scanned, |tag| {
        let whole = tag.whole();
        if tag.named_span(pattern, "comment").is_none()
            && scanned[whole.start..whole.end].contains('\n')
        {
            tags.push((whole.start, whole.end));
        }
        true
    });
    tags
}

/// `encode_template_string_newlines`: hold the line breaks of a string
/// inside a template tag behind a marker.
///
/// The whitespace after such a break is part of the string, but every pass
/// that lays out lines would strip or indent it as layout. Behind the marker
/// the string stays on one line until indenting is done. A raw text body is
/// javascript or css rather than template and is left alone. Most attribute
/// values already hold their breaks behind their own marker; one whose lines
/// are joined or laid out anyway (`class`, `style`, `srcset`, a value
/// formatted as javascript) still has its template strings held.
pub fn encode_template_string_newlines(html: &str) -> String {
    if !html.contains('\n') || (!html.contains("{{") && !html.contains("{%")) {
        return html.to_string();
    }

    let string_pattern = module_re("_TEMPLATE_STRING_PATTERN");
    let mut out = String::with_capacity(html.len());
    let mut last_end = 0;
    let scanned = mask_raw_text_bodies(html, false);
    for (start, end) in multiline_tags(&scanned) {
        if !scanned[start..end].contains(['"', '\'']) {
            continue;
        }
        let tag = &html[start..end];
        out.push_str(&html[last_end..start]);
        out.push_str(&string_pattern.sub(tag, |m| {
            let whole = m.whole();
            let text = &tag[whole.start..whole.end];
            // Only a string (group 1) is encoded, not an escape beside one.
            if m.get(1).is_none() {
                return text.to_string();
            }
            text.replace('\n', template_string_newline())
        }));
        last_end = end;
    }
    out.push_str(&html[last_end..]);
    out
}

/// `restore_template_string_newlines`: restore the line breaks held inside
/// template tag strings.
pub fn restore_template_string_newlines(html: &str) -> String {
    html.replace(template_string_newline(), "\n")
}

/// `restore_verbatim_attribute_newlines`: restore preserved verbatim
/// attribute line breaks.
pub fn restore_verbatim_attribute_newlines(html: &str) -> String {
    html.replace(verbatim_attribute_newline(), "\n")
}

/// `decode_class_attribute_newlines`: restore preserved class attribute line
/// breaks.
pub fn decode_class_attribute_newlines(value: &str, join_space: &str) -> String {
    value.replace(class_attribute_newline(), join_space)
}

/// `restore_class_attribute_newlines`: restore any preserved class line
/// breaks that skipped attribute formatting, lining each class up under the
/// first.
pub fn restore_class_attribute_newlines(html: &str) -> String {
    let marker = class_attribute_newline();
    let mut out = String::with_capacity(html.len());
    let mut pos = 0;
    // The line of the last marker: where it starts, and the class values
    // that open on it with their columns, read once however many markers it
    // holds.
    let mut line_start = 0;
    let mut openings: Option<Vec<(usize, usize)>> = None;

    for (marker_pos, _) in html.match_indices(marker) {
        out.push_str(&html[pos..marker_pos]);
        if let Some(newline) = html[pos..marker_pos].rfind('\n') {
            line_start = pos + newline + 1;
            openings = None;
        }
        let openings = openings.get_or_insert_with(|| {
            let line_end = html[marker_pos..]
                .find('\n')
                .map_or(html.len(), |i| marker_pos + i);
            let (mut at, mut column) = (line_start, 0);
            module_re("_CLASS_ATTRIBUTE_PATTERN")
                .find_iter(&html[line_start..line_end])
                .map(|m| {
                    column += char_len(&html[at..line_start + m.end]);
                    at = line_start + m.end;
                    (at, column)
                })
                .collect()
        });
        let indent_size = match openings.partition_point(|&(end, _)| end <= marker_pos) {
            0 => {
                let line = &html[line_start..marker_pos];
                line.rfind(['"', '\''])
                    .map_or(1, |quote| char_len(&line[..=quote]))
            }
            n => openings[n - 1].1,
        };

        out.push('\n');
        out.extend(std::iter::repeat_n(' ', indent_size));
        pos = marker_pos + marker.len();
    }
    out.push_str(&html[pos..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::attributes::tests::config;

    // The expected values are what djLint's functions return.

    #[test]
    fn css_lists_split_between_entries() {
        let value =
            "a:url(data:x;y);b:\"p;q\";c:&quot;r;s&quot;;d:{{ t;u }};/* v;w */e;ñ:\\;f;(g;h";
        assert_eq!(
            split_css_list(value, b';'),
            [
                "a:url(data:x;y)",
                "b:\"p;q\"",
                "c:&quot;r;s&quot;",
                "d:{{ t;u }}",
                "/* v;w */e",
                "ñ:\\;f",
                "(g;h"
            ]
        );
    }

    #[test]
    fn separators_in_template_tags_do_not_split() {
        assert_eq!(
            split_outside_template_tags("{{ f(\"w, x\") }} 1w, b 2w", "w,"),
            ["{{ f(\"w, x\") }} 1", " b 2w"]
        );
    }

    #[test]
    fn attribute_line_breaks_are_joined_or_held() {
        assert_eq!(
            encode_attribute_newlines(
                " class=\"a\n  {{ \"x  y\" }}   b\" title=\"p\n q\" srcset=\"a 1x,\n b 2x\" style=\"a: 1;\n  b\"",
                &config(|_| {})
            ),
            " class=\"a {{ \"x  y\" }} b\" title=\"p\0DJLINT_ATTR_NEWLINE\0 q\" srcset=\"a 1x,\n b 2x\" style=\"a: 1; b\""
        );
        assert_eq!(
            encode_attribute_newlines(
                " class=\"a b\n\n  c \"",
                &config(|o| o.preserve_class_newlines = true)
            ),
            " class=\"a b\0DJLINT_CLASS_NEWLINE\0c\""
        );
    }

    #[test]
    fn only_template_strings_are_held() {
        let html =
            "<p>{{ \"a\n b\" }}{# \"a\n b\" #}{% x '%}\n' \\\"\n %}<script>{{ \"a\n\" }}</script>";
        let encoded = encode_template_string_newlines(html);
        assert_eq!(
            encoded,
            "<p>{{ \"a\0DJLINT_STRING_NEWLINE\0 b\" }}{# \"a\n b\" #}{% x '%}\0DJLINT_STRING_NEWLINE\0' \\\"\n %}<script>{{ \"a\n\" }}</script>"
        );
        assert_eq!(restore_template_string_newlines(&encoded), html);
    }

    #[test]
    fn class_line_breaks_line_up_under_the_value() {
        let html = "ñ<a class=\"x|y|z\">|\n  |".replace('|', "\0DJLINT_CLASS_NEWLINE\0");
        let below = "\n           ";
        assert_eq!(
            restore_class_attribute_newlines(&html),
            format!("ñ<a class=\"x{below}y{below}z\">{below}\n  \n ")
        );
    }

    #[test]
    fn multiline_tags_and_expressions() {
        assert_eq!(
            multiline_template_tag_spans("ñ{{ \"}}\n\" }}{% a %}${ f({\n}) }{# \n #}"),
            [(2, 13), (20, 31)]
        );
    }
}
