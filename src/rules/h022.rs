//! H022: Use HTTPS for external links. Port of `djlint/rules/H022.py`.
//!
//! The check walks one tag's attribute area at a time, stepping over quoted
//! values whole, and stops at the first plain http link or at the `>`. A walk
//! remembers what it found over each stretch, so tags sharing a stretch do
//! not cross it again (linear, as in djLint).

use crate::engine::{Doc, LintError};
use crate::patterns::{Rule, module_re};
use crate::re::Span;
use crate::text::char_at;

pub const PORTED: bool = true;

const UNVISITED: isize = -2;
const NOTHING: isize = -1;

/// Where the first link the attribute walk reaches ends, or -1.
fn first_link(
    html: &str,
    links: &[isize],
    walked: &mut [isize],
    start: usize,
    limit: usize,
) -> isize {
    let mut crossed: Vec<usize> = Vec::new();
    let mut cursor = start;
    let mut found = NOTHING;
    let bytes = html.as_bytes();
    while cursor <= limit {
        let remembered = walked[cursor];
        if remembered != UNVISITED {
            found = remembered;
            break;
        }
        if links[cursor] != NOTHING {
            found = links[cursor];
            break;
        }
        crossed.push(cursor);
        let b = bytes[cursor];
        if b == b'>' {
            break;
        }
        if b == b'"' || b == b'\'' {
            match html[cursor + 1..].find(b as char) {
                None => break,
                Some(i) => cursor = cursor + 1 + i + 1,
            }
        } else {
            cursor += char_at(html, cursor).map_or(1, char::len_utf8);
        }
    }
    for position in crossed {
        walked[position] = found;
    }
    found
}

fn spans(html: &str) -> Vec<Span> {
    // `finditer(html, overlapped=True)`: every start the pattern matches at
    let link_re = module_re("H022", "_LINK_PATTERN");
    let mut links = vec![NOTHING; html.len() + 1];
    let mut limit: Option<usize> = None;
    let mut from = 0;
    while let Some(m) = link_re.find_at(html, from) {
        links[m.start] = m.end as isize;
        limit = Some(m.start);
        from = m.start + char_at(html, m.start).map_or(1, char::len_utf8);
        if from > html.len() {
            break;
        }
    }
    let Some(limit) = limit else {
        return Vec::new();
    };

    // `_TAG_START_PATTERN.match(html, start)`: a match holds no "<" past its
    // first character, so the non-overlapping search finds every start the
    // pattern matches at.
    let mut tag_ends = vec![NOTHING; html.len() + 1];
    for m in module_re("H022", "_TAG_START_PATTERN").find_iter(html) {
        if m.start > limit {
            break;
        }
        tag_ends[m.start] = m.end as isize;
    }

    let mut walked = vec![UNVISITED; html.len() + 1];
    let mut found = Vec::new();
    let mut position = 0;
    while let Some(start) = html[position..].find('<').map(|i| i + position) {
        if start > limit {
            break;
        }
        let tag_end = tag_ends[start];
        if tag_end == NOTHING {
            position = start + 1;
            continue;
        }
        let end = first_link(html, &links, &mut walked, tag_end as usize, limit);
        if end == NOTHING {
            position = start + 1;
            continue;
        }
        found.push(Span {
            start,
            end: end as usize,
        });
        position = end as usize;
    }
    found
}

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let mut errors = Vec::new();
    for m in spans(doc.html) {
        if !doc.inside_html_attribute(m)
            && !doc.overlaps_ignored_block(m)
            && !doc.inside_template_block(m)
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
        super::super::h025::lint_with("H022", "html", html)
    }

    #[test]
    fn external_http_links() {
        assert_eq!(lint("<a href=\"http://example.com\">x</a>").len(), 1);
        assert!(lint("<a href=\"http://localhost:8000\">x</a>").is_empty());
        assert!(lint("<a title=\"href='http://x.com'\">x</a>").is_empty());
        assert!(lint("<a href=\"https://example.com\">x</a>").is_empty());
    }
}
