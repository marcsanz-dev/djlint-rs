//! T042: Content outside a block is not rendered in a template that extends
//! another. Port of `djlint/rules/T042.py`.

pub const PORTED: bool = true;

use super::t027::{CapsReader, starts_at};
use crate::engine::{Doc, LintError};
use crate::patterns::{Rule, module_re};
use crate::text::take_chars;

/// `_tag_end`: the end of the tag at `start`, or None if it never closes.
/// Read by bytes: everything it looks for is ASCII.
fn tag_end(html: &str, start: usize, braces: bool) -> Option<usize> {
    let b = html.as_bytes();
    let closing: &[u8] = if braces { b"}}" } else { b"%}" };
    let mut quote = 0u8;
    let mut depth: i64 = 0;
    let mut index = start + 2;
    while index < b.len() {
        let ch = b[index];
        if quote != 0 {
            if ch == b'\\' {
                index += 1;
            } else if ch == quote {
                quote = 0;
            }
        } else if ch == b'"' || ch == b'\'' {
            quote = ch;
        } else if braces && ch == b'{' {
            depth += 1;
        } else if braces && ch == b'}' && depth != 0 {
            depth -= 1;
        } else if depth == 0 && starts_at(b, index, closing) {
            return Some(index + 2);
        }
        index += 1;
    }
    None
}

/// `_assigns`: whether a `{% set %}` tag assigns a value instead of opening
/// a body.
fn assigns(rest: &str) -> bool {
    let mut quote: Option<char> = None;
    let mut depth: i64 = 0;
    let mut previous: Option<char> = None;
    for (index, ch) in rest.char_indices() {
        if let Some(q) = quote {
            if ch == q && previous != Some('\\') {
                quote = None;
            }
        } else if ch == '"' || ch == '\'' {
            quote = Some(ch);
        } else if matches!(ch, '(' | '[' | '{') {
            depth += 1;
        } else if matches!(ch, ')' | ']' | '}') {
            depth -= 1;
        } else if ch == '='
            && depth <= 0
            && !matches!(previous, Some('=' | '!' | '<' | '>'))
            && !rest[index + 1..].starts_with('=')
        {
            return true;
        }
        previous = Some(ch);
    }
    false
}

/// `_captured_body`: the name of the captured body a tag opens or closes.
fn captured_body<'t>(reader: &mut CapsReader, tag: &'t str) -> Option<(&'t str, bool)> {
    let re = module_re("T042", "_CAPTURING_PATTERN");
    let c = reader.match_start(tag)?;
    let name = c.named(re, tag, "name").unwrap_or("");
    let closing = c.named_span(re, "end").is_some();
    if name == "set" && !closing && assigns(c.named(re, tag, "rest").unwrap_or("")) {
        return None;
    }
    Some((name, closing))
}

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let html = doc.html;
    let token_re = module_re("T042", "_TOKEN_PATTERN");
    let commented_re = module_re("T042", "_COMMENTED_TOKEN_PATTERN");
    let content_re = module_re("T042", "_CONTENT_PATTERN");
    let extends_re = module_re("T042", "_EXTENDS_PATTERN");
    let mut token_reader = CapsReader::new(token_re);
    let mut commented_reader = CapsReader::new(commented_re);
    let mut capturing_reader = CapsReader::new(module_re("T042", "_CAPTURING_PATTERN"));

    let mut errors = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut commented = false;
    let mut extended = false;
    let mut position = 0usize;
    let last_comment_close: isize = html.rfind("-->").map_or(-1, |i| i as isize);

    loop {
        let (pattern, reader) = if commented {
            (commented_re, &mut commented_reader)
        } else {
            (token_re, &mut token_reader)
        };
        let token = if position <= html.len() {
            reader.captures_at(html, position)
        } else {
            None
        };
        let text_end = token.as_ref().map_or(html.len(), |t| t.whole().start);
        if extended && stack.is_empty() && !commented && position <= text_end {
            // `_CONTENT_PATTERN.search(html, position, text_end)`
            if let Some(content) = content_re.find_at(&html[..text_end], position) {
                if !doc.inside_ignored_rule(content, &rule.name) {
                    errors.push(LintError {
                        code: rule.name.clone(),
                        line: doc.pos(content.start),
                        end: Some(doc.pos(content.end)),
                        match_text: take_chars(&html[content.start..content.end], 20).to_string(),
                        message: rule.message.clone(),
                    });
                }
            }
        }
        let Some(token) = token else { break };

        let whole = token.whole();
        let mut tag = &html[whole.start..whole.end];
        position = whole.end;
        if tag == "<!--" {
            commented = (whole.start as isize) < last_comment_close;
            continue;
        }
        if tag == "-->" {
            commented = false;
            continue;
        }

        if token.named_span(pattern, "hidden").is_none()
            && (tag.starts_with("{%") || tag.starts_with("{{"))
        {
            if let Some(end) = tag_end(html, whole.start, tag.as_bytes()[1] == b'{') {
                if end > position {
                    let longer = &html[whole.start..end];
                    // A tag reaching over another one has read a quote wrong.
                    if !longer[2..].contains("{%") && !longer[2..].contains("{{") {
                        position = end;
                        tag = longer;
                    }
                }
            }
        }

        if !extended {
            extended = extends_re.match_start(tag).is_some();
            if extended {
                continue;
            }
        }

        let Some((name, closing)) = captured_body(&mut capturing_reader, tag) else {
            continue;
        };
        if !closing {
            stack.push(name.to_string());
        } else if stack.iter().any(|n| n == name) {
            while stack.pop().as_deref() != Some(name) {}
        }
    }
    errors
}

#[cfg(test)]
mod tests {
    use crate::rules::t027::lint_rule;

    #[test]
    fn text_outside_blocks() {
        let html =
            "{% extends 'a' %}\nlost text\n{% block b %}kept{% endblock %}\n<p>also lost</p>";
        let found = lint_rule(html, "django", "T042");
        assert_eq!(found.len(), 2);
        assert_eq!(found[0], ("2:0".into(), "2:9".into(), "lost text".into()));
        assert_eq!(found[1].2, "<p>also lost</p>");
    }

    #[test]
    fn captured_bodies_and_comments() {
        let html =
            "{% extends 'a' %}{% set x %}kept{% endset %}{% set y = 1 %}<!-- hidden -->{# c #}";
        assert!(lint_rule(html, "jinja", "T042").is_empty());
    }

    #[test]
    fn assignment_detection() {
        assert!(super::assigns(" x = 1 "));
        assert!(!super::assigns(" body | indent(width=2) "));
        assert!(!super::assigns(" a == b "));
    }
}
