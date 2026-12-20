//! H054: Interactive element nested inside another. Port of
//! `djlint/rules/H054.py`.
//!
//! Only what a template says for certain is judged. An `<a>` without an
//! `href` is not interactive, and an `<input>` whose type a template tag
//! writes could be hidden, so it is left alone.

use std::collections::HashMap;
use std::sync::{LazyLock, OnceLock};

use crate::engine::{Doc, LintError};
use crate::patterns::{Rule, const_set, module_re, module_set, profile_re};
use crate::re::{Caps, Re, Span, flags};
use crate::text::py_strip;

pub const PORTED: bool = true;

// ---------------------------------------------------------------------------
// `config.attribute_pattern.finditer(text)` as Python runs it.
//
// After an empty match at p, Python looks for a non-empty match starting at
// p before moving on to p + 1, so `{{!-- x --}}` after the empty match the
// pattern finds in front of it is read whole by the template alternative.
// `Re::captures_all` (like the pcre2 crate's iterators) skips straight to
// p + 1 and reads `!--` as a name. The retry is a second compile of the
// exported pattern, anchored at the offset and refusing to end there.
// H047 and H048 read attribute_pattern too and use this as well.

static EXPORTED: LazyLock<serde_json::Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../data/djlint_patterns.json")).expect("djLint data")
});

static NON_EMPTY_AT_START: LazyLock<HashMap<String, OnceLock<Re>>> = LazyLock::new(|| {
    EXPORTED["profile_patterns"]
        .as_object()
        .expect("profile patterns")
        .keys()
        .map(|profile| (profile.clone(), OnceLock::new()))
        .collect()
});

/// The profile's attribute_pattern, matching only at the starting offset
/// and only a non-empty text.
fn non_empty_at_start(profile: &str) -> &'static Re {
    let cell = NON_EMPTY_AT_START
        .get(profile)
        .unwrap_or_else(|| panic!("no profile {profile}"));
    cell.get_or_init(|| {
        let raw = &EXPORTED["profile_patterns"][profile]["attribute_pattern"];
        let pattern = raw["pattern"].as_str().expect("attribute_pattern string");
        let py_flags = raw["flags"].as_u64().expect("attribute_pattern flags") as u32;
        let flags = py_flags & (flags::I | flags::M | flags::S | flags::X);
        // the newline ends a trailing comment in verbose mode
        Re::new(&format!("\\G(?:{pattern}\n)(?!\\G)"), flags)
            .expect("anchored attribute_pattern compiles")
    })
}

/// The text with each "{" that no closing delimiter follows written as
/// "\0", which attribute_pattern reads exactly as it reads that "{".
///
/// Every alternative of the pattern that reads a "{" as more than an
/// ordinary character opens a template tag, and needs a "}}", "%}" or "#}"
/// written at least two characters on; otherwise "{" counts only for
/// `[^"]`, `[^']`, `.` and `[\s\S]`, which take "\0" too, and as a
/// character a name cannot hold, which "\0" is not either. So the matches
/// are the same, but a long run of "{" that never closes no longer makes
/// PCRE2 search the rest of the text for a closer from every brace and give
/// up at its match limit, as `type="{{{{...` would; Python's `regex` has no
/// such limit.
fn defuse_unclosed_openers(text: &str) -> std::borrow::Cow<'_, str> {
    let last_closer = ["}}", "%}", "#}"]
        .iter()
        .filter_map(|c| text.rfind(c))
        .max();
    // a "{" at p opens a tag only if a closer starts at p + 2 or later
    let from = last_closer.map_or(0, |l| l.saturating_sub(1));
    let Some(first) = text.get(from..).and_then(|t| t.find('{')).map(|i| i + from) else {
        return std::borrow::Cow::Borrowed(text);
    };
    let mut bytes = text.as_bytes().to_vec();
    for b in &mut bytes[first..] {
        if *b == b'{' {
            *b = 0;
        }
    }
    std::borrow::Cow::Owned(String::from_utf8(bytes).expect("only ASCII bytes were replaced"))
}

/// `config.attribute_pattern.finditer(text)`, with all groups. The spans
/// index `text`.
pub(super) fn attribute_captures(profile: &str, text: &str) -> Vec<Caps> {
    let re = profile_re(profile, "attribute_pattern");
    let defused = defuse_unclosed_openers(text);
    let text = defused.as_ref();
    let mut out = Vec::new();
    let mut position = 0;
    while position <= text.len() {
        let Some(caps) = re.captures_at(text, position) else {
            break;
        };
        let whole = caps.whole();
        out.push(caps);
        if whole.start < whole.end {
            position = whole.end;
            continue;
        }
        if let Some(retry) = non_empty_at_start(profile).captures_at(text, whole.end) {
            position = retry.whole().end;
            out.push(retry);
            continue;
        }
        position = whole.end + crate::text::char_at(text, whole.end).map_or(1, char::len_utf8);
    }
    out
}

/// `_written`: the attribute area without its comments and the statement
/// tags written between attributes.
fn written(area: &str) -> String {
    let re = module_re("H054", "_TEMPLATE_OR_QUOTE_PATTERN");
    let mut out = String::with_capacity(area.len());
    let mut position = 0;
    let mut quote: Option<&str> = None;
    for m in re.find_iter(area) {
        let token = &area[m.start..m.end];
        if token == "\"" || token == "'" {
            match quote {
                None => quote = Some(token),
                Some(q) if q == token => quote = None,
                Some(_) => {}
            }
        } else if token.starts_with("{#") || (quote.is_none() && token.starts_with("{%")) {
            out.push_str(&area[position..m.start]);
            position = m.end;
        }
    }
    out.push_str(&area[position..]);
    out
}

/// `_attributes`: the attribute names the tag writes, with their raw values.
fn attributes(profile: &str, area: &str) -> Vec<(String, Option<String>)> {
    let text = written(area);
    attribute_captures(profile, &text)
        .into_iter()
        .filter_map(|c| {
            let name = c.text(&text, 1).filter(|n| !n.is_empty())?;
            Some((name.to_string(), c.text(&text, 2).map(str::to_string)))
        })
        .collect()
}

/// `_unquote`: the attribute value without the quotes around it.
fn unquote(value: &str) -> &str {
    let mut value = py_strip(value);
    let mut chars = value.chars();
    if let (Some(first), Some(last)) = (chars.next(), chars.next_back()) {
        if (first == '"' || first == '\'') && last == first {
            value = &value[1..value.len() - 1];
        }
    }
    py_strip(value)
}

/// `_is_interactive`: whether the element, given its attribute area, is
/// interactive content.
fn is_interactive(profile: &str, name: &str, area: &str) -> bool {
    if !module_set("H054", "_INTERACTIVE").contains(name) {
        return false;
    }
    let href = module_re("H054", "_HREF_PATTERN");
    if name == "a" {
        return href.is_match(area)
            && attributes(profile, area)
                .iter()
                .any(|(attribute, _)| href.is_match(attribute));
    }
    if name != "input" {
        return true;
    }
    let type_re = module_re("H054", "_TYPE_PATTERN");
    if !type_re.is_match(area) {
        return true;
    }

    for (attribute, value) in attributes(profile, area) {
        if !type_re.is_match(&attribute) {
            continue;
        }
        let Some(value) = value else { return true };
        let written = unquote(&value);
        if module_re("H054", "_TEMPLATE_PATTERN").is_match(written) {
            return false;
        }
        return written.to_lowercase() != "hidden";
    }
    true
}

/// `_comment_block_spans`: the bodies of the comment blocks written with
/// whitespace control.
fn comment_block_spans(html: &str) -> Vec<(usize, usize)> {
    let opening_re = module_re("H054", "_COMMENT_OPENING_PATTERN");
    let closing_re = module_re("H054", "_COMMENT_CLOSING_PATTERN");
    let mut spans = Vec::new();
    let mut position = 0;
    while position <= html.len() {
        let Some(opening) = opening_re.find_at(html, position) else {
            break;
        };
        let Some(body_start) = html[opening.end..].find("%}").map(|i| i + opening.end) else {
            break;
        };
        let Some(closing) = closing_re.find_at(html, body_start + 2) else {
            break;
        };
        spans.push((body_start + 2, closing.start));
        position = closing.end;
    }
    spans
}

/// `_within`: whether the position falls in one of the sorted spans.
fn within(spans: &[(usize, usize)], position: usize) -> bool {
    let index = spans.partition_point(|&(s, _)| s <= position);
    index > 0 && spans[index - 1].0 <= position && position < spans[index - 1].1
}

/// `_close`: pop back to the element a closing tag closes, if one is open.
fn close(
    open_elements: &mut Vec<(String, usize, usize)>,
    open_by_name: &mut HashMap<String, Vec<usize>>,
    name: &str,
) {
    let Some(&closed) = open_by_name.get(name).and_then(|v| v.last()) else {
        return;
    };
    for (popped, _, _) in open_elements[closed..].iter().rev() {
        if let Some(v) = open_by_name.get_mut(popped) {
            v.pop();
        }
    }
    open_elements.truncate(closed);
}

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let html = doc.html;
    let profile = doc.config.profile.as_str();
    let void = const_set("HTML_VOID_ELEMENTS");
    let containers_set = module_set("H054", "_CONTAINERS");
    let inert = module_set("H054", "_INERT");
    let mut errors = Vec::new();
    let mut open_elements: Vec<(String, usize, usize)> = Vec::new();
    let mut open_by_name: HashMap<String, Vec<usize>> = HashMap::new();
    let comment_spans = comment_block_spans(html);

    for token in doc.markup_tags() {
        let name = token.name(html).to_lowercase();
        let (mut containers, pres) = open_elements.last().map_or((0, 0), |(_, c, p)| (*c, *p));
        let span = Span {
            start: token.start,
            end: token.end,
        };
        let skipped = token.declaration
            || doc.overlaps_ignored_block(span)
            || within(&comment_spans, token.start)
            || doc.inside_ignored_rule(span, &rule.name)
            || doc.inside_ignored_linter_block(span);
        if skipped && !(token.closing && pres > 0) {
            continue;
        }

        if token.closing {
            close(&mut open_elements, &mut open_by_name, &name);
            continue;
        }

        let interactive =
            is_interactive(profile, &name, &html[token.name_end..token.attributes_end]);
        if interactive && containers > 0 {
            errors.push(doc.error(rule, span, doc.match_text(span)));
        }

        if token.self_closing || void.contains(&name) {
            continue;
        }
        if inert.contains(&name) {
            containers = 0;
        } else if interactive && containers_set.contains(&name) {
            containers += 1;
        }
        open_by_name
            .entry(name.clone())
            .or_default()
            .push(open_elements.len());
        let pres = if name == "pre" { pres + 1 } else { pres };
        open_elements.push((name, containers, pres));
    }

    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn written_drops_statements_between_attributes() {
        assert_eq!(written(r#" {% if x %}href="a"{% endif %}"#), r#" href="a""#);
        assert_eq!(
            written(r#" title="{% if x %}a{% endif %}""#),
            r#" title="{% if x %}a{% endif %}""#
        );
        assert_eq!(
            written(r#" {# href="{{ url }}" #} class="b""#),
            r#"  class="b""#
        );
    }

    #[test]
    fn template_comment_is_not_an_attribute() {
        // after the empty match in front of it, Python reads the comment
        // whole rather than "!--" as a name
        let names: Vec<String> = attributes("handlebars", r#" {{!-- type="hidden" --}} name="q""#)
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        assert_eq!(names, vec!["name"]);
        let names: Vec<String> = attributes("golang", r#" {{/* type="hidden" */}} name="q""#)
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        assert_eq!(names, vec!["name"]);
    }

    #[test]
    fn unclosed_brace_run_is_read_as_a_value() {
        let area = format!(r#" type="{}" name="q""#, "{".repeat(16000));
        let attributes = attributes("jinja", &area);
        assert_eq!(attributes.len(), 2);
        assert_eq!(attributes[0].0, "type");
        assert!(attributes[0].1.as_deref().unwrap().starts_with("\"{{{"));
        assert_eq!(defuse_unclosed_openers("{{ a }} {{"), "{{ a }} \0\0");
        assert_eq!(defuse_unclosed_openers("{%}"), "\0%}");
    }

    #[test]
    fn unquotes() {
        assert_eq!(unquote(" 'hidden' "), "hidden");
        assert_eq!(unquote("\""), "\"");
        assert_eq!(unquote("\"x'"), "\"x'");
    }
}
