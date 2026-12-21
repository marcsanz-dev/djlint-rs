//! Helpers several rule modules share, ported from djLint's `helpers.py`.
//! Offsets are bytes; every masking keeps the byte length, so positions in a
//! masked copy index the original text.

use std::collections::HashMap;

use crate::patterns::helper_re;
use crate::text::{py_strip, take_chars};

/// Replace every character but `\n` with spaces, keeping the byte length.
pub fn blank(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c == '\n' {
            out.push('\n');
        } else {
            for _ in 0..c.len_utf8() {
                out.push(' ');
            }
        }
    }
    out
}

/// Where the first "-" is of each "<!--" that no "-->" closes.
pub use crate::engine::{rename, unclosed_comments};

/// `_disarm_unclosed_raw_text`: rename the raw text elements and comments
/// nothing closes, returning the text and the renamed positions.
pub fn disarm_unclosed_raw_text(html: &str, closed_by_gt: bool) -> (String, Vec<usize>) {
    let re = helper_re("_RAW_TEXT_TAG_PATTERN");
    let mut last_closing: HashMap<String, usize> = HashMap::new();
    let mut openings: Vec<(usize, String)> = Vec::new();
    for c in re.captures_all(html) {
        let name = c.text(html, 2).unwrap_or("").to_lowercase();
        let is_closing = c.text(html, 1).is_some_and(|s| !s.is_empty());
        let has_gt = c.text(html, 3).is_some_and(|s| !s.is_empty());
        if !is_closing {
            openings.push((c.whole().start, name));
        } else if has_gt || !closed_by_gt {
            last_closing.insert(name, c.whole().start);
        }
    }
    let mut renamed: Vec<usize> = openings
        .iter()
        .filter(|(start, name)| {
            let last = last_closing.get(name).map(|&x| x as isize).unwrap_or(-1);
            last < (start + 1 + name.len()) as isize
        })
        .map(|(start, _)| start + 1)
        .collect();
    renamed.extend(unclosed_comments(html));
    if renamed.is_empty() {
        return (html.to_string(), Vec::new());
    }
    (rename(html, &renamed), renamed)
}

/// `mask_raw_text_bodies`: blank out raw text bodies (and, with `comments`,
/// comments) so the tag tokenizer does not read them as markup.
pub fn mask_raw_text_bodies(html: &str, comments: bool) -> String {
    let (disarmed, renamed) = disarm_unclosed_raw_text(html, false);
    let re = if disarmed.contains("<!--") {
        helper_re("_RAW_TEXT_ELEMENT_OR_COMMENT_PATTERN")
    } else {
        helper_re("_RAW_TEXT_ELEMENT_PATTERN")
    };
    let mut masked = String::with_capacity(disarmed.len());
    let mut last = 0;
    for c in re.captures_all(&disarmed) {
        let whole = c.whole();
        masked.push_str(&disarmed[last..whole.start]);
        if let Some(opening) = c.named(re, &disarmed, "opening") {
            masked.push_str(opening);
            masked.push_str(&blank(c.named(re, &disarmed, "body").unwrap_or("")));
        } else if comments {
            masked.push_str(&blank(&disarmed[whole.start..whole.end]));
        } else {
            masked.push_str(&disarmed[whole.start..whole.end]);
        }
        last = whole.end;
    }
    masked.push_str(&disarmed[last..]);
    if renamed.is_empty() {
        return masked;
    }
    let mut bytes = masked.into_bytes();
    for p in renamed {
        let character = p..html.ceil_char_boundary(p + 1);
        bytes[character.clone()].copy_from_slice(&html.as_bytes()[character]);
    }
    String::from_utf8(bytes).expect("whole characters were restored")
}

/// What Django's template lexer reads in a document (`DjangoTemplate`).
#[derive(Default, Debug, Clone)]
pub struct DjangoTemplate {
    /// The `{# #}` comments, as (start, end).
    pub comments: Vec<(usize, usize)>,
    /// The `{%`, `{{` and `{#` read as text, with where the next closing of
    /// their kind starts, or -1.
    pub stray_openers: Vec<(usize, isize)>,
    /// `{% comment %}` blocks, from the opening tag to past the closing one.
    pub comment_blocks: Vec<(usize, usize)>,
}

/// `read_django_template`.
pub fn read_django_template(html: &str) -> DjangoTemplate {
    let opener_re = helper_re("_DJANGO_OPENER_PATTERN");
    let mut found: HashMap<&'static str, isize> = HashMap::new();
    let mut find = |text: &'static str, start: usize| -> isize {
        let cached = found.get(text).copied();

        match cached {
            Some(p) if !(0 <= p && (p as usize) < start) => p,
            _ => {
                let p = html
                    .get(start..)
                    .and_then(|s| s.find(text))
                    .map(|i| (i + start) as isize)
                    .unwrap_or(-1);
                found.insert(text, p);
                p
            }
        }
    };

    let mut out = DjangoTemplate::default();
    let mut verbatim_closing = String::new();
    let mut comment_block_start: isize = -1;
    let mut position = 0;
    while let Some(opener) = opener_re.find_at(html, position) {
        let start = opener.start;
        let kind = html.as_bytes()[start + 1];
        let closing_text: &'static str = match kind {
            b'%' => "%}",
            b'{' => "}}",
            _ => "#}",
        };
        let closing = find(closing_text, start + 2);
        let line_end = find("\n", start);
        let read = verbatim_closing.is_empty() && comment_block_start < 0;
        if closing < 0 || (0 <= line_end && line_end < closing) {
            if read {
                out.stray_openers.push((start, closing));
            }
            position = start + 1;
            continue;
        }
        let closing = closing as usize;
        if let Some(&(last, _)) = out.stray_openers.last()
            && start > 0
            && last == start - 1
        {
            out.stray_openers.pop();
        }
        position = closing + 2;
        if kind == b'#' {
            if read {
                out.comments.push((start, position));
            }
        } else if kind == b'%' {
            let contents = py_strip(&html[start + 2..closing]);
            if !verbatim_closing.is_empty() {
                if contents == verbatim_closing {
                    verbatim_closing.clear();
                }
            } else if matches!(take_chars(contents, 9), "verbatim" | "verbatim ") {
                verbatim_closing = format!("end{contents}");
            } else if comment_block_start >= 0 {
                if contents == "endcomment" {
                    out.comment_blocks
                        .push((comment_block_start as usize, position));
                    comment_block_start = -1;
                }
            } else if contents.split_whitespace().next() == Some("comment") {
                comment_block_start = start as isize;
            }
        }
    }
    if comment_block_start >= 0 {
        out.comment_blocks
            .push((comment_block_start as usize, html.len()));
    }
    out
}

pub type Blocks = Vec<Vec<(usize, usize)>>;

/// `branched_blocks`: branch spans of every complete conditional or loop.
pub fn branched_blocks(html: &str) -> Blocks {
    let re = helper_re("_BRANCHED_BLOCK_PATTERN");
    let mut complete: Blocks = Vec::new();
    let mut open_blocks: Vec<(Vec<(usize, usize)>, usize)> = Vec::new();
    for c in re.captures_all(html) {
        let whole = c.whole();
        let role = block_role(
            c.named(re, html, "statement"),
            c.named(re, html, "section"),
            c.named(re, html, "name"),
        );
        match role {
            "open" => open_blocks.push((Vec::new(), whole.end)),
            _ if open_blocks.is_empty() => continue,
            "close" => {
                let (mut branches, start) = open_blocks.pop().unwrap();
                branches.push((start, whole.start));
                complete.push(branches);
            }
            _ => {
                let (branches, start) = open_blocks.last_mut().unwrap();
                branches.push((*start, whole.start));
                *start = whole.end;
            }
        }
    }
    complete
}

fn block_role(statement: Option<&str>, section: Option<&str>, name: Option<&str>) -> &'static str {
    if let Some(s) = statement.filter(|s| !s.is_empty()) {
        if s == "if" || s == "for" {
            return "open";
        }
        return if s == "endif" || s == "endfor" {
            "close"
        } else {
            "branch"
        };
    }
    let name = name.unwrap_or("");
    match section.filter(|s| !s.is_empty()) {
        Some("/") => "close",
        Some(sec) => {
            if sec == "^" && name == "else" {
                "branch"
            } else {
                "open"
            }
        }
        None => match name {
            "else" => "branch",
            "end" => "close",
            "if" | "range" | "with" | "block" => "open",
            _ => "branch",
        },
    }
}

/// `branch_context`: each block containing `pos`, mapped to its branch.
pub fn branch_context(blocks: &Blocks, pos: usize) -> HashMap<usize, usize> {
    let mut context = HashMap::new();
    for (index, branches) in blocks.iter().enumerate() {
        let (Some(first), Some(last)) = (branches.first(), branches.last()) else {
            continue;
        };
        if !(first.0 <= pos && pos < last.1) {
            continue;
        }
        for (branch, &(start, end)) in branches.iter().enumerate() {
            if start <= pos && pos < end {
                context.insert(index, branch);
                break;
            }
        }
    }
    context
}

/// `mutually_exclusive`: whether two positions are in sibling branches.
pub fn mutually_exclusive(a: &HashMap<usize, usize>, b: &HashMap<usize, usize>) -> bool {
    a.iter()
        .any(|(block, branch)| b.get(block).unwrap_or(branch) != branch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masking_keeps_length() {
        let html = "<script>var s = \"<div>ñ\";</script><p>";
        let masked = mask_raw_text_bodies(html, false);
        assert_eq!(masked.len(), html.len());
        assert!(!masked.contains("<div>"));
        assert!(masked.ends_with("</script><p>"));
    }

    #[test]
    fn masking_renames_whole_characters() {
        // "\u{17f}" is an "s" to a case-insensitive pattern
        let html = "<\u{17f}tyle><script>a</script>";
        let masked = mask_raw_text_bodies(html, false);
        assert_eq!(masked, "<\u{17f}tyle><script> </script>");
    }

    #[test]
    fn django_comments() {
        let t = read_django_template("{# a #}{% comment %}x{% endcomment %}{{ y");
        assert_eq!(t.comments, vec![(0, 7)]);
        assert_eq!(t.comment_blocks.len(), 1);
        assert_eq!(t.stray_openers.len(), 1);
    }

    #[test]
    fn branches() {
        let html = "{% if a %}x{% else %}y{% endif %}";
        let blocks = branched_blocks(html);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].len(), 2);
        let x = branch_context(&blocks, html.find('x').unwrap());
        let y = branch_context(&blocks, html.find('y').unwrap());
        assert!(mutually_exclusive(&x, &y));
    }
}
