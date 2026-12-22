//! Python-flavoured regular expressions on PCRE2.
//!
//! djLint's patterns are written for Python's `regex` module. PCRE2 reads
//! the same extended syntax they rely on (lookbehind, possessive
//! quantifiers, atomic groups, `\K`, `(*SKIP)(*FAIL)`, conditionals), so the
//! pattern strings are used as they are, with Python's flags translated and
//! the few constructs that differ rewritten (`fix_pattern`). Iteration
//! follows Python's `finditer` exactly, empty matches included.

use std::sync::OnceLock;

use anyhow::{Result, anyhow};

use crate::pcre::{Code, MAX_LOOKBEHIND, options};

mod classes;
mod h007;
mod word;

/// Python `re`/`regex` flag values.
pub mod flags {
    pub const I: u32 = 2;
    pub const M: u32 = 8;
    pub const S: u32 = 16;
    pub const X: u32 = 64;
}

pub struct Re {
    code: Code,
    /// A hand-written matcher used in place of `code` for searches, for a
    /// pattern PCRE2 cannot run in reasonable time (see `h007`).
    native: Option<fn(&str, usize) -> Option<Span>>,
    /// The pattern as djLint wrote it, before `fix_pattern`.
    source: String,
    py_flags: u32,
    /// `\G(?:pattern)`: matches only where the search starts (`re.match`).
    anchored: OnceLock<Code>,
    /// `\G(?:pattern)(?!\G)`: as `anchored`, and never empty.
    anchored_nonempty: OnceLock<Code>,
}

/// A match as byte offsets into the text it was found in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

/// The groups of one match.
#[derive(Clone, Debug)]
pub struct Caps {
    pub spans: Vec<Option<Span>>,
}

impl Caps {
    pub fn whole(&self) -> Span {
        self.spans[0].expect("group 0 always takes part")
    }

    pub fn get(&self, i: usize) -> Option<Span> {
        self.spans.get(i).copied().flatten()
    }

    /// The text of a group, if it took part.
    pub fn text<'t>(&self, text: &'t str, i: usize) -> Option<&'t str> {
        self.get(i).map(|s| &text[s.start..s.end])
    }

    /// The text of a named group of `re`, if it took part.
    pub fn named<'t>(&self, re: &Re, text: &'t str, name: &str) -> Option<&'t str> {
        re.group_index(name).and_then(|i| self.text(text, i))
    }

    pub fn named_span(&self, re: &Re, name: &str) -> Option<Span> {
        re.group_index(name).and_then(|i| self.get(i))
    }
}

fn compile(pattern: &str, py_flags: u32) -> Result<Code> {
    let mut opts = 0;
    if py_flags & flags::I != 0 {
        opts |= options::CASELESS;
    }
    if py_flags & flags::M != 0 {
        // Python's `^` also matches after a line break that ends the text.
        opts |= options::MULTILINE | options::ALT_CIRCUMFLEX;
    }
    if py_flags & flags::S != 0 {
        opts |= options::DOTALL;
    }
    if py_flags & flags::X != 0 {
        opts |= options::EXTENDED;
    }
    Code::compile(pattern, opts).map_err(|e| anyhow!("compiling pattern {pattern:?}: {e}"))
}

/// A search that fails with an error (not "no match") is reported once per
/// run on stderr and treated as no match, as there is no better answer.
fn search<T>(code: &Code, text: &str, start: usize, read: impl FnOnce(&[usize]) -> T) -> Option<T> {
    match code.search(text, start, read) {
        Ok(found) => found,
        Err(error) => {
            static REPORTED: std::sync::Once = std::sync::Once::new();
            REPORTED.call_once(|| {
                eprintln!("djlint-rs: {error}; a pattern was treated as not matching.")
            });
            None
        }
    }
}

fn span_of(ovector: &[usize]) -> Span {
    Span {
        start: ovector[0],
        end: ovector[1],
    }
}

fn caps_of(ovector: &[usize]) -> Caps {
    Caps {
        spans: ovector
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| {
                (pair[0] != usize::MAX).then(|| Span {
                    start: pair[0],
                    end: pair[1],
                })
            })
            .collect(),
    }
}

impl Re {
    pub fn new(pattern: &str, py_flags: u32) -> Result<Re> {
        Ok(Re {
            code: compile(&fix_pattern(pattern, py_flags), py_flags)?,
            native: (pattern == h007::PATTERN && py_flags == flags::I | flags::S)
                .then_some(h007::find_at as fn(&str, usize) -> Option<Span>),
            source: pattern.to_string(),
            py_flags,
            anchored: OnceLock::new(),
            anchored_nonempty: OnceLock::new(),
        })
    }

    /// The pattern as djLint wrote it.
    pub fn pattern(&self) -> &str {
        &self.source
    }

    /// The Python flags it was compiled with.
    pub fn py_flags(&self) -> u32 {
        self.py_flags
    }

    fn anchored(&self, nonempty: bool) -> &Code {
        let cell = if nonempty {
            &self.anchored_nonempty
        } else {
            &self.anchored
        };
        cell.get_or_init(|| {
            // In a verbose pattern a newline ends a trailing comment;
            // elsewhere it would be a literal. The group keeps the
            // numbering and the scope of inline flags.
            let verbose = is_verbose(&self.source, self.py_flags);
            let end = if verbose { "\n)" } else { ")" };
            let tail = if nonempty { "(?!\\G)" } else { "" };
            compile(
                &format!(
                    "\\G(?:{}{end}{tail}",
                    fix_pattern(&self.source, self.py_flags)
                ),
                self.py_flags,
            )
            .expect("an anchored copy of a pattern that compiles")
        })
    }

    /// `pattern.match(text, pos, endpos)`: a match starting exactly at
    /// `pos`, in `text[..endpos]`. Lookbehinds still see the text before
    /// `pos`.
    pub fn match_at(&self, text: &str, pos: usize, endpos: usize) -> Option<Caps> {
        search(self.anchored(false), &text[..endpos], pos, caps_of)
    }

    /// Like `match_at` on the whole text, with the span only.
    pub fn match_span_at(&self, text: &str, pos: usize) -> Option<Span> {
        search(self.anchored(false), text, pos, span_of)
    }

    /// Whether the pattern matches at the very start of `text` (`re.match`).
    pub fn match_start(&self, text: &str) -> Option<Span> {
        self.match_span_at(text, 0)
    }

    /// `pattern.search(text, start)`, read through `read`.
    fn search_from<T>(&self, text: &str, start: usize, read: fn(&[usize]) -> T) -> Option<T> {
        match self.native {
            Some(find) => find(text, start).map(|m| read(&[m.start, m.end])),
            None => search(&self.code, text, start, read),
        }
    }

    /// The first match at or after `start` (`pattern.search(text, start)`).
    pub fn find_at(&self, text: &str, start: usize) -> Option<Span> {
        self.search_from(text, start, span_of)
    }

    /// `pattern.search(text, start)` with all groups.
    pub fn captures_at(&self, text: &str, start: usize) -> Option<Caps> {
        self.search_from(text, start, caps_of)
    }

    pub fn is_match(&self, text: &str) -> bool {
        self.find_at(text, 0).is_some()
    }

    /// Every non-overlapping match, as `finditer` gives them.
    pub fn find_iter<'a>(&'a self, text: &'a str) -> impl Iterator<Item = Span> + 'a {
        let mut out = Vec::new();
        self.finditer_each(text, 0, span_of, |m| {
            out.push(m);
            true
        });
        out.into_iter()
    }

    /// Every match with all its groups, as `finditer` gives them.
    pub fn captures_all(&self, text: &str) -> Vec<Caps> {
        let mut out = Vec::new();
        self.captures_each(text, |c| {
            out.push(c);
            true
        });
        out
    }

    /// The matches of `finditer` with all their groups, handed to `f` in
    /// order until it returns false.
    pub fn captures_each(&self, text: &str, f: impl FnMut(Caps) -> bool) {
        self.captures_each_from(text, 0, f);
    }

    /// `captures_each` for the matches from `start` on
    /// (`pattern.finditer(text, start)`).
    pub fn captures_each_from(&self, text: &str, start: usize, f: impl FnMut(Caps) -> bool) {
        self.finditer_each(text, start, caps_of, f)
    }

    /// Every match with the span of one capture group (if it took part).
    pub fn captures_iter<'a>(
        &'a self,
        text: &'a str,
        group: usize,
    ) -> impl Iterator<Item = (Span, Option<Span>)> + 'a {
        self.captures_all(text)
            .into_iter()
            .map(move |c| (c.whole(), c.get(group)))
    }

    /// `pattern.sub(replace, text)`: every match replaced by what
    /// `replace` makes of it.
    pub fn sub(&self, text: &str, mut replace: impl FnMut(&Caps) -> String) -> String {
        let mut out = String::new();
        let mut end = 0;
        self.captures_each(text, |caps| {
            let m = caps.whole();
            out.push_str(&text[end..m.start]);
            out.push_str(&replace(&caps));
            end = m.end;
            true
        });
        out.push_str(&text[end..]);
        out
    }

    /// Python's `finditer` loop. After an empty match at `p`, Python tries
    /// a non-empty match starting at `p` before it moves on one character;
    /// an empty match right after a non-empty one is kept.
    fn finditer_each<T: HasSpan>(
        &self,
        text: &str,
        start: usize,
        read: fn(&[usize]) -> T,
        mut sink: impl FnMut(T) -> bool,
    ) {
        let mut pos = start;
        let mut empty_at: Option<usize> = None;
        while pos <= text.len() {
            let found = match empty_at {
                None => self.search_from(text, pos, read),
                Some(p) => search(self.anchored(true), text, p, read).or_else(|| {
                    let next = p + crate::text::char_at(text, p).map_or(1, char::len_utf8);
                    if next > text.len() {
                        None
                    } else {
                        self.search_from(text, next, read)
                    }
                }),
            };
            let Some(m) = found else { break };
            let span = m.span();
            empty_at = (span.start == span.end).then_some(span.end);
            pos = span.end;
            if !sink(m) {
                break;
            }
        }
    }

    /// The index of a named group.
    pub fn group_index(&self, name: &str) -> Option<usize> {
        self.code
            .names()
            .iter()
            .position(|n| n.as_deref() == Some(name))
    }
}

/// The letters of a `(?imsx)` group at the very start of a pattern.
fn leading_inline_flags(pattern: &str) -> &str {
    pattern
        .strip_prefix("(?")
        .and_then(|rest| rest.find(')').map(|end| &rest[..end]))
        .filter(|f| !f.is_empty() && f.chars().all(|c| c.is_ascii_alphabetic()))
        .unwrap_or("")
}

trait HasSpan {
    fn span(&self) -> Span;
}

impl HasSpan for Span {
    fn span(&self) -> Span {
        *self
    }
}

impl HasSpan for Caps {
    fn span(&self) -> Span {
        self.whole()
    }
}

/// Rewrite the few constructs PCRE2 reads differently from Python `regex`.
fn fix_pattern(pattern: &str, py_flags: u32) -> String {
    let pattern = unicode_escapes(pattern);
    // djLint's ignored-block patterns skip a `{% endcomment %}` that closes
    // a `djlint:off` comment with a lookbehind of unbounded length, which
    // PCRE2 refuses. The lookbehind ends with the very tag just matched (it
    // can only start at the same `{%`), so it is the same test as looking
    // back from the tag's start for `djlint:off` and whitespace, bounded
    // as far as PCRE2 allows.
    let pattern = pattern.replace(
        r"{%[ ]+?endcomment[ ]+?%}(?<!djlint:off\s*?{%[ ]+endcomment[ ]+%})",
        &format!(
            r"(?={{%[ ]+?endcomment[ ]+?%}})(?<!djlint:off\s{{0,{}}}){{%[ ]+?endcomment[ ]+?%}}",
            MAX_LOOKBEHIND - 10
        ),
    );
    // PCRE2 needs a bound on how far a lookbehind may reach; Python's
    // `regex` does not. Some patterns look back past any run of whitespace,
    // or past a whole template tag; the bound is the longest PCRE2 accepts,
    // far past any real template's. PCRE2 tries every length of such a
    // lookbehind, so it is checked only where the attribute it guards
    // follows: the assertions all hold at one position, so their order does
    // not matter.
    //
    // In a template the whitespace is a few characters long, so a run of up
    // to 16 is checked first, and the bound tried only past that.
    let not_trimmed_within = |most: u32| format!(r"(?<!-[}}%\#]\}}\s{{0,{most}}})");
    let not_trimmed = format!(
        r"(?(?<=\S\s{{0,16}}){}|{})",
        not_trimmed_within(16),
        not_trimmed_within(MAX_LOOKBEHIND - 3)
    );
    let pattern = pattern
        .replace(
            r"(?<!-[}%\#]\}\s*)type\s*=",
            &format!(r"(?=type\s*=){not_trimmed}type\s*="),
        )
        .replace(
            r"(?:(?<=\s)|(?<=\s\{%[^{}]*[^-{}]%\}))",
            &format!(
                r"(?=\s*method\s*=)(?:(?<=\s)|(?<=%\}})(?<=\s\{{%[^{{}}]{{0,{}}}[^-{{}}]%\}}))",
                MAX_LOOKBEHIND - 6
            ),
        )
        .replace(r"(?<!-[}%\#]\}\s*)", &not_trimmed);
    classes::expand(
        &pattern,
        is_verbose(&pattern, py_flags),
        is_caseless(&pattern, py_flags),
    )
}

/// Whether whitespace and comments in the pattern are ignored.
fn is_verbose(pattern: &str, py_flags: u32) -> bool {
    py_flags & flags::X != 0 || leading_inline_flags(pattern).contains('x')
}

fn is_caseless(pattern: &str, py_flags: u32) -> bool {
    py_flags & flags::I != 0 || leading_inline_flags(pattern).contains('i')
}

/// Python writes a code point as `\uXXXX` or `\UXXXXXXXX`; PCRE2 as `\x{...}`.
fn unicode_escapes(pattern: &str) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::with_capacity(pattern.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\\' && i + 1 < chars.len() {
            let width = match chars[i + 1] {
                'u' => 4,
                'U' => 8,
                _ => 0,
            };
            let hex: String = chars.iter().skip(i + 2).take(width).collect();
            if width > 0 && hex.len() == width && hex.chars().all(|c| c.is_ascii_hexdigit()) {
                out.push_str(&format!("\\x{{{hex}}}"));
                i += 2 + width;
                continue;
            }
            // keep any other escape, including an escaped backslash, whole
            out.push(chars[i]);
            out.push(chars[i + 1]);
            i += 2;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn unicode_escape() {
        assert_eq!(super::unicode_escapes(r"[\s\ufeff]"), r"[\s\x{feff}]");
        assert_eq!(super::unicode_escapes(r"\\ufeff"), r"\\ufeff");
    }

    use super::*;

    #[test]
    fn python_flags() {
        let re = Re::new("a.b", flags::S | flags::I).unwrap();
        assert!(re.is_match("A\nB"));
        let re = Re::new("a.b", 0).unwrap();
        assert!(!re.is_match("a\nb"));
    }

    #[test]
    fn empty_matches_follow_python() {
        // re.finditer(r"a|", "ab") -> (0,1) (1,1) (2,2)
        let re = Re::new("a|", 0).unwrap();
        let m: Vec<_> = re.find_iter("ab").map(|s| (s.start, s.end)).collect();
        assert_eq!(m, vec![(0, 1), (1, 1), (2, 2)]);
        // re.finditer(r"|b", "ab") -> (0,0) (1,1) (1,2) (2,2)
        let re = Re::new("|b", 0).unwrap();
        let m: Vec<_> = re.find_iter("ab").map(|s| (s.start, s.end)).collect();
        assert_eq!(m, vec![(0, 0), (1, 1), (1, 2), (2, 2)]);
        assert_eq!(re.captures_all("ab").len(), 4);
    }

    #[test]
    fn anchored_match() {
        let re = Re::new(r"(?<=x)b+", 0).unwrap();
        assert_eq!(
            re.match_at("xbbb", 1, 3).map(|c| c.whole()),
            Some(Span { start: 1, end: 3 })
        );
        assert!(re.match_at("xab", 1, 3).is_none());
        let verbose = Re::new("b # comment", flags::X).unwrap();
        assert!(verbose.match_at("ab", 1, 2).is_some());
    }

    #[test]
    fn lines_start_after_every_break() {
        // regex.finditer("^", "a\n\n", regex.M) -> 0, 2, 3
        let re = Re::new("^", flags::M).unwrap();
        let starts: Vec<_> = re.find_iter("a\n\n").map(|m| m.start).collect();
        assert_eq!(starts, [0, 2, 3]);
    }

    #[test]
    fn trimming_tag_is_seen_past_any_whitespace() {
        let re = Re::new(r"(?<!-[}%\#]\}\s*)x", 0).unwrap();
        for blanks in [0, 1, 15, 16, 17, 40, 60_000] {
            let blanks = " ".repeat(blanks);
            assert!(
                !re.is_match(&format!("a -%}}{blanks}x")),
                "{}",
                blanks.len()
            );
            assert!(!re.is_match(&format!("-%}}{blanks}x")), "{}", blanks.len());
            assert!(re.is_match(&format!("a %}}{blanks}x")), "{}", blanks.len());
            assert!(re.is_match(&format!("{blanks}x")), "{}", blanks.len());
        }
    }

    #[test]
    fn keep_out_moves_the_start() {
        let re = Re::new(r"ab\Kc", 0).unwrap();
        let m: Vec<_> = re.find_iter("xabc").collect();
        assert_eq!(m, vec![Span { start: 3, end: 4 }]);
    }
}
