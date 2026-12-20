//! T045: Template tag inside an html comment. Port of
//! `djlint/rules/T045.py`.
//!
//! An html comment hides markup from the browser, not from the template
//! engine, so a statement tag in one still runs. Comments are found with
//! plain string searches (linear); template comments inside a comment body
//! are stepped over, and downlevel-hidden conditional comments are left
//! alone.

use std::sync::OnceLock;

use pcre2::bytes::CaptureLocations;

use crate::engine::{Doc, LintError};
use crate::patterns::{Rule, module_re, module_set, module_str};
use crate::re::Span;

pub const PORTED: bool = true;

fn find_from(html: &str, needle: &str, pos: usize) -> Option<usize> {
    html.get(pos..)?.find(needle).map(|i| i + pos)
}

/// Where the comment opened before `pos` closes, and the closing's length.
/// The earlier of `-->` and `--!>` wins.
fn closing(
    html: &str,
    pos: usize,
    plain_closing: &str,
    bogus_closing: &str,
) -> Option<(usize, usize)> {
    let plain = find_from(html, plain_closing, pos);
    let bogus = find_from(html, bogus_closing, pos);
    let at = match (plain, bogus) {
        (None, b) => b,
        (Some(p), None) => Some(p),
        (Some(p), Some(b)) => Some(if p < b { p } else { b }),
    }?;
    let len = if html[at..].starts_with(plain_closing) {
        plain_closing.len()
    } else {
        bogus_closing.len()
    };
    Some((at, len))
}

/// An html comment: its span (from `<!--` to past its closing) and body.
struct Comment {
    start: usize,
    end: usize,
    body_start: usize,
    body_end: usize,
}

fn html_comments(html: &str) -> Vec<Comment> {
    let opening = module_str("T045", "_COMMENT_OPENING");
    let plain_closing = module_str("T045", "_COMMENT_CLOSING");
    let bogus_closing = module_str("T045", "_BOGUS_COMMENT_CLOSING");
    let abrupt_closings = abrupt_closings();
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(start) = find_from(html, opening, pos) {
        let body_start = start + opening.len();
        if let Some(abrupt) = abrupt_closings
            .iter()
            .find(|a| html[body_start..].starts_with(a.as_str()))
        {
            pos = body_start + abrupt.len();
            continue;
        }
        let Some((body_end, len)) = closing(html, body_start, plain_closing, bogus_closing) else {
            break;
        };
        pos = body_end + len;
        out.push(Comment {
            start,
            end: pos,
            body_start,
            body_end,
        });
    }
    out
}

/// `_ABRUPT_CLOSINGS`, in the order the module tries them (a tuple, read
/// as written; the set export loses the order, so it is restored here).
fn abrupt_closings() -> &'static [String] {
    static ORDERED: OnceLock<Vec<String>> = OnceLock::new();
    ORDERED.get_or_init(|| {
        let set = module_set("T045", "_ABRUPT_CLOSINGS");
        let mut items: Vec<String> = set.iter().cloned().collect();
        // ">" and "->" never both match at one place, so the order does not
        // change the outcome; keep it stable anyway
        items.sort_by_key(|s| s.len());
        items
    })
}

fn is_conditional_comment(body: &str) -> bool {
    module_re("T045", "_CONDITIONAL_OPENING_PATTERN")
        .match_start(body)
        .is_some()
        && module_re("T045", "_CONDITIONAL_CLOSING_PATTERN").is_match(body)
}

fn holds_statement(profile: &str, body: &str, locs: &mut CaptureLocations) -> bool {
    let reads_statements =
        !module_set("T045", "_PROFILES_WITHOUT_STATEMENT_TAGS").contains(profile);
    let reads_go_keywords = module_set("T045", "_GOLANG_PROFILES").contains(profile);
    let last_statement_closing = body.rfind("%}").map_or(-1, |i| i as isize);
    let last_tag_closing = body.rfind("}}").map_or(-1, |i| i as isize);
    let re = module_re("T045", "_BODY_PATTERN");
    let group = |name: &str| re.group_index(name);
    let (statement, section, go_action, go_keyword) = (
        group("statement"),
        group("section"),
        group("go_action"),
        group("go_keyword"),
    );
    let present = |c: &crate::re::Caps, g: Option<usize>| {
        g.and_then(|g| c.get(g)).is_some_and(|s| s.end > s.start)
    };
    let mut holds = false;
    super::t043::captures_each(re, body, locs, |c| {
        let start = c.whole().start as isize;
        if present(&c, statement) {
            if reads_statements && start < last_statement_closing {
                holds = true;
            }
        } else if start < last_tag_closing
            && (present(&c, section)
                || present(&c, go_action)
                || (reads_go_keywords && present(&c, go_keyword)))
        {
            holds = true;
        }
        !holds
    });
    holds
}

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let html = doc.html;
    let mut ignored_blocks: Option<Vec<Span>> = None;
    let mut locs = module_re("T045", "_BODY_PATTERN").raw().capture_locations();
    let mut errors = Vec::new();
    for comment in html_comments(html) {
        let body = &html[comment.body_start..comment.body_end];
        if !holds_statement(&doc.config.profile, body, &mut locs) || is_conditional_comment(body) {
            continue;
        }
        let m = Span {
            start: comment.start,
            end: comment.end,
        };
        if doc.child_of_ignored_block(m)
            || doc.inside_ignored_rule(m, &rule.name)
            || doc.inside_ignored_linter_block(m)
        {
            continue;
        }
        let blocks = ignored_blocks.get_or_insert_with(|| {
            module_re("T045", "_IGNORED_BLOCK_PATTERN")
                .find_iter(html)
                .collect()
        });
        if blocks.iter().any(|b| b.start < m.start && m.end <= b.end) {
            continue;
        }
        errors.push(doc.error(rule, m, doc.match_text(m)));
    }
    errors
}

#[cfg(test)]
mod tests {
    fn lint(profile: &str, html: &str) -> Vec<String> {
        super::super::h025::lint_with("T045", profile, html)
    }

    #[test]
    fn statements_in_comments() {
        assert_eq!(lint("django", "<!-- {% include \"x.html\" %} -->").len(), 1);
        assert!(lint("django", "<!-- built {{ version }} -->").is_empty());
        assert!(lint("django", "<!-- {# {% if %} #} -->").is_empty());
        assert!(lint("handlebars", "<!-- {% if x %} -->").is_empty());
        assert_eq!(lint("handlebars", "<!-- {{#if x}}{{/if}} -->").len(), 1);
    }

    #[test]
    fn conditional_and_abrupt_comments() {
        assert!(lint("django", "<!--[if IE]>{% if x %}<![endif]-->").is_empty());
        assert!(lint("django", "<!-->{% if x %}-->").is_empty());
        assert_eq!(lint("django", "<!-- {% if x %} --!>").len(), 1);
    }
}
