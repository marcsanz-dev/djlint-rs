//! H053: Id used more than once in the file. Port of `djlint/rules/H053.py`.
//!
//! Two ids in exclusive branches of one `{% if %}...{% else %}...{% endif %}`
//! are never both rendered, so they are not a duplicate. The contents of a
//! `<template>` are a document fragment of their own. A value holding
//! template syntax is unknowable and is left alone, and so is an empty one.

use std::borrow::Cow;
use std::collections::HashMap;

use crate::engine::{Doc, LintError};
use crate::helpers::mutually_exclusive;
use crate::patterns::{Rule, module_re, module_set, profile_re};
use crate::re::{Caps, Re, Span};
use crate::text::take_chars;

pub const PORTED: bool = true;

const TEMPLATE_SYNTAX: [&str; 4] = ["{{", "{%", "{#", "${"];

/// One template tag of the document (`_TemplateTag`).
struct TemplateTag<'a> {
    start: usize,
    end: usize,
    text: &'a str,
    statement: &'a str,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Part {
    Branch,
    Close,
    Open,
}

/// `_template_tags`: the template tags of a document, in one pass.
fn template_tags(html: &str) -> Vec<TemplateTag<'_>> {
    let re = module_re("H053", "_TAG_START_PATTERN");
    let statement_group = re.group_index("statement").expect("H053 statement group");
    let mut exhausted: [bool; 3] = [false; 3];
    let mut position = 0;
    let mut out = Vec::new();

    while position <= html.len() {
        let Some(caps) = re.captures_at(html, position) else {
            break;
        };
        let whole = caps.whole();
        let start = whole.start;
        if let Some(statement) = caps.text(html, statement_group).filter(|s| !s.is_empty()) {
            out.push(TemplateTag {
                start,
                end: whole.end,
                text: &html[start..whole.end],
                statement,
            });
            // a zero-width match cannot happen: the statement takes text
            position = whole.end;
            continue;
        }
        let (slot, closing) = match &html[start..whole.end] {
            "{{" => (0, "}}"),
            "{%" => (1, "%}"),
            _ => (2, "#}"),
        };
        if !exhausted[slot] {
            match html[start + 2..].find(closing) {
                None => exhausted[slot] = true,
                Some(i) => {
                    let end = start + 2 + i + closing.len();
                    out.push(TemplateTag {
                        start,
                        end,
                        text: &html[start..end],
                        statement: "",
                    });
                    position = end;
                    continue;
                }
            }
        }
        position = start + 1;
    }
    out
}

/// `_canonical`: the tag with the whitespace after its opening delimiter
/// written as one space.
fn canonical(tag: &str) -> Cow<'_, str> {
    let re = module_re("H053", "_LEADING_SPACE_PATTERN");
    let Some(caps) = re.captures_at(tag, 0).filter(|c| c.whole().start == 0) else {
        return Cow::Borrowed(tag);
    };
    let end1 = caps.get(1).expect("delimiter group").end;
    let end = caps.whole().end;
    if &tag[end1..end] == " " {
        return Cow::Borrowed(tag);
    }
    Cow::Owned(format!("{} {}", &tag[..end1], &tag[end..]))
}

/// `pattern.match(text)` with its groups.
fn match_caps(re: &Re, text: &str) -> Option<Caps> {
    re.captures_at(text, 0).filter(|c| c.whole().start == 0)
}

fn group_text(caps: &Caps, text: &str, i: usize) -> String {
    caps.text(text, i).unwrap_or("").to_string()
}

/// `_configured_role`: the part a tag plays as the shared indent patterns
/// read it.
fn configured_role(profile: &str, tag: &str) -> Option<(Part, String)> {
    let canonical = canonical(tag);
    let canonical = canonical.as_ref();
    if profile_re(profile, "tag_unindent_line_ix_pattern")
        .match_start(canonical)
        .is_some()
    {
        return Some((Part::Branch, String::new()));
    }
    if profile_re(profile, "template_unindent_ix_pattern")
        .match_start(canonical)
        .is_some()
    {
        let Some(end_name) = match_caps(module_re("H053", "_END_NAME_PATTERN"), canonical) else {
            return Some((Part::Close, String::new()));
        };
        // `group(1) or group(2) or ""`
        let name = [1, 2]
            .iter()
            .filter_map(|&g| end_name.text(canonical, g))
            .find(|s| !s.is_empty())
            .unwrap_or("");
        return Some((Part::Close, name.to_string()));
    }
    if profile_re(profile, "template_indent_ix_pattern")
        .match_start(canonical)
        .is_some()
    {
        let name = match_caps(module_re("H053", "_OPEN_NAME_PATTERN"), canonical)
            .map(|c| group_text(&c, canonical, 1))
            .unwrap_or_default();
        return Some((Part::Open, name));
    }
    None
}

/// `_expression_role`: the part a `{{ }}` tag plays in branching.
fn expression_role(profile: &str, tag: &str) -> Option<(Part, String)> {
    if module_re("H053", "_ELSE_BRANCH_PATTERN")
        .match_start(tag)
        .is_some()
    {
        return Some((Part::Branch, String::new()));
    }
    if let Some(close) = match_caps(module_re("H053", "_SECTION_CLOSE_PATTERN"), tag) {
        return Some((Part::Close, group_text(&close, tag, 1)));
    }
    if let Some(section) = match_caps(module_re("H053", "_SECTION_OPEN_PATTERN"), tag) {
        return Some((Part::Open, group_text(&section, tag, 1)));
    }
    if module_set("H053", "_GOLANG_PROFILES").contains(profile) {
        if module_re("H053", "_GOLANG_CLOSE_PATTERN")
            .match_start(tag)
            .is_some()
        {
            return Some((Part::Close, String::new()));
        }
        if let Some(golang) = match_caps(module_re("H053", "_GOLANG_OPEN_PATTERN"), tag) {
            return Some((Part::Open, group_text(&golang, tag, 1)));
        }
    }
    configured_role(profile, tag)
}

/// `_statement_role`: the part a `{% %}` tag plays in branching.
fn statement_role(profile: &str, tag: &str) -> Option<(Part, String)> {
    if let Some(role) = configured_role(profile, tag) {
        return Some(role);
    }
    if module_set("H053", "_LIQUID_PROFILES").contains(profile) {
        if module_re("H053", "_LIQUID_BRANCH_PATTERN")
            .match_start(tag)
            .is_some()
        {
            return Some((Part::Branch, String::new()));
        }
        if let Some(liquid) = match_caps(module_re("H053", "_LIQUID_OPEN_PATTERN"), tag) {
            return Some((Part::Open, group_text(&liquid, tag, 1)));
        }
    }
    if let Some(django) = match_caps(module_re("H053", "_DJANGO_OPEN_PATTERN"), tag) {
        return Some((Part::Open, group_text(&django, tag, 1)));
    }
    None
}

/// `_role`: the part a tag plays in branching, with the block name it
/// carries.
fn role(profile: &str, tag: &TemplateTag) -> Option<(Part, String)> {
    if !tag.statement.is_empty() {
        if module_set("H053", "_BRANCH_STATEMENTS").contains(tag.statement) {
            return Some((Part::Branch, String::new()));
        }
        if let Some(rest) = tag.statement.strip_prefix("end") {
            return Some((Part::Close, rest.to_string()));
        }
        return Some((Part::Open, tag.statement.to_string()));
    }
    if tag.text.starts_with("{#") {
        return None;
    }
    if tag.text.starts_with("{{") {
        return expression_role(profile, tag.text);
    }
    statement_role(profile, tag.text)
}

/// `_closed_depth`: how many open blocks an end tag closes, or 0.
fn closed_depth(stack: &[(String, usize, usize)], name: &str) -> usize {
    if name.is_empty() {
        return 1;
    }
    for (depth, (open_name, _, _)) in stack.iter().rev().enumerate() {
        if open_name == name {
            return depth + 1;
        }
    }
    0
}

/// `_branch_paths`: the offsets where the branches around change, and the
/// branch of each open block from each one on.
fn branch_paths(doc: &Doc) -> (Vec<usize>, Vec<HashMap<usize, usize>>) {
    let profile = doc.config.profile.as_str();
    let mut boundaries = vec![0usize];
    let mut paths: Vec<HashMap<usize, usize>> = vec![HashMap::new()];
    let mut stack: Vec<(String, usize, usize)> = Vec::new();
    let mut next_block = 0usize;

    for tag in template_tags(doc.html) {
        let span = Span {
            start: tag.start,
            end: tag.end,
        };
        if doc.overlaps_ignored_block(span) || doc.inside_ignored_linter_block(span) {
            continue;
        }
        let Some((part, name)) = role(profile, &tag) else {
            continue;
        };
        match part {
            Part::Branch => {
                let Some(last) = stack.last_mut() else {
                    continue;
                };
                last.2 += 1;
            }
            Part::Close => {
                let closed = closed_depth(&stack, &name);
                if closed == 0 {
                    continue;
                }
                stack.truncate(stack.len() - closed);
            }
            Part::Open => {
                stack.push((name, next_block, 0));
                next_block += 1;
            }
        }
        boundaries.push(tag.end);
        paths.push(
            stack
                .iter()
                .map(|(_, block, branch)| (*block, *branch))
                .collect(),
        );
    }
    (boundaries, paths)
}

/// `pattern.finditer(text, pos, endpos)` with all groups: the text ends at
/// `endpos`, while a lookbehind still sees what comes before `pos`.
fn captures_between(re: &Re, text: &str, pos: usize, endpos: usize) -> Vec<Caps> {
    let text = &text[..endpos];
    let mut out = Vec::new();
    let mut at = pos;
    while at <= text.len() {
        let Some(c) = re.captures_at(text, at) else {
            break;
        };
        let whole = c.whole();
        at = if whole.start == whole.end {
            whole.end + crate::text::char_at(text, whole.end).map_or(1, char::len_utf8)
        } else {
            whole.end
        };
        out.push(c);
    }
    out
}

/// `_ids`: the literal, non-empty id values written between two offsets.
fn ids<'h>(html: &'h str, name_end: usize, attributes_end: usize) -> Vec<(Span, &'h str)> {
    let re = module_re("H053", "_ATTRIBUTE_PATTERN");
    let attribute = re.group_index("attribute").expect("H053 attribute group");
    let groups = ["dq", "sq", "uq"].map(|g| re.group_index(g).expect("H053 value group"));
    captures_between(re, html, name_end, attributes_end)
        .into_iter()
        .filter(|c| c.get(attribute).is_some_and(|a| a.start < a.end))
        .filter_map(|c| {
            let value = groups
                .iter()
                .filter_map(|&g| c.text(html, g))
                .find(|v| !v.is_empty())
                .unwrap_or("");
            if value.is_empty() || TEMPLATE_SYNTAX.iter().any(|m| value.contains(m)) {
                return None;
            }
            Some((c.whole(), value))
        })
        .collect()
}

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let html = doc.html;
    let mut errors = Vec::new();
    let (boundaries, paths) = branch_paths(doc);
    let mut seen: HashMap<(usize, &str), Vec<usize>> = HashMap::new();
    let mut fragments: Vec<usize> = vec![0];
    let mut next_fragment = 1usize;
    let template_element = crate::patterns::module_str("H053", "_TEMPLATE_ELEMENT");

    for token in doc.markup_tags() {
        if token.declaration {
            continue;
        }
        let is_template_element = token.name(html).to_lowercase() == template_element;

        if token.closing {
            if is_template_element && fragments.len() > 1 {
                fragments.pop();
            }
            continue;
        }

        let found = if token.name_end != token.attributes_end {
            ids(html, token.name_end, token.attributes_end)
        } else {
            Vec::new()
        };

        if !found.is_empty()
            && !doc.is_ignored(
                Span {
                    start: token.start,
                    end: token.end,
                },
                &rule.name,
            )
        {
            for (m, value) in found {
                let path = boundaries.partition_point(|&b| b <= m.start) - 1;
                let fragment = *fragments.last().expect("the document fragment");
                let earlier = seen.entry((fragment, value)).or_default();
                if earlier
                    .iter()
                    .any(|&previous| !mutually_exclusive(&paths[previous], &paths[path]))
                {
                    errors.push(LintError {
                        code: rule.name.clone(),
                        line: doc.pos(m.start),
                        end: Some(doc.pos(m.end)),
                        match_text: take_chars(&html[m.start..m.end], 20).to_string(),
                        message: rule.message.clone(),
                    });
                }
                earlier.push(path);
            }
        }

        if is_template_element && !token.self_closing {
            fragments.push(next_fragment);
            next_fragment += 1;
        }
    }

    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_spaces() {
        assert_eq!(canonical("{%\n if x %}"), "{% if x %}");
        assert_eq!(canonical("{% if x %}"), "{% if x %}");
        assert_eq!(canonical("{{-\tend }}"), "{{- end }}");
    }

    #[test]
    fn tags_in_one_pass() {
        let tags = template_tags("{{ a }} {% b {# c #}\n% if x:\n");
        let texts: Vec<_> = tags.iter().map(|t| t.text).collect();
        assert_eq!(texts, vec!["{{ a }}", "{# c #}", "% if x:"]);
    }

    #[test]
    fn depth() {
        let stack = vec![("if".to_string(), 0, 0), ("for".to_string(), 1, 0)];
        assert_eq!(closed_depth(&stack, "if"), 2);
        assert_eq!(closed_depth(&stack, ""), 1);
        assert_eq!(closed_depth(&stack, "with"), 0);
    }
}
