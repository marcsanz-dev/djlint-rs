//! Python's `str.format` for `linter_output_format`.
//!
//! djLint checks the format with `string.Formatter().parse` and fills it in
//! with `str.format(filename=..., line=..., ...)`. This is a port of the
//! parser CPython uses (`MarkupIterator` in `unicode_format.h`), with its
//! error messages, and of the part of the format mini-language a string
//! takes: conversions (`!r`, `!s`, `!a`), indexing (`{code[0]}`), fill,
//! alignment, width and precision.

/// One piece of a format string: literal text, then maybe a field.
#[derive(Debug, PartialEq)]
pub struct Piece<'a> {
    pub literal: String,
    pub field: Option<Field<'a>>,
}

#[derive(Debug, PartialEq)]
pub struct Field<'a> {
    pub name: &'a str,
    pub conversion: Option<char>,
    pub spec: &'a str,
}

/// `string.Formatter().parse(text)`, or the `ValueError` it raises.
pub fn parse(text: &str) -> Result<Vec<Piece<'_>>, String> {
    let mut pieces = Vec::new();
    parse_into(text, &mut pieces)?;
    Ok(pieces)
}

/// The pieces up to the first error, and the error: Python's parser is an
/// iterator, which yields the pieces before the one it fails on.
fn parse_into<'a>(text: &'a str, pieces: &mut Vec<Piece<'a>>) -> Result<(), String> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let byte = |i: usize| chars.get(i).map_or(text.len(), |&(b, _)| b);
    let at = |i: usize| chars.get(i).map(|&(_, c)| c);
    let end = chars.len();
    let mut pos = 0;
    while pos < end {
        let start = pos;
        let mut c = '\0';
        let mut markup = false;
        while pos < end {
            c = chars[pos].1;
            pos += 1;
            if c == '{' || c == '}' {
                markup = true;
                break;
            }
        }
        let at_end = pos >= end;
        let mut len = pos - start;
        if c == '}' && markup && (at_end || at(pos) != Some('}')) {
            return Err("Single '}' encountered in format string".into());
        }
        if at_end && c == '{' && markup {
            return Err("Single '{' encountered in format string".into());
        }
        if !at_end && markup {
            if at(pos) == Some(c) {
                pos += 1;
                markup = false;
            } else {
                len -= 1;
            }
        }
        let literal = text[byte(start)..byte(start + len)].to_string();
        if !markup {
            pieces.push(Piece {
                literal,
                field: None,
            });
            continue;
        }
        // parse_field
        let name_start = pos;
        let mut c = '\0';
        while pos < end {
            c = chars[pos].1;
            pos += 1;
            match c {
                '{' => return Err("unexpected '{' in field name".into()),
                '[' => {
                    while pos < end && chars[pos].1 != ']' {
                        pos += 1;
                    }
                    continue;
                }
                '}' | ':' | '!' => break,
                _ => continue,
            }
        }
        let name_end = if matches!(c, '}' | ':' | '!') && pos > name_start {
            pos - 1
        } else {
            pos
        };
        let name = &text[byte(name_start)..byte(name_end)];
        let mut conversion = None;
        let mut spec = "";
        if c == '!' || c == ':' {
            let mut closed = false;
            if c == '!' {
                if pos >= end {
                    return Err("end of string while looking for conversion specifier".into());
                }
                conversion = Some(chars[pos].1);
                pos += 1;
                if pos < end {
                    let next = chars[pos].1;
                    pos += 1;
                    if next == '}' {
                        closed = true;
                    } else if next != ':' {
                        return Err("expected ':' after conversion specifier".into());
                    }
                }
            }
            if !closed {
                let spec_start = pos;
                let mut count = 1;
                let mut spec_end = None;
                while pos < end {
                    let ch = chars[pos].1;
                    pos += 1;
                    if ch == '{' {
                        count += 1;
                    } else if ch == '}' {
                        count -= 1;
                        if count == 0 {
                            spec_end = Some(pos - 1);
                            break;
                        }
                    }
                }
                let Some(spec_end) = spec_end else {
                    return Err("unmatched '{' in format spec".into());
                };
                spec = &text[byte(spec_start)..byte(spec_end)];
            }
        } else if c != '}' {
            return Err("expected '}' before end of string".into());
        }
        pieces.push(Piece {
            literal,
            field: Some(Field {
                name,
                conversion,
                spec,
            }),
        });
    }
    Ok(())
}

/// The names a format string looks up, in it and in its format specs; a
/// field such as `code[0]` or `message.upper` looks up `code` or `message`.
pub fn field_names(text: &str) -> Result<Vec<String>, String> {
    let mut pieces = Vec::new();
    let parsed = parse_into(text, &mut pieces);
    let mut out = Vec::new();
    for piece in pieces {
        if let Some(field) = piece.field {
            let name = field.name.split(['.', '[']).next().unwrap_or("");
            out.push(name.to_string());
            if !field.spec.is_empty() {
                out.extend(field_names(field.spec)?);
            }
        }
    }
    parsed.map(|()| out)
}

/// `template.format(**fields)`, or the exception Python raises, as
/// `"Type: message"`. The template has passed `field_names` already, so
/// every name it looks up is one of the fields.
pub fn format(template: &str, fields: &[(&str, String)]) -> Result<String, String> {
    let pieces = parse(template).map_err(|e| format!("ValueError: {e}"))?;
    let mut out = String::new();
    for piece in pieces {
        out.push_str(&piece.literal);
        let Some(field) = piece.field else { continue };
        let (base, mut rest) = match field.name.find(['.', '[']) {
            Some(i) => field.name.split_at(i),
            None => (field.name, ""),
        };
        let mut value = fields
            .iter()
            .find(|(n, _)| *n == base)
            .map(|(_, v)| v.clone())
            .ok_or_else(|| format!("KeyError: {}", crate::python::str_repr(base)))?;
        // `.name` and `[index]` lookups, left to right, on a str.
        while !rest.is_empty() {
            if let Some(after) = rest.strip_prefix('.') {
                let name_end = after.find(['.', '[']).unwrap_or(after.len());
                let name = &after[..name_end];
                return Err(format!(
                    "AttributeError: 'str' object has no attribute {}",
                    crate::python::str_repr(name)
                ));
            }
            let close = rest.find(']').unwrap_or(rest.len());
            let key = &rest[1..close];
            rest = rest.get(close + 1..).unwrap_or("");
            let Some(index) = (!key.is_empty() && key.bytes().all(|b| b.is_ascii_digit()))
                .then(|| key.parse::<usize>().ok())
                .flatten()
            else {
                return Err("TypeError: string indices must be integers, not 'str'".to_string());
            };
            value = value
                .chars()
                .nth(index)
                .map(String::from)
                .ok_or_else(|| "IndexError: string index out of range".to_string())?;
        }
        value = match field.conversion {
            None | Some('s') => value,
            Some('r') => crate::python::str_repr(&value),
            Some('a') => ascii_repr(&value),
            Some(other) => return Err(format!("ValueError: Unknown conversion specifier {other}")),
        };
        let spec = format(field.spec, fields)?;
        out.push_str(&apply_spec(&value, &spec).map_err(|e| format!("ValueError: {e}"))?);
    }
    Ok(out)
}

/// `ascii(text)`: `repr` with everything outside ASCII escaped.
fn ascii_repr(text: &str) -> String {
    let mut out = String::new();
    for c in crate::python::str_repr(text).chars() {
        let code = c as u32;
        if code < 0x80 {
            out.push(c);
        } else if code < 0x100 {
            out.push_str(&format!("\\x{code:02x}"));
        } else if code < 0x10000 {
            out.push_str(&format!("\\u{code:04x}"));
        } else {
            out.push_str(&format!("\\U{code:08x}"));
        }
    }
    out
}

/// `format(value, spec)` for a str, as CPython parses the spec
/// (`parse_internal_render_format_spec`):
/// `[[fill]align][sign][z][#][0][width][grouping][.precision][type]`,
/// with the errors it raises for what a string does not take.
fn apply_spec(value: &str, spec: &str) -> Result<String, String> {
    if spec.is_empty() {
        return Ok(value.to_string());
    }
    let chars: Vec<char> = spec.chars().collect();
    let is_align = |c: char| matches!(c, '<' | '>' | '^' | '=');
    let mut i = 0;
    let mut fill = ' ';
    let mut align = None;
    let mut fill_given = false;
    if chars.len() >= 2 && is_align(chars[1]) {
        fill = chars[0];
        align = Some(chars[1]);
        fill_given = true;
        i = 2;
    } else if is_align(chars[0]) {
        align = Some(chars[0]);
        i = 1;
    }
    let sign = matches!(chars.get(i), Some('+' | '-' | ' '));
    if sign {
        i += 1;
    }
    let no_neg_zero = chars.get(i) == Some(&'z');
    if no_neg_zero {
        i += 1;
    }
    let alternate = chars.get(i) == Some(&'#');
    if alternate {
        i += 1;
    }
    // The 0 flag pads with zeros; a string stays left-aligned.
    if chars.get(i) == Some(&'0') {
        if !fill_given {
            fill = '0';
        }
        i += 1;
    }
    let digits = |i: &mut usize| -> Result<Option<usize>, String> {
        let start = *i;
        let mut n: usize = 0;
        while let Some(d) = chars.get(*i).and_then(|c| c.to_digit(10)) {
            n = n
                .checked_mul(10)
                .and_then(|n| n.checked_add(d as usize))
                .filter(|n| *n <= isize::MAX as usize)
                .ok_or("Too many decimal digits in format string")?;
            *i += 1;
        }
        Ok((*i > start).then_some(n))
    };
    let width = digits(&mut i)?.unwrap_or(0);
    let mut grouping = None;
    if let Some(&c @ (',' | '_')) = chars.get(i) {
        grouping = Some(c);
        i += 1;
        if let Some(&other @ (',' | '_')) = chars.get(i)
            && other != c
        {
            return Err("Cannot specify both ',' and '_'.".to_string());
        }
        if chars.get(i) == Some(&c) {
            return Err(format!("Cannot specify '{c}' with '{c}'."));
        }
    }
    let mut precision = None;
    if chars.get(i) == Some(&'.') {
        i += 1;
        precision = Some(digits(&mut i)?.ok_or("Format specifier missing precision")?);
    }
    if chars.len() - i > 1 {
        return Err(format!(
            "Invalid format specifier '{spec}' for object of type 'str'"
        ));
    }
    let kind = chars.get(i).copied();
    if let Some(g) = grouping
        && !matches!(kind, Some('d' | 'e' | 'f' | 'g' | 'E' | 'G' | '%' | 'F'))
    {
        // with no type, a string's is 's'
        return Err(format!(
            "Cannot specify '{g}' with '{}'.",
            kind.unwrap_or('s')
        ));
    }
    if let Some(k) = kind
        && k != 's'
    {
        return Err(format!(
            "Unknown format code '{k}' for object of type 'str'"
        ));
    }
    if sign {
        return Err("Sign not allowed in string format specifier".to_string());
    }
    if no_neg_zero {
        return Err(
            "Negative zero coercion (z) not allowed in string format specifier".to_string(),
        );
    }
    if alternate {
        return Err("Alternate form (#) not allowed in string format specifier".to_string());
    }
    if align == Some('=') {
        return Err("'=' alignment not allowed in string format specifier".to_string());
    }
    let mut text: Vec<char> = value.chars().collect();
    if let Some(p) = precision {
        text.truncate(p);
    }
    let pad = width.saturating_sub(text.len());
    let (left, right) = match align {
        Some('>') => (pad, 0),
        Some('^') => (pad / 2, pad - pad / 2),
        _ => (0, pad),
    };
    let fill_str = |n: usize| std::iter::repeat_n(fill, n).collect::<String>();
    Ok(format!(
        "{}{}{}",
        fill_str(left),
        text.into_iter().collect::<String>(),
        fill_str(right)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_like_python() {
        assert_eq!(
            field_names("{code} {line:>{end}} {{x}}").unwrap(),
            ["code", "line", "end"]
        );
        assert_eq!(
            field_names("{code[0]}{message.upper}").unwrap(),
            ["code", "message"]
        );
        assert_eq!(
            parse("{code").unwrap_err(),
            "expected '}' before end of string"
        );
        assert_eq!(
            parse("a}").unwrap_err(),
            "Single '}' encountered in format string"
        );
        assert_eq!(
            parse("a{").unwrap_err(),
            "Single '{' encountered in format string"
        );
        assert_eq!(parse("{a:{b}").unwrap_err(), "unmatched '{' in format spec");
        assert_eq!(parse("{a{b}").unwrap_err(), "unexpected '{' in field name");
        assert_eq!(field_names("{}").unwrap(), [""]);
    }

    #[test]
    fn formats_like_python() {
        let fields = [("code", "H001".to_string()), ("line", "1:2".to_string())];
        let f = |t: &str| format(t, &fields);
        assert_eq!(f("{code}:{line} {{x}}").unwrap(), "H001:1:2 {x}");
        assert_eq!(f("{code:>6}|{code:.2}|{code[1]}").unwrap(), "  H001|H0|0");
        assert_eq!(f("{code!r}").unwrap(), "'H001'");
        assert_eq!(f("{code:*^8}").unwrap(), "**H001**");
        assert_eq!(f("{code:06}|{code:>06}").unwrap(), "H00100|00H001");
        assert_eq!(
            f("{code!x}").unwrap_err(),
            "ValueError: Unknown conversion specifier x"
        );
        assert_eq!(
            f("{code.x}").unwrap_err(),
            "AttributeError: 'str' object has no attribute 'x'"
        );
        assert_eq!(
            f("{code[9]}").unwrap_err(),
            "IndexError: string index out of range"
        );
        assert_eq!(
            f("{code[a]}").unwrap_err(),
            "TypeError: string indices must be integers, not 'str'"
        );
        assert_eq!(
            f("{code:{line}}").unwrap_err(),
            "ValueError: Invalid format specifier '1:2' for object of type 'str'"
        );
        assert_eq!(
            f("{code:d}").unwrap_err(),
            "ValueError: Unknown format code 'd' for object of type 'str'"
        );
        assert_eq!(
            f("{code:+}").unwrap_err(),
            "ValueError: Sign not allowed in string format specifier"
        );
        assert_eq!(
            f("{code:=5}").unwrap_err(),
            "ValueError: '=' alignment not allowed in string format specifier"
        );
        assert_eq!(
            f("{code:,}").unwrap_err(),
            "ValueError: Cannot specify ',' with 's'."
        );
        assert_eq!(
            f("{code:.}").unwrap_err(),
            "ValueError: Format specifier missing precision"
        );
    }
}
