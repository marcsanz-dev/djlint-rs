//! A thin wrapper over PCRE2 that reads Python `regex` flags.
//!
//! djLint's patterns are written for Python's `regex` module. PCRE2 supports
//! the same extended syntax they rely on (lookbehind, possessive
//! quantifiers, atomic groups, `\K`, `(*SKIP)(*FAIL)`, conditionals), so the
//! pattern strings are used as they are, with the flags translated.

use anyhow::{Context, Result};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use pcre2::bytes::{CaptureLocations, Regex, RegexBuilder};

/// Python `re`/`regex` flag values.
pub mod flags {
    pub const I: u32 = 2;
    pub const M: u32 = 8;
    pub const S: u32 = 16;
    pub const X: u32 = 64;
}

pub struct Re {
    inner: Regex,
    /// The pattern as djLint wrote it, before `fix_pattern`.
    source: String,
    py_flags: u32,
    /// `\G(?:pattern)`: matches only where the search starts (`re.match`).
    anchored: OnceLock<Regex>,
    /// `\G(?:pattern)(?!\G)`: as `anchored`, and never empty.
    anchored_nonempty: OnceLock<Regex>,
    /// Keys this regex's capture buffers in each thread's cache.
    id: u64,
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

impl Re {
    pub fn new(pattern: &str, py_flags: u32) -> Result<Re> {
        let inner = build(&fix_pattern(pattern), py_flags)?;
        Ok(Re {
            inner,
            source: pattern.to_string(),
            py_flags,
            anchored: OnceLock::new(),
            anchored_nonempty: OnceLock::new(),
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        })
    }

    /// The pattern as djLint wrote it.
    #[allow(dead_code)] // part of the porting API (docs/PORTING.md)
    pub fn pattern(&self) -> &str {
        &self.source
    }

    /// The Python flags it was compiled with.
    #[allow(dead_code)] // part of the porting API (docs/PORTING.md)
    pub fn py_flags(&self) -> u32 {
        self.py_flags
    }

    fn anchored(&self, nonempty: bool) -> &Regex {
        let cell = if nonempty {
            &self.anchored_nonempty
        } else {
            &self.anchored
        };
        // In a verbose pattern a newline ends a trailing comment; elsewhere
        // it would be a literal. The group keeps the numbering and the
        // scope of inline flags.
        let verbose =
            self.py_flags & flags::X != 0 || leading_inline_flags(&self.source).contains('x');
        let end = if verbose { "\n)" } else { ")" };
        let tail = if nonempty { "(?!\\G)" } else { "" };
        cell.get_or_init(|| {
            build(
                &format!("\\G(?:{}{end}{tail}", fix_pattern(&self.source)),
                self.py_flags,
            )
            .expect("an anchored copy of a pattern that compiles")
        })
    }

    /// `pattern.match(text, pos, endpos)`: a match starting exactly at
    /// `pos`, in `text[..endpos]`. Lookbehinds still see the text before
    /// `pos`.
    #[allow(dead_code)] // part of the porting API (docs/PORTING.md)
    pub fn match_at(&self, text: &str, pos: usize, endpos: usize) -> Option<Caps> {
        let anchored = self.anchored(false);
        self.with_locations(|locs| read_caps(anchored, locs, &text[..endpos], pos))
    }

    /// Run `f` with this thread's capture buffer for this regex. Making a
    /// buffer sets up a JIT stack, which costs more than most matches, and
    /// a buffer shared between threads would need a lock on every match.
    /// The anchored copies have the same groups, so one buffer serves all
    /// three regexes.
    fn with_locations<T>(&self, f: impl FnOnce(&mut CaptureLocations) -> T) -> T {
        // Taken out while in use, so a nested call cannot borrow it twice.
        let taken = LOCATIONS.with(|cache| cache.borrow_mut().remove(&self.id));
        let mut locs = taken.unwrap_or_else(|| self.inner.capture_locations());
        let out = f(&mut locs);
        LOCATIONS.with(|cache| cache.borrow_mut().insert(self.id, locs));
        out
    }

    /// Like `match_at`, with the span only.
    #[allow(dead_code)] // part of the porting API (docs/PORTING.md)
    pub fn match_span_at(&self, text: &str, pos: usize) -> Option<Span> {
        let anchored = self.anchored(false);
        self.with_locations(|locs| read_span(anchored, locs, text, pos))
    }
}

fn build(pattern: &str, py_flags: u32) -> Result<Regex> {
    RegexBuilder::new()
        .utf(true)
        .ucp(true)
        .jit_if_available(true)
        .max_jit_stack_size(Some(64 * 1024 * 1024))
        .caseless(py_flags & flags::I != 0)
        .multi_line(py_flags & flags::M != 0)
        .dotall(py_flags & flags::S != 0)
        .extended(py_flags & flags::X != 0)
        .build(pattern)
        .with_context(|| format!("compiling pattern {pattern:?}"))
}

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static LOCATIONS: RefCell<HashMap<u64, CaptureLocations>> = RefCell::new(HashMap::new());
}

fn read_span(re: &Regex, locs: &mut CaptureLocations, text: &str, start: usize) -> Option<Span> {
    let m = re
        .captures_read_at(locs, text.as_bytes(), start)
        .ok()
        .flatten()?;
    Some(Span {
        start: m.start(),
        end: m.end(),
    })
}

fn read_caps(re: &Regex, locs: &mut CaptureLocations, text: &str, start: usize) -> Option<Caps> {
    re.captures_read_at(locs, text.as_bytes(), start)
        .ok()
        .flatten()?;
    let spans = (0..locs.len())
        .map(|i| locs.get(i).map(|(s, e)| Span { start: s, end: e }))
        .collect();
    Some(Caps { spans })
}

impl Re {
    /// Every non-overlapping match, as `finditer` gives them.
    pub fn find_iter<'a>(&'a self, text: &'a str) -> impl Iterator<Item = Span> + 'a {
        self.with_locations(|locs| {
            self.finditer(text, |re, text, at| read_span(re, locs, text, at))
        })
        .into_iter()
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

    /// Python's `finditer` loop. After an empty match at `p`, Python tries
    /// a non-empty match starting at `p` before it moves on one character;
    /// an empty match right after a non-empty one is kept.
    fn finditer<T>(
        &self,
        text: &str,
        search: impl FnMut(&Regex, &str, usize) -> Option<T>,
    ) -> Vec<T>
    where
        T: HasSpan,
    {
        let mut out = Vec::new();
        self.finditer_each(text, search, |m| {
            out.push(m);
            true
        });
        out
    }

    /// The `finditer` loop, handing each match to `sink` until it returns
    /// false.
    fn finditer_each<T>(
        &self,
        text: &str,
        mut search: impl FnMut(&Regex, &str, usize) -> Option<T>,
        mut sink: impl FnMut(T) -> bool,
    ) where
        T: HasSpan,
    {
        let mut pos = 0;
        let mut empty_at: Option<usize> = None;
        while pos <= text.len() {
            let found = match empty_at {
                None => search(&self.inner, text, pos),
                Some(p) => search(self.anchored(true), text, p).or_else(|| {
                    let next = p + crate::text::char_at(text, p).map_or(1, char::len_utf8);
                    if next > text.len() {
                        None
                    } else {
                        search(&self.inner, text, next)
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

    /// The matches of `finditer` with all their groups, handed to `f` in
    /// order until it returns false.
    pub fn captures_each(&self, text: &str, f: impl FnMut(Caps) -> bool) {
        self.with_locations(|locs| {
            self.finditer_each(text, |re, text, at| read_caps(re, locs, text, at), f)
        })
    }

    /// The first match at or after `start`.
    pub fn find_at(&self, text: &str, start: usize) -> Option<Span> {
        self.with_locations(|locs| read_span(&self.inner, locs, text, start))
    }

    /// The index of a named group.
    pub fn group_index(&self, name: &str) -> Option<usize> {
        self.inner
            .capture_names()
            .iter()
            .position(|n| n.as_deref() == Some(name))
    }

    /// `pattern.search(text, pos)` with all groups.
    pub fn captures_at(&self, text: &str, start: usize) -> Option<Caps> {
        self.with_locations(|locs| read_caps(&self.inner, locs, text, start))
    }

    /// Every match with all its groups, as `finditer` gives them.
    pub fn captures_all(&self, text: &str) -> Vec<Caps> {
        self.with_locations(|locs| {
            self.finditer(text, |re, text, at| read_caps(re, locs, text, at))
        })
    }

    pub fn is_match(&self, text: &str) -> bool {
        self.find_at(text, 0).is_some()
    }

    /// Whether the pattern matches at the very start of `text` (`re.match`).
    pub fn match_start(&self, text: &str) -> Option<Span> {
        self.find_at(text, 0).filter(|s| s.start == 0)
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
fn fix_pattern(pattern: &str) -> String {
    let pattern = unicode_escapes(pattern);
    // PCRE2 limits how far a lookbehind may reach; Python's `regex` does not.
    // H024 looks back past any run of whitespace, which a bound this long
    // still covers in any real template.
    let pattern = pattern.replace(r"(?<!-[}%\#]\}\s*)", r"(?<!-[}%\#]\}\s{0,250})");
    // H007 steps over the junk before <html> with a repeated group of lazy
    // items (`{%.*?%}`, `{{.*?}}`, whitespace runs...) that can cover the
    // same text in exponentially many ways when no <html> follows. Python's
    // `regex` guards against that; PCRE2 does not. Each item is made atomic,
    // so it matches as little as it would first try and is not stretched
    // over a later closing delimiter. That differs only for a junk item that
    // has to swallow text past its first closing to reach <html>.
    pattern.replace(r"(?:\s+|<!--.*?-->", r"(?>\s+|<!--.*?-->")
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
    fn keep_out_moves_the_start() {
        let re = Re::new(r"ab\Kc", 0).unwrap();
        let m: Vec<_> = re.find_iter("xabc").collect();
        assert_eq!(m, vec![Span { start: 3, end: 4 }]);
    }
}
