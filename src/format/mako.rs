//! Keep Mako's line-based syntax out of the formatter's hands. Port of
//! `djlint/formatter/mako.py`.
//!
//! Mako reads a line that starts with "%" as a control line and one that
//! starts with "##" as a comment. Both must start a line of their own:
//! joined onto another line, a control line is text and a comment comments
//! out what follows it. The formatter moves lines around freely, so each of
//! them is swapped for a marker it keeps in place, and put back as written
//! afterwards. A `${}` expression is python code, which the formatter would
//! read as markup, so it is swapped for a marker as well.

use std::collections::{HashMap, VecDeque};

use crate::helpers::blank;
use crate::patterns::{python_re, python_set, python_str};
use crate::re::Re;
use crate::text::{char_before, char_len, py_strip};
use crate::tokenizer::tokenize_tags;

/// A piece of the template swapped for a marker.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "debug-stages", derive(serde::Serialize, serde::Deserialize))]
pub struct MaskedMako {
    pub marker: String,
    pub text: String,
    /// "expression", "attributes", "line", "verbatim", or "open" or
    /// "close" for a Mako tag.
    pub kind: String,
    /// That of the line an expression starts on, or None for one in a
    /// python block, whose lines must not move.
    pub indent: Option<String>,
}

fn re(name: &str) -> &'static Re {
    python_re("formatter/mako", name)
}

/// `str.lstrip(" \t")`.
fn lstrip_blank(text: &str) -> &str {
    text.trim_start_matches([' ', '\t'])
}

/// The spaces and tabs a text starts with.
fn leading_blank(text: &str) -> &str {
    &text[..text.len() - lstrip_blank(text).len()]
}

/// Where the line a position is on starts.
fn line_start(html: &str, position: usize) -> usize {
    html[..position]
        .rfind('\n')
        .map_or(0, |newline| newline + 1)
}

/// Where the line a position is on ends, before its newline.
fn line_end(html: &str, position: usize) -> usize {
    html[position..]
        .find('\n')
        .map_or(html.len(), |newline| position + newline)
}

/// The indentation of the line a position is on.
fn line_indent(html: &str, position: usize) -> &str {
    leading_blank(&html[line_start(html, position)..position])
}

/// `_blank`: the template with stretches of it blanked, newlines kept.
fn blank_stretches(html: &str, mut stretches: Vec<(usize, usize)>) -> String {
    stretches.sort_unstable();
    let mut output = String::with_capacity(html.len());
    let mut previous_end = 0;
    for (start, end) in stretches {
        if start < previous_end {
            continue;
        }
        output.push_str(&html[previous_end..start]);
        output.push_str(&blank(&html[start..end]));
        previous_end = end;
    }
    output.push_str(&html[previous_end..]);
    output
}

/// `_covers`: spans merged to tell whether they hold the whole of a stretch.
struct Cover(Vec<(usize, usize)>);

impl Cover {
    fn new(spans: impl IntoIterator<Item = (usize, usize)>) -> Cover {
        let mut spans: Vec<_> = spans.into_iter().collect();
        spans.sort_unstable();
        let mut merged: Vec<(usize, usize)> = Vec::new();
        for (start, end) in spans {
            match merged.last_mut() {
                Some(last) if start < last.1 => last.1 = last.1.max(end),
                _ => merged.push((start, end)),
            }
        }
        Cover(merged)
    }

    fn holds(&self, start: usize, end: usize) -> bool {
        let index = self.0.partition_point(|span| span.0 <= start);
        index > 0 && end <= self.0[index - 1].1
    }
}

/// `_expression_end`: where the expression that opens at `start` ends
/// before `stop`.
///
/// As in Mako, it ends at the first "}" outside a string or a comment where
/// no bracket of any kind is open.
fn expression_end(html: &str, start: usize, stop: usize) -> Option<usize> {
    let tokens = re("_EXPRESSION_TOKEN_PATTERN");
    let html = &html[..stop];
    let mut levels = [0i64; 3];
    let mut position = start + 2;
    while let Some(token) = tokens.find_at(html, position) {
        position = token.end;
        // which of the three nesting levels the bracket changes, and how
        let (level, change) = match &html[token.start..token.end] {
            "{" => (0, 1),
            "}" => (0, -1),
            "(" => (1, 1),
            ")" => (1, -1),
            "[" => (2, 1),
            "]" => (2, -1),
            _ => continue,
        };
        if (level, change) == (0, -1) && levels.iter().all(|&open| open <= 0) {
            return Some(token.end);
        }
        levels[level] += change;
    }
    None
}

/// A `${}` expression, and whether it is in a python block.
struct Expression {
    start: usize,
    end: usize,
    in_block: bool,
}

/// `_expressions`: the `${}` expressions outside the stretches covered.
///
/// In a python block one is only text in the code, which the formatter
/// leaves alone, but text that reads as a stand-in would be taken for one.
/// So it is masked too if it ends inside the block. One that holds nothing
/// is a syntax error and left alone.
///
/// Outside a python block, one that never ends is a syntax error in Mako,
/// and the search stops there rather than read the rest of the template
/// again for each one after it.
fn expressions(html: &str, covered: &Cover, python_blocks: &[(usize, usize)]) -> Vec<Expression> {
    let find = |from: usize| html[from..].find("${").map(|at| from + at);
    let mut found = Vec::new();
    let mut next = find(0);
    while let Some(start) = next {
        next = find(start + 2);
        if covered.holds(start, start + 2) {
            continue;
        }
        let index = python_blocks.partition_point(|block| block.0 <= start);
        let block_end = index.checked_sub(1).map(|index| python_blocks[index].1);
        let block_end = block_end.filter(|&end| start < end);
        let in_block = block_end.is_some();
        match expression_end(html, start, block_end.unwrap_or(html.len())) {
            Some(end) if !py_strip(&html[start + 2..end - 1]).is_empty() => {
                found.push(Expression {
                    start,
                    end,
                    in_block,
                });
                next = find(end);
            }
            None if !in_block => break,
            _ => {}
        }
    }
    found
}

fn alone_on_its_line(html: &str, start: usize, end: usize) -> bool {
    py_strip(&html[line_start(html, start)..start]).is_empty()
        && py_strip(&html[end..line_end(html, end)]).is_empty()
}

/// A stretch of the template to mask, and its kind (see `MaskedMako`).
/// They sort as djLint's tuples do.
type Stretch = (usize, usize, &'static str);

/// `_block_tags`: the Mako tags that hold a block of lines, as `<%block>`
/// or `<%def>`.
///
/// Only a pair whose opening and closing tags each stand alone on their
/// line is one: laid out over lines, the tags of `<%block name="title">Hi
/// </%block>` would add the line breaks to what the block renders.
fn block_tags(html: &str, covered: &Cover) -> Vec<Stretch> {
    let mut found = Vec::new();
    let mut opened: Vec<(&str, usize, usize)> = Vec::new();
    for tag in re("_MAKO_TAG_PATTERN").captures_all(html) {
        let group = |index| tag.text(html, index).unwrap_or("");
        let (closing, name, self_closing) = (group(1), group(2), group(3));
        let (start, end) = (tag.whole().start, tag.whole().end);
        if !self_closing.is_empty() || matches!(name, "doc" | "text") || covered.holds(start, end) {
            continue;
        }
        if closing.is_empty() {
            opened.push((name, start, end));
            continue;
        }
        let Some(index) = opened.iter().rposition(|open| open.0 == name) else {
            continue;
        };
        let (_, open_start, open_end) = opened[index];
        opened.truncate(index);
        if alone_on_its_line(html, open_start, open_end) && alone_on_its_line(html, start, end) {
            found.push((open_start, open_end, "open"));
            found.push((start, end, "close"));
        }
    }
    found
}

/// `_identity`: the index in base 36.
fn identity(mut index: usize) -> String {
    let digits = python_str("formatter/mako", "_IDENTITY_DIGITS").as_bytes();
    let mut reversed = Vec::new();
    loop {
        reversed.push(digits[index % 36] as char);
        index /= 36;
        if index == 0 {
            return reversed.into_iter().rev().collect();
        }
    }
}

/// `_expression_stand_in`: a stand-in in the shape of the expression, and
/// the identity it holds.
///
/// Each line keeps its indentation and length, so the formatter lays the
/// lines out as it would have, and holds no space where the formatter could
/// break it or read an attribute. The first run of the expression holds its
/// index, or the last digits of it where the run is shorter, and
/// underscores fill the rest: a marker would make a short expression
/// longer. The stand-ins go back in the order they come in, the identity
/// telling apart ones the formatter swapped, as in sorting attributes.
fn expression_stand_in(text: &str, index: usize) -> (String, String) {
    let lines: Vec<String> = text
        .split('\n')
        .map(|line| {
            let content = lstrip_blank(line);
            format!("{}{}", leading_blank(line), "_".repeat(char_len(content)))
        })
        .collect();
    // the "${" and the "}" are ASCII, and underscores now
    let lines = lines.join("\n");
    let shape = format!("${{{}}}", &lines[2..lines.len() - 1]);
    let Some(run) = re("_UNDERSCORES_PATTERN").find_at(&shape, 2) else {
        return (shape, String::new());
    };
    let identity = identity(index);
    let identity = &identity[identity.len().saturating_sub(run.end - run.start)..];
    let stand_in = format!(
        "{}{identity}{}",
        &shape[..run.start],
        &shape[run.start + identity.len()..]
    );
    (stand_in, identity.to_string())
}

/// `_stand_in`: what stands in for the masked text while the formatter runs.
///
/// A control line or Mako tag that starts, goes on with or ends a block
/// stands in as a template tag of that part, so the formatter indents the
/// lines between as it does any template block. Attributes stand in as one
/// attribute, and anything else as a comment, which the formatter keeps on
/// the line it is written on.
fn stand_in(kind: &str, text: &str, marker: &str) -> String {
    let starts_with = |pattern| re(pattern).match_start(text).is_some();
    match kind {
        "attributes" => format!(" {marker}"),
        "open" => format!("{{% if {marker} %}}"),
        "close" => format!("{{% endif {marker} %}}"),
        "verbatim" => format!("<!--{marker}-->"),
        _ if starts_with("_BRANCH_PATTERN") => format!("{{% else {marker} %}}"),
        _ if starts_with("_END_PATTERN") => format!("{{% endif {marker} %}}"),
        _ if starts_with("_START_PATTERN") => format!("{{% if {marker} %}}"),
        _ => format!("<!--{marker}-->"),
    }
}

/// `mask_mako`: swap the Mako syntax the formatter must not touch for
/// markers.
///
/// An opening tag that holds a control line, as in an attribute written
/// only `% if` some condition holds, keeps its attributes as written: the
/// lines between the control lines belong to them. The tag is read with the
/// control lines and expressions blanked, so a ">" in a condition, as in
/// `% if a > b:`, does not end it.
///
/// Expressions are masked only when asked for: under the all profile a
/// `${}` is as likely a javascript template literal.
pub fn mask_mako(html: &str, mask_expressions: bool) -> (String, Vec<MaskedMako>) {
    if !html.contains('%') && !html.contains("##") && !(mask_expressions && html.contains("${")) {
        return (html.to_string(), Vec::new());
    }

    let mut prefix = python_str("formatter/mako", "_MARKER_PREFIX").to_string();
    while html.contains(&prefix) {
        prefix.insert(0, '_');
    }

    let mut spans: Vec<Stretch> = Vec::new();
    let mut python_blocks = Vec::new();
    for block in re("_VERBATIM_PATTERN").captures_all(html) {
        let (start, end) = (block.whole().start, block.whole().end);
        if block.get(2).is_some() {
            python_blocks.push((start, end));
        } else {
            let start = start + leading_blank(&html[start..end]).len();
            spans.push((start, end, "verbatim"));
        }
    }
    let protected: Vec<(usize, usize)> = python_blocks
        .iter()
        .copied()
        .chain(spans.iter().map(|&(start, end, _)| (start, end)))
        .collect();
    let covered = Cover::new(protected.iter().copied());

    let mako_line = re("_MAKO_LINE_PATTERN");
    let mako_lines: Vec<(usize, usize)> = mako_line
        .find_iter(html)
        .map(|line| (line.start, line.end))
        .collect();
    for &(start, end) in &mako_lines {
        let start = start + leading_blank(&html[start..end]).len();
        if !covered.holds(start, end) {
            spans.push((start, end, "line"));
        }
    }

    let found = if mask_expressions {
        let covered = Cover::new(spans.iter().map(|&(start, end, _)| (start, end)));
        expressions(html, &covered, &python_blocks)
    } else {
        Vec::new()
    };
    let in_python_blocks: std::collections::HashSet<usize> = found
        .iter()
        .filter(|expression| expression.in_block)
        .map(|expression| expression.start)
        .collect();
    let found_spans = || found.iter().map(|found| (found.start, found.end));
    spans.extend(found_spans().map(|(start, end)| (start, end, "expression")));
    let covered = Cover::new(protected.into_iter().chain(found_spans()));

    let blanked = blank_stretches(html, mako_lines.into_iter().chain(found_spans()).collect());
    for token in tokenize_tags(&blanked) {
        if token.closing || token.declaration {
            continue;
        }
        // The attributes run up to the ">", or the "/" of "/>", whitespace
        // before it included, so the last control line keeps its line.
        let mut area_end = token.end - 1;
        if token.self_closing {
            area_end = char_before(html, area_end).map_or(area_end, |(_, at)| at);
        }
        let area = html.get(token.name_end..area_end).unwrap_or("");
        if area.contains('\n') && mako_line.is_match(area) && !covered.holds(token.start, token.end)
        {
            spans.push((token.name_end, area_end, "attributes"));
        }
    }

    spans.extend(block_tags(html, &covered));

    spans.sort_unstable();
    let mut masked: Vec<MaskedMako> = Vec::new();
    let mut output = String::with_capacity(html.len());
    let mut previous_end = 0;
    for (start, end, kind) in spans {
        if start < previous_end {
            continue;
        }
        let text = &html[start..end];
        output.push_str(&html[previous_end..start]);
        let (marker, indent) = if kind == "expression" {
            let (stand_in, marker) = expression_stand_in(text, masked.len());
            output.push_str(&stand_in);
            let in_block = in_python_blocks.contains(&start);
            (
                marker,
                (!in_block).then(|| line_indent(html, start).to_string()),
            )
        } else {
            let marker = format!("{prefix}{}__", masked.len());
            output.push_str(&stand_in(kind, text, &marker));
            (marker, Some(String::new()))
        };
        masked.push(MaskedMako {
            marker,
            text: text.to_string(),
            kind: kind.to_string(),
            indent,
        });
        previous_end = end;
    }
    output.push_str(&html[previous_end..]);

    // Text after an expression that never ends, an error in Mako, could
    // read as a stand-in.
    let stand_ins = || {
        re("_EXPRESSION_STAND_IN_PATTERN")
            .find_iter(&output)
            .count()
    };
    if !found.is_empty() && stand_ins() != masked.iter().filter(|p| p.kind == "expression").count()
    {
        return mask_mako(html, false);
    }
    (output, masked)
}

/// `holds_mako`: whether a script or style body holds Mako syntax.
///
/// A beautifier would take it apart: `${x}` outside a backquoted string and
/// a `<%block>` tag are not javascript. Under the mako profile any of it
/// counts, since Mako evaluates a `${}` in a script before the browser sees
/// it; under another one only a masked control line or comment does.
pub fn holds_mako(profile: &str, source: &str) -> bool {
    source.contains(python_str("formatter/mako", "_MARKER_PREFIX"))
        || profile == "mako"
            && python_set("formatter/mako", "_MAKO_SYNTAX")
                .iter()
                .any(|syntax| source.contains(syntax.as_str()))
}

fn starts_with_mako_line(text: &str) -> bool {
    re("_MAKO_LINE_PATTERN").match_start(text).is_some()
}

fn ends_with_mako_line(text: &str) -> bool {
    starts_with_mako_line(&text[line_start(text, text.len())..])
}

/// The text of an expression, for a stand-in on a line of the given
/// indentation: the lines after its first move as far as that line did.
fn moved_expression(piece: &MaskedMako, indent: &str) -> String {
    let text = &piece.text;
    let Some(old_indent) = &piece.indent else {
        return text.clone();
    };
    if !text.contains('\n') || indent == old_indent || re("_SPANS_LINES_PATTERN").is_match(text) {
        return text.clone();
    }
    let mut lines = text.split('\n');
    let mut output = lines.next().unwrap_or("").to_string();
    for line in lines {
        output.push('\n');
        match line.strip_prefix(old_indent.as_str()) {
            Some(rest) if !py_strip(line).is_empty() => {
                output.push_str(indent);
                output.push_str(rest);
            }
            _ => output.push_str(line),
        }
    }
    output
}

/// `_restore_expressions`: put the expressions back, or None if their
/// stand-ins are not all there.
///
/// Python reads the lines inside brackets the same wherever they start, so
/// they move with the expression. One that runs a string or a line
/// continuation over lines goes back exactly as written.
fn restore_expressions(html: &str, masked: &[MaskedMako]) -> Option<String> {
    let mut waiting: HashMap<&str, VecDeque<&MaskedMako>> = HashMap::new();
    for piece in masked.iter().filter(|piece| piece.kind == "expression") {
        waiting.entry(&piece.marker).or_default().push_back(piece);
    }
    if waiting.is_empty() {
        return Some(html.to_string());
    }

    let mut output = String::with_capacity(html.len());
    let mut previous_end = 0;
    for (stand_in, identity) in re("_EXPRESSION_STAND_IN_PATTERN").captures_iter(html, 1) {
        let identity = identity.map_or("", |group| &html[group.start..group.end]);
        let piece = waiting.get_mut(identity)?.pop_front()?;
        output.push_str(&html[previous_end..stand_in.start]);
        output.push_str(&moved_expression(piece, line_indent(html, stand_in.start)));
        previous_end = stand_in.end;
    }
    if waiting.values().any(|pieces| !pieces.is_empty()) {
        return None;
    }
    output.push_str(&html[previous_end..]);
    Some(output)
}

/// Where the first comment or template tag that stands in for a marker is:
/// djLint's `<!--MARKER-->|\{%[^%]*?MARKER[ \t]*%\}`, without compiling a
/// pattern for each marker.
fn find_stand_in(html: &str, marker: &str) -> Option<(usize, usize)> {
    let mut from = 0;
    while let Some(at) = html[from..].find(marker).map(|at| from + at) {
        // a tag that starts before the comment comes first
        let opener = html[..at]
            .rfind('%')
            .filter(|&percent| html[..percent].ends_with('{'));
        if let Some(percent) = opener
            && let Some(length) = html[at..].find('%')
            && html[at..at + length]
                .trim_end_matches([' ', '\t'])
                .ends_with(marker)
            && html[at + length..].starts_with("%}")
        {
            return Some((percent - 1, at + length + 2));
        }
        let end = at + marker.len();
        if html[..at].ends_with("<!--") && html[end..].starts_with("-->") {
            return Some((at - 4, end + 3));
        }
        from = at + 1;
    }
    None
}

/// The document while the pieces go back into it, which they mostly do in
/// the order they are in: what is before the last one is done, and the
/// search for the next goes on from there.
struct Restoring {
    done: String,
    rest: String,
    /// Where in `rest` what is left starts.
    at: usize,
    /// A marker was passed over, so the next one may be in `done`.
    passed_a_marker: bool,
}

impl Restoring {
    /// What `find` finds in the document. The text before it is moved to
    /// `done`, and what it spans is dropped.
    fn take(&mut self, find: impl Fn(&str) -> Option<(usize, usize)>) -> bool {
        let mut found = None;
        if !self.passed_a_marker {
            found = find(&self.rest[self.at..]);
        }
        if found.is_none() {
            self.done.push_str(&self.rest[self.at..]);
            self.rest = std::mem::take(&mut self.done);
            self.at = 0;
            self.passed_a_marker = false;
            found = find(&self.rest);
        }
        let Some((start, end)) = found else {
            return false;
        };
        let before = &self.rest[self.at..self.at + start];
        self.passed_a_marker |= before.contains(python_str("formatter/mako", "_MARKER_PREFIX"));
        self.done.push_str(before);
        self.at += end;
        true
    }
}

/// `restore_mako`: put the masked Mako syntax back as it was written.
///
/// A control line or a comment gets a line of its own again, at the
/// indentation the formatter gave its marker, since Mako reads the line the
/// same wherever it starts. The other lines of an expression move with its
/// first, and anything else goes back exactly as written. None means the
/// expressions could not all be put back.
pub fn restore_mako(html: &str, masked: &[MaskedMako]) -> Option<String> {
    let restored = restore_expressions(html, masked)?;
    let mut html = Restoring {
        done: String::with_capacity(restored.len()),
        rest: restored,
        at: 0,
        passed_a_marker: false,
    };
    let blank = [' ', '\t', '\n'];
    for piece in masked {
        if piece.kind == "expression" {
            continue;
        }
        let marker = piece.marker.as_str();
        if piece.kind == "attributes" {
            if html.take(|html| html.find(marker).map(|at| (at, at + marker.len()))) {
                html.done.truncate(html.done.trim_end_matches(blank).len());
                html.done.push_str(&piece.text);
                let left = &html.rest[html.at..];
                html.at += left.len() - left.trim_start_matches(blank).len();
            }
            continue;
        }
        if !html.take(|html| find_stand_in(html, marker)) {
            continue;
        }

        let before = &html.done[line_start(&html.done, html.done.len())..];
        let indent = leading_blank(before).to_string();
        let mut text = piece.text.as_str();
        if starts_with_mako_line(text) {
            text = lstrip_blank(text);
            if !py_strip(before).is_empty() {
                html.done.push('\n');
                html.done.push_str(&indent);
            }
        }
        html.done.push_str(text);
        let after = &html.rest[html.at..line_end(&html.rest, html.at)];
        if ends_with_mako_line(&piece.text) && !py_strip(after).is_empty() {
            html.done.push('\n');
            html.done.push_str(&indent);
            html.at += after.len() - after.trim_start_matches(' ').len();
        }
    }
    html.done.push_str(&html.rest[html.at..]);
    Some(html.done)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mask and put back, with what the formatter would see in between.
    fn masked(html: &str) -> String {
        let (output, pieces) = mask_mako(html, true);
        assert_eq!(restore_mako(&output, &pieces).as_deref(), Some(html));
        output
    }

    #[test]
    fn control_lines_stand_in_as_template_tags() {
        assert_eq!(
            masked("% if x:\n<p>\n% else:\n## note\n% endif\n"),
            "{% if __djlint_mako_0__ %}\n<p>\n{% else __djlint_mako_1__ %}\n\
             <!--__djlint_mako_2__-->\n{% endif __djlint_mako_3__ %}\n"
        );
    }

    #[test]
    fn expressions_keep_their_shape() {
        assert_eq!(masked("<p>${ñandú}${x}</p>"), "<p>${0____}${1}</p>");
        assert_eq!(masked("${a[\n  '}']}"), "${0_\n  ____}");
        // one that never ends is left alone, as is an empty one
        assert_eq!(masked("${ } ${a"), "${ } ${a");
    }

    #[test]
    fn attributes_with_a_control_line_are_one_attribute() {
        assert_eq!(
            masked("<a\n% if a > b:\nid=\"x\"\n% endif\n/>"),
            "<a __djlint_mako_0__/>"
        );
        // whitespace of more than one byte between the "/" and the ">"
        assert_eq!(
            masked("<a\n% if a:\nid=\"x\"\n% endif\n/\u{a0}>"),
            "<a __djlint_mako_0__\u{a0}>"
        );
    }

    #[test]
    fn a_control_line_gets_a_line_of_its_own_back() {
        let (_, pieces) = mask_mako("% if x:\n% endif", true);
        assert_eq!(
            restore_mako(
                "  <p>{% if __djlint_mako_0__ %} a {% endif __djlint_mako_1__ %}</p>",
                &pieces
            )
            .as_deref(),
            Some("  <p>\n  % if x:\n  a \n  % endif\n  </p>")
        );
        // in another order than they were written
        assert_eq!(
            restore_mako(
                "<!--__djlint_mako_1__-->\n<!--__djlint_mako_0__-->",
                &pieces
            )
            .as_deref(),
            Some("% endif\n% if x:")
        );
    }

    #[test]
    fn expressions_that_got_lost_are_noticed() {
        let (_, pieces) = mask_mako("${a}${b}", true);
        assert_eq!(restore_mako("${0}", &pieces), None);
        assert_eq!(
            restore_mako("${1}${0}", &pieces).as_deref(),
            Some("${b}${a}")
        );
    }
}
