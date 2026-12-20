//! Lossless HTML tag tokenization, ported from djLint's
//! `formatter/tokenizer.py`. Offsets are bytes.

use std::collections::HashSet;

use crate::text::{char_at, char_before, py_isspace};

#[derive(Clone, Debug)]
pub struct TagToken {
    pub start: usize,
    pub end: usize,
    pub name_start: usize,
    pub name_end: usize,
    pub attributes_end: usize,
    pub closing: bool,
    pub declaration: bool,
    pub self_closing: bool,
}

impl TagToken {
    pub fn name<'a>(&self, source: &'a str) -> &'a str {
        &source[self.name_start..self.name_end]
    }
}

const LONGEST_BRACE_RUN: usize = 4;

fn find_from(source: &str, needle: &str, start: usize) -> Option<usize> {
    if start > source.len() {
        return None;
    }
    source[start..].find(needle).map(|i| i + start)
}

fn find_in(source: &str, needle: &str, start: usize, stop: usize) -> Option<usize> {
    let stop = stop.min(source.len());
    if start > stop {
        return None;
    }
    source[start..stop].find(needle).map(|i| i + start)
}

fn byte(source: &str, i: usize) -> Option<u8> {
    source.as_bytes().get(i).copied()
}

fn after_mako_expression(
    source: &str,
    start: usize,
    unclosed: &mut HashSet<usize>,
) -> Option<usize> {
    if unclosed.contains(&start) {
        return None;
    }
    let bytes = source.as_bytes();
    let mut depth: i64 = 1;
    let mut quote: Option<u8> = None;
    let mut cursor = start + 2;
    let length = bytes.len();
    let mut inner: Vec<(usize, i64, usize)> = Vec::new();
    let mut depths: Vec<i64> = Vec::new();
    while cursor < length {
        let ch = bytes[cursor];
        if let Some(q) = quote {
            if ch == b'\\' {
                cursor += 2;
                continue;
            }
            if ch == q {
                quote = None;
            }
        } else if ch == b'"' || ch == b'\'' {
            quote = Some(ch);
        } else if ch == b'{' {
            if cursor > 0 && bytes[cursor - 1] == b'$' {
                inner.push((cursor - 1, depth, depths.len()));
            }
            depth += 1;
        } else if ch == b'}' {
            depth -= 1;
            if depth == 0 {
                return Some(cursor + 1);
            }
            depths.push(depth);
        }
        cursor += 1;
    }
    unclosed.insert(start);
    let mut lowest = vec![length as i64; depths.len() + 1];
    for index in (0..depths.len()).rev() {
        lowest[index] = depths[index].min(lowest[index + 1]);
    }
    for (opener, at, seen) in inner {
        if lowest[seen] > at {
            unclosed.insert(opener);
        }
    }
    None
}

fn starts_markup(source: &str, index: usize) -> bool {
    matches!(byte(source, index), Some(b'<') | Some(b'>'))
}

fn after_delimited(source: &str, start: usize, opening: &str, closing: &str) -> Option<usize> {
    let after_opening = start + opening.len();
    let stop = match find_from(source, opening, after_opening) {
        None => source.len(),
        Some(nested) => nested + closing.len() - 1,
    };
    find_in(source, closing, after_opening, stop).map(|end| end + closing.len())
}

fn after_brace_run_expression(source: &str, start: usize) -> Option<usize> {
    let mut open_length = 2;
    while open_length < LONGEST_BRACE_RUN && byte(source, start + open_length) == Some(b'{') {
        open_length += 1;
    }
    if starts_markup(source, start + open_length) {
        return None;
    }
    let opening = &source[start..start + open_length];
    let closing = "}".repeat(open_length);
    after_delimited(source, start, opening, &closing)
}

pub fn after_template(source: &str, start: usize, unclosed: &mut HashSet<usize>) -> Option<usize> {
    let rest = &source.as_bytes()[start.min(source.len())..];
    if rest.starts_with(b"${") {
        return after_mako_expression(source, start, unclosed);
    }
    if rest.starts_with(b"{{") {
        return after_brace_run_expression(source, start);
    }
    let closing = if rest.starts_with(b"{%") {
        "%}"
    } else if rest.starts_with(b"{#") {
        "#}"
    } else {
        return None;
    };
    if closing == "%}" {
        let at = if matches!(byte(source, start + 2), Some(b'-') | Some(b'+')) {
            start + 3
        } else {
            start + 2
        };
        if starts_markup(source, at) {
            return None;
        }
    }
    after_delimited(source, start, &source[start..start + 2], closing)
}

fn has_bare_gt(source: &str, start: usize, end: usize) -> bool {
    let bytes = source.as_bytes();
    let mut quote: Option<u8> = None;
    let mut gt_in_quote = false;
    let mut cursor = start;
    while cursor < end {
        let ch = bytes[cursor];
        if let Some(q) = quote {
            if ch == b'\\' {
                cursor += 1;
            } else if ch == q {
                quote = None;
                gt_in_quote = false;
            } else if ch == b'>' {
                gt_in_quote = true;
            }
        } else if ch == b'"' || ch == b'\'' {
            quote = Some(ch);
        } else if ch == b'>' {
            return true;
        }
        cursor += 1;
    }
    gt_in_quote
}

/// The next "{" or "${" position in [start, stop).
fn next_template_opener(source: &str, start: usize, stop: usize) -> Option<usize> {
    let brace = find_in(source, "{", start, stop)?;
    if brace > start && source.as_bytes()[brace - 1] == b'$' {
        Some(brace - 1)
    } else {
        Some(brace)
    }
}

fn enclosing_template_end(
    source: &str,
    start: usize,
    lt: usize,
    unclosed: &mut HashSet<usize>,
) -> Option<usize> {
    let mut cursor = start;
    while cursor < lt {
        let opener = next_template_opener(source, cursor, lt)?;
        match after_template(source, opener, unclosed) {
            None => cursor = opener + 1,
            Some(after) if after > lt => return Some(after),
            Some(after) => cursor = after,
        }
    }
    None
}

fn opens_a_value(source: &str, name_end: usize, cursor: usize) -> bool {
    // Step back over whitespace (no further than the name's end) to the
    // character before the quote.
    let mut back = cursor;
    loop {
        match char_before(source, back) {
            Some((c, at)) if at > name_end && py_isspace(c) => back = at,
            Some((c, _)) => return c == '=',
            None => return false,
        }
    }
}

/// Trim whitespace back from `end` towards `floor`.
fn trim_back(source: &str, mut end: usize, floor: usize) -> usize {
    while end > floor {
        match char_before(source, end) {
            Some((c, at)) if py_isspace(c) => end = at,
            _ => break,
        }
    }
    end
}

/// `source.find(needle, start)` for starts that only grow, remembering the
/// last answer: a thousand unclosed `<!--` then cost one search, not a
/// thousand searches to the end of the file.
struct CachedFind {
    needle: &'static str,
    /// (searched from, found at)
    last: Option<(usize, Option<usize>)>,
}

impl CachedFind {
    fn new(needle: &'static str) -> Self {
        CachedFind { needle, last: None }
    }

    fn find(&mut self, source: &str, start: usize) -> Option<usize> {
        if let Some((from, found)) = self.last {
            if from <= start {
                match found {
                    None => return None,
                    Some(at) if at >= start => return Some(at),
                    Some(_) => {}
                }
            }
        }
        let found = find_from(source, self.needle, start);
        self.last = Some((start, found));
        found
    }
}

pub fn tokenize_tags(source: &str) -> Vec<TagToken> {
    let mut tokens = Vec::new();
    let has_templates = source.contains('{');
    let mut unclosed: HashSet<usize> = HashSet::new();
    let bytes = source.as_bytes();
    let length = bytes.len();
    let mut search_from = 0;
    let mut comment_end = CachedFind::new("-->");
    let mut cdata_end = CachedFind::new("]]>");
    'outer: while let Some(start) = find_from(source, "<", search_from) {
        if has_templates {
            if let Some(end) = enclosing_template_end(source, search_from, start, &mut unclosed) {
                search_from = end;
                continue;
            }
        }
        let marker = byte(source, start + 1);
        let closing = marker == Some(b'/');
        let declaration = marker == Some(b'!');
        if declaration {
            if bytes[start..].starts_with(b"<!--") {
                match comment_end.find(source, start + 4) {
                    None => search_from = start + 4,
                    Some(e) => search_from = e + 3,
                }
                continue;
            }
            if bytes[start..].starts_with(b"<![CDATA[") {
                match cdata_end.find(source, start + 9) {
                    None => search_from = start + 9,
                    Some(e) => search_from = e + 3,
                }
                continue;
            }
        }

        let mut name_start = start + 1;
        if closing || declaration {
            name_start += 1;
        }
        if name_start >= length {
            search_from = start + 1;
            continue;
        }

        let first = char_at(source, name_start).unwrap_or('\0');
        let name_end;
        if first.is_alphabetic() {
            let mut i = name_start + first.len_utf8();
            while i < length {
                let c = char_at(source, i).unwrap();
                if c == '/' || c == '>' || c == '{' || py_isspace(c) {
                    break;
                }
                i += c.len_utf8();
            }
            name_end = i;
        } else {
            let named = if has_templates && (first == '{' || first == '$') {
                after_template(source, name_start, &mut unclosed)
            } else {
                None
            };
            match named {
                None => {
                    search_from = start + 1;
                    continue;
                }
                Some(e) => name_end = e,
            }
        }

        let mut quote: Option<u8> = None;
        let mut quote_end: isize = -1;
        let mut cursor = name_end;
        while cursor < length {
            if let Some(q) = quote {
                if quote_end < cursor as isize {
                    match find_from(source, if q == b'"' { "\"" } else { "'" }, cursor) {
                        None => return tokens,
                        Some(e) => quote_end = e as isize,
                    }
                }
                cursor = match next_template_opener(source, cursor, quote_end as usize) {
                    None => quote_end as usize,
                    Some(o) => o,
                };
            }

            let ch = bytes[cursor];
            if ch == b'>' {
                let mut attributes_end = trim_back(source, cursor, name_end);
                let self_closing = attributes_end > 0
                    && bytes.get(attributes_end - 1) == Some(&b'/')
                    && attributes_end - 1 >= start;
                if self_closing {
                    attributes_end -= 1;
                    attributes_end = trim_back(source, attributes_end, name_end);
                }
                tokens.push(TagToken {
                    start,
                    end: cursor + 1,
                    name_start,
                    name_end,
                    attributes_end,
                    closing,
                    declaration,
                    self_closing,
                });
                search_from = cursor + 1;
                continue 'outer;
            }

            if ch == b'$' || ch == b'{' {
                let template_end = after_template(source, cursor, &mut unclosed);
                let spans_tag_end = match template_end {
                    Some(te) => {
                        quote.is_some()
                            && ch != b'$'
                            && find_in(source, ">", cursor, te).is_some()
                            && has_bare_gt(source, cursor, te)
                    }
                    None => false,
                };
                if let Some(te) = template_end {
                    if !spans_tag_end {
                        cursor = te;
                        continue;
                    }
                }
            }

            if ch == b'"' || ch == b'\'' {
                if quote.is_some() {
                    quote = None;
                } else if opens_a_value(source, name_end, cursor) {
                    quote = Some(ch);
                }
            } else if (ch == b'{' || ch == b'}') && quote.is_none() {
                search_from = start + 1;
                continue 'outer;
            }
            cursor += 1;
        }
        return tokens;
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(src: &str) -> Vec<String> {
        tokenize_tags(src)
            .iter()
            .map(|t| t.name(src).to_string())
            .collect()
    }

    #[test]
    fn simple_tags() {
        assert_eq!(
            names("<div class=\"a\"><br/></div>"),
            vec!["div", "br", "div"]
        );
        let t = &tokenize_tags("<br />")[0];
        assert!(t.self_closing);
        assert_eq!(t.attributes_end, 3);
    }

    #[test]
    fn template_in_value_does_not_end_tag() {
        let src = r#"<a title="{% trans "don't" %}">x</a>"#;
        assert_eq!(names(src), vec!["a", "a"]);
        assert_eq!(tokenize_tags(src)[0].end, src.find('x').unwrap());
    }

    #[test]
    fn comments_are_skipped() {
        assert_eq!(names("<!-- <p> --><b>"), vec!["b"]);
    }
}
