//! Matchers for the beautifiers' regular expressions, and the `Pattern`
//! reader built on them (`jsbeautifier/core/pattern.py`).
//!
//! Every regular expression jsbeautifier and cssbeautifier apply to the
//! source is simple enough to be matched by hand: a literal, a character
//! class, a short sequence, or an alternation of those. Hand-written
//! matchers work on the `char` slice directly, at code point positions,
//! with no regex engine and no conversion. Each one documents the Python
//! pattern it stands for.

use std::rc::Rc;

use super::inputscanner::InputScanner;

/// One regular expression.
#[derive(Clone)]
pub enum Pat {
    /// A literal string.
    Lit(&'static str),
    /// One character of a class (`[...]`).
    Class(fn(char) -> bool),
    /// A run of one or more characters of a class (`[...]+`).
    Run(fn(char) -> bool),
    /// A hand-written matcher: the end of a match starting at the given
    /// position, if there is one.
    Func(fn(&[char], usize) -> Option<usize>),
    /// An alternation (`(?:a|b|c)`): the first alternative that matches.
    Any(Rc<[Pat]>),
}

impl Pat {
    /// `pattern.match(text, pos)`: the end of a match starting at `pos`.
    pub fn match_at(&self, text: &[char], pos: usize) -> Option<usize> {
        match self {
            Pat::Lit(lit) => lit_at(text, pos, lit),
            Pat::Class(class) => text
                .get(pos)
                .copied()
                .filter(|&c| class(c))
                .map(|_| pos + 1),
            Pat::Run(class) => {
                let len = text[pos.min(text.len())..]
                    .iter()
                    .take_while(|&&c| class(c))
                    .count();
                (len > 0).then_some(pos + len)
            }
            Pat::Func(f) => f(text, pos),
            Pat::Any(alternatives) => alternatives.iter().find_map(|p| p.match_at(text, pos)),
        }
    }

    /// `pattern.search(text, pos)`: the first match at or after `pos`, as
    /// a `(start, end)` pair. None of these patterns matches the empty
    /// string, so the search stops at the last character.
    pub fn search(&self, text: &[char], pos: usize) -> Option<(usize, usize)> {
        match self {
            Pat::Class(class) | Pat::Run(class) => {
                let start = pos + text.get(pos..)?.iter().position(|&c| class(c))?;
                Some((start, self.match_at(text, start)?))
            }
            _ => (pos..text.len())
                .find_map(|start| self.match_at(text, start).map(|end| (start, end))),
        }
    }
}

/// The end of `lit` if it is found at `pos`.
pub fn lit_at(text: &[char], pos: usize, lit: &str) -> Option<usize> {
    let mut i = pos;
    for c in lit.chars() {
        if text.get(i) != Some(&c) {
            return None;
        }
        i += 1;
    }
    Some(i)
}

/// A reader of one kind of token: an optional starting pattern, then an
/// optional pattern to match or a pattern to read up to (or past).
#[derive(Clone, Default)]
pub struct Pattern {
    pub starting: Option<Pat>,
    pub matching: Option<Pat>,
    pub until: Option<Pat>,
    pub until_after: bool,
}

impl Pattern {
    pub fn new() -> Pattern {
        Pattern::default()
    }

    /// Reads the pattern at the cursor; the empty string if it does not
    /// match there.
    pub fn read(&self, input: &mut InputScanner) -> String {
        let mut result = input.read(self.starting.as_ref(), None, false);
        if self.starting.is_none() || !result.is_empty() {
            result.push_str(&input.read(
                self.matching.as_ref(),
                self.until.as_ref(),
                self.until_after,
            ));
        }
        result
    }

    /// The span of `matching` at the cursor, moving past it.
    pub fn read_match(&self, input: &mut InputScanner) -> Option<(usize, usize)> {
        input.match_pat(self.matching.as_ref()?)
    }

    pub fn until_after(&self, pattern: Pat) -> Pattern {
        Pattern {
            until_after: true,
            until: Some(pattern),
            ..self.clone()
        }
    }

    pub fn until(&self, pattern: Pat) -> Pattern {
        Pattern {
            until_after: false,
            until: Some(pattern),
            ..self.clone()
        }
    }

    pub fn starting_with(&self, pattern: Pat) -> Pattern {
        Pattern {
            starting: Some(pattern),
            ..self.clone()
        }
    }

    pub fn matching(&self, pattern: Pat) -> Pattern {
        Pattern {
            matching: Some(pattern),
            ..self.clone()
        }
    }
}
