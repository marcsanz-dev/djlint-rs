//! The string tokens `tokenize.generate_tokens` finds in a text (as of
//! Python 3.12, whose f-strings are read as code rather than as one string).
//!
//! The text is mostly no valid Python, so what matters as much as the
//! strings is which texts the tokenizer gives up on.

use super::pyliteral::MAX_NESTING;

const MAX_INDENTS: usize = 100;
const MAX_NESTED_FSTRINGS: usize = 150;
const MAX_NESTED_EXPRESSIONS: i32 = 3;

/// A string token.
#[derive(Debug, PartialEq)]
pub struct StringToken {
    /// Where it starts and ends, as a 0-based row and a column, both
    /// counted in characters.
    pub start: (usize, usize),
    pub end: (usize, usize),
    pub text: String,
}

/// The string tokens of `source`. `None` where the tokenizer raises an
/// error.
pub fn string_tokens(source: &str) -> Option<Vec<StringToken>> {
    // A carriage return never gets here: line endings are normalised before
    // the document is formatted.
    if source.contains(['\0', '\r']) {
        return None;
    }
    let mut chars: Vec<char> = source.chars().collect();
    if chars.last().is_some_and(|&c| c != '\n') {
        chars.push('\n');
    }
    let mut tokenizer = Tokenizer {
        chars,
        pos: 0,
        at_line_start: true,
        nesting: 0,
        indents: vec![(0, 0)],
        fstrings: Vec::new(),
        strings: Vec::new(),
    };
    while tokenizer.pos < tokenizer.chars.len() {
        match tokenizer.fstrings.last() {
            Some(fstring) if fstring.in_text => tokenizer.fstring_text()?,
            _ => tokenizer.token()?,
        }
    }
    let in_text = tokenizer.fstrings.last().is_some_and(|f| f.in_text);
    if tokenizer.nesting > 0 || in_text {
        return None;
    }
    let mut line_starts = vec![0];
    let newlines = tokenizer.chars.iter().enumerate();
    line_starts.extend(newlines.filter(|(_, c)| **c == '\n').map(|(i, _)| i + 1));
    let position = |at: usize| {
        let row = line_starts.partition_point(|&start| start <= at) - 1;
        (row, at - line_starts[row])
    };
    let token = |&(start, end): &(usize, usize)| StringToken {
        start: position(start),
        end: position(end),
        text: tokenizer.chars[start..end].iter().collect(),
    };
    Some(tokenizer.strings.iter().map(token).collect())
}

/// An f-string being read.
struct FString {
    quote: char,
    quote_size: usize,
    /// Whether what comes next is its text rather than an expression.
    in_text: bool,
    /// The brackets open in its expressions.
    depth: i32,
    /// The depth outside the innermost expression, -1 outside all.
    expression_depth: i32,
    in_format_spec: bool,
    raw: bool,
}

struct Tokenizer {
    chars: Vec<char>,
    pos: usize,
    at_line_start: bool,
    /// How many brackets are open.
    nesting: usize,
    /// The indentation of the open blocks, with a tab reaching the next
    /// multiple of eight and counting as one; the two must agree.
    indents: Vec<(usize, usize)>,
    fstrings: Vec<FString>,
    /// Where each string found starts and ends.
    strings: Vec<(usize, usize)>,
}

fn starts_name(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || !c.is_ascii()
}

fn continues_name(c: char) -> bool {
    starts_name(c) || c.is_ascii_digit()
}

impl Tokenizer {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek();
        self.pos += usize::from(c.is_some());
        c
    }

    fn take(&mut self, c: char) -> bool {
        let found = self.peek() == Some(c);
        self.pos += usize::from(found);
        found
    }

    fn skip_while(&mut self, accepts: impl Fn(char) -> bool) {
        while self.peek().is_some_and(&accepts) {
            self.pos += 1;
        }
    }

    /// The rest of a backslash that joins the next line to this one.
    fn continue_line(&mut self) -> Option<()> {
        (self.next() == Some('\n') && self.peek().is_some()).then_some(())
    }

    /// Read the indentation of a line, and check it against that of the
    /// lines before.
    fn indentation(&mut self) -> Option<()> {
        self.at_line_start = false;
        let mut indent = (0, 0);
        let mut continued_column = 0;
        loop {
            match self.peek() {
                Some(' ') => indent = (indent.0 + 1, indent.1 + 1),
                Some('\t') => indent = ((indent.0 / 8 + 1) * 8, indent.1 + 1),
                Some('\x0c') => indent = (0, 0),
                Some('\\') => {
                    if continued_column == 0 {
                        continued_column = indent.0;
                    }
                    self.pos += 1;
                    self.continue_line()?;
                    continue;
                }
                _ => break,
            }
            self.pos += 1;
        }
        let is_blank = matches!(self.peek(), Some('#' | '\n'));
        if is_blank || self.nesting > 0 {
            if is_blank {
                self.skip_while(|c| c != '\n');
                self.pos += 1;
                self.at_line_start = true;
            }
            return Some(());
        }
        if continued_column > 0 {
            indent = (continued_column, continued_column);
        }
        let current = *self.indents.last()?;
        if indent.0 > current.0 {
            if self.indents.len() >= MAX_INDENTS || indent.1 <= current.1 {
                return None;
            }
            self.indents.push(indent);
            return Some(());
        }
        while self.indents.last()?.0 > indent.0 {
            self.indents.pop();
        }
        (*self.indents.last()? == indent).then_some(())
    }

    /// Read one token outside the text of an f-string.
    fn token(&mut self) -> Option<()> {
        if self.at_line_start {
            return self.indentation();
        }
        self.skip_while(|c| matches!(c, ' ' | '\t' | '\x0c'));
        let start = self.pos;
        let c = self.next()?;
        match c {
            '#' => {
                if !self.fstrings.is_empty() {
                    return None;
                }
                self.skip_while(|c| c != '\n');
            }
            '\n' => self.at_line_start = true,
            '\\' => self.continue_line()?,
            '"' | '\'' => self.string(start, c)?,
            '0'..='9' => self.number(c)?,
            '.' if self.chars[self.pos..].starts_with(&['.', '.']) => self.pos += 2,
            '.' if self.peek().is_some_and(|c| c.is_ascii_digit()) => self.fraction()?,
            c if starts_name(c) => self.name(start, c)?,
            '(' | '[' | '{' => {
                self.nesting += 1;
                if self.nesting > MAX_NESTING {
                    return None;
                }
                if let Some(fstring) = self.fstrings.last_mut() {
                    fstring.depth += 1;
                }
            }
            ')' | ']' | '}' => {
                self.nesting = self.nesting.saturating_sub(1);
                if let Some(fstring) = self.fstrings.last_mut() {
                    fstring.depth -= 1;
                    if fstring.depth < 0 {
                        return None;
                    }
                    if c == '}' && fstring.depth == fstring.expression_depth {
                        fstring.expression_depth -= 1;
                        fstring.in_text = true;
                        fstring.in_format_spec = false;
                    }
                }
            }
            ':' => {
                if let Some(fstring) = self.fstrings.last_mut()
                    && fstring.expression_depth >= 0
                    && fstring.depth - 1 == fstring.expression_depth
                {
                    fstring.in_text = true;
                    fstring.in_format_spec = true;
                }
            }
            c if c.is_ascii_control() => return None,
            _ => {}
        }
        Some(())
    }

    /// The rest of a name, or of a string with a prefix.
    fn name(&mut self, start: usize, first: char) -> Option<()> {
        let (mut b, mut r, mut u, mut f) = (false, false, false, false);
        let mut c = first;
        loop {
            match c.to_ascii_lowercase() {
                'b' if !(b || u || f) => b = true,
                'u' if !(b || u || r || f) => u = true,
                'r' if !(r || u) => r = true,
                'f' if !(f || b || u) => f = true,
                _ => break,
            }
            match self.peek() {
                Some(quote @ ('"' | '\'')) => {
                    self.pos += 1;
                    if f {
                        return self.fstring_start(quote, r);
                    }
                    return self.string(start, quote);
                }
                Some(next) if continues_name(next) => {
                    self.pos += 1;
                    c = next;
                }
                _ => break,
            }
        }
        self.skip_while(continues_name);
        Some(())
    }

    /// The size of the quotes that open here, the first one being read.
    fn quote_size(&mut self, quote: char) -> usize {
        if self.chars[self.pos..].starts_with(&[quote, quote]) {
            self.pos += 2;
            return 3;
        }
        1
    }

    fn string(&mut self, start: usize, quote: char) -> Option<()> {
        let size = self.quote_size(quote);
        let mut closing = 0;
        while closing < size {
            let c = self.next()?;
            if c == quote {
                closing += 1;
                continue;
            }
            closing = 0;
            if c == '\n' && size == 1 {
                return None;
            }
            if c == '\\' {
                self.next();
            }
        }
        self.strings.push((start, self.pos));
        Some(())
    }

    fn fstring_start(&mut self, quote: char, raw: bool) -> Option<()> {
        let quote_size = self.quote_size(quote);
        if self.fstrings.len() + 1 >= MAX_NESTED_FSTRINGS {
            return None;
        }
        self.fstrings.push(FString {
            quote,
            quote_size,
            in_text: true,
            depth: 0,
            expression_depth: -1,
            in_format_spec: false,
            raw,
        });
        Some(())
    }

    /// Read the text of the innermost f-string up to an expression, to the
    /// end of a format specification or to its closing quotes.
    fn fstring_text(&mut self) -> Option<()> {
        let fstring = self.fstrings.last_mut()?;
        let next = |at: usize| self.chars.get(at).copied();
        let mut closing = 0;
        loop {
            let in_format_spec = fstring.in_format_spec && fstring.expression_depth >= 0;
            let c = next(self.pos)?;
            if c == '\n' && fstring.quote_size == 1 {
                if !in_format_spec {
                    return None;
                }
                fstring.in_text = false;
                fstring.in_format_spec = false;
                return Some(());
            }
            self.pos += 1;
            if c == fstring.quote {
                closing += 1;
                if closing == fstring.quote_size {
                    self.fstrings.pop();
                    return Some(());
                }
                continue;
            }
            closing = 0;
            match c {
                '{' if next(self.pos) == Some('{') && !in_format_spec => self.pos += 1,
                '{' => {
                    self.pos -= 1;
                    fstring.expression_depth += 1;
                    fstring.in_text = false;
                    return (fstring.expression_depth < MAX_NESTED_EXPRESSIONS).then_some(());
                }
                '}' if next(self.pos) == Some('}') && !in_format_spec && fstring.depth == 0 => {
                    self.pos += 1;
                }
                '}' => {
                    self.pos -= 1;
                    fstring.in_text = false;
                    return Some(());
                }
                '\\' => match next(self.pos) {
                    // A brace is read as if nothing escaped it.
                    Some('{' | '}') => {}
                    Some('N') if !fstring.raw && next(self.pos + 1) == Some('{') => {
                        self.pos += 2;
                        while next(self.pos)? != '}' {
                            self.pos += 1;
                        }
                        self.pos += 1;
                    }
                    _ => self.pos += 1,
                },
                _ => {}
            }
        }
    }

    /// Digits after the first one, that single underscores may separate.
    fn more_digits(&mut self) -> Option<()> {
        loop {
            self.skip_while(|c| c.is_ascii_digit());
            if !self.take('_') {
                return Some(());
            }
            self.peek().filter(char::is_ascii_digit)?;
        }
    }

    /// The rest of a number. What follows it is not looked at, but for the
    /// digits its base does not have.
    fn number(&mut self, first: char) -> Option<()> {
        let radix = match self.peek() {
            Some('x' | 'X') if first == '0' => 16,
            Some('o' | 'O') if first == '0' => 8,
            Some('b' | 'B') if first == '0' => 2,
            _ => {
                self.more_digits()?;
                if self.take('.') {
                    return self.fraction();
                }
                return self.exponent();
            }
        };
        self.pos += 1;
        loop {
            self.take('_');
            self.peek().filter(|c| c.is_digit(radix))?;
            self.skip_while(|c| c.is_digit(radix));
            if self.peek() != Some('_') {
                break;
            }
        }
        (!self.peek().is_some_and(|c| c.is_ascii_digit())).then_some(())
    }

    /// The digits after the point of a number.
    fn fraction(&mut self) -> Option<()> {
        if self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.more_digits()?;
        }
        self.exponent()
    }

    fn exponent(&mut self) -> Option<()> {
        if matches!(self.peek(), Some('e' | 'E')) {
            let has_sign = matches!(self.chars.get(self.pos + 1), Some('+' | '-'));
            let digits = self.pos + 1 + usize::from(has_sign);
            if self.chars.get(digits).is_some_and(char::is_ascii_digit) {
                self.pos = digits;
                self.more_digits()?;
            } else if has_sign {
                return None;
            } else {
                // The "e" starts a name.
                return Some(());
            }
        }
        if matches!(self.peek(), Some('j' | 'J')) {
            self.pos += 1;
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(source: &str) -> Option<Vec<String>> {
        let tokens = string_tokens(source)?;
        Some(tokens.into_iter().map(|token| token.text).collect())
    }

    #[track_caller]
    fn same(source: &str, expected: &[&str]) {
        let found = strings(source).unwrap_or_else(|| panic!("{source:?} is no error"));
        assert_eq!(found, expected, "{source:?}");
    }

    #[test]
    fn finds_strings() {
        same("a='b' ~ rB\"c\\\"\" | d('')", &["'b'", "rB\"c\\\"\"", "''"]);
        same("bu'a' 1if'b' $ ? ! ) 'c'", &["'a'", "'b'", "'c'"]);
        same("'''a\n'' ' b'''", &["'''a\n'' ' b'''"]);
        same("'a' # 'b'\n'c' \\\n 'd'", &["'a'", "'c'", "'d'"]);
        same("é='ñ', 0777, 1e, 1²", &["'ñ'"]);
        same("...0b1B'' .0b1B''", &["B''", "''"]);
    }

    #[test]
    fn places_strings() {
        let tokens = string_tokens("ñ 'a\\\nb'\n").unwrap();
        assert_eq!((tokens[0].start, tokens[0].end), ((0, 2), (1, 2)));
    }

    #[test]
    fn reads_expressions_of_fstrings() {
        same("f'a{\"b\"}c' 'd'", &["\"b\"", "'d'"]);
        same("f'{{\"b\"}}' rf'''{'x':{'y'}>4}'''", &["'x'", "'y'"]);
        same("f'\\N{DASH}{'a'}'", &["'a'"]);
        same("f'{a:b{c:{'d'}}}'", &["'d'"]);
        same("f'{'a'] 'b'", &["'a'", "'b'"]);
        for source in [
            "f'}'",
            "f'{'",
            "f'{a)}'",
            "f'a",
            "f'{a#}'",
            "f'{a:{b:{c:{d}}}}'",
        ] {
            assert_eq!(strings(source), None, "{source:?}");
        }
    }

    #[test]
    fn gives_up_where_python_does() {
        for source in [
            "'a",
            "'''a'",
            "('a'",
            "'a\0'",
            "'a' \\",
            "'a' \\x",
            "1__0",
            "1_",
            "0x",
            "0b3",
            "0o18",
            "1e+",
            "\x01",
            "'a'\x0b",
            "'a'\n  'b'\n 'c'",
            "'a'\n\t'b'\n        'c'",
        ] {
            assert_eq!(strings(source), None, "{source:?}");
        }
    }
}
