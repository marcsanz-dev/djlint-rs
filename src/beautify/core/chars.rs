//! Character classes and string helpers with Python's semantics.
//!
//! The beautifiers were written against Python's `re` and `str`, whose
//! `\w`, `\d`, `\s`, `strip()` and `len()` are defined on Unicode code
//! points by Python's own Unicode database. The tables in `tables.rs` are
//! generated from that database, so these predicates answer exactly as
//! Python does.

use super::tables;

/// Whether `c` falls in one of the sorted, inclusive ranges of `table`.
pub fn in_table(c: char, table: &[(u32, u32)]) -> bool {
    let cp = c as u32;
    table
        .binary_search_by(|&(lo, hi)| {
            if hi < cp {
                std::cmp::Ordering::Less
            } else if lo > cp {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

/// Python's `\w`.
pub fn is_word(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphanumeric() || c == '_'
    } else {
        in_table(c, tables::WORD)
    }
}

/// Python's `\d`: any Unicode decimal digit, not only `0-9`.
pub fn is_digit(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_digit()
    } else {
        in_table(c, tables::DIGIT)
    }
}

/// Python's `\s`, which is also the set `str.strip()` removes. It differs
/// from Rust's `char::is_whitespace` (it includes U+001C..U+001F).
pub fn is_space(c: char) -> bool {
    if c.is_ascii() {
        matches!(
            c,
            '\t' | '\n' | '\x0b' | '\x0c' | '\r' | '\x1c'..='\x1f' | ' '
        )
    } else {
        in_table(c, tables::SPACE)
    }
}

/// The value of a Unicode decimal digit (`\d`), as Python's `int()` reads
/// it. Every range of the digit table starts at a zero digit.
pub fn digit_value(c: char) -> Option<u32> {
    if c.is_ascii_digit() {
        return Some(c as u32 - '0' as u32);
    }
    let cp = c as u32;
    tables::DIGIT
        .iter()
        .find(|&&(lo, hi)| lo <= cp && cp <= hi)
        .map(|&(lo, _)| (cp - lo) % 10)
}

/// The JavaScript line terminators of acorn's `newline` class.
pub fn is_js_newline(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// Python's `str.strip()`.
pub fn py_strip(s: &str) -> &str {
    s.trim_matches(is_space)
}

/// Python's `str.lstrip()`.
pub fn py_lstrip(s: &str) -> &str {
    s.trim_start_matches(is_space)
}

/// Python's `str.rstrip()`.
pub fn py_rstrip(s: &str) -> &str {
    s.trim_end_matches(is_space)
}

/// `len()` of a Python string: its number of code points.
pub fn py_len(s: &str) -> usize {
    if s.is_ascii() {
        s.len()
    } else {
        s.chars().count()
    }
}

/// Which characters end a line: JavaScript's four line terminators
/// (acorn's `lineBreak`, `\r\n|[\n\r\u2028\u2029]`), or only `\r` and
/// `\n` (the css beautifier's `\r\n|[\n\r]`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LineBreaks {
    Js,
    Css,
}

impl LineBreaks {
    fn is_break(self, c: char) -> bool {
        match self {
            LineBreaks::Js => is_js_newline(c),
            LineBreaks::Css => c == '\n' || c == '\r',
        }
    }

    /// Replaces every line break with `\n` (`re.sub(lineBreak, "\n", s)`).
    pub fn normalize(self, s: &str) -> String {
        if !s.chars().any(|c| c != '\n' && self.is_break(c)) {
            return s.to_string();
        }
        let mut out = String::with_capacity(s.len());
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\r' {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            } else if self.is_break(c) {
                out.push('\n');
            } else {
                out.push(c);
            }
        }
        out
    }

    /// Splits on the line breaks, as Python's `pattern.split` does.
    pub fn split(self, s: &str) -> Vec<&str> {
        let mut out = Vec::new();
        let mut start = 0;
        let mut iter = s.char_indices().peekable();
        while let Some((i, c)) = iter.next() {
            if self.is_break(c) {
                out.push(&s[start..i]);
                let mut end = i + c.len_utf8();
                if c == '\r'
                    && let Some(&(_, '\n')) = iter.peek()
                {
                    iter.next();
                    end += 1;
                }
                start = end;
            }
        }
        out.push(&s[start..]);
        out
    }

    /// The first line break of `s` (`lineBreak.search(s).group()`).
    pub fn first(self, s: &str) -> Option<&str> {
        let (i, c) = s.char_indices().find(|&(_, c)| self.is_break(c))?;
        if c == '\r' && s[i + 1..].starts_with('\n') {
            Some(&s[i..i + 2])
        } else {
            Some(&s[i..i + c.len_utf8()])
        }
    }

    /// Whether `s` holds a line break.
    pub fn any(self, s: &str) -> bool {
        s.chars().any(|c| self.is_break(c))
    }
}

/// The leading run of tabs and spaces (`re.search("^[\t ]*", s)`).
pub fn leading_blanks(s: &str) -> &str {
    let end = s.find(|c| c != '\t' && c != ' ').unwrap_or(s.len());
    &s[..end]
}

/// Python's `str * n`: the empty string for `n <= 0`.
pub fn repeat(s: &str, n: i64) -> String {
    if n <= 0 {
        String::new()
    } else {
        s.repeat(n as usize)
    }
}
