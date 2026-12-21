//! The brackets and strings of one line of a template tag's value.

use crate::text::py_isspace;

/// What `_line_brackets` reads off a line.
pub struct LineBrackets {
    /// How many closing brackets the line starts with.
    pub leading: usize,
    /// How much the line changes the bracket depth.
    pub depth: i64,
    /// The lowest depth it reaches.
    lowest: i64,
    /// The quote still open at its end.
    pub quote: Option<char>,
}

impl LineBrackets {
    /// How many brackets of earlier lines it closes.
    pub fn closed(&self) -> usize {
        self.lowest.unsigned_abs() as usize
    }

    /// How many brackets it opens and leaves open.
    pub fn opened(&self) -> usize {
        (self.depth - self.lowest) as usize
    }
}

/// `_line_brackets`: a bracket inside a quoted string counts for nothing,
/// also when the string began on an earlier line, whose open quote is
/// passed in.
pub fn line_brackets(line: &str, mut quote: Option<char>) -> LineBrackets {
    let mut leading = 0;
    let mut depth = 0i64;
    let mut lowest = 0i64;
    let mut at_start = quote.is_none();
    let mut escaped = false;
    for c in line.chars() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == open {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => {
                quote = Some(c);
                at_start = false;
            }
            '(' | '[' | '{' => {
                depth += 1;
                at_start = false;
            }
            ')' | ']' | '}' => {
                depth -= 1;
                lowest = lowest.min(depth);
                if at_start {
                    leading += 1;
                }
            }
            c if !py_isspace(c) => at_start = false,
            _ => {}
        }
    }
    LineBrackets {
        leading,
        depth,
        lowest,
        quote,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_brackets_outside_strings() {
        let read = line_brackets(" ) ] , f('(', [", None);
        assert_eq!((read.leading, read.depth), (2, 0));
        assert_eq!((read.closed(), read.opened()), (2, 2));
        assert_eq!(read.quote, None);
    }

    #[test]
    fn follows_a_string_over_lines() {
        let read = line_brackets(r"a (\' b' )", Some('\''));
        assert_eq!((read.leading, read.depth), (0, -1));
        assert_eq!(line_brackets(r#"("a \" ("#, None).quote, Some('"'));
    }
}
