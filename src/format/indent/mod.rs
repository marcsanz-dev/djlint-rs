//! Indent every line, and lay out the template tags on it.
//! Port of `djlint/formatter/indent.py`: `tags` respaces the template tags,
//! this file walks over the lines, and `values` lays out `{% set %}` values
//! and function calls.

mod brackets;
mod html_tags;
mod patterns;
mod tags;
mod values;

use std::cell::OnceCell;
use std::collections::HashMap;

pub use patterns::IndentPatterns;

use super::blocks::{
    ignored_block_opening_start, is_ignored_block_closing, is_raw_text_block_closing,
    is_raw_text_block_opening, is_safe_closing_tag,
};
use super::class_attributes::{multiline_template_tag_spans, restore_template_string_newlines};
use crate::config::Config;
use crate::patterns::{const_str, python_re};
use crate::re::Re;
use crate::text::{py_lstrip, py_rstrip};
use brackets::line_brackets;
use html_tags::HtmlTags;

/// A pattern of indent.py.
fn re(name: &str) -> &'static Re {
    python_re("formatter/indent", name)
}

/// The patterns of indent.py the walk over the lines reads, looked up once
/// per document.
struct LinePatterns {
    set_close: &'static Re,
    tag_close_start: &'static Re,
    single_line_template_tag: &'static Re,
    set_open: &'static Re,
    template_tag_close: &'static Re,
    multiline_tag_open: &'static Re,
    multiline_tag_close: &'static Re,
    leading_close_bracket: &'static Re,
    textarea_close: &'static Re,
    line_template_tag: &'static Re,
    trimmed_trans_open: &'static Re,
    trans_close: &'static Re,
}

impl LinePatterns {
    fn new() -> LinePatterns {
        LinePatterns {
            set_close: re("_SET_CLOSE_PATTERN"),
            tag_close_start: re("_TAG_CLOSE_START_PATTERN"),
            single_line_template_tag: re("_SINGLE_LINE_TEMPLATE_TAG_PATTERN"),
            set_open: re("_SET_OPEN_PATTERN"),
            template_tag_close: re("_TEMPLATE_TAG_CLOSE_PATTERN"),
            multiline_tag_open: re("_MULTILINE_TAG_OPEN_PATTERN"),
            multiline_tag_close: re("_MULTILINE_TAG_CLOSE_PATTERN"),
            leading_close_bracket: re("_LEADING_CLOSE_BRACKET_PATTERN"),
            textarea_close: re("_TEXTAREA_CLOSE_PATTERN"),
            line_template_tag: re("_LINE_TEMPLATE_TAG_PATTERN"),
            trimmed_trans_open: re("_TRIMMED_TRANS_OPEN_PATTERN"),
            trans_close: re("_TRANS_CLOSE_PATTERN"),
        }
    }

    /// Whether the line is a whole tag. The quotes inside its template tags
    /// are blanked out first (`_without_template_quotes`).
    ///
    /// The pattern reads an attribute value as quote to quote, so the value
    /// of `value="{{ _("it's") }}"` ended at the quote inside the tag, and
    /// the apostrophe opened another that never closed.
    fn is_single_line_tag(&self, single_line_tag: &Re, line: &str) -> bool {
        let holds_a_template_tag = ["{{", "{%", "${"].iter().any(|open| line.contains(open));
        if !holds_a_template_tag || !line.contains(['"', '\'']) {
            return single_line_tag.is_match(line);
        }
        let without_quotes = self.line_template_tag.sub(line, |caps| {
            let m = caps.whole();
            line[m.start..m.end].replace(['"', '\''], "_")
        });
        single_line_tag.is_match(&without_quotes)
    }
}

/// An open template block.
struct TemplateBlock {
    /// The level at its opening tag.
    saved_level: i64,
    /// The depth delta of its first branch, once that ends.
    branch_delta: Option<i64>,
    /// Whether the branches agree on it.
    consistent: bool,
}

impl TemplateBlock {
    fn opened_at(saved_level: i64) -> TemplateBlock {
        TemplateBlock {
            saved_level,
            branch_delta: None,
            consistent: true,
        }
    }

    /// The level of what is directly inside the innermost open block.
    fn inner_level(stack: &[TemplateBlock]) -> i64 {
        stack.last().map_or(0, |block| block.saved_level + 1)
    }
}

/// A line inside a template tag written across lines holds template code,
/// where `"<a href='x'>"` is a string: spreading its attributes put line
/// breaks into the string, a syntax error in mako. The markup may still
/// render, as with `{{ "<b>"|safe }}` or mako's `HTML()`, so its tags are
/// still counted for indentation. Each such line maps to where markup may
/// start on it, `None` for nowhere, as on a line the tag covers.
fn find_markup_starts(html: &str, lines: &[&str]) -> HashMap<usize, Option<usize>> {
    let mut markup_starts = HashMap::new();
    let tag_spans = multiline_template_tag_spans(html);
    if tag_spans.is_empty() {
        return markup_starts;
    }
    let mut line_starts = Vec::with_capacity(lines.len());
    let mut start = 0;
    for line in lines {
        line_starts.push(start);
        start += line.len() + 1;
    }
    for (span_start, span_end) in tag_spans {
        let first = line_starts.partition_point(|&start| start <= span_start) - 1;
        let last = line_starts.partition_point(|&start| start < span_end) - 1;
        for line_index in first + 1..last {
            markup_starts.insert(line_index, None);
        }
        markup_starts.insert(last, Some(span_end - line_starts[last]));
    }
    markup_starts
}

/// Close the `count` innermost open html tags, and say how many of them
/// give an indent level back.
fn close_html_tags(open_html_indents: &mut Vec<bool>, count: usize) -> i64 {
    let kept = open_html_indents.len().saturating_sub(count);
    open_html_indents
        .drain(kept..)
        .filter(|&indented| indented)
        .count() as i64
}

/// Indent raw code.
pub fn indent_html(html: &str, config: &Config) -> String {
    let html = tags::normalize_tags(html, config);
    let html = indent_lines(&html, config);
    // The strings are whole again before sets and calls are laid out, which
    // read their values as data.
    let html = values::format_values(restore_template_string_newlines(&html), config);

    let whitespace: Vec<char> = const_str("COLLAPSIBLE_WHITESPACE").chars().collect();
    let mut html = html.as_str();
    if !config.preserve_blank_lines {
        html = html.trim_start_matches(whitespace.as_slice());
    }
    format!("{}\n", html.trim_end_matches(whitespace.as_slice()))
}

/// The walk over the lines.
///
/// `template_block_stack` holds the open template blocks. Closing one
/// restores the level it was opened at, so html tags left unclosed inside
/// it, such as a conditionally rendered wrapper, do not leak indentation to
/// the siblings that follow.
///
/// `open_html_indents` holds one entry per html tag left open by an earlier
/// line, saying whether closing it gives an indent level back. A line is
/// only indented when it starts with the opening tag, so a tag opened after
/// text on its line owes nothing. A close with nothing to pair against, from
/// a tag opened before this file or from unbalanced markup, dedents all the
/// same.
///
/// A line closing more tags than it opens still owes a dedent, whatever
/// whole tag happens to end it, as in `</b><small></small>`. A branch tag
/// such as `{% else %}` or `{% elif %}` instead aligns with its block,
/// whatever html the rest of its line closes.
///
/// A line starting with a template block it leaves open indents what follows,
/// even when the rest of it looks like a single-line tag, as in
/// `{% call modal("<b>" ~ n ~ "</b>") %}` or `{% if a %}<b>x</b>`.
///
/// Markup written after the end of a verbatim block, as in `</pre> <span>x`,
/// is real markup: the line was skipped as raw, so what it leaves open is
/// tracked once the block ends, or the tags closing it later take levels
/// from tags opened before the block.
fn indent_lines(html: &str, config: &Config) -> String {
    let lines: Vec<&str> = html.split('\n').collect();
    let markup_starts = find_markup_starts(html, &lines);

    let patterns = &config.format_patterns().indent;
    let line_patterns = LinePatterns::new();
    let template_indent = config.template_indent_imx_pattern();
    let template_unindent = config.template_unindent_imx_pattern();
    let html_tags = HtmlTags::new(config, patterns);
    let count = |pattern: &Re, text: &str| pattern.find_iter(text).count();
    let formatted_item = |item| {
        if config.preserve_leading_space {
            py_lstrip(item)
        } else {
            item
        }
    };
    // The text written at a level; one below zero has no indentation.
    let at_level = |level: i64, text: &str| {
        let mut line = config.indent.repeat(level.max(0) as usize);
        line.push_str(text);
        line.push('\n');
        line
    };

    let mut output = String::with_capacity(html.len() + html.len() / 4);
    let mut indent_level = 0i64;
    let mut in_set_tag = false;
    // The level of the line that opened the set tag, which its closing line
    // returns to however many brackets the lines between left open.
    let mut set_tag_level = 0i64;
    // The quote of a string in the set tag's value that a line left open.
    let mut set_quote = None;
    let mut in_multiline_tag = false;
    let mut multiline_tag_level = 0i64;
    let mut multiline_tag_is_block = false;
    // For each bracket the multiline tag's value has open, the level of the
    // line that opened it, and the quote of a string a line left open.
    let mut multiline_brackets: Vec<i64> = Vec::new();
    let mut multiline_quote = None;
    let mut is_raw_first_line = false;
    let mut in_raw_text_tag = false;
    let mut is_block_raw = false;

    let mut ignored_level = 0usize;
    // Trimmed blocktrans blocks opened inside the current ignored block.
    let mut open_trimmed_trans = 0usize;

    let mut template_block_stack: Vec<TemplateBlock> = Vec::new();
    // How many template blocks are open. The tags inside an ignored block
    // are not counted, but the ones that open and close it are, as a pair.
    // At zero an end tag closes nothing.
    let mut open_template_blocks = 0usize;

    let mut open_html_indents: Vec<bool> = Vec::new();

    for (line_index, &item) in lines.iter().enumerate() {
        let stripped_item = py_lstrip(item);
        // The patterns for html and template tags match nothing without one
        // of these, which spares most text lines from them.
        let holds_tags = item.contains(['<', '{']);
        let markup_start = markup_starts.get(&line_index).copied().unwrap_or(Some(0));
        let no_template_block_open = open_template_blocks == 0;
        let mut closes_safely = is_safe_closing_tag(config, item);
        let ignored_block_start = ignored_block_opening_start(config, item);
        let was_block_raw = is_block_raw;
        let mut dedent_after = 0i64;
        let indent_level_before = indent_level;
        let mut opened_html = 0usize;
        let mut unclosed_closes = 0usize;
        let mut html_dedent = 0i64;
        let mut indented_closes = 0i64;
        let mut closes_nothing_indented = false;
        let mut closed_a_template_block = false;

        let unclosed_html_tag = OnceCell::new();
        let starts_unclosed_html_tag =
            || *unclosed_html_tag.get_or_init(|| html_tags.starts_unclosed_html_tag(item));
        let starts_with_end_tag =
            holds_tags && template_unindent.match_start(stripped_item).is_some();

        if ignored_block_start.is_some() {
            if !is_block_raw {
                is_raw_first_line = true;
            }
            is_block_raw = true;
            ignored_level += 1;
        }

        if is_raw_text_block_opening(config, item) {
            in_raw_text_tag = true;
        }

        let marker_is_shown_as_text =
            closes_safely && in_raw_text_tag && !is_raw_text_block_closing(config, item);
        if marker_is_shown_as_text {
            closes_safely = false;
        }

        if !is_block_raw && (item.contains("{%") || item.contains("{{")) && !starts_with_end_tag {
            let close_count = count(template_unindent, item);
            if close_count > 0 {
                let unopened = close_count.saturating_sub(count(&patterns.template_start, item));
                dedent_after = unopened as i64;
                template_block_stack.truncate(template_block_stack.len().saturating_sub(unopened));
            }
        }

        if !is_block_raw && item.contains('<') {
            (opened_html, unclosed_closes) = html_tags.scan_html_tags(item);
            if unclosed_closes > 0 {
                let any_open = !open_html_indents.is_empty();
                indented_closes = close_html_tags(&mut open_html_indents, unclosed_closes);
                closes_nothing_indented = any_open && indented_closes == 0;
                html_dedent = unclosed_closes.saturating_sub(opened_html) as i64;
            }
        }

        if closes_safely {
            ignored_level = ignored_level.saturating_sub(1);
            if is_block_raw && ignored_level == 0 {
                is_block_raw = false;
            }
        }

        let mut set_leading_closes = false;
        let mut set_depth_change = 0;
        let mut starts_in_set_string = false;
        if in_set_tag {
            starts_in_set_string = set_quote.is_some();
            let brackets = line_brackets(item, set_quote);
            set_leading_closes = brackets.leading > 0;
            set_depth_change = brackets.depth;
            set_quote = brackets.quote;
        }
        // A line of the multiline tag's value sits a level inside the line
        // that opened its innermost open bracket, or inside the tag when
        // none is open. A line that starts by closing that bracket lines up
        // with the line that opened it.
        let mut multiline_close_level = None;
        let mut multiline_opened = 0;
        if in_multiline_tag {
            let brackets = line_brackets(item, multiline_quote);
            multiline_quote = brackets.quote;
            match multiline_brackets.last() {
                Some(&level) if brackets.leading > 0 => {
                    indent_level = level;
                    multiline_close_level = Some(level);
                }
                Some(&level) => indent_level = level + 1,
                None => indent_level = multiline_tag_level + 1,
            }
            multiline_brackets.truncate(multiline_brackets.len().saturating_sub(brackets.closed()));
            multiline_opened = brackets.opened();
        }

        let is_single_line = || {
            patterns.ignored_inline_start.is_match(item)
                || (line_patterns.is_single_line_tag(&patterns.single_line_tag, stripped_item)
                    && !starts_unclosed_html_tag()
                    && !starts_with_end_tag
                    && patterns
                        .tag_unindent_line
                        .match_start(stripped_item)
                        .is_none()
                    && !(template_indent.match_start(stripped_item).is_some()
                        && !template_unindent.is_match(item)))
        };

        let mut line;
        if !is_block_raw && holds_tags && is_single_line() {
            line = at_level(indent_level, formatted_item(item));
        } else if !config.no_set_formatting
            && !is_block_raw
            && in_set_tag
            && line_patterns.set_close.is_match(item)
        {
            in_set_tag = false;
            // A line that starts with a closing bracket lines up with what
            // that bracket closes, the bare tag close with the tag; anything
            // else is one more line of the value. A line that goes on with a
            // string gets no indentation, which would become part of the
            // string.
            let line_level = if starts_in_set_string {
                0
            } else if set_leading_closes {
                (indent_level - 1).max(set_tag_level)
            } else if line_patterns.tag_close_start.match_start(item).is_some() {
                set_tag_level
            } else {
                indent_level
            };
            line = at_level(line_level, formatted_item(item));
            indent_level = set_tag_level;
            set_quote = None;
        } else if !config.no_set_formatting
            && !is_block_raw
            && in_set_tag
            && (set_leading_closes || set_depth_change != 0 || starts_in_set_string)
        {
            // A line that starts with a closing bracket lines up with what
            // that bracket closes; the next line follows every bracket this
            // one opens or closes, and stays a level inside the tag, as the
            // rest of the value.
            let line_level = if starts_in_set_string {
                0
            } else {
                (indent_level - i64::from(set_leading_closes)).max(set_tag_level)
            };
            line = at_level(line_level, formatted_item(item));
            indent_level = (indent_level + set_depth_change).max(set_tag_level + 1);
        } else if !is_block_raw
            && in_multiline_tag
            && line_patterns.multiline_tag_close.is_match(item)
        {
            let line_level = multiline_close_level.unwrap_or_else(|| {
                let closing_bracket = line_patterns.leading_close_bracket.match_start(item);
                multiline_tag_level + i64::from(closing_bracket.is_none())
            });
            line = at_level(line_level, formatted_item(item));
            // Brackets of a tag the line opens are counted from that tag's
            // opener.
            multiline_opened = 0;
            indent_level = multiline_tag_level;
            if multiline_tag_is_block {
                indent_level += 1;
                template_block_stack.push(TemplateBlock::opened_at(multiline_tag_level));
            }
            let closes_an_html_tag_too = patterns.tag_unindent.is_match(stripped_item);
            if closes_an_html_tag_too {
                indent_level = (indent_level - 1).max(0);
            }
            if let Some(opening) = line_patterns.multiline_tag_open.find_at(item, 0) {
                multiline_tag_level = indent_level;
                let brackets = line_brackets(&item[opening.start + 2..], None);
                multiline_quote = brackets.quote;
                multiline_brackets = vec![multiline_tag_level; brackets.opened()];
                multiline_tag_is_block =
                    count(&patterns.template_start, item) > count(template_unindent, item);
                indent_level += 1;
            } else {
                in_multiline_tag = false;
            }
        } else if !is_block_raw && in_multiline_tag {
            line = at_level(indent_level, formatted_item(item));
        } else if !is_block_raw
            && holds_tags
            && !closes_safely
            && patterns.tag_unindent.is_match(stripped_item)
            && (unclosed_closes > opened_html || !patterns.inline_slt_no_attrs_end.is_match(item))
            && !starts_unclosed_html_tag()
            && patterns
                .tag_unindent_line
                .match_start(stripped_item)
                .is_none()
        {
            if patterns.inline_slt_no_attrs.is_match(item)
                || patterns.inline_slt_attrs.is_match(item)
            {
                line = at_level(indent_level, formatted_item(item));
                indent_level = (indent_level - 1).max(0);
            } else if starts_with_end_tag && let Some(block) = template_block_stack.pop() {
                closed_a_template_block = true;
                let saved_level = block.saved_level;
                let delta = indent_level - saved_level - 1;
                let target = if block.consistent && block.branch_delta == Some(delta) {
                    saved_level + delta
                } else {
                    saved_level
                };
                indent_level = (indent_level - 1).max(0).min(target.max(0));
                line = at_level(indent_level.min(saved_level), formatted_item(item));
                if config.profile == "golang" {
                    let other_closes = count(template_unindent, item).saturating_sub(1);
                    let openers = count(&patterns.template_start, item);
                    for _ in other_closes..openers {
                        template_block_stack.push(TemplateBlock::opened_at(indent_level));
                        indent_level += 1;
                    }
                }
            } else if closes_nothing_indented
                || (no_template_block_open && unclosed_closes == 0 && starts_with_end_tag)
            {
                // An end tag with no block open to close, as an unknown
                // `{% endtoc %}` or a stray `{% endif %}`, closes nothing,
                // so it stays at the level of what it is written in.
                line = at_level(indent_level, formatted_item(item));
            } else {
                let floor = TemplateBlock::inner_level(&template_block_stack);
                if indent_level - 1 < floor {
                    html_dedent = 0;
                }
                indent_level = (indent_level - 1).max(floor);
                line = at_level(indent_level, formatted_item(item));
            }
        } else if !is_block_raw && holds_tags && patterns.tag_unindent_line.is_match(item) {
            if let Some(block) = template_block_stack.last_mut() {
                let delta = indent_level - block.saved_level - 1;
                match block.branch_delta {
                    None => block.branch_delta = Some(delta),
                    Some(first) => block.consistent &= first == delta,
                }
                line = at_level(block.saved_level, formatted_item(item));
                indent_level = block.saved_level + 1;
            } else {
                line = at_level(indent_level - 1, formatted_item(item));
            }
        } else if !config.no_set_formatting
            && !is_block_raw
            && !in_set_tag
            && holds_tags
            && let Some(opening) = line_patterns.set_open.captures_at(item, 0)
        {
            line = at_level(indent_level, formatted_item(item));
            set_tag_level = indent_level;
            // The value starts a level in, or one per bracket it leaves
            // open, as in `outer(inner(`.
            let keyword = opening.get(1).expect("the group always takes part");
            let brackets = line_brackets(&item[keyword.end..], None);
            set_quote = brackets.quote;
            indent_level += brackets.depth.max(1);
            in_set_tag = true;
        } else if !is_block_raw
            && !config.preserve_leading_space
            && !in_set_tag
            && !in_multiline_tag
            && holds_tags
            && let Some(opening) = line_patterns.multiline_tag_open.find_at(item, 0)
            && !starts_unclosed_html_tag()
        {
            line = at_level(indent_level, formatted_item(item));
            in_multiline_tag = true;
            multiline_tag_level = indent_level;
            // The opener's own braces are not part of the value.
            let brackets = line_brackets(&item[opening.start + 2..], None);
            multiline_quote = brackets.quote;
            multiline_brackets = vec![multiline_tag_level; brackets.opened()];
            multiline_tag_is_block =
                count(&patterns.template_start, item) > count(template_unindent, item);
            indent_level += 1;
        } else if !is_block_raw
            && holds_tags
            && (patterns.tag_indent.is_match(stripped_item)
                || (patterns
                    .prefixed_template_tag_indent
                    .is_match(stripped_item)
                    && !line_patterns.template_tag_close.is_match(item)))
        {
            line = at_level(indent_level, formatted_item(item));
            if template_indent.match_start(stripped_item).is_some()
                && count(template_indent, item) > count(template_unindent, item)
            {
                template_block_stack.push(TemplateBlock::opened_at(indent_level));
            }
            indent_level += 1;
        } else if is_raw_first_line || (closes_safely && !is_block_raw) {
            if is_raw_first_line && let Some(start) = ignored_block_start {
                // A tag closed before the block opens, as in
                // `</noscript><script>`, closes what it closes as on any
                // other line. Left open, it indented the rest of the file a
                // level deeper once the script was written over several
                // lines.
                let (_, closes) = html_tags.scan_html_tags(&item[..start]);
                let given_back = close_html_tags(&mut open_html_indents, closes);
                let floor = TemplateBlock::inner_level(&template_block_stack);
                indent_level = (indent_level - given_back).max(floor.min(indent_level));
            }
            line = at_level(indent_level, formatted_item(item));
        } else if is_block_raw || stripped_item.is_empty() {
            let closes_a_trimmed_value = is_block_raw
                && matches!(
                    config.profile.as_str(),
                    "jinja" | "askama" | "tera" | "liquid" | "nunjucks"
                )
                && line_patterns.textarea_close.is_match(item)
                && {
                    let written = py_rstrip(&output);
                    written.ends_with("-}}") || written.ends_with("-%}")
                };
            line = if closes_a_trimmed_value {
                at_level(indent_level, stripped_item)
            } else {
                at_level(0, item)
            };
        } else if !config.preserve_leading_space {
            line = at_level(indent_level, item);
        } else if line_patterns.single_line_template_tag.is_match(item) {
            line = at_level(indent_level, stripped_item);
        } else {
            line = at_level(0, item);
        }

        multiline_brackets.extend(std::iter::repeat_n(indent_level, multiline_opened));

        if html_dedent > 0 {
            let already_given_back = indent_level < indent_level_before;
            let took_no_level_of_its_own = indent_level == indent_level_before
                || !stripped_item.starts_with('<')
                || stripped_item.starts_with("</");
            if already_given_back && !closed_a_template_block {
                html_dedent = 0;
            } else if took_no_level_of_its_own {
                html_dedent = html_dedent.min(indented_closes);
            }
            dedent_after += html_dedent;
        }

        if opened_html > 0 {
            if indent_level != indent_level_before {
                if indent_level < indent_level_before {
                    indent_level += 1;
                }
                open_html_indents.push(true);
                opened_html -= 1;
            }
            open_html_indents.extend(std::iter::repeat_n(false, opened_html));
        }

        if dedent_after > 0 {
            indent_level = (indent_level - dedent_after).max(0);
        }

        // Whether a tag the line opens is part of the text of a template tag
        // written across lines, which spreading it would change.
        let in_template_text = match markup_start {
            None => true,
            Some(start) => item[..start].contains('<'),
        };
        if let Some(start) = ignored_block_start {
            let opening_tail = &item[start..];
            let text_end = line.len() - 1;
            if is_raw_first_line && !in_template_text && line[..text_end].ends_with(opening_tail) {
                line = html_tags.format_raw_text_opening(&line, text_end - opening_tail.len());
            }
            is_block_raw = true;
            is_raw_first_line = false;
            let (opened, _) = html_tags.scan_html_tags(&item[..start]);
            if opened > 0 {
                indent_level += 1;
                open_html_indents.push(true);
                open_html_indents.extend(std::iter::repeat_n(false, opened - 1));
            }
        } else if !is_block_raw && !in_template_text {
            line = html_tags.format_html_attributes(&line);
        }

        // A trimmed blocktrans is formatted rather than left alone, so it
        // opens no ignored block, but its endblocktrans looks like the close
        // of one: inside a `{% filter %}` it ended the filter early. Each
        // one opened in an ignored block claims the next endblocktrans
        // there.
        let mut unclaimed = None;
        if is_block_raw && item.contains("{%") {
            let trans_closes: Vec<_> = line_patterns.trans_close.find_iter(item).collect();
            open_trimmed_trans += count(line_patterns.trimmed_trans_open, item);
            let claimed = trans_closes.len().min(open_trimmed_trans);
            open_trimmed_trans -= claimed;
            if claimed > 0 {
                let mut rest = String::with_capacity(item.len());
                let mut end = 0;
                for close in &trans_closes[..claimed] {
                    rest.push_str(&item[end..close.start]);
                    end = close.end;
                }
                rest.push_str(&item[end..]);
                unclaimed = Some(rest);
            }
        }
        let closing_item = unclaimed.as_deref().unwrap_or(item);

        if (!in_raw_text_tag || is_raw_text_block_closing(config, item))
            && is_ignored_block_closing(config, closing_item)
        {
            in_raw_text_tag = false;
            if !closes_safely {
                ignored_level = ignored_level.saturating_sub(1);
            }
            if ignored_level == 0 {
                is_block_raw = false;
                open_trimmed_trans = 0;
                if was_block_raw && item.contains('<') {
                    let closes = config.ignored_block_closing_pattern().find_iter(item);
                    let tail = closes.last().map_or("", |close| &item[close.end..]);
                    let (opened, closed) = html_tags.scan_html_tags(tail);
                    let given_back = close_html_tags(&mut open_html_indents, closed);
                    indent_level = (indent_level - given_back).max(0);
                    open_html_indents.extend(std::iter::repeat_n(false, opened));
                }
            }
        }

        if item.contains('{') && !(was_block_raw && is_block_raw) {
            if !was_block_raw {
                open_template_blocks += count(template_indent, item);
            }
            open_template_blocks =
                open_template_blocks.saturating_sub(count(template_unindent, item));
        }

        output.push_str(&line);
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Options;

    #[track_caller]
    fn check(profile: &str, html: &str, expected: &str) {
        let options = Options {
            profile: Some(profile.to_string()),
            ..Options::default()
        };
        let config = Config::new("dummy/source.html", &options)
            .unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!(indent_html(html, &config), expected);
    }

    #[test]
    fn lays_out_values() {
        check(
            "jinja",
            "<div>\n{% set x = {\n'a': [1,\n2] } %}\n{{ f('a', \"it's\") }}\n</div>",
            "<div>\n    {% set x = {\"a\": [1, 2]} %}\n    {{ f('a', \"it's\") }}\n</div>\n",
        );
        check(
            "jinja",
            "<a title=\"{{ f(b, \"c\") }}\">",
            "<a title=\"{{ f(b, 'c') }}\">\n",
        );
    }

    #[test]
    fn indents_a_call_over_lines() {
        check(
            "jinja",
            "<p>\n{{\nf({a: 1}, \n'b')\n}}\n</p>",
            "<p>\n    {{\n        f({a: 1}, \n            'b')\n    }}\n</p>\n",
        );
    }

    #[test]
    fn closing_a_block_restores_its_level() {
        check(
            "django",
            "{%  if a  ==  'b  c' %}\n<div>\n{%else%}\n<div class=\"x\">\n{%endif%}\nx\n</div>\n{% endtoc %}\ny",
            "{% if a == \"b  c\" %}\n    <div>\n{% else %}\n    <div class=\"x\">\n{% endif %}\n    x\n</div>\n{% endtoc %}\ny\n",
        );
        check(
            "golang",
            "{{ if .A }}\n<p>a</p>\n{{ else }}\nb\n{{ end }}",
            "{{ if .A }}\n    <p>a</p>\n{{ else }}\n    b\n{{ end }}\n",
        );
    }

    #[test]
    fn tracks_markup_after_a_verbatim_block() {
        check(
            "django",
            "<div>\n<b>x</b></div>\n<pre>\n  a\n</pre> <span>x\n</span>\n<p>c</p>",
            "<div>\n    <b>x</b></div>\n<pre>\n  a\n</pre> <span>x\n</span>\n<p>c</p>\n",
        );
    }

    #[test]
    fn spaces_the_end_of_handlebars_blocks() {
        check(
            "handlebars",
            "{{#if a}}\n<p>\n{{else}}\nb\n{{/if}}",
            "{{#if a }}\n    <p>\n{{else}}\n    b\n{{/if}}\n",
        );
    }
}
