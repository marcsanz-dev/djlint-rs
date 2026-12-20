//! The reader of the whitespace before a token
//! (`jsbeautifier/core/whitespacepattern.py`).

use super::chars::LineBreaks;
use super::inputscanner::InputScanner;
use super::pattern::Pat;

pub struct WhitespacePattern {
    /// The whitespace class, newlines included (`[<chars>\t <newlines>\n\r]+`).
    whitespace: Pat,
    /// What counts as a line break when counting lines.
    newlines: LineBreaks,
    /// How many line breaks the last read crossed.
    pub newline_count: usize,
    /// The whitespace after the last line break of the last read.
    pub whitespace_before_token: String,
}

impl WhitespacePattern {
    pub fn new(whitespace: fn(char) -> bool, newlines: LineBreaks) -> WhitespacePattern {
        WhitespacePattern {
            whitespace: Pat::Run(whitespace),
            newlines,
            newline_count: 0,
            whitespace_before_token: String::new(),
        }
    }

    /// Reads the whitespace at the cursor and records its shape.
    pub fn read(&mut self, input: &mut InputScanner) -> String {
        self.newline_count = 0;
        self.whitespace_before_token.clear();

        let resulting_string = input.read(Some(&self.whitespace), None, false);
        if resulting_string == " " {
            self.whitespace_before_token.push(' ');
        } else if !resulting_string.is_empty() {
            let lines = self.newlines.split(&resulting_string);
            self.newline_count = lines.len() - 1;
            self.whitespace_before_token
                .push_str(lines[lines.len() - 1]);
        }
        resulting_string
    }
}
