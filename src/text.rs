//! Positions in a document, reported the way djLint reports them.
//!
//! Offsets are bytes everywhere inside the linter. djLint reports columns in
//! characters (Python string indexes), so they are converted only when a
//! finding is written out.

use std::sync::LazyLock;

use crate::re::Re;

/// Where each line starts and ends, as djLint's `(?:.*\n)|(?:[^\n]+$)` reads
/// lines: a line runs through its `\n`, and a last line without one counts
/// only if it is not empty.
pub struct Lines<'a> {
    text: &'a str,
    /// (start, end) byte offsets, `end` past the newline.
    spans: Vec<(usize, usize)>,
    /// The last (line index, byte offset, column) converted: findings come
    /// mostly in order, so counting on from there keeps a long line with
    /// many findings linear.
    last: std::cell::Cell<(usize, usize, usize)>,
}

impl<'a> Lines<'a> {
    pub fn new(text: &'a str) -> Lines<'a> {
        let mut spans = Vec::new();
        let mut start = 0;
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                spans.push((start, i + 1));
                start = i + 1;
            }
        }
        if start < text.len() {
            spans.push((start, text.len()));
        }
        Lines {
            text,
            spans,
            last: std::cell::Cell::new((usize::MAX, 0, 0)),
        }
    }

    /// The 1-based line and the 0-based character column of a byte offset,
    /// as djLint's `get_line` gives them.
    pub fn position(&self, offset: usize) -> Position {
        if self.spans.is_empty() {
            return Position {
                line: 1,
                column: char_len(&self.text[..offset.min(self.text.len())]),
            };
        }
        // bisect_right on the line ends
        let index = self
            .spans
            .partition_point(|&(_, end)| end <= offset)
            .min(self.spans.len() - 1);
        let (start, _) = self.spans[index];
        let offset = offset.min(self.text.len());
        let column = if offset < start {
            0
        } else {
            let (line, from, col) = self.last.get();
            let column = if line == index && from <= offset {
                col + char_len(&self.text[from..offset])
            } else {
                char_len(&self.text[start..offset])
            };
            self.last.set((index, offset, column));
            column
        };
        Position {
            line: index + 1,
            column,
        }
    }

    /// The byte offset of a 1-based line and character column, if the line
    /// exists.
    pub fn offset(&self, pos: Position) -> Option<usize> {
        if pos.line < 1 || pos.line > self.spans.len() {
            return None;
        }
        let index = pos.line - 1;
        let (start, _) = self.spans[index];
        let (line, from, col) = self.last.get();
        let offset = if line == index && col <= pos.column {
            advance_chars(self.text, from, pos.column - col)
        } else {
            advance_chars(self.text, start, pos.column)
        };
        if offset <= self.spans[index].1 {
            self.last.set((index, offset, pos.column));
        }
        Some(offset)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Position {
    pub line: usize,
    pub column: usize,
}

impl std::fmt::Display for Position {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.line, self.column)
    }
}

pub fn char_len(s: &str) -> usize {
    s.chars().count()
}

/// The byte offset `n` characters past `start` (clamped to the text).
pub fn advance_chars(text: &str, start: usize, n: usize) -> usize {
    match text[start..].char_indices().nth(n) {
        Some((i, _)) => start + i,
        None => text.len(),
    }
}

/// The character starting at byte `i`.
pub fn char_at(text: &str, i: usize) -> Option<char> {
    text.get(i..).and_then(|s| s.chars().next())
}

/// The character ending at byte `i`, and where it starts.
pub fn char_before(text: &str, i: usize) -> Option<(char, usize)> {
    text.get(..i)
        .and_then(|s| s.char_indices().next_back())
        .map(|(at, c)| (c, at))
}

/// The first `n` characters of `s`.
pub fn take_chars(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// Python's `str.strip()`: trims Unicode whitespace from both ends.
pub fn py_strip(s: &str) -> &str {
    s.trim_matches(py_isspace)
}

/// Python's `str.lstrip()`.
pub fn py_lstrip(s: &str) -> &str {
    s.trim_start_matches(py_isspace)
}

/// Python's `str.rstrip()`.
pub fn py_rstrip(s: &str) -> &str {
    s.trim_end_matches(py_isspace)
}

/// Python's `str.splitlines()`, which also breaks on form feeds, the
/// information separators, U+0085, U+2028 and U+2029.
pub fn py_splitlines(s: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut chars = s.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if !matches!(
            c,
            '\n' | '\r' | '\x0b' | '\x0c' | '\x1c'..='\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
        ) {
            continue;
        }
        lines.push(&s[start..i]);
        start = i + c.len_utf8();
        if c == '\r' && chars.next_if(|&(_, next)| next == '\n').is_some() {
            start += 1;
        }
    }
    if start < s.len() {
        lines.push(&s[start..]);
    }
    lines
}

/// Characters Python's `str.isspace()` accepts that Rust's `is_whitespace`
/// does not: the ASCII information separators.
fn is_py_space_extra(c: char) -> bool {
    matches!(c, '\x1c'..='\x1f')
}

pub fn py_isspace(c: char) -> bool {
    c.is_whitespace() || is_py_space_extra(c)
}

/// Python's `c.isalpha()`: a letter by its category, which leaves out what
/// Unicode only calls alphabetic, such as `Ⅷ`.
pub fn py_isalpha(c: char) -> bool {
    static LETTER: LazyLock<Re> = LazyLock::new(|| Re::new(r"\p{L}", 0).expect("a valid pattern"));
    if c.is_ascii() {
        return c.is_ascii_alphabetic();
    }
    c.is_alphabetic() && LETTER.is_match(c.encode_utf8(&mut [0; 4]))
}

/// The byte order mark a text starts with, or nothing, and the rest. Only the
/// first one is a mark: any after it is content.
pub fn split_byte_order_mark(text: &str) -> (&str, &str) {
    let mark = '\u{feff}';
    text.split_at(if text.starts_with(mark) {
        mark.len_utf8()
    } else {
        0
    })
}

/// Read a file the way Python's `Path.read_text(encoding="utf-8")` does:
/// universal newlines, so `\r\n` and a lone `\r` both become `\n`.
pub fn normalize_newlines(text: String) -> String {
    if !text.contains('\r') {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_are_pythons() {
        assert!("aZéß字ªʰ".chars().all(py_isalpha));
        assert!(!"5_-Ⅷⓐ\u{345}".chars().any(py_isalpha));
    }

    #[test]
    fn positions_match_djlint() {
        let lines = Lines::new("ab\ncd\n");
        assert_eq!(lines.position(0).to_string(), "1:0");
        assert_eq!(lines.position(3).to_string(), "2:0");
        assert_eq!(lines.position(4).to_string(), "2:1");
        // past the end stays on the last line
        assert_eq!(lines.position(6).to_string(), "2:3");
    }

    #[test]
    fn columns_count_characters() {
        let lines = Lines::new("ñañ<b>");
        assert_eq!(lines.position("ñañ".len()).to_string(), "1:3");
    }

    #[test]
    fn offsets_round_trip() {
        let text = "aé\nbç<x>";
        let lines = Lines::new(text);
        let off = text.find("<x>").unwrap();
        let pos = lines.position(off);
        assert_eq!(lines.offset(pos), Some(off));
    }
}
