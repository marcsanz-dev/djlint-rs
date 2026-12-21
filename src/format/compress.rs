//! Rewrite each tag's attributes on one line, with its spacing normalised.
//! Port of `djlint/formatter/compress.py`.

use std::borrow::Cow;

use crate::config::Config;
use crate::engine::Doc;
use crate::format::attributes::{normalize_attributes, sort_attributes};
use crate::format::class_attributes::encode_attribute_newlines;
use crate::helpers::mask_raw_text_bodies;
use crate::patterns::{const_set, python_re, python_set};
use crate::re::{Caps, Span};
use crate::text::{char_len, py_isspace, py_rstrip, py_splitlines, py_strip};
use crate::tokenizer::{TagToken, tokenize_tags};

/// `_normalize_spacing`: drop the slack around "=" and between the
/// attributes of a tag.
///
/// Rebuilding the attributes drops it, so a tag measured with the slack is
/// spread and then measures short enough to be put back on one line,
/// spreading again on the next run. A tag that stays as written keeps its
/// spacing: quoted values and template tags are matched first, so their own
/// whitespace is left alone either way.
fn normalize_spacing(attributes: String, config: &Config) -> String {
    if (char_len(py_strip(&attributes)) as i64) < config.max_attribute_length {
        return attributes;
    }
    python_re("formatter/compress", "_LOOSE_ATTRIBUTE_SPACING_PATTERN").sub(&attributes, |m| {
        let whole = m.whole();
        let text = &attributes[whole.start..whole.end];
        match py_strip(text) {
            "" => " ",
            "=" => "=",
            _ => text,
        }
        .to_string()
    })
}

fn same_length_blank(m: &Caps) -> String {
    let whole = m.whole();
    " ".repeat(whole.end - whole.start)
}

/// `_tokenizer_source`: blank out what the tag tokenizer should not read as
/// markup.
///
/// A raw text element holds text: the "<" of `var s = "<div>"` inside a
/// `<script>` opens no tag, and rewriting it would change what the page
/// shows. Template comments are skipped for the same reason. Each is
/// replaced by a blank of the same (byte) length, so a token's offsets still
/// index the original html.
fn tokenizer_source(html: &str, config: &Config) -> String {
    let mut source = mask_raw_text_bodies(html, false);
    let profiles = python_set("formatter/compress", "_TEMPLATE_COMMENT_PROFILES");
    if !profiles.contains(&config.profile) {
        return source;
    }

    if source.contains("{#") {
        source = config
            .unformatted_blocks_pattern()
            .sub(&source, same_length_blank);
    }
    if source.contains("comment") {
        source = python_re("formatter/compress", "_TEMPLATE_COMMENT_BLOCK_PATTERN")
            .sub(&source, same_length_blank);
    }
    source
}

/// `_fix_case`: a known tag name in lowercase.
fn fix_case<'a>(tag: &'a str, config: &Config) -> Cow<'a, str> {
    if config.ignore_case {
        return Cow::Borrowed(tag);
    }
    let lowered = tag.to_lowercase();
    if const_set("HTML_TAG_NAMES").contains(&lowered) {
        Cow::Owned(lowered)
    } else if lowered == "doctype" {
        Cow::Borrowed("DOCTYPE")
    } else {
        Cow::Borrowed(tag)
    }
}

/// `compress_html`: the document with the attributes of every tag flattened
/// back to one line and their values quoted.
pub fn compress_html(html: &str, config: &Config) -> String {
    let source = tokenizer_source(html, config);
    let doc = Doc::new(html, "", config);
    let mut output = String::with_capacity(html.len());
    let mut previous_end = 0;
    for token in tokenize_tags(&source) {
        output.push_str(&html[previous_end..token.start]);
        clean_tag(&doc, &source, &token, &mut output);
        previous_end = token.end;
    }
    output.push_str(&html[previous_end..]);
    output
}

/// `_clean_tag`: flatten multiline attributes back to one line and quote
/// values.
///
/// A tag opening an ignored block still has its own attributes formatted, so
/// `<textarea class="..." id="...">` is tidied while its contents are left
/// alone.
fn clean_tag(doc: &Doc, source: &str, token: &TagToken, output: &mut String) {
    let (config, html) = (doc.config, doc.html);
    let span = Span {
        start: token.start,
        end: token.end,
    };
    if doc.child_of_unformatted_block(span) {
        output.push_str(&html[token.start..token.end]);
        return;
    }

    let tag = fix_case(token.name(source), config);

    // A template comment after the last attribute was blanked for the
    // tokenizer, which ends the attributes before it; it is still part of
    // the tag and is kept where it was written.
    let mut attributes_end = token.attributes_end;
    let close = if token.self_closing { '/' } else { '>' };
    if let Some(close) = source[attributes_end..token.end].rfind(close) {
        let close = attributes_end + close;
        attributes_end += py_rstrip(&html[attributes_end..close]).len();
    }

    output.push_str(&html[token.start..token.name_start]);
    output.push_str(&tag);

    let raw_attributes = &html[token.name_end..attributes_end];
    if !raw_attributes.is_empty() {
        if raw_attributes.starts_with(py_isspace) {
            output.push(' ');
        }
        let flattened = py_splitlines(py_strip(&encode_attribute_newlines(raw_attributes, config)))
            .into_iter()
            .map(py_strip)
            .collect::<Vec<_>>()
            .join(" ");
        let normalized = normalize_attributes(config, &flattened);
        let sorted = sort_attributes(config, &normalized);
        output.push_str(&normalize_spacing(sorted, config));
    }

    let is_void = || const_set("HTML_VOID_ELEMENTS").contains(&tag.to_lowercase());
    let self_closing = token.self_closing || (config.close_void_tags && is_void());
    output.push_str(if self_closing { " />" } else { ">" });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::attributes::tests::config;

    // The expected values are what djLint's `compress_html` returns.

    #[test]
    fn tags_are_flattened_outside_comments_and_scripts() {
        let config = config(|o| {
            o.profile = Some("django".to_string());
            o.close_void_tags = true;
        });
        assert_eq!(
            compress_html(
                "<DIV\n  CLASS=\" a  b \"\n  id = x>{# <DIV  A> #}<Br><script a=1>\"<DIV>\"</script>",
                &config
            ),
            "<div class=\"a b\" id=\"x\">{# <DIV  A> #}<br /><script a=\"1\">\"<DIV>\"</script>"
        );
        // a comment after the last attribute stays in the tag
        assert_eq!(
            compress_html("<a href=\"x\" {# y #} >", &config),
            "<a href=\"x\" {# y #}>"
        );
    }

    #[test]
    fn slack_is_dropped_from_long_tags() {
        let config = config(|o| o.max_attribute_length = Some(3));
        assert_eq!(
            compress_html("<!DOCtype HTML><My-Tag a=\"1\"   b  =  \"2 \">", &config),
            "<!DOCTYPE HTML><My-Tag a=\"1\" b=\"2 \">"
        );
    }
}
