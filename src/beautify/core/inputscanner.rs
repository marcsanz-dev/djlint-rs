//! A cursor over the source text (`jsbeautifier/core/inputscanner.py`).
//!
//! Python strings are indexed by code point, and every position the
//! beautifiers keep is a code point index, so the text is held as a
//! `Vec<char>`: indexing stays O(1) and positions mean what they meant in
//! Python.

use std::sync::OnceLock;

use super::pattern::Pat;

pub struct InputScanner {
    input: Vec<char>,
    position: usize,
    /// The text as a `String` with the byte offset of every code point,
    /// built on first use for the rare patterns run through PCRE2.
    utf8: OnceLock<(String, Vec<usize>)>,
}

impl InputScanner {
    pub fn new(input: &str) -> InputScanner {
        InputScanner {
            input: input.chars().collect(),
            position: 0,
            utf8: OnceLock::new(),
        }
    }

    pub fn restart(&mut self) {
        self.position = 0;
    }

    pub fn back(&mut self) {
        if self.position > 0 {
            self.position -= 1;
        }
    }

    pub fn has_next(&self) -> bool {
        self.position < self.input.len()
    }

    pub fn next(&mut self) -> Option<char> {
        let val = self.input.get(self.position).copied();
        if val.is_some() {
            self.position += 1;
        }
        val
    }

    /// The character `index` places from the cursor (negative looks back).
    pub fn peek(&self, index: isize) -> Option<char> {
        let index = self.position as isize + index;
        if index >= 0 {
            self.input.get(index as usize).copied()
        } else {
            None
        }
    }

    /// Whether the character `index` places from the cursor is in a class
    /// (`testChar`).
    pub fn test_char(&self, class: fn(char) -> bool, index: isize) -> bool {
        self.peek(index).is_some_and(class)
    }

    /// `pattern.match` at the cursor, moving past the match.
    pub fn match_pat(&mut self, pattern: &Pat) -> Option<(usize, usize)> {
        if !self.has_next() {
            return None;
        }
        let end = pattern.match_at(&self.input, self.position)?;
        let start = self.position;
        self.position = end;
        Some((start, end))
    }

    /// `read(starting_pattern, until_pattern, until_after)`: the match of
    /// `starting` at the cursor, then (if it matched, or there was none to
    /// match) the text up to `until`.
    pub fn read(
        &mut self,
        starting: Option<&Pat>,
        until: Option<&Pat>,
        until_after: bool,
    ) -> String {
        let mut val = String::new();
        let mut matched = false;
        if let Some(starting) = starting
            && let Some((start, end)) = self.match_pat(starting)
        {
            val = self.slice(start, end);
            matched = true;
        }
        if let Some(until) = until
            && (matched || starting.is_none())
        {
            val.push_str(&self.read_until(until, until_after));
        }
        val
    }

    /// The text from the cursor to the next match of `pattern` (or to the
    /// end), including the match itself with `include_match`.
    pub fn read_until(&mut self, pattern: &Pat, include_match: bool) -> String {
        if !self.has_next() {
            return String::new();
        }
        let match_index = match pattern.search(&self.input, self.position) {
            Some((start, end)) => {
                if include_match {
                    end
                } else {
                    start
                }
            }
            None => self.input.len(),
        };
        let val = self.slice(self.position, match_index);
        self.position = match_index;
        val
    }

    pub fn read_until_after(&mut self, pattern: &Pat) -> String {
        self.read_until(pattern, true)
    }

    /// What `read_until_after` would return, without moving.
    pub fn peek_until_after(&mut self, pattern: &Pat) -> String {
        let start = self.position;
        let val = self.read_until_after(pattern);
        self.position = start;
        val
    }

    /// Whether the text just before the last character read, lowercased,
    /// is `test_val` (the css beautifier's `lookBack`).
    pub fn look_back(&self, test_val: &str) -> bool {
        let len = test_val.chars().count();
        let Some(start) = self.position.checked_sub(1) else {
            return false;
        };
        if start < len {
            return false;
        }
        let lowered: String = self.input[start - len..start]
            .iter()
            .flat_map(|c| c.to_lowercase())
            .collect();
        lowered == test_val
    }

    /// The text between two code point positions.
    pub fn slice(&self, start: usize, end: usize) -> String {
        self.input[start..end].iter().collect()
    }

    /// The text as UTF-8 and the cursor as a byte offset into it, for
    /// matching a PCRE2 pattern at the cursor.
    pub fn utf8_at_cursor(&self) -> (&str, usize) {
        let (text, offsets) = self.utf8_view();
        (text, offsets[self.position])
    }

    /// Moves the cursor to a byte offset of `utf8_at_cursor`'s text.
    pub fn seek_byte(&mut self, byte: usize) {
        let (_, offsets) = self.utf8_view();
        self.position = offsets.partition_point(|&b| b < byte);
    }

    fn utf8_view(&self) -> &(String, Vec<usize>) {
        self.utf8.get_or_init(|| {
            let mut text = String::with_capacity(self.input.len());
            let mut offsets = Vec::with_capacity(self.input.len() + 1);
            for &c in &self.input {
                offsets.push(text.len());
                text.push(c);
            }
            offsets.push(text.len());
            (text, offsets)
        })
    }
}
