//! H041: Html tag closed in a different template block. Port of
//! `djlint/rules/H041.py`.

use crate::engine::{Doc, LintError};
use crate::patterns::{Rule, const_set, module_re};
use crate::re::Span;

pub const PORTED: bool = true;

/// `_block_paths`: the offsets where the stack of `{% block %}` tags
/// changes, and the stack from each one on.
fn block_paths(doc: &Doc) -> (Vec<usize>, Vec<Vec<usize>>) {
    let re = module_re("H041", "_BLOCK_PATTERN");
    let closing_group = re.group_index("closing").expect("H041 closing group");
    let mut boundaries = vec![0usize];
    let mut paths: Vec<Vec<usize>> = vec![Vec::new()];
    let mut stack: Vec<usize> = Vec::new();
    let mut counter = 0usize;

    for caps in re.captures_all(doc.html) {
        let whole = caps.whole();
        if doc.overlaps_ignored_block(whole) || doc.inside_ignored_linter_block(whole) {
            continue;
        }
        if caps.get(closing_group).is_some_and(|c| c.start < c.end) {
            stack.pop();
        } else {
            counter += 1;
            stack.push(counter);
        }
        boundaries.push(whole.end);
        paths.push(stack.clone());
    }
    (boundaries, paths)
}

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let html = doc.html;
    let (boundaries, paths) = block_paths(doc);
    if boundaries.len() == 1 {
        return Vec::new();
    }
    // bisect_right(boundaries, pos) - 1
    let path_at = |pos: usize| boundaries.partition_point(|&b| b <= pos) - 1;
    let void = const_set("HTML_VOID_ELEMENTS");

    let mut errors = Vec::new();
    let mut open_tags: Vec<(String, usize)> = Vec::new();

    for token in doc.markup_tags() {
        let span = Span {
            start: token.start,
            end: token.end,
        };
        let tag_name = token.name(html).to_lowercase();
        if token.declaration
            || token.self_closing
            || void.contains(&tag_name)
            || doc.is_ignored(span, &rule.name)
            || doc.inside_template_block(span)
        {
            continue;
        }

        if !token.closing {
            open_tags.push((tag_name, path_at(token.start)));
            continue;
        }

        if let Some(index) = open_tags.iter().rposition(|(name, _)| *name == tag_name) {
            let open_path = open_tags[index].1;
            open_tags.truncate(index);
            if paths[open_path] != paths[path_at(token.start)] {
                errors.push(doc.error(rule, span, doc.match_text(span)));
            }
        }
    }

    errors
}
