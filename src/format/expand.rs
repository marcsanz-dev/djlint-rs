//! Put each tag that starts or ends a block on a line of its own.
//! Port of `djlint/formatter/expand.py`.

use std::borrow::Cow;
use std::cell::{OnceCell, RefCell};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::rc::Rc;
use std::sync::{Arc, RwLock};

use crate::config::Config;
use crate::engine::Doc;
use crate::helpers::mask_raw_text_bodies;
use crate::patterns::{const_set, const_str, python_dict, python_re, python_set, python_str};
use crate::re::{Re, Span, flags};
use crate::text::{char_at, char_before, char_len, py_strip};
use crate::tokenizer::{TagToken, tokenize_tags};

const MODULE: &str = "formatter/expand";

fn re(name: &str) -> &'static Re {
    python_re(MODULE, name)
}

/// The side of a tag a line break goes on (`_BREAK_BEFORE_TAG` and
/// `_BREAK_AFTER_TAG`).
#[derive(Clone, Copy, PartialEq)]
enum Break {
    Before,
    After,
}

/// The patterns of the tags that open and close one kind of template block.
type BlockTags = (Re, Re);

/// The patterns `expand_html` builds from a Config, compiled once for it.
pub struct ExpandPatterns {
    /// `html_tag`: an html tag that breaks lines, read whole.
    html_tag: Re,
    template_tag_to_break_before: Re,
    template_tag_to_break_after: Re,
    /// The start of an html tag that a template tag may be inside of.
    enclosing_tag_start: Re,
    /// `_open_close_template_tag_patterns`, by the block's name.
    block_tags: RwLock<HashMap<String, Arc<BlockTags>>>,
}

impl ExpandPatterns {
    fn new(config: &Config) -> ExpandPatterns {
        const IX: u32 = flags::I | flags::X;
        const IMX: u32 = IX | flags::M;
        let compile = |pattern: &str, py_flags| {
            Re::new(pattern, py_flags).unwrap_or_else(|e| panic!("a formatter pattern: {e:#}"))
        };
        let html_tags = &config.tags.break_html_tags;
        let template_tags = &config.tags.break_template_tags;
        ExpandPatterns {
            html_tag: compile(
                &format!(
                    r"</(?:{html_tags})\b(?:{})*+>|<(?:{html_tags})\b(?:{})*+>",
                    python_str(MODULE, "_CLOSING_TAG_PART"),
                    python_str(MODULE, "_ATTRIBUTE_PART"),
                ),
                IX,
            ),
            // A tag left open ends at the next opener, or each of a run of
            // unclosed ones is read to the end of the file.
            template_tag_to_break_before: compile(
                &format!(r"(?:{{%|{{{{\#)[ ]*?(?:{template_tags})(?:(?!\{{[{{%])[^}}])+?[%}}]}}"),
                IMX,
            ),
            template_tag_to_break_after: compile(
                &format!(
                    r"(?:{{%|{{{{\#)[ ]*?(?:{template_tags})(?>{}|(?!\{{[{{%])[^}}])+?[%}}]}}(?=[^\n])",
                    config.template_tags(),
                ),
                IMX,
            ),
            enclosing_tag_start: compile(
                &format!(r"\<(?:{})\b", config.tags.indent_html_tags),
                flags::M | flags::X,
            ),
            block_tags: RwLock::new(HashMap::new()),
        }
    }

    /// `_open_close_template_tag_patterns`. The names are the few that
    /// `optional_single_line_template_pattern` allows.
    fn block_tags(&self, name: &str) -> Arc<BlockTags> {
        const POISONED: &str = "no thread panics while it holds the lock";
        if let Some(tags) = self.block_tags.read().expect(POISONED).get(name) {
            return tags.clone();
        }
        let end_name = python_dict(MODULE, "_TEMPLATE_START_TAG_END_NAMES")
            .get(name)
            .and_then(|end| end.as_str())
            .map_or_else(|| format!("end{name}"), str::to_string);
        let tag = |name: &str| {
            Re::new(
                &format!(r"{{%[-+]?\s*{}\b(?:(?!%}}).)*?%}}", escape(name)),
                flags::I | flags::X,
            )
            .expect("an escaped name in a valid pattern")
        };
        let tags = Arc::new((tag(name), tag(&end_name)));
        self.block_tags
            .write()
            .expect(POISONED)
            .insert(name.to_string(), tags.clone());
        tags
    }
}

/// `re.escape` for the name of a template tag, which holds no whitespace.
fn escape(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_ascii_punctuation() && c != '_' {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `_tag_name`: the lowercased name of an html tag, or "" if this is not
/// one.
fn tag_name(tag: &str) -> String {
    re("_HTML_TAG_NAME_PATTERN")
        .match_at(tag, 0, tag.len())
        .and_then(|m| m.text(tag, 1).map(str::to_lowercase))
        .unwrap_or_default()
}

fn template_tag_name(tag: &str) -> Option<String> {
    re("_TEMPLATE_TAG_NAME_PATTERN")
        .match_at(tag, 0, tag.len())
        .and_then(|m| m.text(tag, 1).map(str::to_lowercase))
}

/// `_template_start_tag_name`: the name of the block a tag opens or closes,
/// and whether it closes it (`_is_closing_template_tag`).
fn template_start_tag_name(tag: &str) -> Option<(String, bool)> {
    let name = template_tag_name(tag)?;
    let closing = name.starts_with("end");
    let start = python_dict(MODULE, "_TEMPLATE_END_TAG_NAMES")
        .get(&name)
        .and_then(|start| start.as_str());
    let name = match (start, name.strip_prefix("end")) {
        (Some(start), _) | (None, Some(start)) => start.to_string(),
        (None, None) => name,
    };
    Some((name, closing))
}

/// `_past_raw_text_element`: the position on the far side of a script or
/// style element.
///
/// Its body renders nothing and is not markup, so text on either side of
/// the element is adjacent and the body itself never counts as content.
fn past_raw_text_element(html: &str, mut index: usize, name: &str, back: bool) -> Option<usize> {
    let starts_with = |at: usize, tag: &str| {
        html.as_bytes()
            .get(at..at + tag.len())
            .is_some_and(|found| found.eq_ignore_ascii_case(tag.as_bytes()))
    };
    if back {
        let opening = format!("<{name}");
        loop {
            index = html[..index].rfind('<')?;
            if starts_with(index, &opening) {
                return Some(index);
            }
        }
    }
    let closing = format!("</{name}");
    loop {
        index += html[index..].find('<')?;
        if starts_with(index, &closing) {
            let end = html[index..].find('>');
            return Some(end.map_or(html.len(), |end| index + end + 1));
        }
        index += 1;
    }
}

/// Whether `value.strip(COLLAPSIBLE_WHITESPACE)` leaves anything.
fn has_content(value: &str) -> bool {
    let whitespace = const_str("COLLAPSIBLE_WHITESPACE");
    value.chars().any(|c| !whitespace.contains(c))
}

/// `without_html_tags`, given the tags of the text.
fn without_html_tags(value: &str, tokens: &[TagToken]) -> String {
    let mut output = String::with_capacity(value.len());
    let mut previous_end = 0;
    for token in tokens {
        output.push_str(&value[previous_end..token.start]);
        previous_end = token.end;
    }
    output.push_str(&value[previous_end..]);
    output
}

fn has_rendered_text(value: &str) -> bool {
    let value = re("_COMMENT_TEMPLATE_BLOCK_PATTERN").sub(value, |_| String::new());
    let value = re("_TRIMMED_TRANSLATION_BLOCK_PATTERN").sub(&value, |_| String::new());
    let value = without_html_tags(&value, &tokenize_tags(&value));
    let value = re("_NON_RENDERING_TEMPLATE_TAG_PATTERN").sub(&value, |_| String::new());
    has_content(&value)
}

fn has_template_block_tag(line: &str) -> bool {
    (line.contains("{%") && line.contains("%}")) || (line.contains("{{#") && line.contains("}}"))
}

fn is_trimmed_translation_content(line: &str, inside_trimmed_translation: bool) -> bool {
    let open = re("_TRIMMED_TRANSLATION_OPEN_PATTERN").find_at(line, 0);
    if open.is_some_and(|open| has_rendered_text(&line[..open.start])) {
        return false;
    }
    if let Some(close) = re("_TRIMMED_TRANSLATION_CLOSE_PATTERN").find_at(line, 0) {
        return inside_trimmed_translation && !has_rendered_text(&line[close.end..]);
    }
    inside_trimmed_translation || open.is_some()
}

/// The condition of `protect_line`: a line stays as it is when a template
/// block tag shares it with text it renders, which a break would space out.
/// `scanned` is the line with raw text bodies blanked.
fn is_protected(scanned: &str, inside_trimmed_translation: bool) -> bool {
    if !has_template_block_tag(scanned) {
        return false;
    }
    let has_rendered_text_here = has_rendered_text(scanned);
    let stripped = py_strip(scanned);
    let is_one_opening_tag = stripped.starts_with('<')
        && stripped.ends_with('>')
        && !stripped.contains("</")
        && !has_rendered_text_here;
    !is_one_opening_tag
        && !is_trimmed_translation_content(scanned, inside_trimmed_translation)
        && (has_rendered_text_here || re("_VERBATIM_SET_BLOCK_PATTERN").is_match(scanned))
}

/// The lines no pass may break, swapped for markers.
struct ProtectedLines<'a> {
    marker_prefix: String,
    lines: Vec<&'a str>,
}

impl<'a> ProtectedLines<'a> {
    /// The document with its protected lines swapped for markers.
    fn mask(html: &'a str) -> (String, ProtectedLines<'a>) {
        let mut marker_prefix = "__DJLINT_WS_LINE_".to_string();
        while html.contains(&marker_prefix) {
            marker_prefix.insert(0, '_');
        }
        let mut protected = ProtectedLines {
            marker_prefix,
            lines: Vec::new(),
        };
        if !has_template_block_tag(html) {
            return (html.to_string(), protected);
        }

        let mut output = String::with_capacity(html.len());
        let mut inside_trimmed_translation = false;
        let masked = mask_raw_text_bodies(html, false);
        for (number, (line, scanned)) in html.split('\n').zip(masked.split('\n')).enumerate() {
            if number > 0 {
                output.push('\n');
            }
            if is_protected(scanned, inside_trimmed_translation) {
                let number = protected.lines.len();
                output.push_str(&format!("{}{number}__", protected.marker_prefix));
                protected.lines.push(line);
            } else {
                output.push_str(line);
            }
            if re("_TRIMMED_TRANSLATION_CLOSE_PATTERN").is_match(scanned) {
                inside_trimmed_translation = false;
            } else if re("_TRIMMED_TRANSLATION_OPEN_PATTERN").is_match(scanned) {
                inside_trimmed_translation = true;
            }
        }
        (output, protected)
    }

    /// Put the protected lines back. The document has the prefix only where
    /// `mask` wrote a marker.
    fn restore(&self, html: String) -> String {
        if self.lines.is_empty() {
            return html;
        }
        let mut output = String::with_capacity(html.len());
        let mut rest = html.as_str();
        while let Some((before, marker)) = rest.split_once(&self.marker_prefix) {
            let (number, after) = marker.split_once("__").expect("a whole marker");
            let number: usize = number.parse().expect("the number of a line");
            output.push_str(before);
            output.push_str(self.lines[number]);
            rest = after;
        }
        output.push_str(rest);
        output
    }
}

/// The tags of a line by lowercased name, each in document order.
type TagsByName = HashMap<String, Vec<TagToken>>;

/// A line of the document (or the few that one match spreads over), with
/// what the checks of every tag on it share.
struct Line<'a> {
    start: usize,
    text: &'a str,
    is_single: bool,
    tags: OnceCell<TagsByName>,
    /// The template tags of each kind of block, by its name.
    blocks: RefCell<HashMap<String, Rc<LineBlocks>>>,
}

impl Line<'_> {
    /// `tokens_by_name`.
    fn tags(&self) -> &TagsByName {
        self.tags.get_or_init(|| {
            let mut grouped = TagsByName::new();
            for token in tokenize_tags(self.text) {
                let name = token.name(self.text).to_lowercase();
                grouped.entry(name).or_default().push(token);
            }
            grouped
        })
    }

    fn blocks(&self, name: &str, patterns: impl FnOnce() -> Arc<BlockTags>) -> Rc<LineBlocks> {
        let mut blocks = self.blocks.borrow_mut();
        if let Some(found) = blocks.get(name) {
            return found.clone();
        }
        let patterns = patterns();
        let found = Rc::new(LineBlocks {
            openings: patterns.0.find_iter(self.text).collect(),
            closings: patterns.1.find_iter(self.text).collect(),
            patterns,
        });
        blocks.insert(name.to_string(), found.clone());
        found
    }
}

/// The opening and closing template tags of one kind of block on a line.
struct LineBlocks {
    patterns: Arc<BlockTags>,
    openings: Vec<Span>,
    closings: Vec<Span>,
}

impl LineBlocks {
    /// The end of the last opening tag in `line[..position]`. It is one of
    /// the whole line's: a tag that runs past the position has no `%}`
    /// before it, so it hides none that ends there.
    fn last_opening_before(&self, position: usize) -> Option<usize> {
        let index = self.openings.partition_point(|tag| tag.end <= position);
        index.checked_sub(1).map(|last| self.openings[last].end)
    }

    /// The start of the first closing tag from a position on.
    fn first_closing_after(&self, line: &str, position: usize) -> Option<usize> {
        let index = self.closings.partition_point(|tag| tag.start < position);
        if index > 0 && self.closings[index - 1].end > position {
            // that tag may hide one that starts inside it
            return self.patterns.1.find_at(line, position).map(|tag| tag.start);
        }
        self.closings.get(index).map(|tag| tag.start)
    }
}

/// Which template tags stand inside an html tag that no ">" has closed yet.
///
/// For each template tag djLint searches all of the document up to its end
/// for
///
/// ```text
/// \<(?:TAGS)\b(?:"[^">]*"|'[^'>]*'|{{[^}]*}}|{%[^%]*%}|{\#[^\#]*\#}|[^>{}])*?TAG$
/// ```
///
/// where TAG is the text of the template tag. The search is multiline, so
/// `$` is the end of any line: a tag also counts as inside when the same
/// text ended a line inside an html tag before it. Quoted values exclude
/// ">" so that a match cannot run past the end of a tag (djLint's issue
/// 640). This walks the document once instead, from the start of every html
/// tag through the pieces of that pattern, and notes where it gets to a
/// template tag.
struct EnclosedTemplateTags<'a> {
    html: &'a str,
    /// Where each template tag got to starts, in order.
    starts: Vec<usize>,
    /// The same, by the text from there to the first "}".
    by_text: HashMap<&'a str, Vec<usize>>,
    /// Where each tag text looked up first ends a line inside an html tag.
    line_ends: RefCell<HashMap<&'a str, Option<usize>>>,
}

impl<'a> EnclosedTemplateTags<'a> {
    fn new(html: &'a str, enclosing_tag_start: &Re) -> EnclosedTemplateTags<'a> {
        let bytes = html.as_bytes();
        let find = |wanted: &[u8], from: usize| {
            let rest = bytes.get(from..)?;
            let at = rest.iter().position(|byte| wanted.contains(byte))?;
            Some(from + at)
        };
        // asked for ever further positions, so each is read only once
        let mut brace = find(b"}", 0);
        let mut next_brace = |from: usize| {
            if brace.is_some_and(|at| at < from) {
                brace = find(b"}", from);
            }
            brace
        };

        let mut starts = Vec::new();
        let mut by_text: HashMap<&str, Vec<usize>> = HashMap::new();
        let mut pending: BinaryHeap<Reverse<usize>> = enclosing_tag_start
            .find_iter(html)
            .map(|tag| Reverse(tag.end))
            .collect();
        // every position up to here that can be got to has been
        let mut walked = 0;
        while let Some(Reverse(mut at)) = pending.pop() {
            if at < walked {
                continue;
            }
            // one character at a time (`[^>{}]`), noting the longer pieces
            while let Some(&byte) = bytes.get(at) {
                match byte {
                    b'>' | b'{' | b'}' => break,
                    b'"' | b'\'' => {
                        if let Some(end) = find(&[byte, b'>'], at + 1)
                            && bytes[end] == byte
                        {
                            pending.push(Reverse(end + 1));
                        }
                    }
                    _ => {}
                }
                at += 1;
            }
            walked = at + 1;
            let piece_end = match &bytes[at..] {
                [b'{', b'{', ..] => next_brace(at + 2),
                [b'{', mark @ (b'%' | b'#'), ..] => find(&[*mark], at + 2),
                _ => continue,
            };
            if let Some(end) = piece_end
                && bytes.get(end + 1) == Some(&b'}')
            {
                pending.push(Reverse(end + 2));
            }
            if (html[at..].starts_with("{%") || html[at..].starts_with("{{#"))
                && let Some(end) = next_brace(at)
            {
                starts.push(at);
                by_text.entry(&html[at..end]).or_default().push(at);
            }
        }
        EnclosedTemplateTags {
            html,
            starts,
            by_text,
            line_ends: RefCell::new(HashMap::new()),
        }
    }

    /// Whether the template tag at `m` counts as inside an html tag.
    fn contains(&self, m: Span) -> bool {
        if self.starts.is_empty() {
            return false;
        }
        if self.starts.binary_search(&m.start).is_ok() {
            return true;
        }
        let tag = &self.html[m.start..m.end];
        let first_line_end = || {
            let (text, _) = tag.split_once('}')?;
            let ends_a_line = |start: &&usize| {
                self.html[**start..]
                    .strip_prefix(tag)
                    .is_some_and(|rest| rest.starts_with('\n'))
            };
            let start = self.by_text.get(text)?.iter().find(ends_a_line)?;
            Some(start + tag.len())
        };
        self.line_ends
            .borrow_mut()
            .entry(tag)
            .or_insert_with(first_line_end)
            .is_some_and(|end| end <= m.end)
    }
}

/// One pass over the document, as the pass before left it.
struct Pass<'a> {
    html: &'a str,
    config: &'a Config,
    patterns: &'a ExpandPatterns,
    doc: Doc<'a>,
    /// The line of the last tag looked at.
    line: RefCell<Option<Rc<Line<'a>>>>,
    /// The block tag patterns this pass has used, to lock their map once
    /// for each.
    block_tags: RefCell<HashMap<String, Arc<BlockTags>>>,
    /// The answers of `touches_rendered_content`.
    touching: RefCell<HashMap<(usize, bool), bool>>,
    enclosed: OnceCell<EnclosedTemplateTags<'a>>,
}

impl<'a> Pass<'a> {
    fn new(html: &'a str, config: &'a Config, patterns: &'a ExpandPatterns) -> Pass<'a> {
        Pass {
            html,
            config,
            patterns,
            doc: Doc::new(html, "", config),
            line: RefCell::new(None),
            block_tags: RefCell::new(HashMap::new()),
            touching: RefCell::new(HashMap::new()),
            enclosed: OnceCell::new(),
        }
    }

    /// The line a match is on.
    fn line(&self, m: Span) -> Rc<Line<'a>> {
        let mut current = self.line.borrow_mut();
        if let Some(line) = &*current
            && line.is_single
            && line.start <= m.start
            && m.end <= line.start + line.text.len()
        {
            return line.clone();
        }
        let start = self.html[..m.start].rfind('\n').map_or(0, |i| i + 1);
        let end = self.html[m.end..]
            .find('\n')
            .map_or(self.html.len(), |i| m.end + i);
        let line = Rc::new(Line {
            start,
            text: &self.html[start..end],
            is_single: !self.html[m.start..m.end].contains('\n'),
            tags: OnceCell::new(),
            blocks: RefCell::new(HashMap::new()),
        });
        *current = Some(line.clone());
        line
    }

    fn block_tags(&self, name: &str) -> Arc<BlockTags> {
        self.block_tags
            .borrow_mut()
            .entry(name.to_string())
            .or_insert_with(|| self.patterns.block_tags(name))
            .clone()
    }

    fn should_preserve_inline_body(&self, side: Break, m: Span) -> bool {
        let tag = &self.html[m.start..m.end];
        let tag_tokens = tokenize_tags(tag);
        let Some(tag_token) = tag_tokens.first() else {
            return false;
        };
        let tag_name = tag_token.name(tag).to_lowercase();
        let is_optional = self
            .config
            .optional_single_line_html_pattern()
            .match_start(&tag_name)
            .is_some();
        if !is_optional || tag_token.closing != (side == Break::Before) {
            return false;
        }

        let should_break_multiline_opening_tag = |opening_tag: &str| {
            self.config.line_break_after_multiline_tag
                && char_len(opening_tag) as i64 >= self.config.max_attribute_length
        };
        if should_break_multiline_opening_tag(tag) {
            return false;
        }

        let line = self.line(m);
        let match_start = m.start - line.start;
        let match_end = m.end - line.start;

        // A body holding a tag of the same name is never kept inline, so
        // only the nearest tag of that name on the side of the body can
        // pair with this one.
        let same_name = line.tags().get(&tag_name).map_or(&[][..], Vec::as_slice);
        let body = if tag_token.closing {
            let index = same_name.partition_point(|token| token.start < match_start);
            let Some(opening) = same_name[..index].last().filter(|token| !token.closing) else {
                return false;
            };
            if should_break_multiline_opening_tag(&line.text[opening.start..opening.end]) {
                return false;
            }
            line.text.get(opening.end..match_start).unwrap_or("")
        } else {
            let index = same_name.partition_point(|token| token.start < match_end);
            let Some(closing) = same_name.get(index).filter(|token| token.closing) else {
                return false;
            };
            &line.text[match_end..closing.start]
        };

        let tokens = tokenize_tags(body);
        let holds_only_inline_tags = tokens.iter().all(|token| {
            let name = token.name(body).to_lowercase();
            name != tag_name && const_set("HTML_INLINE_ELEMENTS").contains(&name)
        });
        holds_only_inline_tags && has_content(&without_html_tags(body, &tokens))
    }

    fn should_preserve_template_body(&self, side: Break, m: Span) -> bool {
        let Some((tag_name, closing)) = template_start_tag_name(&self.html[m.start..m.end]) else {
            return false;
        };
        let is_optional = !tag_name.is_empty()
            && self
                .config
                .optional_single_line_template_pattern()
                .match_start(&tag_name)
                .is_some();
        if !is_optional || closing != (side == Break::Before) {
            return false;
        }

        let line = self.line(m);
        let match_start = m.start - line.start;
        let match_end = m.end - line.start;
        let blocks = line.blocks(&tag_name, || self.block_tags(&tag_name));
        let body = if closing {
            let Some(opened) = blocks.last_opening_before(match_start) else {
                return false;
            };
            &line.text[opened..match_start]
        } else {
            let Some(closed) = blocks.first_closing_after(line.text, match_end) else {
                return false;
            };
            &line.text[match_end..closed]
        };

        let tokens = tokenize_tags(body);
        let body_without_html = without_html_tags(body, &tokens);
        !re("_BODY_TEMPLATE_TAG_PATTERN").is_match(&body_without_html)
            && has_content(&body_without_html)
            && tokens.iter().all(|token| {
                const_set("HTML_INLINE_ELEMENTS").contains(&token.name(body).to_lowercase())
            })
    }

    /// Whether rendered content runs right up to this position.
    ///
    /// Looks through tags that lay out nothing of their own, and through
    /// the inside edge of a box, where whitespace is the edge of that box's
    /// own content, so what lies beyond it is what would be parted.
    ///
    /// Comments and template statements lay out nothing and are looked
    /// past; an interpolation renders a value and counts. Where template
    /// statements break is the template's own business, not this check's.
    fn touches_rendered_content(&self, mut index: usize, back: bool) -> bool {
        // The answer depends on the position alone, so every position
        // looked past shares it, and a run of tags is read only once.
        let mut looked_past = Vec::new();
        let mut touching = self.touching.borrow_mut();
        let answer = loop {
            if let Some(&known) = touching.get(&(index, back)) {
                break known;
            }
            looked_past.push(index);
            match self.look_past(index, back) {
                Ok(beyond) => index = beyond,
                Err(answer) => break answer,
            }
        };
        touching.extend(looked_past.into_iter().map(|index| ((index, back), answer)));
        answer
    }

    /// One step of `touches_rendered_content`: the position beyond what
    /// stands next to this one or, as an `Err`, the answer that gives.
    fn look_past(&self, index: usize, back: bool) -> Result<usize, bool> {
        let html = self.html;
        let (before, after) = html.split_at(index);
        let next = if back {
            char_before(html, index).map(|(c, _)| c)
        } else {
            char_at(html, index)
        };
        let Some(next) = next.filter(|&c| !const_str("COLLAPSIBLE_WHITESPACE").contains(c)) else {
            return Err(false);
        };
        if next == if back { '}' } else { '{' } {
            let is_comment = if back {
                before.ends_with("#}")
            } else {
                after.starts_with("{#")
            };
            if is_comment {
                let beyond = if back {
                    before.rfind("{#")
                } else {
                    after.find("#}").map(|i| index + i + 2)
                };
                return beyond.ok_or(true);
            }
            return Err(if back {
                before.ends_with("}}")
            } else {
                after.starts_with("{{")
            });
        }
        if next != if back { '>' } else { '<' } {
            return Err(true);
        }
        let (tag, beyond) = if back {
            let start = before.rfind('<').ok_or(true)?;
            (&before[start..], start)
        } else {
            let end = after.find('>').ok_or(true)? + 1;
            (&after[..end], index + end)
        };
        if tag.starts_with("<!--") {
            return Ok(beyond);
        }
        let name = tag_name(tag);
        if python_set(MODULE, "_ELEMENTS_THAT_RENDER_NOTHING").contains(&name) {
            return past_raw_text_element(html, beyond, &name, back).ok_or(false);
        }
        if const_set("HTML_ATOMIC_INLINE_ELEMENTS").contains(&name) {
            let at_outside_edge = back == tag.starts_with("</");
            return Err(const_set("HTML_VOID_ELEMENTS").contains(&name) || at_outside_edge);
        }
        if python_set(MODULE, "_TRANSPARENT_ELEMENTS").contains(&name) {
            Ok(beyond)
        } else {
            Err(false)
        }
    }

    /// Whether a break here would part rendered content that touches.
    ///
    /// A line break between two inline boxes renders as a space, so writing
    /// one would change the page: "x<img>y" is not "x <img> y". Against a
    /// block edge, or whitespace already there, css drops it either way,
    /// and there the break is only this formatter's layout.
    fn splits_inline_boxes(&self, side: Break, m: Span) -> bool {
        let index = match side {
            Break::Before => m.start,
            Break::After => m.end,
        };
        self.touches_rendered_content(index, true) && self.touches_rendered_content(index, false)
    }

    /// `add_html_line`: whether an html tag gets a break on this side.
    ///
    /// Not in a block left as written, in a template block or in an html
    /// attribute, nor when the ">" is in one: the pattern stopped at one in
    /// a template string.
    fn breaks_html_tag(&self, side: Break, m: Span) -> bool {
        let is_ignored = match side {
            Break::After => self.doc.breaks_an_ignored_block(m.end),
            Break::Before => self.doc.inside_ignored_block(m),
        };
        !(is_ignored
            || self.doc.inside_template_block(m)
            || self.doc.ends_inside_html_attribute(m)
            || (self.config.keep_br_inline && tag_name(&self.html[m.start..m.end]) == "br")
            || self.should_preserve_inline_body(side, m)
            || self.splits_inline_boxes(side, m)
            || (side == Break::Before && m.start == 0))
    }

    /// `should_i_move_template_tag`: break against a template tag unless it
    /// belongs where it is.
    ///
    /// A tag inside an html tag or an ignored block stays put, and so does
    /// one already at the start of the file.
    fn breaks_template_tag(&self, side: Break, m: Span) -> bool {
        !((side == Break::Before && m.start == 0)
            || self.doc.inside_ignored_block(m)
            || self.doc.inside_html_attribute(m)
            || self.should_preserve_template_body(side, m)
            || self.is_enclosed(m))
    }

    fn is_enclosed(&self, m: Span) -> bool {
        let start = &self.patterns.enclosing_tag_start;
        self.enclosed
            .get_or_init(|| EnclosedTemplateTags::new(self.html, start))
            .contains(m)
    }

    /// `(?<=\n[ \t]*)`: whether only blanks stand between a line break and
    /// this position. PCRE2 allows no lookbehind without a bound, so the
    /// patterns that begin with one, or with djLint's `break_before`, are
    /// matched without it and their matches checked here.
    fn starts_a_line(&self, position: usize) -> bool {
        self.html[..position]
            .trim_end_matches([' ', '\t'])
            .ends_with('\n')
    }

    /// The opposite of `(?!\s*?\n)(?=[^\n])`: whether only whitespace
    /// stands between this position and the end of its line.
    fn ends_a_line(&self, position: usize) -> bool {
        let rest = &self.html[position..];
        let text = rest.trim_start_matches(char::is_whitespace);
        rest.is_empty() || rest[..rest.len() - text.len()].contains('\n')
    }

    /// The html tags broken on one side (`_sub_tags`).
    ///
    /// A tag read whole and not broken is stepped over whole, so that a tag
    /// written inside it, as the "<p" in the closing tag `</p <p x="a">`,
    /// is not broken out of it.
    fn break_html_tags(&self, side: Break) -> String {
        // No tag starts after the last ">", but reading on for one from each
        // "<" there would take quadratic time, so those are hidden from the
        // pattern. The text itself has to stay: a quoted value may hold the
        // start of a template tag that ends there.
        let end = self.html.rfind('>').map_or(0, |i| i + 1);
        let (tags, tail) = self.html.split_at(end);
        let html = if tail.contains('<') {
            Cow::Owned(tags.to_string() + &tail.replace('<', "\0"))
        } else {
            Cow::Borrowed(self.html)
        };
        let mut breaks = Breaks::new(self.html, side);
        for m in self.patterns.html_tag.find_iter(&html) {
            let is_at_the_edge = match side {
                Break::Before => self.starts_a_line(m.start),
                Break::After => self.ends_a_line(m.end),
            };
            if !is_at_the_edge && self.breaks_html_tag(side, m) {
                breaks.push(m);
            }
        }
        breaks.finish()
    }

    fn break_before_template_tags(&self) -> String {
        let pattern = &self.patterns.template_tag_to_break_before;
        let mut breaks = Breaks::new(self.html, Break::Before);
        let mut from = 0;
        while let Some(m) = pattern.find_at(self.html, from) {
            if self.starts_a_line(m.start) {
                // no match in djLint, which goes on from the next character
                from = m.start + 1;
                continue;
            }
            from = m.end;
            if self.breaks_template_tag(Break::Before, m) {
                breaks.push(m);
            }
        }
        breaks.finish()
    }

    fn break_after_template_tags(&self) -> String {
        let pattern = &self.patterns.template_tag_to_break_after;
        let mut breaks = Breaks::new(self.html, Break::After);
        for m in pattern.find_iter(self.html) {
            if self.breaks_template_tag(Break::After, m) {
                breaks.push(m);
            }
        }
        breaks.finish()
    }
}

/// A copy of the document being made, with line breaks beside some tags.
struct Breaks<'a> {
    html: &'a str,
    side: Break,
    output: String,
    copied: usize,
}

impl<'a> Breaks<'a> {
    fn new(html: &'a str, side: Break) -> Breaks<'a> {
        Breaks {
            html,
            side,
            output: String::with_capacity(html.len() + html.len() / 8),
            copied: 0,
        }
    }

    fn push(&mut self, tag: Span) {
        let position = match self.side {
            Break::Before => tag.start,
            Break::After => tag.end,
        };
        self.output.push_str(&self.html[self.copied..position]);
        self.output.push('\n');
        self.copied = position;
    }

    fn finish(mut self) -> String {
        self.output.push_str(&self.html[self.copied..]);
        self.output
    }
}

/// `expand_html`: split single line html into many lines based on tags.
pub fn expand_html(html: &str, config: &Config) -> String {
    let patterns = config
        .expand_patterns
        .get_or_init(|| ExpandPatterns::new(config));
    let (html, protected) = ProtectedLines::mask(html);
    let html = Pass::new(&html, config, patterns).break_html_tags(Break::Before);
    let html = Pass::new(&html, config, patterns).break_html_tags(Break::After);
    let html = Pass::new(&html, config, patterns).break_before_template_tags();
    let html = Pass::new(&html, config, patterns).break_after_template_tags();
    protected.restore(html)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::test_config::config;

    /// Every expected text is what djLint 1.54.9 returns.
    fn check(html: &str, expected: &str) {
        assert_eq!(expand_html(html, &config(|_| {})), expected);
    }

    #[test]
    fn breaks_do_not_part_inline_boxes() {
        check("x<img>y", "x<img>y");
        check("x <img>y", "x \n<img>y");
        check("x<b><img></b>", "x<b><img>\n</b>");
        check("é<script>a</script>é<br>x", "é<script>a</script>é\n<br>\nx");
    }

    #[test]
    fn a_tag_inside_a_closing_tag_is_not_broken_out() {
        check("</p <p x=\"a\">y", "</p <p x=\"a\">\ny");
        check("<p>a</p>\n<div", "<p>a</p>\n<div");
        // the quote it opens holds a template tag that ends past the last ">"
        check("x </div \" {{ \"> }}<p y", "x </div \" {{ \"> }}<p y");
    }

    #[test]
    fn any_whitespace_ends_a_line() {
        check(
            "<span>a</span><div>\u{a0}\n",
            "<span>a</span>\n<div>\u{a0}\n",
        );
    }

    #[test]
    fn template_tags_inside_html_tags_stay() {
        check(
            "<a title='>' {% if x %}{% trans y %}",
            "<a title='>' {% if x %}{% trans y %}",
        );
        // the same tag ended a line inside an html tag before
        check(
            "<a\n{% if x %}\n b>\n{% trans y %}{% if x %}{% trans z %}",
            "<a\n{% if x %}\n b>\n{% trans y %}{% if x %}{% trans z %}",
        );
        check(
            "<a\n{% if q %}\n b>\n{% trans y %}{% if x %}{% trans z %}",
            "<a\n{% if q %}\n b>\n{% trans y %}\n{% if x %}\n{% trans z %}",
        );
    }

    #[test]
    fn enclosed_tags_follow_the_pieces_of_the_pattern() {
        let config = config(|_| {});
        let patterns = ExpandPatterns::new(&config);
        let is_enclosed = |html: &str| {
            let start = html.rfind("{% if").unwrap();
            let end = start + html[start..].find("%}").unwrap() + 2;
            EnclosedTemplateTags::new(html, &patterns.enclosing_tag_start)
                .contains(Span { start, end })
        };
        assert!(is_enclosed("<a {% if x %}"));
        assert!(is_enclosed("<a \"}\" {% if x %}"));
        assert!(is_enclosed("<a {{ '>' }}{# > #}{% > %}{% if x %}"));
        assert!(is_enclosed("<a \"{% if x %}"));
        assert!(!is_enclosed("<a> {% if x %}"));
        assert!(!is_enclosed("<a \">\" {% if x %}"));
        assert!(!is_enclosed("<a } {% if x %}"));
        assert!(!is_enclosed("<unknown {% if x %}"));
        assert!(!is_enclosed("<a {{ x } }}{% if x %}"));
    }

    #[test]
    fn a_closing_tag_hidden_in_an_unclosed_one_is_found() {
        check(
            "<div>{% endif {% if }} {% endif %}",
            "<div>\n{% endif \n{% if }}\n \n{% endif %}",
        );
    }

    #[test]
    fn options_keep_or_break_a_line() {
        let br = config(|o| o.keep_br_inline = true);
        assert_eq!(expand_html("a<br>b", &br), "a<br>b");
        // the limit counts characters
        let multiline = |limit| {
            config(|o| {
                o.line_break_after_multiline_tag = true;
                o.max_attribute_length = Some(limit);
            })
        };
        let html = "<p class='é'>x</p>";
        assert_eq!(expand_html(html, &multiline(14)), html);
        assert_eq!(expand_html(html, &multiline(13)), "<p class='é'>\nx\n</p>");
    }
}
