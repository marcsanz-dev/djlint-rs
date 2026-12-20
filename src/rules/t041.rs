//! T041: Extends tag should be the first tag in the template. Port of
//! `djlint/rules/T041.py`.

pub const PORTED: bool = true;

use std::collections::HashSet;
use std::sync::LazyLock;

use super::t027::find_from;
use crate::engine::{Doc, LintError};
use crate::patterns::{Rule, module_re, module_set};
use crate::re::{Caps, Re, Span, flags};

/// `_END_LITERAL_PATTERNS`, the f-string
/// `rf"{{%[-+]?\s*end{name}\b(?:(?!%}}).)*%}}"` for each name.
fn end_literal(name: &str) -> Re {
    Re::new(
        &format!(r"{{%[-+]?\s*end{name}\b(?:(?!%}}).)*%}}"),
        flags::I | flags::S,
    )
    .expect("T041 pattern")
}

static END_RAW: LazyLock<Re> = LazyLock::new(|| end_literal("raw"));
static END_VERBATIM: LazyLock<Re> = LazyLock::new(|| end_literal("verbatim"));

/// `_CLOSING_RAW_TEXT_PATTERNS`, the f-string `rf"</{name}\b"` for each name.
fn closing_raw_text(name: &str) -> Re {
    Re::new(&format!(r"</{name}\b"), flags::I).expect("T041 pattern")
}

static CLOSING_SCRIPT: LazyLock<Re> = LazyLock::new(|| closing_raw_text("script"));
static CLOSING_STYLE: LazyLock<Re> = LazyLock::new(|| closing_raw_text("style"));
static CLOSING_PRE: LazyLock<Re> = LazyLock::new(|| closing_raw_text("pre"));
static CLOSING_TEXTAREA: LazyLock<Re> = LazyLock::new(|| closing_raw_text("textarea"));

/// `pattern.match(text, pos, endpos)`.
fn match_at(re: &Re, html: &str, pos: usize, endpos: usize) -> Option<Span> {
    re.find_at(&html[..endpos], pos).filter(|m| m.start == pos)
}

/// `_region_end`: where a djlint:off region ends, its closing marker
/// included.
fn region_end(html: &str, start: usize, closing: &Re) -> usize {
    closing.find_at(html, start).map_or(html.len(), |m| m.end)
}

/// `_turns_off`: whether a djlint:off marker turns off this rule, or every
/// rule.
fn turns_off(rules: &str, name: &str) -> bool {
    let separator = module_re("T041", "_RULE_SEPARATOR_PATTERN");
    let mut listed = Vec::new();
    let mut last = 0;
    for m in separator.find_iter(rules) {
        listed.push(&rules[last..m.start]);
        last = m.end;
    }
    listed.push(&rules[last..]);
    let listed: Vec<&str> = listed.into_iter().filter(|x| !x.is_empty()).collect();
    listed.is_empty() || listed.contains(&name)
}

/// `_span`: the part of the file this opening skips, or None.
fn span(
    html: &str,
    re: &Re,
    opening: &Caps,
    name: &str,
    exhausted: &mut HashSet<&'static str>,
) -> Option<(usize, usize)> {
    let Span { start, end: after } = opening.whole();
    let group = |g: &str| opening.named(re, html, g).filter(|s| !s.is_empty());

    if group("off_html").is_some() {
        if turns_off(
            opening.named(re, html, "off_html_rules").unwrap_or(""),
            name,
        ) {
            return Some((
                start,
                region_end(html, after, module_re("T041", "_ON_HTML_PATTERN")),
            ));
        }
        return Some((start, after));
    }
    if group("on_html").is_some() {
        return Some((start, after));
    }
    if group("off_hash").is_some() {
        if turns_off(
            opening.named(re, html, "off_hash_rules").unwrap_or(""),
            name,
        ) {
            return Some((
                start,
                region_end(html, after, module_re("T041", "_ON_HASH_PATTERN")),
            ));
        }
        return Some((start, after));
    }
    if group("off_comment").is_some() {
        if turns_off(
            opening.named(re, html, "off_comment_rules").unwrap_or(""),
            name,
        ) {
            return Some((
                start,
                region_end(html, after, module_re("T041", "_ON_COMMENT_PATTERN")),
            ));
        }
        return Some((start, after));
    }
    if group("hash").is_some() {
        if exhausted.contains("hash") {
            return None;
        }
        let closed = find_from(html, "#}", after);
        if closed < 0 {
            exhausted.insert("hash");
            return None;
        }
        return Some((start, closed as usize + 2));
    }
    if group("comment").is_some() {
        return block_span(html, start, after, "comment", exhausted);
    }
    if group("literal").is_some() {
        let literal = group("literal_name").unwrap_or("").to_lowercase();
        let literal: &'static str = if literal == "raw" { "raw" } else { "verbatim" };
        return block_span(html, start, after, literal, exhausted);
    }
    let raw_text = group("raw_text_name").unwrap_or("").to_lowercase();
    raw_text_span(html, after, &raw_text, exhausted)
}

/// `_block_span`: the span of a `{% comment %}`, `{% raw %}` or
/// `{% verbatim %}`, through its closing tag.
fn block_span(
    html: &str,
    start: usize,
    after: usize,
    name: &'static str,
    exhausted: &mut HashSet<&'static str>,
) -> Option<(usize, usize)> {
    if exhausted.contains(name) {
        return None;
    }
    let opening_end = find_from(html, "%}", after);
    if opening_end < 0 {
        exhausted.insert(name);
        return None;
    }
    let closing_re: &Re = match name {
        "comment" => module_re("T041", "_END_COMMENT_PATTERN"),
        "raw" => &END_RAW,
        _ => &END_VERBATIM,
    };
    match closing_re.find_at(html, opening_end as usize + 2) {
        None => {
            exhausted.insert(name);
            None
        }
        Some(closing) => Some((start, closing.end)),
    }
}

/// `_raw_text_span`: the body of a script, style, pre or textarea element.
fn raw_text_span(
    html: &str,
    after: usize,
    name: &str,
    exhausted: &mut HashSet<&'static str>,
) -> Option<(usize, usize)> {
    if exhausted.contains("raw_text") {
        return None;
    }
    let body = find_from(html, ">", after);
    if body < 0 {
        exhausted.insert("raw_text");
        return None;
    }
    let body = body as usize;
    let closing_re: &Re = match name {
        "script" => &CLOSING_SCRIPT,
        "style" => &CLOSING_STYLE,
        "pre" => &CLOSING_PRE,
        _ => &CLOSING_TEXTAREA,
    };
    let closing = closing_re.find_at(html, body + 1);
    Some((body + 1, closing.map_or(html.len(), |m| m.start)))
}

/// `_skipped_spans`: the parts of the file that write nothing into the page.
fn skipped_spans(html: &str, name: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut position = 0;
    if let Some(front_matter) = module_re("T041", "_FRONT_MATTER_PATTERN").match_start(html) {
        spans.push((front_matter.start, front_matter.end));
        position = front_matter.end;
    }
    let re = module_re("T041", "_OPENING_PATTERN");
    let mut reader = super::t027::CapsReader::new(re);
    let mut exhausted: HashSet<&'static str> = HashSet::new();
    while position <= html.len() {
        let Some(opening) = reader.captures_at(html, position) else {
            break;
        };
        position = opening.whole().end;
        if let Some(s) = span(html, re, &opening, name, &mut exhausted) {
            spans.push(s);
            position = s.1;
        }
    }
    spans
}

/// `_skipped`: whether a span of the file lies inside a skipped one.
fn skipped(spans: &[(usize, usize)], start: usize, end: usize) -> bool {
    let index = spans.partition_point(|&(s, _)| s <= start);
    index > 0 && spans[index - 1].0 <= start && end <= spans[index - 1].1
}

/// `_holds_content`: whether the slice holds anything the page will show.
fn holds_content(html: &str, start: usize, end: usize, skippable: &Re) -> bool {
    let mut position = start;
    while position < end {
        match match_at(skippable, html, position, end) {
            None => return true,
            Some(m) => position = m.end,
        }
    }
    false
}

/// `_something_precedes`: whether anything the page will show comes before
/// the extends.
fn something_precedes(html: &str, spans: &[(usize, usize)], end: usize, skippable: &Re) -> bool {
    let mut position = 0;
    for &(span_start, span_end) in spans {
        if span_start >= end {
            break;
        }
        if holds_content(html, position, span_start.min(end), skippable) {
            return true;
        }
        position = position.max(span_end);
        if position >= end {
            return false;
        }
    }
    holds_content(html, position, end, skippable)
}

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let html = doc.html;
    let skippable = if module_set("T041", "_PROFILES_REJECTING_A_BRANCHED_EXTENDS")
        .contains(&doc.config.profile)
    {
        module_re("T041", "_BLANK_PATTERN")
    } else {
        module_re("T041", "_BLANK_OR_BRANCH_PATTERN")
    };
    let spans = skipped_spans(html, &rule.name);
    let extends = module_re("T041", "_EXTENDS_PATTERN")
        .find_iter(html)
        .find(|m| !skipped(&spans, m.start, m.end));
    let Some(extends) = extends else {
        return Vec::new();
    };
    if !something_precedes(html, &spans, extends.start, skippable) {
        return Vec::new();
    }
    vec![doc.error(rule, extends, doc.match_text(extends))]
}

#[cfg(test)]
mod tests {
    use crate::rules::t027::lint_rule;

    #[test]
    fn text_before_extends() {
        let found = lint_rule("hi\n{% extends 'a.html' %}", "django", "T041");
        assert_eq!(
            found,
            vec![("2:0".into(), "2:22".into(), "{% extends 'a.html' ".into())]
        );
    }

    #[test]
    fn comments_may_precede() {
        assert!(
            lint_rule(
                "{# a #}\n{% comment %}x{% endcomment %}{% extends 'a' %}",
                "django",
                "T041"
            )
            .is_empty()
        );
        assert_eq!(
            lint_rule("<!-- a -->{% extends 'a' %}", "django", "T041").len(),
            1
        );
    }

    #[test]
    fn branch_depends_on_profile() {
        let html = "{% if x %}{% extends 'a' %}{% else %}{% extends 'b' %}{% endif %}";
        assert_eq!(lint_rule(html, "django", "T041").len(), 1);
        assert!(lint_rule(html, "jinja", "T041").is_empty());
    }

    #[test]
    fn literal_patterns() {
        assert!(super::END_VERBATIM.is_match("{% endverbatim x %}"));
        assert!(super::CLOSING_SCRIPT.is_match("</SCRIPT>"));
    }
}
