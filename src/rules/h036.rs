//! H036: Avoid use of <br> tags for vertical space. Port of
//! `djlint/rules/H036.py`.
//!
//! Reported are a run of breaks, and a break against the inside edge of a
//! block box (right after its opening tag or right before its closing one).
//! Where a block's opening tag ends is answered for the whole document at
//! once from its quotes and brackets, as djLint does, to stay linear.

use std::sync::LazyLock;

use crate::engine::{Doc, LintError};
use crate::patterns::{Rule, module_re, module_str};
use crate::re::{Re, Span, flags};

pub const PORTED: bool = true;

/// `_BREAK_PATTERN.match(html, pos)`: built from `_BREAK`, anchored.
static BREAK_AT: LazyLock<Re> = LazyLock::new(|| {
    Re::new(
        &format!(r"\G(?:{})", module_str("H036", "_BREAK")),
        flags::I,
    )
    .expect("break pattern")
});

/// Where a tag running into each quote or bracket of the document ends.
struct TagEnds {
    marks: Vec<usize>,
    ends: Vec<isize>,
}

impl TagEnds {
    fn new(html: &str) -> TagEnds {
        let marks: Vec<usize> = module_re("H036", "_MARK_PATTERN")
            .find_iter(html)
            .map(|m| m.start)
            .collect();
        let unclosed = marks.len();
        let mut ends = vec![-1isize; unclosed + 1];
        let mut following_double = unclosed;
        let mut following_single = unclosed;
        let bytes = html.as_bytes();
        for index in (0..unclosed).rev() {
            let quote = bytes[marks[index]];
            if quote == b'>' {
                ends[index] = marks[index] as isize;
                continue;
            }
            let following = if quote == b'"' {
                &mut following_double
            } else {
                &mut following_single
            };
            let closing = *following;
            if closing < unclosed {
                ends[index] = ends[closing + 1];
            }
            *following = index;
        }
        TagEnds { marks, ends }
    }

    /// The `>` ending a tag whose attributes start here, or -1.
    fn after(&self, position: usize) -> isize {
        self.ends[self.marks.partition_point(|&m| m < position)]
    }
}

fn against_a_block_opening(html: &str) -> Vec<Span> {
    let mut out = Vec::new();
    let mut ends: Option<TagEnds> = None;
    let mut reported_to = 0;
    let space = module_re("H036", "_SPACE_PATTERN");
    for opening in module_re("H036", "_OPENING_BLOCK_PATTERN").find_iter(html) {
        if opening.start < reported_to {
            continue;
        }
        let ends = ends.get_or_insert_with(|| TagEnds::new(html));
        let tag_end = ends.after(opening.end);
        if tag_end < 0 {
            continue;
        }
        let from = tag_end as usize + 1;
        // `\s*` matches, maybe empty, right where the search starts
        let space_end = space
            .find_at(html, from)
            .filter(|s| s.start == from)
            .map_or(from, |s| s.end);
        if let Some(following) = BREAK_AT
            .find_at(html, space_end)
            .filter(|s| s.start == space_end)
        {
            out.push(Span {
                start: opening.start,
                end: following.end,
            });
            reported_to = following.end;
        }
    }
    out
}

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let html = doc.html;
    let found = module_re("H036", "_RUN_PATTERN")
        .find_iter(html)
        .chain(against_a_block_opening(html))
        .chain(module_re("H036", "_BEFORE_A_CLOSING_PATTERN").find_iter(html));
    let mut errors = Vec::new();
    for m in found {
        let ignored = doc.inside_html_attribute(m)
            || doc.inside_template_block(m)
            || doc.overlaps_ignored_block(m)
            || doc.inside_ignored_rule(m, &rule.name)
            || doc.inside_ignored_linter_block(m);
        if !ignored {
            errors.push(doc.error(rule, m, doc.match_text(m)));
        }
    }
    errors
}

#[cfg(test)]
mod tests {
    fn lint(html: &str) -> Vec<String> {
        super::super::h025::lint_with("H036", "html", html)
    }

    #[test]
    fn runs_and_edges() {
        assert_eq!(lint("<p>a<br><br>b</p>").len(), 1);
        assert_eq!(lint("<p class=\"x>y\"> <br>a</p>").len(), 1);
        assert_eq!(lint("<p>a<br/> </p>").len(), 1);
        assert!(lint("<p>a<br>b</p>").is_empty());
    }

    #[test]
    fn unclosed_tag_is_not_a_block_edge() {
        assert!(lint("<p class=\"x <br>").is_empty());
    }
}
