//! Join what fits on one line, and space blocks with blank lines.
//! Port of `djlint/formatter/condense.py`.

use std::cell::LazyCell;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

use super::attributes::format_attributes;
use super::blocks::{TransBlocks, is_ignored_block_opening, is_safe_closing_tag};
use crate::config::{Config, TagPatterns, UsageError, compile_built, split_option_list};
use crate::engine::Doc;
use crate::patterns::{const_set, const_str, python_re, python_set};
use crate::re::{Caps, Re, Span, flags};
use crate::text::{
    char_at, char_before, char_len, py_isspace, py_lstrip, py_rstrip, py_splitlines, py_strip,
};

const MODULE: &str = "formatter/condense";
const IMS: u32 = flags::I | flags::M | flags::S;
const IMX: u32 = flags::I | flags::M | flags::X;

/// The patterns `condense_html` builds from a Config, compiled once for it.
pub struct CondensePatterns {
    /// A short html element with only text in it.
    html_line: Re,
    /// A short template block with no tag in it.
    template_line: Re,
    /// The same, as the author may have written it across lines.
    authored_template_block: Re,
}

impl CondensePatterns {
    fn new(config: &Config) -> CondensePatterns {
        let compile = |pattern: &str, py_flags| {
            Re::new(pattern, py_flags).unwrap_or_else(|e| panic!("a formatter pattern: {e:#}"))
        };
        let template_tags = &config.tags.optional_single_line_template_tags;
        CondensePatterns {
            html_line: compile(
                &format!(
                    r"(<({})\b{}>)\s*+([^<\n]*?)\s*+(</(\2)>)",
                    config.optional_single_line_html_tags(),
                    const_str("TAG_ATTRIBUTES"),
                ),
                IMX | flags::S,
            ),
            template_line: compile(
                &format!(
                    r"((?:\s|^){{%[-+]?[ ]*?({template_tags})\b(?:(?!\n|%}}).)*?%}})\s*+([^%\n]*?)\s*+({{%[-+]?[ ]++end(\2)[ ]*?%}})"
                ),
                IMX,
            ),
            authored_template_block: compile(
                &format!(
                    r"
                    {{%[-+]?[ ]*?({template_tags})\b(?:(?!\n|%}}).)*?%}}
                    ([^%]*?)
                    {{%[-+]?[ ]++end\1[ ]*?%}}
                    "
                ),
                IMX,
            ),
        }
    }
}

/// The patterns of the tags in the `blank_line_after_tag` and
/// `blank_line_before_tag` settings.
pub struct BlankLinePatterns {
    after: Vec<SpacedTag>,
    before: Vec<SpacedTag>,
    /// `_opening_line_pattern`, to match a whole line; made when a tag gets
    /// a blank line before it.
    opening_line: Option<Arc<Re>>,
}

struct SpacedTag {
    /// A run of the tag, as spacing it looks for it.
    run: Arc<Re>,
    /// The same as condensing looks for it, without a word boundary.
    loose_run: Arc<Re>,
    /// Whether comment lines right above the tag belong to it.
    attach_comments: bool,
}

impl BlankLinePatterns {
    /// Each setting is a comma separated list of regular expressions, so
    /// one of them may not compile.
    pub fn new(
        after: Option<&str>,
        before: Option<&str>,
        tags: &TagPatterns,
    ) -> Result<BlankLinePatterns, UsageError> {
        let spaced_tag = |name: &str, tag: &str, lead: &str, attach_comments: bool| {
            let comment_lines = if attach_comments {
                r"(?:^[ \t]*(?:\{#[^\n]*?#\}|<!--[^\n]*?-->)[ \t]*\n)*"
            } else {
                ""
            };
            let run = format!(r"{lead}({comment_lines}(?:{{%[-+]?\s*?{tag}\b[^}}]+?[-+]?%}}\n?)+)");
            let loose_run = format!(r"((?:{{%[-+]?\s*?{tag}[^}}]+?[-+]?%}}\n?)+)");
            Ok(SpacedTag {
                run: compile_built(name, &run, IMS)?,
                loose_run: compile_built(name, &loose_run, IMS)?,
                attach_comments,
            })
        };
        let after = split_option_list(after.unwrap_or(""))
            .iter()
            .map(|tag| spaced_tag("blank_line_after_tag", tag, "", false))
            .collect::<Result<Vec<_>, UsageError>>()?;
        let before = split_option_list(before.unwrap_or(""))
            .iter()
            .map(|tag| {
                let attach_comments = !tag.starts_with("end");
                // The lookahead, true of every match, only makes PCRE2 fast.
                let lead = r"(?=[ \t{<])(?<!^\n)";
                spaced_tag("blank_line_before_tag", tag, lead, attach_comments)
            })
            .collect::<Result<Vec<_>, UsageError>>()?;
        let opening_line = if before.is_empty() {
            None
        } else {
            Some(opening_line_pattern(tags)?)
        };
        Ok(BlankLinePatterns {
            after,
            before,
            opening_line,
        })
    }
}

/// `_opening_line_pattern`: the mirror of the pattern for a line that closes
/// a block, anchored at its end for `fullmatch`.
///
/// A line that opens a block and increases the indentation: a template
/// block tag, or an html tag that is neither void nor self closed, with
/// nothing else on the line.
fn opening_line_pattern(tags: &TagPatterns) -> Result<Arc<Re>, UsageError> {
    let pattern = format!(
        r#"(?:
        [ \t]*
        (?:
            (?:{})
            (?:(?!%\}}|\}}\}}).)*(?:%\}}|\}}\}})
          | <(?!(?:{})\b)
            (?:{})\b
            (?:"[^"]*"|'[^']*'|[^>"'])*(?<!/)>
        )
        [ \t]*
        )\Z"#,
        tags.template_indent, tags.always_self_closing_html_tags, tags.indent_html_tags,
    );
    compile_built("opening line", &pattern, flags::I | flags::X)
}

/// `_COMMENT_LINE_PATTERN`, for `fullmatch`.
static COMMENT_LINE: LazyLock<Re> = LazyLock::new(|| {
    let pattern = python_re(MODULE, "_COMMENT_LINE_PATTERN");
    Re::new(&format!(r"(?:{})\Z", pattern.pattern()), pattern.py_flags())
        .expect("a valid pattern with an anchor added")
});

/// What `strip_spaces` takes for the layout of a line.
#[derive(Clone, Copy, PartialEq)]
enum Layout {
    /// Its indentation and its trailing whitespace.
    Both,
    /// The same, on the lines that start with a tag only.
    BothOfTagLines,
    /// Its trailing whitespace.
    Trailing,
}

/// Trim every line, with `strip_space`.
///
/// djLint does it with `^[ \t]*(.*?)([\n \t]*)$`, multiline, and variants
/// of it. What that matches is a line and, but with `preserve_blank_lines`,
/// the blank lines after it, up to the last line break of the run.
fn strip_spaces(html: &str, config: &Config, layout: Layout) -> String {
    let doc = Doc::new(html, "", config);
    let trans_blocks = LazyCell::new(|| TransBlocks::new(config, html));
    let bytes = html.as_bytes();
    let blank = |c: char| c == ' ' || c == '\t';
    let mut output = String::with_capacity(html.len());
    let mut start = 0;
    loop {
        let line_end = html[start..].find('\n').map_or(html.len(), |i| start + i);
        let line = &html[start..line_end];
        let unindented = line.trim_start_matches(blank);
        let mut end = line_end;
        let starts_with_tag = unindented.starts_with('<') || unindented.starts_with("{%");
        if layout == Layout::BothOfTagLines && !starts_with_tag {
            output.push_str(line);
        } else {
            if !config.preserve_blank_lines {
                let run = bytes[line_end..]
                    .iter()
                    .take_while(|b| matches!(b, b'\n' | b' ' | b'\t'))
                    .count();
                end = match html[line_end..line_end + run].rfind('\n') {
                    Some(last) if line_end + run < html.len() => line_end + last,
                    _ => line_end + run,
                };
            }
            let contents_start = if layout == Layout::Trailing {
                start
            } else {
                line_end - unindented.len()
            };
            let contents = html[contents_start..line_end].trim_end_matches(blank);
            strip_space(
                &doc,
                &trans_blocks,
                Span { start, end },
                Span {
                    start: contents_start,
                    end: contents_start + contents.len(),
                },
                &mut output,
            );
        }
        if end == html.len() {
            return output;
        }
        output.push('\n');
        start = end + 1;
    }
}

/// `strip_space`: trim the whitespace on a line that is layout rather than
/// content. `m` is the line with the blank lines after it, `contents` the
/// line without the whitespace around it.
///
/// A line inside an ignored block keeps everything, unless it is a closing
/// tag safe to indent. One that starts inside a verbatim block but runs
/// past its end, as in "  x  </pre> tail", opens with the block's own
/// content rather than with indentation, so that whitespace stays; a block
/// whose closing tag is safe to indent (script, style) holds none to keep.
/// One that opens a multi-line ignored block, as in "<textarea>x", has
/// verbatim content after the opening tag, so only its leading indentation
/// goes and the line can still be re-indented.
fn strip_space(
    doc: &Doc,
    trans_blocks: &TransBlocks,
    m: Span,
    contents: Span,
    output: &mut String,
) {
    let config = doc.config;
    let text = &doc.html[m.start..m.end];
    let is_safe_closing_tag = LazyCell::new(|| is_safe_closing_tag(config, text));
    if doc.inside_ignored_block(m) && !*is_safe_closing_tag {
        output.push_str(text);
        return;
    }

    let indentation = Span {
        start: m.start,
        end: contents.start,
    };
    let leading = if doc.inside_ignored_block(indentation) && !*is_safe_closing_tag {
        &doc.html[indentation.start..indentation.end]
    } else {
        ""
    };

    if is_ignored_block_opening(config, text) {
        output.push_str(leading);
        output.push_str(&doc.html[contents.start..m.end]);
        return;
    }

    if trans_blocks.inside_protected_trans_block(m) {
        output.push_str(py_rstrip(text));
        return;
    }

    output.push_str(leading);
    output.push_str(&doc.html[contents.start..contents.end]);
    let lines = doc.html[contents.end..m.end].matches('\n').count();
    let most = config.max_blank_lines.max(0) as usize;
    output.extend(std::iter::repeat_n('\n', lines.min(most)));
}

/// `add_blank_line_after`: whether a run of tags gets a blank line after it.
fn needs_blank_line_after(doc: &Doc, m: Span) -> bool {
    let html = doc.html;
    if html[m.end..].starts_with('\n')
        || doc.inside_ignored_block(m)
        || doc.inside_html_attribute(m)
    {
        return false;
    }
    // djLint matches against the rest of the line only
    let closing_line = python_re(MODULE, "_CLOSING_LINE_PATTERN").match_span_at(html, m.end);
    closing_line.is_none_or(|line| html[line.start..line.end].contains('\n'))
}

/// `add_blank_line_before`: whether a run of tags gets a blank line before
/// it.
///
/// The first line of the file gets none, nor does a line inside an ignored
/// block. A comment line directly above belongs to this tag, and if it was
/// not swallowed into the match there is already a blank line above it. A
/// previous line that opens a block gets none either, since that increases
/// the indent.
fn needs_blank_line_before(doc: &Doc, m: Span, tag: &SpacedTag, opening_line: &Re) -> bool {
    let html = doc.html;
    let start = m.start;
    if start == 0 || doc.inside_ignored_block(m) || doc.inside_html_attribute(m) {
        return false;
    }
    let before = html[..start].trim_end_matches(|c| c != '\n' && py_isspace(c));
    if !before.is_empty() && !before.ends_with('\n') {
        return false;
    }
    if before.len() == start {
        let previous_end = start - 1;
        let previous_start = html[..previous_end].rfind('\n').map_or(0, |i| i + 1);
        let is_whole_line = |line: &Re| line.match_at(html, previous_start, previous_end).is_some();
        if (tag.attach_comments && is_whole_line(&COMMENT_LINE)) || is_whole_line(opening_line) {
            return false;
        }
    }
    true
}

/// `clean_whitespace`: compress back tags that do not need to be expanded.
pub fn clean_whitespace(html: &str, config: &Config) -> String {
    let mut html = if config.preserve_leading_space {
        let html = strip_spaces(html, config, Layout::BothOfTagLines);
        strip_spaces(&html, config, Layout::Trailing)
    } else {
        strip_spaces(html, config, Layout::Both)
    };

    let blank_lines = &config.blank_line_patterns;
    for tag in &blank_lines.after {
        let doc = Doc::new(&html, "", config);
        let spaced = tag.run.sub(&html, |caps| {
            let m = caps.whole();
            let line_break = if needs_blank_line_after(&doc, m) {
                "\n"
            } else {
                ""
            };
            format!("{}{line_break}", &html[m.start..m.end])
        });
        html = spaced;
    }
    if let Some(opening_line) = &blank_lines.opening_line {
        for tag in &blank_lines.before {
            let doc = Doc::new(&html, "", config);
            let spaced = tag.run.sub(&html, |caps| {
                let m = caps.whole();
                let line_break = if needs_blank_line_before(&doc, m, tag, opening_line) {
                    "\n"
                } else {
                    ""
                };
                format!("{line_break}{}", &html[m.start..m.end])
            });
            html = spaced;
        }
    }

    // `yaml_add_blank_line_after`: yaml front matter that has none after it
    if !config.no_line_after_yaml
        && let Some(front_matter) =
            python_re(MODULE, "_YAML_FRONT_MATTER_PATTERN").match_start(&html)
        && !html[front_matter.end..].starts_with("\n\n")
    {
        html.insert(front_matter.end, '\n');
    }
    html
}

/// `_Neighbour`: whether what stands beside a block renders the space
/// beside it.
///
/// Css collapses a run of whitespace to one space, so a whitespace
/// neighbour, or the edge of the page, already renders that space and the
/// block need not carry one of its own. Anything else does not, and a
/// neighbour djLint cannot see is counted as anything else.
#[derive(Clone, Copy, PartialEq)]
enum Neighbour {
    Collapses,
    Renders,
}

fn is_collapsible(c: char) -> bool {
    const_str("COLLAPSIBLE_WHITESPACE").contains(c)
}

/// `_neighbour`.
fn neighbour(character: Option<char>) -> Neighbour {
    if character.is_none_or(is_collapsible) {
        Neighbour::Collapses
    } else {
        Neighbour::Renders
    }
}

/// `_neighbour_after`: what stands beside the block once the template has
/// run.
///
/// A run of whitespace is normally what renders the space beside it, but a
/// tag written with jinja's "-" marker strips the run before it, so the run
/// is not there at render time and cannot stand in for anything. The "+"
/// marker asks for the opposite and is left alone.
fn neighbour_after(text: &str, position: usize) -> Neighbour {
    let rest = text[position..].trim_start_matches(is_collapsible);
    let end = text.len() - rest.len();
    if end > position
        && python_re(MODULE, "_STRIPS_WHITESPACE_BEFORE")
            .match_start(rest)
            .is_some()
    {
        return Neighbour::Renders;
    }
    neighbour(char_at(text, position))
}

/// `_neighbour_before`: what stands before the block once the template has
/// run.
fn neighbour_before(text: &str, position: usize) -> Neighbour {
    let before = text[..position].trim_end_matches(is_collapsible);
    if before.len() < position
        && python_set(MODULE, "_STRIPS_WHITESPACE_AFTER")
            .iter()
            .any(|marker| before.ends_with(marker))
    {
        return Neighbour::Renders;
    }
    neighbour(char_before(text, position).map(|(c, _)| c))
}

/// `_line_around`: how many characters of the line holding `m` lie outside
/// it.
///
/// The text before it is the line's indentation and whatever shares the
/// line, and counts as much as the text after it: the limit is on the line,
/// and a line put together past it has its attributes spread on the next
/// run. Neither side is read further than `limit`, which already rules the
/// line out, so a long line of short tags stays linear.
fn line_around(text: &str, m: Span, limit: i64) -> i64 {
    let Ok(most) = usize::try_from(limit) else {
        // what the arithmetic on Python's slices comes to
        return 2 * limit;
    };
    let is_on_the_line = |c: &char| *c != '\n';
    let before = text[..m.start].chars().rev().take(most);
    let after = text[m.end..].chars().take(most);
    (before.take_while(is_on_the_line).count() + after.take_while(is_on_the_line).count()) as i64
}

/// `_rendered_whitespace`: whitespace at the edge of an element's content,
/// as it renders.
///
/// Css collapses each run of space, tab and line break to one space, then
/// drops that space where it falls against a line edge or against other
/// collapsible whitespace, since the neighbour renders it instead. Whatever
/// is left over is layout this formatter owns rather than content, so it
/// goes. Other whitespace (e.g. u+2005) is never collapsed or dropped.
///
/// `left` and `right` say whether the neighbour on each side renders that
/// space itself.
fn rendered_whitespace(text: &str, left: Neighbour, right: Neighbour) -> String {
    let text = python_re(MODULE, "_COLLAPSIBLE_WHITESPACE_PATTERN").sub(text, |_| " ".to_string());
    let mut text = text.as_str();
    if left == Neighbour::Collapses {
        text = text.strip_prefix(' ').unwrap_or(text);
    }
    if right == Neighbour::Collapses {
        text = text.strip_suffix(' ').unwrap_or(text);
    }
    text.to_string()
}

/// `condense_line`: the contents of `m` on a single line, if that is below
/// the maximum line length.
///
/// `inline` says whether the element shares a line box with what sits
/// either side of it, so that whitespace at its edges can render. A block
/// starts and ends one of its own, where css drops it.
///
/// With content present, each side is bounded by that content, which never
/// starts or ends with whitespace, so only the outer neighbour can render
/// the space. With none, the tags enclose a single run and both neighbours
/// are outside it.
fn condense_line(doc: &Doc, caps: &Caps, inline: bool) -> Option<String> {
    let html = doc.html;
    let config = doc.config;
    let group = |i| caps.get(i).expect("every group takes part");
    let m = caps.whole();
    let (opening, body, closing) = (group(1), group(3), group(4));
    let opening_tag = &html[opening.start..opening.end];
    let content = &html[body.start..body.end];

    let mut leading = String::new();
    let mut trailing = String::new();
    if closing.start > opening.end {
        let opening_tag_start = opening.end - py_lstrip(opening_tag).len();
        let before = if inline && opening_tag_start > 0 {
            neighbour_before(html, opening_tag_start)
        } else {
            Neighbour::Collapses
        };
        let after = if inline {
            neighbour_after(html, m.end)
        } else {
            Neighbour::Collapses
        };
        if content.is_empty() {
            leading = rendered_whitespace(&html[opening.end..closing.start], before, after);
        } else {
            leading = rendered_whitespace(
                &html[opening.end..body.start],
                before,
                neighbour(content.chars().next()),
            );
            trailing = rendered_whitespace(
                &html[body.end..closing.start],
                neighbour(content.chars().next_back()),
                after,
            );
        }
    }

    let holds_back_multiline_content = config.line_break_after_multiline_tag
        && !content.is_empty()
        && py_strip(opening_tag).contains('\n');
    if holds_back_multiline_content {
        return None;
    }
    let closing_tag = &html[closing.start..closing.end];
    // Measured from the last line of an opening tag spread over lines.
    let start = opening.start + opening_tag.rfind('\n').map_or(0, |i| i + 1);
    let combined_length = [
        &html[start..opening.end],
        &leading,
        content,
        &trailing,
        closing_tag,
    ]
    .iter()
    .map(|piece| char_len(piece) as i64)
    .sum::<i64>()
        + line_around(html, Span { start, end: m.end }, config.max_line_length);

    let blank_lines = &config.blank_line_patterns;
    let gets_a_blank_line = || {
        let mut tags = blank_lines.after.iter().chain(&blank_lines.before);
        tags.any(|tag| tag.loose_run.is_match(content))
    };
    if combined_length < config.max_line_length
        && !doc.inside_ignored_block(m)
        && !gets_a_blank_line()
    {
        return Some([opening_tag, &leading, content, &trailing, closing_tag].concat());
    }
    None
}

/// `condense_html_line`.
fn condense_html_line(doc: &Doc, caps: &Caps) -> String {
    let html = doc.html;
    let m = caps.whole();
    let name = caps.text(html, 2).unwrap_or("").to_lowercase();
    let inline = const_set("HTML_INLINE_ELEMENTS").contains(&name);
    let condensed = match condense_line(doc, caps, inline) {
        Some(condensed) if condensed != html[m.start..m.end] => condensed,
        _ => return html[m.start..m.end].to_string(),
    };
    if !python_set(MODULE, "_RAW_TEXT_ELEMENTS").contains(&name) {
        return condensed;
    }

    // The opening tag of a script or style starts a block left as written,
    // so indenting did not spread its attributes. Joined to its closing tag
    // it no longer does, and the next run would spread them.
    let opening = caps.text(html, 1).unwrap_or("");
    let opening_doc = Doc::new(opening, "", doc.config);
    let Some(token) = opening_doc.tags().first() else {
        return condensed;
    };
    if opening.contains('\n') {
        return condensed;
    }
    let line_start = html[..m.start].rfind('\n').map_or(0, |i| i + 1);
    let spread = format_attributes(&opening_doc, token, &html[line_start..m.start]);
    spread + &condensed[opening.len()..]
}

/// A template block by what it is, not by where it is.
type BlockKey = (String, String);

/// `_template_block_key`.
///
/// All whitespace is dropped: the two sides being compared differ in line
/// breaks and indentation, and indenting also respaces template tags
/// ("{{x}}" -> "{{ x }}"). Quotes are read as one kind, since indenting
/// also rewrites the quotes of a tag's strings ("_('x')" -> '_("x")').
fn template_block_key(tag: &str, contents: &str) -> BlockKey {
    let contents = contents
        .chars()
        .filter(|&c| !py_isspace(c))
        .map(|c| if c == '\'' { '"' } else { c })
        .collect();
    (tag.to_lowercase(), contents)
}

/// `_multiline_template_blocks`: count simple template blocks that were
/// authored across lines.
///
/// The condensing pass runs over the expanded html, whose blocks do not
/// line up one for one with the authored ones: expanding splits some lines
/// and joins others, and a block inside an attribute is matched in one and
/// not the other. Key the blocks by tag and contents so each is looked up
/// rather than paired off by position.
fn multiline_template_blocks(authored_html: &str, pattern: &Re) -> HashMap<BlockKey, usize> {
    let mut blocks = HashMap::new();
    let authored_html = py_splitlines(authored_html).join("\n");
    if !authored_html.contains("{%") || !authored_html.contains('\n') {
        return blocks;
    }
    pattern.captures_each(&authored_html, |caps| {
        let tag = caps.text(&authored_html, 1).unwrap_or("");
        let contents = caps.text(&authored_html, 2).unwrap_or("");
        if contents.contains('\n') && !py_strip(contents).is_empty() {
            *blocks.entry(template_block_key(tag, contents)).or_insert(0) += 1;
        }
        true
    });
    blocks
}

/// `condense_html`: put short tags back on a single line.
///
/// `authored_html` is the compressed document, before any line was broken:
/// it tells which breaks the author wrote.
pub fn condense_html(html: &str, config: &Config, authored_html: &str) -> String {
    if config.preserve_leading_space {
        return html.to_string();
    }
    let patterns = config
        .condense_patterns
        .get_or_init(|| CondensePatterns::new(config));

    let doc = Doc::new(html, "", config);
    let html = patterns
        .html_line
        .sub(html, |caps| condense_html_line(&doc, caps));

    // `condense_template_line`: put a short template block back on one line.
    //
    // One block of a kind stays spread for each one the author wrote that
    // way. A template block lays out no box of its own, so its body runs on
    // with the text either side and whitespace at its edges renders.
    let mut multiline_blocks =
        multiline_template_blocks(authored_html, &patterns.authored_template_block);
    let doc = Doc::new(&html, "", config);
    patterns.template_line.sub(&html, |caps| {
        let m = caps.whole();
        let unchanged = || html[m.start..m.end].to_string();
        if doc.inside_html_attribute(m) {
            return unchanged();
        }
        let group = |i| caps.text(&html, i).unwrap_or("");
        let key = template_block_key(group(2), group(3));
        if let Some(count) = multiline_blocks.get_mut(&key).filter(|count| **count > 0) {
            *count -= 1;
            return unchanged();
        }
        condense_line(&doc, caps, true).unwrap_or_else(unchanged)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Options;
    use crate::format::test_config::config;

    /// Every expected text is what djLint 1.54.9 returns.
    fn check_clean(set: impl FnOnce(&mut Options), html: &str, expected: &str) {
        assert_eq!(clean_whitespace(html, &config(set)), expected);
    }

    fn check_condense(set: impl FnOnce(&mut Options), html: &str, expected: &str) {
        assert_eq!(condense_html(html, &config(set), ""), expected);
    }

    #[test]
    fn blank_lines_go() {
        let html = "  a  \n\n\n\n <b> \n";
        check_clean(|_| {}, html, "a\n<b>");
        check_clean(|o| o.max_blank_lines = Some(2), html, "a\n\n\n<b>\n");
        check_clean(|o| o.preserve_blank_lines = true, html, "a\n\n\n\n<b>\n");
        check_clean(|o| o.preserve_leading_space = true, html, "  a\n<b>");
        check_clean(|_| {}, "\n\n", "");
    }

    #[test]
    fn verbatim_whitespace_stays() {
        check_clean(
            |_| {},
            "  <pre>\n  x  \n  </pre> t  \n",
            "<pre>\n  x  \n  </pre> t",
        );
        check_clean(
            |_| {},
            "<script>\n  x  \n  </script>  \n",
            "<script>\n  x  \n</script>",
        );
    }

    #[test]
    fn only_a_trimmed_translation_is_unindented() {
        check_clean(
            |_| {},
            "{% blocktrans %}\n a\n   {% endblocktrans %} b  \n x",
            "{% blocktrans %}\n a\n   {% endblocktrans %} b\nx",
        );
        check_clean(
            |_| {},
            "{% blocktrans trimmed %}\n a\n   {% endblocktrans %} b  \n x",
            "{% blocktrans trimmed %}\na\n{% endblocktrans %} b\nx",
        );
    }

    #[test]
    fn tags_and_front_matter_get_blank_lines() {
        check_clean(
            |o| o.blank_line_after_tag = "load".into(),
            "{% load a %}\n{% load b %}\nx\n{% load c %}\n</p>",
            "{% load a %}\n{% load b %}\n\nx\n{% load c %}\n</p>",
        );
        check_clean(
            |o| o.blank_line_before_tag = "block".into(),
            "a\n{# c #}\n{% block a %}\n<div>\n{% block b %}\nx {% block c %}",
            "a\n\n{# c #}\n{% block a %}\n<div>\n{% block b %}\nx {% block c %}",
        );
        check_clean(|_| {}, "---\na: b\n---\nx", "---\na: b\n---\n\nx");
    }

    #[test]
    fn rendered_whitespace_stays() {
        check_condense(|_| {}, "a\n<span>\n  x\n</span>\nb", "a\n<span>x</span>\nb");
        check_condense(|_| {}, "a<span>\n  x\n</span>b", "a<span> x </span>b");
        check_condense(|_| {}, "a<span>\n</span>b", "a<span> </span>b");
    }

    #[test]
    fn the_line_length_counts_characters() {
        let html = "<p>\n  éééééééééé\n</p>";
        check_condense(|o| o.max_line_length = Some(18), html, "<p>éééééééééé</p>");
        check_condense(|o| o.max_line_length = Some(17), html, html);
    }

    #[test]
    fn a_block_stays_spread_for_each_the_author_spread() {
        let block = "{% if a %}\n  b\n{% endif %}\n";
        assert_eq!(
            condense_html(
                &block.repeat(2),
                &config(|_| {}),
                "{% if a %}\nb\n{% endif %}{% if a %}b{% endif %}"
            ),
            format!("{block}{{% if a %}}b{{% endif %}}\n")
        );
    }
}
