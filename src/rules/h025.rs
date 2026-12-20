//! H025: Tag seems to be an orphan. Port of `djlint/rules/H025.py`.
//!
//! A tag left open when its parent closes is mis-nested and reported, as the
//! `<b>` in `<h1>a <b>b</h1>`. Tags in sibling branches of a block are not
//! orphans of each other: only one branch renders, so several opens share one
//! close, and a close in another branch shares an open already matched.

use std::collections::HashMap;

use crate::engine::{Doc, LintError};
use crate::helpers::{branch_context, mutually_exclusive};
use crate::patterns::{Rule, const_set, module_set, module_str};
use crate::re::Span;
use crate::tokenizer::TagToken;

pub const PORTED: bool = true;

type Context = HashMap<usize, usize>;

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let html = doc.html;
    let tokens = doc.markup_tags();
    let void = const_set("HTML_VOID_ELEMENTS");
    let p_list_child_tags = module_set("H025", "P_LIST_CHILD_TAGS");
    let blocks = doc.branched_blocks();

    // `open_tags` in Python keeps the most recent tag first; here the most
    // recent is last, so pushes are cheap.
    let mut open_tags: Vec<usize> = Vec::new();
    let mut orphan_tags: Vec<usize> = Vec::new();
    let mut p_child_tags: Vec<usize> = Vec::new();
    let mut matched_closes: Vec<usize> = Vec::new();
    let mut contexts: HashMap<usize, Context> = HashMap::new();
    let names: Vec<String> = tokens.iter().map(|t| t.name(html).to_lowercase()).collect();

    let span = |t: &TagToken| Span {
        start: t.start,
        end: t.end,
    };

    fn context<'c>(
        contexts: &'c mut HashMap<usize, Context>,
        blocks: &crate::helpers::Blocks,
        start: usize,
    ) -> &'c Context {
        contexts
            .entry(start)
            .or_insert_with(|| branch_context(blocks, start))
    }

    for (index, token) in tokens.iter().enumerate() {
        let tag_name = names[index].as_str();
        if token.declaration || token.self_closing || void.contains(tag_name) {
            continue;
        }
        let m = span(token);
        let in_unformatted_block = doc.child_of_unformatted_block(m);
        if (!in_unformatted_block
            && (doc.overlaps_ignored_block(m) || doc.inside_ignored_rule(m, &rule.name)))
            || doc.inside_ignored_linter_block(m)
            || doc.inside_template_block(m)
        {
            continue;
        }

        if !token.closing {
            if p_list_child_tags.contains(tag_name) && open_tags.iter().any(|&t| names[t] == "p") {
                p_child_tags.push(index);
            }
            let token_context = context(&mut contexts, blocks, token.start).clone();
            let mut shared = false;
            for k in (0..open_tags.len()).rev() {
                let tag = open_tags[k];
                if names[tag] == tag_name
                    && mutually_exclusive(
                        context(&mut contexts, blocks, tokens[tag].start),
                        &token_context,
                    )
                {
                    shared = true;
                    break;
                }
            }
            if shared {
                continue;
            }
            open_tags.push(index);
        } else {
            let found = (0..open_tags.len())
                .rev()
                .find(|&k| names[open_tags[k]] == tag_name);
            if let Some(k) = found {
                let close_context = context(&mut contexts, blocks, token.start).clone();
                // the tags opened after the match, most recent first
                let mut still_open: Vec<usize> = Vec::new();
                for j in (k + 1..open_tags.len()).rev() {
                    let crossed = open_tags[j];
                    if *context(&mut contexts, blocks, tokens[crossed].start) == close_context {
                        orphan_tags.push(crossed);
                    } else {
                        still_open.push(crossed);
                    }
                }
                open_tags.truncate(k);
                open_tags.extend(still_open.into_iter().rev());
                matched_closes.push(index);
            } else {
                let close_context = context(&mut contexts, blocks, token.start).clone();
                let mut replaced = false;
                for slot in matched_closes.iter_mut() {
                    let matched = *slot;
                    if names[matched] == tag_name
                        && mutually_exclusive(
                            context(&mut contexts, blocks, tokens[matched].start),
                            &close_context,
                        )
                    {
                        *slot = index;
                        replaced = true;
                        break;
                    }
                }
                if !replaced {
                    orphan_tags.push(index);
                }
            }
        }
    }

    let reportable = |t: &TagToken| {
        let m = span(t);
        !doc.overlaps_ignored_block(m)
            && !doc.inside_ignored_rule(m, &rule.name)
            && !doc.inside_ignored_linter_block(m)
    };
    let error = |t: &TagToken, message: &str| LintError {
        code: rule.name.clone(),
        line: doc.pos(t.start),
        end: Some(doc.pos(t.end)),
        match_text: doc.match_text(span(t)),
        message: message.to_string(),
    };

    let mut errors = Vec::new();
    for &t in open_tags.iter().rev().chain(orphan_tags.iter()) {
        if reportable(&tokens[t]) {
            errors.push(error(&tokens[t], &rule.message));
        }
    }
    let p_message = module_str("H025", "P_LIST_CHILD_MESSAGE");
    for &t in &p_child_tags {
        if reportable(&tokens[t]) {
            errors.push(error(&tokens[t], p_message));
        }
    }
    errors
}

/// Lint a snippet with one rule, for the unit tests of this group of rules.
#[cfg(test)]
pub(crate) fn lint_with(code: &str, profile: &str, html: &str) -> Vec<String> {
    let options = crate::config::Options {
        profile: Some(profile.to_string()),
        ..Default::default()
    };
    let src = std::env::temp_dir().to_string_lossy().into_owned();
    let mut config =
        crate::config::Config::with_reporter(&src, &options, &mut |_| {}).expect("config");
    config.linter_rules = crate::patterns::DATA_SET
        .rules
        .iter()
        .filter(|r| r.name == code)
        .cloned()
        .collect();
    crate::engine::lint(html, "test.html", &config)
        .into_iter()
        .map(|e| {
            format!(
                "{} {} {} {}",
                e.line,
                e.end.map(|p| p.to_string()).unwrap_or_default(),
                e.match_text,
                e.message
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    fn lint(html: &str) -> Vec<String> {
        super::lint_with("H025", "django", html)
    }

    #[test]
    fn misnested_child() {
        let out = lint("<h1>a <b>b</h1>");
        assert_eq!(out.len(), 1);
        assert!(out[0].starts_with("1:6 1:9 <b>"));
    }

    #[test]
    fn sibling_branches_share_a_close() {
        assert!(lint("{% if a %}<div class=\"x\">{% else %}<div>{% endif %}</div>").is_empty());
        assert!(lint("<div>{% if a %}</div>{% else %}</div>{% endif %}").is_empty());
    }

    #[test]
    fn list_in_paragraph() {
        let out = lint("<p><ul></ul></p>");
        assert!(
            out.iter()
                .any(|e| e.contains("List tags should not be nested"))
        );
    }
}
