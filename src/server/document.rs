//! Open documents, and places in them as the protocol counts them: lines
//! that end in `\n`, `\r\n` or a lone `\r`, and columns in UTF-16 units.

use super::protocol::{object, text};
use crate::engine::LintError;
use crate::python::PyValue;
use crate::text::advance_chars;

const SEVERITY_WARNING: i64 = 2;

pub struct Document {
    pub text: String,
    pub language: String,
    pub version: i64,
    /// Where each line of the protocol starts.
    starts: Vec<usize>,
    /// Where each line of djLint starts: it counts line feeds only, and the
    /// first line from after a byte order mark.
    finding_starts: Vec<usize>,
}

impl Document {
    pub fn new(text: String, language: String, version: i64) -> Document {
        let byte_order_mark = crate::text::split_byte_order_mark(&text).0;
        let finding_starts = std::iter::once(byte_order_mark.len())
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        Document {
            starts: line_starts(&text),
            finding_starts,
            text,
            language,
            version,
        }
    }

    /// Turn a line of djLint and a column in characters into a position.
    fn position(&self, line: usize, column: usize) -> PyValue {
        let index = line.min(self.finding_starts.len()).max(1) - 1;
        let offset = advance_chars(&self.text, self.finding_starts[index], column);
        let line = self.starts.partition_point(|&start| start <= offset) - 1;
        let start = self.starts[line];
        let end = *self.starts.get(line + 1).unwrap_or(&self.text.len());
        let content = self.text[start..end].trim_end_matches(['\r', '\n']);
        // an offset inside the line's ending is at the end of its content
        let before = &content[..(offset - start).min(content.len())];
        position(line, utf16_length(before))
    }

    pub fn diagnostic(&self, finding: &LintError) -> PyValue {
        let start = finding.line;
        let end = finding.end.unwrap_or(start);
        let range = object([
            ("start", self.position(start.line, start.column)),
            ("end", self.position(end.line, end.column)),
        ]);
        let mut entries = vec![
            ("range", range),
            ("severity", PyValue::Int(SEVERITY_WARNING)),
            ("code", text(&finding.code)),
            ("source", text("djLint")),
            ("message", text(&finding.message)),
        ];
        if is_rule_code(&finding.code) {
            let anchor = finding.code.to_lowercase();
            let href = format!("https://djlint.com/docs/linter/#{anchor}");
            entries.push(("codeDescription", object([("href", text(href))])));
        }
        PyValue::Dict(entries.into_iter().fold(
            crate::python::PyDict::new(),
            |mut diagnostic, (key, value)| {
                diagnostic.insert(key.to_string(), value);
                diagnostic
            },
        ))
    }
}

/// Whether a code has the form of djLint's own, which its site documents.
fn is_rule_code(code: &str) -> bool {
    let code = code.as_bytes();
    code.len() == 4 && code[0].is_ascii_uppercase() && code[1..].iter().all(u8::is_ascii_digit)
}

fn line_starts(text: &str) -> Vec<usize> {
    let bytes = text.as_bytes();
    let ends_line =
        |i: usize| bytes[i] == b'\n' || (bytes[i] == b'\r' && bytes.get(i + 1) != Some(&b'\n'));
    std::iter::once(0)
        .chain((0..bytes.len()).filter(|&i| ends_line(i)).map(|i| i + 1))
        .collect()
}

fn utf16_length(text: &str) -> usize {
    text.encode_utf16().count()
}

fn position(line: usize, character: usize) -> PyValue {
    object([
        ("line", PyValue::Int(line as i64)),
        ("character", PyValue::Int(character as i64)),
    ])
}

/// The edits that turn `old` into `new`: they replace only the lines that
/// differ, which keeps the cursor in place.
pub fn edits(old: &str, new: &str) -> Vec<PyValue> {
    if old == new {
        return Vec::new();
    }
    let edit = |start: PyValue, end: PyValue, new_text: &str| {
        vec![object([
            ("range", object([("start", start), ("end", end)])),
            ("newText", text(new_text)),
        ])]
    };
    let old_starts = line_starts(old);
    let last_line = old_starts.len() - 1;
    if old.replace("\r\n", "").contains('\r') {
        // editors differ on whether a lone CR ends a line
        let end = position(last_line, utf16_length(&old[old_starts[last_line]..]));
        return edit(position(0, 0), end, new);
    }
    let old_lines = lines(old, &old_starts);
    let new_lines = lines(new, &line_starts(new));
    let limit = old_lines.len().min(new_lines.len());
    let first = (0..limit)
        .take_while(|&i| old_lines[i] == new_lines[i])
        .count();
    let last = old_lines
        .iter()
        .rev()
        .zip(new_lines.iter().rev())
        .take(limit - first)
        .take_while(|(old, new)| old == new)
        .count();
    let end = if last == 0 {
        position(last_line, utf16_length(old_lines[last_line]))
    } else {
        position(old_lines.len() - last, 0)
    };
    let changed = new_lines[first..new_lines.len() - last].concat();
    edit(position(first, 0), end, &changed)
}

fn lines<'a>(text: &'a str, starts: &[usize]) -> Vec<&'a str> {
    let ends = starts[1..].iter().copied().chain([text.len()]);
    starts
        .iter()
        .zip(ends)
        .map(|(&start, end)| &text[start..end])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document(text: &str) -> Document {
        Document::new(text.to_string(), "html".to_string(), 1)
    }

    #[test]
    fn positions_count_utf16_units() {
        let doc = document("a\n😀é<b>\n");
        assert_eq!(doc.position(2, 2), position(1, 3));
        assert_eq!(doc.position(2, 99), position(2, 0));
        assert_eq!(doc.position(99, 0), position(2, 0));
    }

    #[test]
    fn a_byte_order_mark_counts_in_the_protocol_only() {
        let doc = document("\u{feff}<img>\n<img>");
        assert_eq!(doc.position(1, 0), position(0, 1));
        assert_eq!(doc.position(2, 0), position(1, 0));
    }

    #[test]
    fn a_lone_cr_ends_a_line_of_the_protocol_only() {
        let doc = document("a\rbc\nd");
        assert_eq!(doc.position(1, 3), position(1, 1));
        assert_eq!(doc.position(2, 0), position(2, 0));
    }

    #[test]
    fn edits_cover_the_lines_that_differ() {
        let edit = |old, new| edits(old, new).pop();
        let expected = |start: PyValue, end: PyValue, new: &str| {
            Some(object([
                ("range", object([("start", start), ("end", end)])),
                ("newText", text(new)),
            ]))
        };
        assert_eq!(edit("a\nb\n", "a\nb\n"), None);
        assert_eq!(
            edit("a\nb\nc\n", "a\nx\ny\nc\n"),
            expected(position(1, 0), position(2, 0), "x\ny\n")
        );
        assert_eq!(
            edit("a\nb", "a\nc"),
            expected(position(1, 0), position(1, 1), "c")
        );
        assert_eq!(
            edit("a\rb", "a\nb"),
            expected(position(0, 0), position(1, 1), "a\nb")
        );
    }
}
