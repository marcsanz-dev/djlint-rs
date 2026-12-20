//! Identifier and line break classes, translated to Python from acorn
//! (`jsbeautifier/javascript/acorn.py`).
//!
//! Acorn was written by Marijn Haverbeke and released under an MIT
//! license. Its Unicode identifier classes were taken from Esprima by
//! Ariya Hidayat. The tables themselves are generated from the Python
//! package by `tools/gen_beautify_tables.py`.

use crate::beautify::core::chars::in_table;
use crate::beautify::core::tables::{IDENTIFIER_CHAR, IDENTIFIER_START};

/// A character that can start an identifier. Besides letters, `$` and
/// `_`, acorn here allows `#` (private names) and `@` (decorators).
pub fn is_identifier_start_char(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphabetic() || matches!(c, '#' | '$' | '@' | '_')
    } else {
        in_table(c, IDENTIFIER_START)
    }
}

/// A character that can continue an identifier (`@` and `#` cannot).
pub fn is_identifier_char(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphanumeric() || matches!(c, '$' | '_')
    } else {
        in_table(c, IDENTIFIER_CHAR)
    }
}

/// `\\u[0-9a-fA-F]{4}|\\u\{[0-9a-fA-F]+\}`: an escaped code point.
fn unicode_escape(text: &[char], pos: usize) -> Option<usize> {
    if text.get(pos) != Some(&'\\') || text.get(pos + 1) != Some(&'u') {
        return None;
    }
    let hex = |i: usize| text.get(i).is_some_and(char::is_ascii_hexdigit);
    let start = pos + 2;
    if (start..start + 4).all(hex) {
        return Some(start + 4);
    }
    if text.get(start) == Some(&'{') {
        let digits = (start + 1..).take_while(|&i| hex(i)).count();
        if digits > 0 && text.get(start + 1 + digits) == Some(&'}') {
            return Some(start + 2 + digits);
        }
    }
    None
}

/// `_identifierStart`: one escape or identifier start character.
pub fn identifier_start(text: &[char], pos: usize) -> Option<usize> {
    unicode_escape(text, pos).or_else(|| {
        text.get(pos)
            .filter(|&&c| is_identifier_start_char(c))
            .map(|_| pos + 1)
    })
}

/// One escape or identifier character.
fn identifier_part(text: &[char], pos: usize) -> Option<usize> {
    unicode_escape(text, pos).or_else(|| {
        text.get(pos)
            .filter(|&&c| is_identifier_char(c))
            .map(|_| pos + 1)
    })
}

/// The end of a run of identifier parts from `pos` (`_identifierChars`).
fn identifier_parts(text: &[char], mut pos: usize) -> usize {
    while let Some(end) = identifier_part(text, pos) {
        pos = end;
    }
    pos
}

/// `identifier`: a start then any number of identifier parts.
pub fn identifier(text: &[char], pos: usize) -> Option<usize> {
    identifier_start(text, pos).map(|end| identifier_parts(text, end))
}

/// `identifierMatch`: one or more identifier parts.
pub fn identifier_match(text: &[char], pos: usize) -> Option<usize> {
    let end = identifier_parts(text, pos);
    (end > pos).then_some(end)
}
