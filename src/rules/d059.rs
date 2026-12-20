//! D059: (Django) Consecutive {# #} comment lines should be one
//! {% comment %} block. Port of `djlint/rules/D059.py`.

pub const PORTED: bool = true;

use crate::engine::{Doc, LintError};
use crate::helpers::{DjangoTemplate, mask_raw_text_bodies};
use crate::patterns::{Rule, module_set};
use crate::re::Span;
use crate::text::py_strip;
use crate::tokenizer::tokenize_tags;

/// `_preformatted_bodies`: the bodies of `<pre>` and `<textarea>`, in order.
///
/// Python blanks a comment holding markup one space per character; here
/// each character becomes as many spaces as it has bytes, so every byte
/// offset still indexes the document.
fn preformatted_bodies(doc: &Doc, template: &DjangoTemplate) -> Vec<(usize, usize)> {
    let html = doc.html;
    let preformatted = module_set("D059", "_PREFORMATTED");
    let mut comments: Vec<(usize, usize)> = template
        .comments
        .iter()
        .chain(template.comment_blocks.iter())
        .copied()
        .collect();
    comments.sort();
    let mut joined = String::with_capacity(html.len());
    let mut previous = 0;
    let mut blanked = false;
    for (start, end) in comments {
        if !html[start..end].contains('<') {
            continue;
        }
        joined.push_str(&html[previous..start]);
        joined.push_str(&crate::helpers::blank(&html[start..end]));
        previous = end;
        blanked = true;
    }
    joined.push_str(&html[previous..]);

    // with nothing blanked the text is the document, whose tags are cached
    let owned;
    let (masked, tags): (&str, &[crate::tokenizer::TagToken]) = if blanked {
        let masked = mask_raw_text_bodies(&joined, false);
        let tags = tokenize_tags(&masked);
        owned = (masked, tags);
        (&owned.0, &owned.1)
    } else {
        (html, doc.markup_tags())
    };
    let mut bodies = Vec::new();
    let mut opening: Option<(usize, String)> = None;
    for tag in tags {
        let name = tag.name(masked).to_lowercase();
        if !preformatted.contains(&name) {
            continue;
        }
        match &opening {
            None => {
                if !tag.closing {
                    opening = Some((tag.end, name));
                }
            }
            Some((open_end, open_name)) => {
                if tag.closing && name == *open_name {
                    bodies.push((*open_end, tag.start));
                    opening = None;
                }
            }
        }
    }
    if let Some((open_end, _)) = opening {
        bodies.push((open_end, html.len()));
    }
    bodies
}

/// `_joins_a_block`: whether the comment is all its line holds and could go
/// in a block.
fn joins_a_block(html: &str, comment: (usize, usize), bodies: &[(usize, usize)]) -> bool {
    let (start, end) = comment;
    let line_start = html[..start].rfind('\n').map_or(0, |i| i + 1);
    let line_end = html[end..].find('\n').map_or(html.len(), |i| i + end);
    if !py_strip(&html[line_start..start]).is_empty() || !py_strip(&html[end..line_end]).is_empty()
    {
        return false;
    }
    let contents = py_strip(&html[start + 2..end - 2]);
    if contents.to_lowercase().starts_with("djlint:") || contents.starts_with("Translators") {
        return false;
    }
    // bisect_right(bodies, (start, len(html))) - 1
    let index = bodies.partition_point(|&b| b <= (start, html.len()));
    if index == 0 {
        return true;
    }
    let (s, e) = bodies[index - 1];
    !(s <= start && start < e)
}

/// `_runs`: each run of two or more comment lines in a row, as one span.
fn runs(doc: &Doc, template: &DjangoTemplate) -> Vec<Span> {
    let html = doc.html;
    let bodies = preformatted_bodies(doc, template);
    let mut out = Vec::new();
    let mut lines: Vec<(usize, usize)> = Vec::new();
    let flush = |lines: &Vec<(usize, usize)>, out: &mut Vec<Span>| {
        if lines.len() > 1 {
            out.push(Span {
                start: lines[0].0,
                end: lines[lines.len() - 1].1,
            });
        }
    };
    for &comment in &template.comments {
        if !joins_a_block(html, comment, &bodies) {
            flush(&lines, &mut out);
            lines.clear();
            continue;
        }
        if let Some(&(_, last_end)) = lines.last() {
            let gap = &html[last_end..comment.0];
            if gap.matches('\n').count() != 1 || !py_strip(gap).is_empty() {
                flush(&lines, &mut out);
                lines.clear();
            }
        }
        lines.push(comment);
    }
    flush(&lines, &mut out);
    out
}

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    runs(doc, doc.django_template())
        .into_iter()
        .filter(|&s| !doc.inside_ignored_rule(s, &rule.name) && !doc.inside_ignored_linter_block(s))
        .map(|s| doc.error(rule, s, doc.match_text(s)))
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::rules::t027::lint_rule;

    #[test]
    fn run_of_comment_lines() {
        let found = lint_rule("{# a #}\n  {# b #}\n{# c #}\n\n{# d #}\n", "django", "D059");
        assert_eq!(
            found,
            vec![("1:0".into(), "3:7".into(), "{# a #}\n  {# b #}\n{#".into())]
        );
    }

    #[test]
    fn comments_in_pre_are_left_alone() {
        assert!(lint_rule("<pre>\n{# a #}\n{# b #}\n</pre>", "django", "D059").is_empty());
        // a comment holding markup does not open a <pre>
        let found = lint_rule("{# <pre> #}\n{# a #}\n{# b #}\n", "django", "D059");
        assert_eq!(found.len(), 1);
    }
}
