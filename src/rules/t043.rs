//! T043: Block name used more than once. Port of `djlint/rules/T043.py`.
//!
//! A name that appears twice in one template scope is an error, and each
//! occurrence after the first is reported at its own tag. Comments and
//! `{% comment %}`, `{% raw %}` and `{% verbatim %}` bodies are stepped
//! over; a closed `{% embed %}` opens a scope of its own.

use std::collections::{HashMap, HashSet};

use crate::engine::{Doc, LintError};
use crate::patterns::{Rule, module_re, module_str};
use pcre2::bytes::CaptureLocations;

use crate::re::{Caps, Re, Span};

pub const PORTED: bool = true;

/// `Re::captures_all`, reusing one set of capture locations for every match.
///
/// The shared `Re::captures_at` makes a fresh `CaptureLocations` per call,
/// and with the 64 MiB `max_jit_stack_size` each one allocates a JIT stack,
/// which costs some 20 microseconds a match. Same results otherwise,
/// including the step past an empty match.
pub(crate) fn captures_all(re: &Re, text: &str) -> Vec<Caps> {
    let mut locs = re.raw().capture_locations();
    let mut out = Vec::new();
    captures_each(re, text, &mut locs, |c| {
        out.push(c);
        true
    });
    out
}

/// The matches of `finditer`, in order, handed to `f` until it returns
/// false, with capture locations the caller can reuse across calls.
pub(crate) fn captures_each(
    re: &Re,
    text: &str,
    locs: &mut CaptureLocations,
    mut f: impl FnMut(Caps) -> bool,
) {
    let raw = re.raw();
    let mut last_end = 0;
    let mut last_match: Option<usize> = None;
    while last_end <= text.len() {
        match raw.captures_read_at(locs, text.as_bytes(), last_end) {
            Ok(Some(_)) => {}
            _ => break,
        }
        let spans: Vec<Option<Span>> = (0..locs.len())
            .map(|i| locs.get(i).map(|(s, e)| Span { start: s, end: e }))
            .collect();
        let whole = spans[0].expect("group 0");
        if whole.start == whole.end {
            last_end = whole.end + crate::text::char_at(text, whole.end).map_or(1, char::len_utf8);
            if Some(whole.end) == last_match {
                continue;
            }
        } else {
            last_end = whole.end;
        }
        last_match = Some(whole.end);
        if !f(Caps { spans }) {
            break;
        }
    }
}

/// `_LITERAL_BLOCKS`: the closing tag of each block the engine keeps whole.
fn literal_closing(tag: &str) -> Option<&'static str> {
    match tag {
        "comment" => Some("endcomment"),
        "raw" => Some("endraw"),
        "verbatim" => Some("endverbatim"),
        _ => None,
    }
}

/// Every block tag the engine parses, with its name and the scope holding it.
fn block_occurrences(html: &str) -> Vec<(Span, &str, usize)> {
    let re = module_re("T043", "_TOKEN_PATTERN");
    let scope_opening = module_str("T043", "_SCOPE_OPENING");
    let scope_closing = module_str("T043", "_SCOPE_CLOSING");
    let block_opening = module_str("T043", "_BLOCK_OPENING");
    let tag_group = re.group_index("tag");
    let name_group = re.group_index("name");

    let mut occurrences = Vec::new();
    let mut closing: Option<&'static str> = None;
    let mut enclosing: HashMap<usize, usize> = HashMap::new();
    let mut closed_scopes: HashSet<usize> = HashSet::from([0]);
    let mut scopes: Vec<usize> = vec![0];
    let mut scopes_opened = 0;

    for c in captures_all(re, html) {
        let tag = tag_group.and_then(|g| c.text(html, g));
        if let Some(lc) = closing {
            if tag == Some(lc) {
                closing = None;
            }
        } else if let Some(lc) = tag.and_then(literal_closing) {
            closing = Some(lc);
        } else if tag == Some(scope_opening) {
            scopes_opened += 1;
            enclosing.insert(scopes_opened, *scopes.last().unwrap());
            scopes.push(scopes_opened);
        } else if tag == Some(scope_closing) {
            if scopes.len() > 1 {
                closed_scopes.insert(scopes.pop().unwrap());
            }
        } else if tag == Some(block_opening) {
            let name = name_group
                .and_then(|g| c.text(html, g))
                .filter(|n| !n.is_empty());
            if let Some(name) = name {
                occurrences.push((c.whole(), name, *scopes.last().unwrap()));
            }
        }
    }

    occurrences
        .into_iter()
        .map(|(m, name, mut scope)| {
            while !closed_scopes.contains(&scope) {
                scope = enclosing[&scope];
            }
            (m, name, scope)
        })
        .collect()
}

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let mut errors = Vec::new();
    let mut seen: HashSet<(usize, &str)> = HashSet::new();
    for (m, name, scope) in block_occurrences(doc.html) {
        if doc.inside_ignored_rule(m, &rule.name) {
            continue;
        }
        if seen.insert((scope, name)) {
            continue;
        }
        errors.push(doc.error(rule, m, doc.match_text(m)));
    }
    errors
}

#[cfg(test)]
mod tests {
    fn lint(html: &str) -> Vec<String> {
        super::super::h025::lint_with("T043", "django", html)
    }

    #[test]
    fn duplicate_names() {
        assert_eq!(
            lint("{% block a %}{% endblock %}{% block a %}{% endblock %}").len(),
            1
        );
        assert!(lint("{% block a %}{% endblock %}{% block A %}{% endblock %}").is_empty());
        assert!(lint("{% comment %}{% block a %}{% endcomment %}{% block a %}").is_empty());
    }

    #[test]
    fn embeds_open_scopes() {
        let html = "{% embed 'x' %}{% block a %}{% endblock %}{% endembed %}\
                    {% embed 'x' %}{% block a %}{% endblock %}{% endembed %}";
        assert!(lint(html).is_empty());
        // an unclosed embed hands its blocks back to the scope around it
        assert_eq!(lint("{% embed url %}{% block a %}{% block a %}").len(), 1);
    }
}
