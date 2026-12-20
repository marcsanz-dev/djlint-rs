//! H007's pattern, matched by hand.
//!
//! The pattern finds the `<html` of a document that has no doctype before
//! it, skipping the "junk" a template may open with:
//!
//! ```text
//! ^(?!(?:JUNK)*<!doctype\b)(?:JUNK)*\K<html(?![\w-])
//! JUNK = \s+ | <!--.*?--> | {\#.*?\#} | {%.*?%} | {{.*?}} | <\?.*?\?> | <!(?!doctype\b)[^>]*>
//! ```
//!
//! (case-insensitive, `.` matching newlines). A lazy item such as `{{.*?}}`
//! may stretch over any later `}}`, so a backtracking engine can cover the
//! same text in exponentially many ways when no `<html` follows; Python's
//! `regex` survives the documents djLint meets, PCRE2 does not. Making the
//! items atomic would avoid that but changes the result: `{{}}}<html` needs
//! `{{.*?}}` to reach past its first `}}`.
//!
//! So the search is done here, exactly as a backtracking engine orders it
//! (the repetition greedy, each lazy item shortest first, alternatives in
//! order), but remembering the positions from which the rest of the pattern
//! already failed. Every position is then explored once.

use super::Span;

/// The pattern this module implements, as djLint 1.54.9 writes it. A
/// unit test checks that the exported rule still holds it.
pub const PATTERN: &str = r"^(?!(?:\s+|<!--.*?-->|{\#.*?\#}|{%.*?%}|{{.*?}}|<\?.*?\?>|<!(?!doctype\b)[^>]*>)*<!doctype\b)(?:\s+|<!--.*?-->|{\#.*?\#}|{%.*?%}|{{.*?}}|<\?.*?\?>|<!(?!doctype\b)[^>]*>)*\K<html(?![\w-])";

/// The match of `PATTERN` searched from `start`: the `<html` it reports.
pub fn find_at(text: &str, start: usize) -> Option<Span> {
    // `^` without MULTILINE: only a search from the very start can match.
    if start != 0 || first_reachable(text, starts_doctype).is_some() {
        return None;
    }
    first_reachable(text, starts_html).map(|p| Span {
        start: p,
        end: p + "<html".len(),
    })
}

/// `\w` as Python's `regex` and PCRE2 with Unicode properties read it.
fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn starts_with_ignore_case(text: &str, at: usize, prefix: &str) -> bool {
    text.as_bytes()
        .get(at..at + prefix.len())
        .is_some_and(|b| b.eq_ignore_ascii_case(prefix.as_bytes()))
}

/// `<html(?![\w-])`
fn starts_html(text: &str, p: usize) -> bool {
    starts_with_ignore_case(text, p, "<html")
        && !text[p + 5..]
            .chars()
            .next()
            .is_some_and(|c| c == '-' || is_word(c))
}

/// `<!doctype\b`
fn starts_doctype(text: &str, p: usize) -> bool {
    starts_with_ignore_case(text, p, "<!doctype")
        && !text[p + 9..].chars().next().is_some_and(is_word)
}

/// `\s` of Python's `regex`: the Unicode White_Space characters.
fn is_space(c: char) -> bool {
    matches!(
        c,
        '\t'..='\r'
            | ' '
            | '\u{85}'
            | '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
    )
}

/// The lazy items, `OPEN.*?CLOSE`, in the pattern's order (after `\s+`).
const LAZY: [(&str, &str); 5] = [
    ("<!--", "-->"),
    ("{#", "#}"),
    ("{%", "%}"),
    ("{{", "}}"),
    ("<?", "?>"),
];

/// Where the search stands in one position's alternatives.
enum Step {
    /// `\s+`, greedy: the next end to try, going down.
    Space(usize),
    /// A lazy item: where to look for the next closing delimiter.
    Lazy(usize, usize),
    /// `<!(?!doctype\b)[^>]*>`: its one possible end, not yet tried.
    Declaration,
    Done,
}

struct Frame {
    position: usize,
    step: Step,
}

impl Frame {
    fn new(text: &str, position: usize) -> Frame {
        let run_end = text[position..]
            .char_indices()
            .find(|&(_, c)| !is_space(c))
            .map_or(text.len(), |(i, _)| position + i);
        let step = if run_end > position {
            Step::Space(run_end)
        } else {
            Frame::lazy_from(text, position, 0)
        };
        Frame { position, step }
    }

    /// The first lazy item from `index` on whose opener is at `position`.
    fn lazy_from(text: &str, position: usize, index: usize) -> Step {
        for (i, (open, _)) in LAZY.iter().enumerate().skip(index) {
            if text[position..].starts_with(open) {
                return Step::Lazy(i, position + open.len());
            }
        }
        Step::Declaration
    }

    /// The end of the next way to match one more item here, if any.
    fn next_end(&mut self, text: &str) -> Option<usize> {
        let p = self.position;
        loop {
            match self.step {
                Step::Space(end) => {
                    // the next try ends one character earlier
                    let shorter = text[..end].char_indices().next_back().map_or(p, |(i, _)| i);
                    self.step = if shorter > p {
                        Step::Space(shorter)
                    } else {
                        Frame::lazy_from(text, p, 0)
                    };
                    return Some(end);
                }
                Step::Lazy(index, from) => {
                    let close = LAZY[index].1;
                    match text[from..].find(close) {
                        Some(i) => {
                            self.step = Step::Lazy(index, from + i + 1);
                            return Some(from + i + close.len());
                        }
                        None => self.step = Frame::lazy_from(text, p, index + 1),
                    }
                }
                Step::Declaration => {
                    self.step = Step::Done;
                    if text[p..].starts_with("<!")
                        && !starts_doctype(text, p)
                        && let Some(i) = text[p + 2..].find('>')
                    {
                        return Some(p + 2 + i + 1);
                    }
                }
                Step::Done => return None,
            }
        }
    }
}

/// The first position, in backtracking order, that `(?:JUNK)*` reaches
/// from the start and where `target` holds.
fn first_reachable(text: &str, target: fn(&str, usize) -> bool) -> Option<usize> {
    let mut failed = vec![false; text.len() + 1];
    let mut stack = vec![Frame::new(text, 0)];
    while let Some(top) = stack.last_mut() {
        match top.next_end(text) {
            // items are never empty, so `end` is past every open position
            Some(end) => {
                if !failed[end] {
                    stack.push(Frame::new(text, end));
                }
            }
            None => {
                let position = top.position;
                if target(text, position) {
                    return Some(position);
                }
                failed[position] = true;
                stack.pop();
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Option<usize> {
        find_at(text, 0).map(|s| s.start)
    }

    #[test]
    fn plain_html() {
        assert_eq!(found("<html>"), Some(0));
        assert_eq!(found("  {# c #}\n{% load x %}<html lang=en>"), Some(22));
        assert_eq!(found("<!DOCTYPE html><html>"), None);
        assert_eq!(found("<div><html>"), None);
        assert_eq!(found("<html-x>"), None);
    }

    #[test]
    fn lazy_item_stretches_past_its_first_closing() {
        assert_eq!(found("{{}}}<html"), Some(5));
        assert_eq!(found("{{{x}}}<html>"), Some(7));
    }

    #[test]
    fn doctype_reached_any_way_blocks_the_match() {
        assert_eq!(found("{{ a }}<!doctype html>{{ b }}<html>"), None);
        assert_eq!(found("<!-- x --><!doctypes><html>"), Some(21));
    }

    #[test]
    fn no_blowup_without_html() {
        let text = "{{ a }}".repeat(20_000);
        assert_eq!(found(&text), None);
    }

    #[test]
    fn the_exported_rule_still_holds_this_pattern() {
        let rule = crate::patterns::DATA_SET
            .rules
            .iter()
            .find(|r| r.name == "H007")
            .expect("H007");
        let crate::patterns::RuleKind::Patterns(patterns) = &rule.kind else {
            panic!("H007 is a pattern rule");
        };
        assert_eq!(patterns[0].pattern(), PATTERN);
    }
}
