//! The layout of `{% set %}` values and of the arguments of function calls,
//! read as data.

use super::re;
use crate::config::Config;
use crate::engine::Doc;
use crate::format::json5::{self, QuoteStyle};
use crate::format::pyliteral::{Literal, literal_eval};
use crate::format::pytokenize::string_tokens;
use crate::re::Caps;
use crate::text::{char_len, py_lstrip, py_rstrip, py_strip};

/// Lay out every set assignment and function call, as the options allow.
pub fn format_values(mut html: String, config: &Config) -> String {
    if !config.no_set_formatting && html.contains("{%") {
        let doc = Doc::new(&html, "", config);
        html = re("_SET_CONTENT_PATTERN").sub(&html, |caps| format_set(&doc, caps));
    }
    if !config.no_function_formatting && html.contains("{{") {
        let doc = Doc::new(&html, "", config);
        let pattern = re("_FUNCTION_CONTENT_PATTERN");
        let groups = FunctionGroups {
            indent: pattern.group_index("indent"),
            open: pattern.group_index("open"),
            name: pattern.group_index("name"),
            paren: pattern.group_index("paren"),
            index: pattern.group_index("index"),
            gap: pattern.group_index("gap"),
            close: pattern.group_index("close"),
        };
        let mut attribute_quotes = AttributeQuotes::default();
        html = pattern.sub(&html, |caps| {
            format_function(&doc, caps, &groups, &mut attribute_quotes)
        });
    }
    html
}

/// The quote style of a configuration (`_QUOTE_STYLES`).
fn preferred_quotes(config: &Config) -> QuoteStyle {
    if config.quote_style == "single" {
        QuoteStyle::PreferSingle
    } else {
        QuoteStyle::PreferDouble
    }
}

fn format_set(doc: &Doc, caps: &Caps) -> String {
    let group = |index| caps.text(doc.html, index).unwrap_or("");
    if doc.inside_ignored_block(caps.whole()) {
        return group(0).to_string();
    }
    let (leading_space, open_bracket, tag, close_bracket) =
        (group(1), group(2), group(3), group(5));
    let contents = py_strip(group(4));
    let contents = match contents.split_once('=') {
        None => contents.to_string(),
        Some((name, value)) => {
            let around = char_len(&format!("{open_bracket} {tag}  {close_bracket}"));
            let quotes = preferred_quotes(doc.config);
            let value = format_data(doc.config, value, around, leading_space, quotes, false);
            format!("{} = {value}", py_strip(name))
        }
    };
    format!("{leading_space}{open_bracket} {tag} {contents} {close_bracket}")
}

/// The numbers of the named groups of `_FUNCTION_CONTENT_PATTERN`.
struct FunctionGroups {
    indent: Option<usize>,
    open: Option<usize>,
    name: Option<usize>,
    paren: Option<usize>,
    index: Option<usize>,
    gap: Option<usize>,
    close: Option<usize>,
}

fn format_function(
    doc: &Doc,
    caps: &Caps,
    groups: &FunctionGroups,
    attribute_quotes: &mut AttributeQuotes,
) -> String {
    if doc.inside_ignored_block(caps.whole()) {
        return caps.text(doc.html, 0).unwrap_or("").to_string();
    }
    let group = |index: Option<usize>| index.and_then(|i| caps.text(doc.html, i)).unwrap_or("");
    let indent = group(groups.indent);
    let open_bracket = group(groups.open);
    let name = group(groups.name);
    let tag = py_strip(name);
    let index = group(groups.index);
    let close_bracket = group(groups.close);
    // A call written on a line of its own after the "{{" stays there, as the
    // closing "}}" does: its lines were indented for that layout, and
    // lifting the call onto the "{{" line left them a level too deep until
    // the next run. They are laid out from the call's own line.
    let name_gap = &name[..name.len() - py_lstrip(name).len()];
    let (opening_gap, leading_space) = match (name_gap.find('\n'), name_gap.rfind('\n')) {
        (Some(first), Some(last)) => (&name_gap[first..], &name_gap[last + 1..]),
        _ => (" ", indent),
    };

    let mut quote_style = preferred_quotes(doc.config);
    let mut normalize_string_quotes = false;
    if doc.config.profile == "jinja" {
        let start = groups.open.and_then(|i| caps.get(i)).map_or(0, |m| m.start);
        let outer_quote = attribute_quotes.quote_at(doc.html, start);
        if let Some(outer_quote) = outer_quote {
            normalize_string_quotes = true;
            quote_style = if outer_quote == '"' {
                QuoteStyle::AlwaysSingle
            } else {
                QuoteStyle::AlwaysDouble
            };
        }
    }

    let paren = group(groups.paren);
    let contents = format_data(
        doc.config,
        &paren[1..paren.len() - 1],
        char_len(&format!("{open_bracket} {tag}() {close_bracket}")),
        leading_space,
        quote_style,
        normalize_string_quotes,
    );
    let closes_the_tag = close_bracket
        .trim_start_matches(['-', '+'])
        .starts_with("}}");
    let separator = if closes_the_tag {
        " "
    } else {
        group(groups.gap)
    };
    let closing_space = if contents.ends_with('\n') {
        leading_space
    } else {
        ""
    };
    format!(
        "{indent}{open_bracket}{opening_gap}{tag}({contents}{closing_space}){index}{separator}{close_bracket}"
    )
}

/// `_attribute_quote_at`, for places asked in order: the quote of the html
/// attribute value around each. What was read of a tag for one place is kept
/// for the next.
#[derive(Default)]
struct AttributeQuotes {
    /// How far the document was read.
    read: usize,
    /// The last "<" before that.
    tag_start: Option<usize>,
    /// The quote open there.
    quote: Option<char>,
    /// Whether a ">" outside quotes closed the tag.
    closed: bool,
}

impl AttributeQuotes {
    fn quote_at(&mut self, html: &str, place: usize) -> Option<char> {
        if let Some(tag_start) = html[self.read..place].rfind('<') {
            let tag_start = self.read + tag_start;
            *self = AttributeQuotes {
                read: tag_start + 1,
                tag_start: Some(tag_start),
                ..AttributeQuotes::default()
            };
        }
        if let Some(tag_start) = self.tag_start
            && !self.closed
        {
            for (offset, c) in html[self.read..place].char_indices() {
                match self.quote {
                    Some(quote) if c == quote => self.quote = None,
                    Some(_) => {}
                    None if c == '>' => {
                        self.closed = true;
                        break;
                    }
                    None if matches!(c, '"' | '\'') => {
                        let before = &html[tag_start + 1..self.read + offset];
                        if py_rstrip(before).ends_with('=') {
                            self.quote = Some(c);
                        }
                    }
                    None => {}
                }
            }
        }
        self.read = place;
        self.quote.filter(|_| !self.closed)
    }
}

/// Lay out the contents of a set assignment or function call.
///
/// Data written over several lines is indented from its own first line, so
/// it is shifted by `leading_space`. The fallback keeps the indentation the
/// indent pass already applied, so its lines are joined unshifted. Contents
/// spread over several lines that are neither data nor a literal have no
/// layout to give them, so they are left as written.
fn format_data(
    config: &Config,
    contents: &str,
    tag_size: usize,
    leading_space: &str,
    quote_style: QuoteStyle,
    normalize_string_quotes: bool,
) -> String {
    if let Some(data) = json5::loads(contents) {
        let on_one_line = json5::dumps(&data, quote_style, None);
        if ((tag_size + char_len(&on_one_line)) as i64) < config.max_line_length {
            return on_one_line;
        }
        return json5::dumps(&data, quote_style, Some(config.indent_size))
            .replace('\n', &format!("\n{leading_space}"));
    }
    // A string json cannot read, as `"a" "b"`, is left as written too: str()
    // would drop its quotes and leave a name.
    let literal = literal_eval(contents).filter(|literal| !matches!(literal, Literal::Str(_)));
    let mut contents = match literal {
        Some(literal) => {
            let evaluated = literal.repr();
            if !contents.starts_with('(') && evaluated.starts_with('(') {
                evaluated[1..evaluated.len() - 1].to_string()
            } else {
                evaluated
            }
        }
        None if contents.contains('\n') => return contents.trim_matches([' ', '\t']).to_string(),
        None => py_strip(contents).to_string(),
    };
    if normalize_string_quotes {
        contents = format_string_tokens(&contents, quote_style);
    }
    contents.strip_suffix('\n').unwrap_or(&contents).to_string()
}

/// Rewrite the strings in template code to a quote style, where Python can
/// read it as tokens.
fn format_string_tokens(contents: &str, quote_style: QuoteStyle) -> String {
    let tokens = match string_tokens(contents) {
        Some(tokens) if !tokens.is_empty() => tokens,
        _ => return contents.to_string(),
    };
    let chars: Vec<char> = contents.chars().collect();
    let line_offsets = line_offsets(&chars);
    let text = |start: usize, end: usize| -> String {
        let end = end.min(chars.len());
        chars[start.min(end)..end].iter().collect()
    };
    let mut formatted = String::with_capacity(contents.len());
    let mut last_offset = 0;
    for token in tokens {
        let offset = |(row, column): (usize, usize)| line_offsets[row] + column;
        formatted += &text(last_offset, offset(token.start));
        formatted += &format_string_token(&token.text, quote_style);
        last_offset = offset(token.end);
    }
    formatted + &text(last_offset, chars.len())
}

/// Where each line starts, in characters, as `str.splitlines()` divides
/// them: that breaks lines at more characters than the tokenizer does, and
/// djLint places a token by its lines.
fn line_offsets(chars: &[char]) -> Vec<usize> {
    let mut offsets = vec![0];
    for (index, &c) in chars.iter().enumerate() {
        let breaks = matches!(
            c,
            '\n' | '\x0b' | '\x0c' | '\x1c'..='\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
        );
        if breaks {
            offsets.push(index + 1);
        }
    }
    offsets
}

/// A string of template code in a quote style. Bytes, and what Python cannot
/// evaluate, stay as they are.
fn format_string_token(token: &str, quote_style: QuoteStyle) -> String {
    let Some(Literal::Str(points)) = literal_eval(token) else {
        return token.to_string();
    };
    let text: Option<String> = points.into_iter().map(char::from_u32).collect();
    text.map_or_else(
        || token.to_string(),
        |text| json5::quote_string(&text, quote_style),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_quote_around_a_place() {
        let html =
            r#"{{ a }} <a b = "{{ c }}" '{{ d }} e='{{ f }}'> {{ g }} "{{ h }}<i j='{{ k }}"#;
        let mut quotes = AttributeQuotes::default();
        let found: Vec<Option<char>> = html
            .match_indices("{{")
            .map(|(place, _)| quotes.quote_at(html, place))
            .collect();
        assert_eq!(
            found,
            [None, Some('"'), None, Some('\''), None, None, Some('\'')]
        );
    }

    #[test]
    fn normalizes_the_quotes_of_strings() {
        let single = |contents| format_string_tokens(contents, QuoteStyle::AlwaysSingle);
        assert_eq!(single(r#"a, "b" ~ c("it's")"#), r"a, 'b' ~ c('it\'s')");
        assert_eq!(single(r#"a("b""#), r#"a("b""#);
        assert_eq!(single(r#"b"c" "\ud800""#), r#"b"c" "\ud800""#);
    }
}
