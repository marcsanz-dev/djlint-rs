//! A thin wrapper over PCRE2 that reads Python `regex` flags.
//!
//! djLint's patterns are written for Python's `regex` module. PCRE2 supports
//! the same extended syntax they rely on (lookbehind, possessive
//! quantifiers, atomic groups, `\K`, `(*SKIP)(*FAIL)`, conditionals), so the
//! pattern strings are used as they are, with the flags translated.

use anyhow::{Context, Result};
use pcre2::bytes::{Regex, RegexBuilder};

/// Python `re`/`regex` flag values.
pub mod flags {
    pub const I: u32 = 2;
    pub const M: u32 = 8;
    pub const S: u32 = 16;
    pub const X: u32 = 64;
}

pub struct Re {
    inner: Regex,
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
        let pattern = fix_pattern(pattern);
        let inner = RegexBuilder::new()
            .utf(true)
            .ucp(true)
            .jit_if_available(true)
            .max_jit_stack_size(Some(64 * 1024 * 1024))
            .caseless(py_flags & flags::I != 0)
            .multi_line(py_flags & flags::M != 0)
            .dotall(py_flags & flags::S != 0)
            .extended(py_flags & flags::X != 0)
            .build(&pattern)
            .with_context(|| format!("compiling pattern {pattern:?}"))?;
        Ok(Re { inner })
    }

    /// Every non-overlapping match, as `finditer` gives them.
    pub fn find_iter<'a>(&'a self, text: &'a str) -> impl Iterator<Item = Span> + 'a {
        self.inner
            .find_iter(text.as_bytes())
            .filter_map(|m| m.ok())
            .map(|m| Span { start: m.start(), end: m.end() })
    }

    /// Every match with the span of one capture group (if it took part).
    pub fn captures_iter<'a>(
        &'a self,
        text: &'a str,
        group: usize,
    ) -> impl Iterator<Item = (Span, Option<Span>)> + 'a {
        self.inner.captures_iter(text.as_bytes()).filter_map(|c| c.ok()).map(move |c| {
            let whole = c.get(0).expect("group 0 always exists");
            let g = c.get(group).map(|m| Span { start: m.start(), end: m.end() });
            (Span { start: whole.start(), end: whole.end() }, g)
        })
    }

    /// The first match at or after `start`.
    pub fn find_at(&self, text: &str, start: usize) -> Option<Span> {
        self.inner
            .find_at(text.as_bytes(), start)
            .ok()
            .flatten()
            .map(|m| Span { start: m.start(), end: m.end() })
    }

    /// The PCRE2 regex, for named groups and other advanced use.
    pub fn raw(&self) -> &Regex {
        &self.inner
    }

    /// The index of a named group.
    pub fn group_index(&self, name: &str) -> Option<usize> {
        self.inner.capture_names().iter().position(|n| n.as_deref() == Some(name))
    }

    /// `pattern.search(text, pos)` with all groups.
    pub fn captures_at(&self, text: &str, start: usize) -> Option<Caps> {
        let mut locs = self.inner.capture_locations();
        let m = self.inner.captures_read_at(&mut locs, text.as_bytes(), start).ok().flatten()?;
        let spans = (0..locs.len()).map(|i| locs.get(i).map(|(s, e)| Span { start: s, end: e })).collect();
        let _ = m;
        Some(Caps { spans })
    }

    /// Every match with all its groups, as `finditer` gives them.
    pub fn captures_all(&self, text: &str) -> Vec<Caps> {
        let mut out = Vec::new();
        let mut last_end = 0;
        let mut last_match: Option<usize> = None;
        while last_end <= text.len() {
            let Some(c) = self.captures_at(text, last_end) else { break };
            let whole = c.spans[0].expect("group 0");
            if whole.start == whole.end {
                // step past an empty match, to the next character boundary
                last_end = whole.end + crate::text::char_at(text, whole.end).map_or(1, char::len_utf8);
                if Some(whole.end) == last_match {
                    continue;
                }
            } else {
                last_end = whole.end;
            }
            last_match = Some(whole.end);
            out.push(c);
        }
        out
    }

    pub fn is_match(&self, text: &str) -> bool {
        self.inner.is_match(text.as_bytes()).unwrap_or(false)
    }

    /// Whether the pattern matches at the very start of `text` (`re.match`).
    pub fn match_start(&self, text: &str) -> Option<Span> {
        self.find_at(text, 0).filter(|s| s.start == 0)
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
    fn keep_out_moves_the_start() {
        let re = Re::new(r"ab\Kc", 0).unwrap();
        let m: Vec<_> = re.find_iter("xabc").collect();
        assert_eq!(m, vec![Span { start: 3, end: 4 }]);
    }
}
