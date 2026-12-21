//! What the formatter must leave alone: ignored blocks as seen from one
//! line, and template tags and `djlint:off` blocks swapped for markers.
//! Ported from djLint's `helpers.py`.
//!
//! The checks that place a span in the whole document are methods of
//! `engine::Doc` (`inside_ignored_block`, `inside_html_attribute`...).

use std::sync::LazyLock;

use crate::config::Config;
use crate::engine::inside_non_overlapping_span;
use crate::patterns::{helper_re, settings_str};
use crate::re::{Caps, Re, Span, flags};
use crate::text::{py_lstrip, py_strip};

/// `ignored_block_opening_start`: where the line opens an ignored block it
/// does not close.
pub fn ignored_block_opening_start(config: &Config, item: &str) -> Option<usize> {
    if !item.contains(['<', '{']) {
        return None;
    }
    let mut inline: Option<Vec<(usize, usize)>> = None;
    for m in config.ignored_block_opening_pattern().find_iter(item) {
        let inline = inline.get_or_insert_with(|| {
            config
                .ignored_blocks_inline_pattern()
                .find_iter(item)
                .map(|block| (block.start, block.end))
                .collect()
        });
        // the marker's last character (always ASCII)
        if !inside_non_overlapping_span(inline, m.end - 1, m.end) {
            return Some(m.start);
        }
    }
    None
}

/// `is_ignored_block_opening`.
pub fn is_ignored_block_opening(config: &Config, item: &str) -> bool {
    ignored_block_opening_start(config, item).is_some()
}

/// `_past_inline_blocks`: what is left of the line beyond every block it
/// opens and closes.
fn past_inline_blocks<'a>(item: &'a str, inline_blocks: &Re) -> &'a str {
    match inline_blocks.find_iter(item).last() {
        Some(last) => &item[last.end..],
        None => item,
    }
}

/// `is_raw_text_block_opening`: whether the line opens a raw text element
/// it does not close.
pub fn is_raw_text_block_opening(config: &Config, item: &str) -> bool {
    let rest = past_inline_blocks(item, config.raw_text_inline_imsx_pattern());
    config.raw_text_opening_pattern().is_match(rest)
}

/// `is_raw_text_block_closing`: whether the line closes a raw text element
/// opened on an earlier one.
pub fn is_raw_text_block_closing(config: &Config, item: &str) -> bool {
    let rest = past_inline_blocks(item, config.raw_text_inline_ix_pattern());
    config.raw_text_closing_pattern().is_match(rest)
}

/// `is_safe_closing_tag`: whether the line closes an ignored block and can
/// still be indented.
pub fn is_safe_closing_tag(config: &Config, item: &str) -> bool {
    let rest = past_inline_blocks(item, config.safe_closing_block_pattern());
    config.safe_closing_tag_pattern().is_match(rest)
}

/// `is_ignored_block_closing`: whether the line closes an ignored block
/// opened on an earlier one.
pub fn is_ignored_block_closing(config: &Config, item: &str) -> bool {
    let rest = past_inline_blocks(item, config.ignored_inline_blocks_ix_pattern());
    config
        .ignored_block_closing_anywhere_pattern()
        .is_match(rest)
        || ((rest.contains("-->") || rest.contains("#}"))
            && config
                .ignored_block_closing_at_start_pattern()
                .match_start(rest)
                .is_some())
}

/// `inside_protected_trans_block`: whether the match closes a trans block
/// whose contents keep their form.
pub fn inside_protected_trans_block(config: &Config, html: &str, m: Span) -> bool {
    let closing = config.ignored_trans_blocks_closing_pattern();
    let text = &html[m.start..m.end];
    let Some(close_block) = closing.find_at(text, 0) else {
        return false;
    };
    let html = &html[..m.end];
    let non_trimmed = config.ignored_trans_blocks_pattern().find_iter(html).last();
    let trimmed = config.trans_trimmed_blocks_pattern().find_iter(html).last();
    match (non_trimmed, trimmed) {
        (Some(open), trimmed) if trimmed.is_none_or(|t| open.end > t.end) => {
            if config.ignored_trans_blocks_pattern().is_match(text) {
                return closing.is_match(&html[open.end..]);
            }
            // djLint compares an offset in the match with one in the
            // document here; so does the port.
            chars_before(text, close_block.end) <= chars_before(html, open.end)
        }
        (_, Some(trimmed)) => chars_before(text, close_block.end) > chars_before(html, trimmed.end),
        _ => false,
    }
}

fn chars_before(text: &str, offset: usize) -> usize {
    crate::text::char_len(&text[..offset])
}

/// Pieces of the document and the markers that stand for them.
pub type Masked = Vec<(String, String)>;

fn unused_prefix(html: &str, prefix: &str) -> String {
    let mut prefix = prefix.to_string();
    while html.contains(&prefix) {
        prefix.insert(0, '_');
    }
    prefix
}

/// `mask_template_tags`: hide template tags from formatters that parse js
/// or css.
pub fn mask_template_tags(html: &str) -> (String, Masked) {
    static PATTERN: LazyLock<Re> = LazyLock::new(|| {
        let source = format!(
            r"(?:{})|\{{\#(?:(?!\#\}}).)*\#\}}",
            settings_str("_TEMPLATE_TAGS")
        );
        Re::new(&source, flags::I | flags::S | flags::X).expect("the template tag pattern compiles")
    });
    let mut masked = Masked::new();
    if !["{%", "{{", "{#"].iter().any(|open| html.contains(open)) {
        return (html.to_string(), masked);
    }
    let prefix = unused_prefix(html, "__DJLINT_TEMPLATE_TAG_");
    let output = PATTERN.sub(html, |caps: &Caps| {
        let m = caps.whole();
        let marker = format!("{prefix}{}__", masked.len());
        masked.push((marker.clone(), html[m.start..m.end].to_string()));
        let line_start = html[..m.start].rfind('\n').map_or(0, |i| i + 1);
        let line_end = html[m.end..].find('\n').map_or(html.len(), |i| m.end + i);
        if py_strip(&html[line_start..m.start]).is_empty()
            && py_strip(&html[m.end..line_end]).is_empty()
        {
            return format!("/*{marker}*/");
        }
        marker
    });
    (output, masked)
}

/// `restore_template_tags`.
pub fn restore_template_tags(html: &str, masked: &[(String, String)]) -> String {
    let mut html = html.to_string();
    for (marker, text) in masked {
        html = html
            .replace(&format!("/*{marker}*/"), text)
            .replace(marker, text);
    }
    html
}

/// `mask_unformatted_blocks`: hide `djlint:off` blocks from the pipeline.
pub fn mask_unformatted_blocks(html: &str) -> (String, Masked) {
    let mut masked = Masked::new();
    if !html.contains("djlint:") {
        return (html.to_string(), masked);
    }
    let prefix = unused_prefix(html, "__DJLINT_UNFORMATTED_BLOCK_");
    let inside_opening_tag = |index: usize| {
        let Some(tag) = html[..index].rfind('<') else {
            return false;
        };
        html[..index].rfind('>').is_none_or(|end| tag > end)
            && helper_re("_OPENING_HTML_TAG_PATTERN")
                .match_start(&html[tag..])
                .is_some()
    };
    let output = helper_re("_UNFORMATTED_BLOCK_PATTERN").sub(html, |caps: &Caps| {
        let m = caps.whole();
        let mut marker = format!("{prefix}{}__", masked.len());
        let mut text = html[m.start..m.end].to_string();
        if !inside_opening_tag(m.start) {
            marker = format!("/*{marker}*/");
        } else {
            let line_start = html[..m.start].rfind('\n').map_or(0, |i| i + 1);
            let leading = &html[line_start..m.start];
            if !leading.is_empty() && py_strip(leading).is_empty() {
                text = format!("\n{leading}{text}");
            }
        }
        masked.push((marker.clone(), text));
        marker
    });
    (output, masked)
}

/// `restore_unformatted_blocks`: put the masked blocks back.
pub fn restore_unformatted_blocks(html: &str, masked: &[(String, String)]) -> String {
    let mut html = html.to_string();
    for (marker, text) in masked {
        if html.contains(marker) {
            html = restore_unformatted_block(&html, marker, text);
        }
    }
    html
}

/// Every occurrence of a marker is replaced; one alone on its line also
/// moves the block's first line, and its `djlint:on`, to the marker's
/// indentation.
fn restore_unformatted_block(html: &str, marker: &str, text: &str) -> String {
    let blank = |c: char| c == ' ' || c == '\t';
    let mut lines: Vec<String> = Vec::new();
    for line in html.split('\n') {
        if line.trim_matches(blank) != marker {
            lines.push(line.to_string());
            continue;
        }
        let indent = &line[..line.len() - line.trim_start_matches(blank).len()];
        let mut block: Vec<String> = text.split('\n').map(str::to_string).collect();
        block[0] = format!("{indent}{}", py_lstrip(&block[0]));
        let last = block.last_mut().expect("split gives at least one line");
        if last.contains("djlint:on") {
            *last = format!("{indent}{}", py_lstrip(last));
        }
        lines.push(block.join("\n"));
    }
    let html = lines.join("\n");
    if !text.starts_with('\n') {
        return html.replace(marker, text);
    }
    // the block brings the whitespace before it
    let mut out = String::with_capacity(html.len());
    let mut rest = html.as_str();
    while let Some(at) = rest.find(marker) {
        out.push_str(rest[..at].trim_end_matches(blank));
        out.push_str(text);
        rest = &rest[at + marker.len()..];
    }
    out.push_str(rest);
    out
}
