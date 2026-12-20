//! H012: There should be no spaces around attribute =. Port of
//! `djlint/rules/H012.py`.
//!
//! The check walks one tag's attribute area at a time, stepping over quoted
//! values and template tags whole, and reports the last spaced equals the
//! walk reaches. A walk remembers what it found over each stretch of the
//! document, so tags sharing a stretch do not cross it again (linear, as in
//! djLint).

use std::cell::OnceCell;

use crate::engine::{Doc, LintError};
use crate::patterns::{Rule, module_re};
use crate::re::Span;
use crate::text::char_at;

pub const PORTED: bool = true;

const UNVISITED: isize = -2;
const NOTHING: isize = -1;

/// Where each character of interest sits, read once per document.
struct Marks<'a> {
    html: &'a str,
    found: [OnceCell<Vec<usize>>; 5],
}

impl<'a> Marks<'a> {
    fn new(html: &'a str) -> Marks<'a> {
        Marks {
            html,
            found: Default::default(),
        }
    }

    fn positions(&self, char: u8) -> &[usize] {
        let slot = match char {
            b'"' => 0,
            b'\'' => 1,
            b'}' => 2,
            b'%' => 3,
            _ => 4, // '#'
        };
        self.found[slot].get_or_init(|| {
            self.html
                .bytes()
                .enumerate()
                .filter(|&(_, b)| b == char)
                .map(|(i, _)| i)
                .collect()
        })
    }

    /// The first `char` written at or after `start`, or -1.
    fn after(&self, char: u8, start: usize) -> isize {
        let positions = self.positions(char);
        let index = positions.partition_point(|&p| p < start);
        positions.get(index).map_or(NOTHING, |&p| p as isize)
    }
}

/// Up to two places a walk can go next, in the order the pattern tried.
#[derive(Clone, Copy)]
struct Steps {
    to: [usize; 2],
    len: usize,
}

impl Steps {
    fn push(&mut self, p: usize) {
        self.to[self.len] = p;
        self.len += 1;
    }
}

fn steps(html: &str, marks: &Marks, position: usize) -> Steps {
    let mut out = Steps { to: [0; 2], len: 0 };
    let bytes = html.as_bytes();
    let Some(&b) = bytes.get(position) else {
        return out;
    };
    match b {
        b'"' | b'\'' => {
            let closing = marks.after(b, position + 1);
            if closing >= 0 {
                out.push(closing as usize + 1);
            }
        }
        b'{' => {
            let opener = bytes.get(position + 1).copied();
            if matches!(opener, Some(b'{') | Some(b'%') | Some(b'#')) {
                let opener = opener.unwrap();
                let mark = if opener == b'{' { b'}' } else { opener };
                let closing = marks.after(mark, position + 2);
                if closing >= 0 && bytes.get(closing as usize + 1) == Some(&b'}') {
                    out.push(closing as usize + 2);
                }
            }
            let closing = marks.after(b'}', position + 1);
            if closing >= 0 {
                out.push(closing as usize + 1);
            }
        }
        b'>' | b'}' => {}
        _ => {
            let width = char_at(html, position).map_or(1, char::len_utf8);
            out.push(position + width);
        }
    }
    out
}

/// Where the walk starting here ends, or -1 if it reaches no equals.
fn walk(
    html: &str,
    marks: &Marks,
    exits: &[isize],
    walked: &mut [isize],
    limit: usize,
    start: usize,
) -> isize {
    let mut pending: Vec<(usize, Steps, usize)> = Vec::new();
    let mut position = start;
    loop {
        let mut found = walked.get(position).copied().unwrap_or(UNVISITED);
        if found == UNVISITED {
            if position > limit {
                found = NOTHING;
            } else {
                let s = steps(html, marks, position);
                if s.len > 0 {
                    pending.push((position, s, 0));
                    position = s.to[0];
                    continue;
                }
                found = exits[position];
                walked[position] = found;
            }
        }

        let mut descending = false;
        while let Some((origin, s, index)) = pending.pop() {
            if found != NOTHING {
                walked[origin] = found;
                continue;
            }
            let index = index + 1;
            if index < s.len {
                pending.push((origin, s, index));
                position = s.to[index];
                descending = true;
                break;
            }
            found = exits[origin];
            walked[origin] = found;
        }
        if descending {
            continue;
        }
        return found;
    }
}

/// The tags reported for one kind of spaced equals, in pattern order.
fn spans(html: &str, marks: &Marks, exits: &[isize], limit: Option<usize>, out: &mut Vec<Span>) {
    let Some(limit) = limit else { return };
    let mut walked = vec![UNVISITED; html.len() + 1];
    let tag_start = module_re("H012", "_TAG_START_PATTERN");
    let mut position = 0;
    while let Some(tag) = tag_start.find_at(html, position) {
        let start = tag.start;
        if start > limit {
            return;
        }
        let end = walk(html, marks, exits, &mut walked, limit, tag.end);
        if end == NOTHING {
            position = start + 1;
            continue;
        }
        out.push(Span {
            start,
            end: end as usize,
        });
        position = end as usize;
    }
}

/// Exits for a space before `=`: landing anywhere in the run of spaces
/// reaches the same equals.
fn space_before(html: &str) -> (Vec<isize>, Option<usize>) {
    let mut exits = vec![NOTHING; html.len() + 1];
    let mut limit = None;
    for m in module_re("H012", "_SPACE_BEFORE_PATTERN").find_iter(html) {
        for (i, _) in html[m.start..m.end - 1].char_indices() {
            exits[m.start + i] = m.end as isize;
            limit = Some(m.start + i);
        }
    }
    (exits, limit)
}

fn space_after(html: &str) -> (Vec<isize>, Option<usize>) {
    let mut exits = vec![NOTHING; html.len() + 1];
    let mut limit = None;
    for m in module_re("H012", "_SPACE_AFTER_PATTERN").find_iter(html) {
        exits[m.start] = m.end as isize;
        limit = Some(m.start);
    }
    (exits, limit)
}

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let html = doc.html;
    let marks = Marks::new(html);
    let mut found = Vec::new();
    let (exits, limit) = space_before(html);
    spans(html, &marks, &exits, limit, &mut found);
    drop(exits);
    let (exits, limit) = space_after(html);
    spans(html, &marks, &exits, limit, &mut found);

    let mut errors = Vec::new();
    for m in found {
        if !doc.overlaps_ignored_block(m)
            && !doc.inside_template_block(m)
            && !doc.inside_html_attribute(m)
            && !doc.inside_ignored_rule(m, &rule.name)
            && !doc.inside_ignored_linter_block(m)
        {
            errors.push(doc.error(rule, m, doc.match_text(m)));
        }
    }
    errors
}

#[cfg(test)]
mod tests {
    fn lint(html: &str) -> Vec<String> {
        super::super::h025::lint_with("H012", "django", html)
    }

    #[test]
    fn spaced_equals() {
        // the space after the equals gives the same line and text, deduplicated
        assert_eq!(lint("<div class = \"a\">").len(), 1);
        assert_eq!(lint("<div class= \"a\">").len(), 1);
        assert!(lint("<div class=\"a = b\" title=\"{{ x = y }}\">").is_empty());
    }

    #[test]
    fn many_unclosed_tags_stay_linear() {
        let html = "<a ".repeat(20000) + "x =y";
        assert!(!lint(&html).is_empty());
    }
}
