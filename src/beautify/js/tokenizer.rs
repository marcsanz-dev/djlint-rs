//! The javascript tokenizer (`jsbeautifier/javascript/tokenizer.py`).

use std::sync::LazyLock;

use super::acorn;
use super::options::JsOptions;
use crate::beautify::core::chars::{LineBreaks, is_digit, is_js_newline, py_strip};
use crate::beautify::core::directives;
use crate::beautify::core::inputscanner::InputScanner;
use crate::beautify::core::pattern::{Pat, Pattern, lit_at};
use crate::beautify::core::templatablepattern::TemplatablePattern;
use crate::beautify::core::token::{Token, TokenId, TokenType, Tokens};
use crate::beautify::core::tokenizer::{self, TokenSource};
use crate::beautify::core::whitespacepattern::WhitespacePattern;
use crate::re::Re;

/// The operators a line may break before or after
/// (`positionable_operators`).
pub const POSITIONABLE_OPERATORS: &[&str] = &[
    ">>>", "===", "!==", "&&=", "??=", "||=", "<<", "&&", ">=", "**", "!=", "==", "<=", ">>", "||",
    "??", "|>", "<", "/", "-", "+", ">", ":", "&", "%", "?", "^", "|", "*",
];

/// Words which always should start on a new line (`line_starters`).
pub const LINE_STARTERS: &[&str] = &[
    "continue", "try", "throw", "return", "var", "let", "const", "if", "switch", "case", "default",
    "for", "while", "break", "function", "import", "export",
];

/// The reserved words besides the line starters.
const OTHER_RESERVED_WORDS: &[&str] = &[
    "do", "in", "of", "else", "get", "set", "new", "catch", "finally", "typeof", "yield", "async",
    "await", "from", "as", "class", "extends",
];

/// The punctuators after `?.`, in the order Python's alternation tries
/// them (`punct`).
const PUNCT: &[&str] = &[
    ">>>=", "...", ">>=", "<<=", "===", ">>>", "!==", "**=", "&&=", "??=", "||=", "=>", "^=", "::",
    "/=", "<<", "<=", "==", "&&", "-=", ">=", ">>", "!=", "--", "+=", "**", "||", "??", "++", "%=",
    "&=", "*=", "|=", "|>", "=", "!", "?", ">", "<", ":", "/", "^", "-", "+", "*", "&", "%", "~",
    "|",
];

pub fn is_positionable_operator(text: &str) -> bool {
    POSITIONABLE_OPERATORS.contains(&text)
}

pub fn is_line_starter(text: &str) -> bool {
    LINE_STARTERS.contains(&text)
}

/// `reserved_word_pattern.match(text)`: `^(?:words)$`, where `$` also
/// matches before a final newline.
fn is_reserved_word(text: &str) -> bool {
    let word = text.strip_suffix('\n').unwrap_or(text);
    LINE_STARTERS.contains(&word) || OTHER_RESERVED_WORDS.contains(&word)
}

/// The e4x literal pattern (`xmlRegExp`), run through PCRE2: its nested,
/// backtracking groups are not worth matching by hand.
static XML_REGEXP: LazyLock<Re> = LazyLock::new(|| {
    Re::new(
        r#"[\s\S]*?<(\/?)([-a-zA-Z:0-9_.]+|{[^}]+?}|!\[CDATA\[[^\]]*?\]\]|)(\s*{[^}]+?}|\s+[-a-zA-Z:0-9_.]+|\s+[-a-zA-Z:0-9_.]+\s*=\s*('[^']*'|"[^"]*"|{([^{}]|{[^}]+?})+?}))*\s*(\/?)\s*>"#,
        0,
    )
    .expect("the e4x pattern compiles")
});

/// The javascript whitespace characters, line terminators included.
fn is_whitespace(c: char) -> bool {
    matches!(
        c,
        '\u{00A0}' | '\u{1680}' | '\u{180e}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
                | '\t'
                | ' '
                | '\u{2028}'
                | '\u{2029}'
                | '\n'
                | '\r'
    )
}

/// The end of a run of `[\d_]` from `pos`.
fn digits_underscores(text: &[char], mut pos: usize) -> usize {
    while text.get(pos).is_some_and(|&c| is_digit(c) || c == '_') {
        pos += 1;
    }
    pos
}

/// `number_pattern`:
/// `0[xX][0-9a-fA-F_]*n?|0[oO][0-7_]*n?|0[bB][01_]*n?|\d[\d_]*n|`
/// `(?:\.\d[\d_]*|\d[\d_]*\.?[\d_]*)(?:[eE][+-]?[\d_]+)?`
fn number(text: &[char], pos: usize) -> Option<usize> {
    let at = |i: usize| text.get(i).copied();
    let run = |mut i: usize, class: fn(char) -> bool| {
        while at(i).is_some_and(class) {
            i += 1;
        }
        i
    };
    let bigint = |i: usize| if at(i) == Some('n') { i + 1 } else { i };

    if at(pos) == Some('0') {
        match at(pos + 1) {
            Some('x' | 'X') => {
                return Some(bigint(run(pos + 2, |c| c.is_ascii_hexdigit() || c == '_')));
            }
            Some('o' | 'O') => {
                return Some(bigint(run(pos + 2, |c| matches!(c, '0'..='7' | '_'))));
            }
            Some('b' | 'B') => return Some(bigint(run(pos + 2, |c| matches!(c, '0' | '1' | '_')))),
            _ => {}
        }
    }
    if at(pos).is_some_and(is_digit) {
        let end = digits_underscores(text, pos + 1);
        if at(end) == Some('n') {
            return Some(end + 1);
        }
    }
    let mantissa_end = if at(pos) == Some('.') && at(pos + 1).is_some_and(is_digit) {
        digits_underscores(text, pos + 2)
    } else if at(pos).is_some_and(is_digit) {
        let mut end = digits_underscores(text, pos + 1);
        if at(end) == Some('.') {
            end += 1;
        }
        digits_underscores(text, end)
    } else {
        return None;
    };
    if matches!(at(mantissa_end), Some('e' | 'E')) {
        let mut i = mantissa_end + 1;
        if matches!(at(i), Some('+' | '-')) {
            i += 1;
        }
        let end = digits_underscores(text, i);
        if end > i {
            return Some(end);
        }
    }
    Some(mantissa_end)
}

/// `punct_pattern`: `\?\.(?!\d)` first, then the punctuators in order.
fn punct(text: &[char], pos: usize) -> Option<usize> {
    if let Some(end) = lit_at(text, pos, "?.")
        && !text.get(end).is_some_and(|&c| is_digit(c))
    {
        return Some(end);
    }
    PUNCT.iter().find_map(|p| lit_at(text, pos, p))
}

/// acorn's `lineBreak`: `\r\n|[\n\r\u2028\u2029]`.
fn line_break(text: &[char], pos: usize) -> Option<usize> {
    match text.get(pos)? {
        '\r' if text.get(pos + 1) == Some(&'\n') => Some(pos + 2),
        &c if is_js_newline(c) => Some(pos + 1),
        _ => None,
    }
}

/// The readers of each kind of token.
struct TokenizerPatterns {
    identifier: TemplatablePattern,
    number: Pattern,
    punct: Pattern,
    comment: Pattern,
    block_comment: Pattern,
    html_comment_start: Pattern,
    html_comment_end: Pattern,
    include: Pattern,
    shebang: Pattern,
    single_quote: TemplatablePattern,
    double_quote: TemplatablePattern,
    template_text: TemplatablePattern,
    template_expression: TemplatablePattern,
}

impl TokenizerPatterns {
    fn new(options: &JsOptions) -> TokenizerPatterns {
        let pattern = Pattern::new();
        let templatable = TemplatablePattern::new().read_options(&options.base.templating);
        TokenizerPatterns {
            identifier: templatable
                .starting_with(Pat::Func(acorn::identifier))
                .matching(Pat::Func(acorn::identifier_match)),
            number: pattern.matching(Pat::Func(number)),
            punct: pattern.matching(Pat::Func(punct)),
            comment: pattern
                .starting_with(Pat::Lit("//"))
                .until(Pat::Class(is_js_newline)),
            block_comment: pattern
                .starting_with(Pat::Lit("/*"))
                .until_after(Pat::Lit("*/")),
            html_comment_start: pattern.matching(Pat::Lit("<!--")),
            html_comment_end: pattern.matching(Pat::Lit("-->")),
            include: pattern
                .starting_with(Pat::Lit("#include"))
                .until_after(Pat::Func(line_break)),
            shebang: pattern
                .starting_with(Pat::Lit("#!"))
                .until_after(Pat::Func(line_break)),
            single_quote: templatable.until(Pat::Class(|c| {
                matches!(c, '\'' | '\\' | '\n' | '\r' | '\u{2028}' | '\u{2029}')
            })),
            double_quote: templatable.until(Pat::Class(|c| {
                matches!(c, '"' | '\\' | '\n' | '\r' | '\u{2028}' | '\u{2029}')
            })),
            template_text: templatable.until(Pat::Class(|c| matches!(c, '`' | '\\' | '$'))),
            template_expression: templatable.until(Pat::Class(|c| matches!(c, '`' | '}' | '\\'))),
        }
    }
}

pub struct Tokenizer<'o> {
    input: InputScanner,
    options: &'o JsOptions,
    whitespace: WhitespacePattern,
    patterns: TokenizerPatterns,
    in_html_comment: bool,
    has_char_escapes: bool,
}

impl<'o> Tokenizer<'o> {
    pub fn new(input: &str, options: &'o JsOptions) -> Tokenizer<'o> {
        Tokenizer {
            input: InputScanner::new(input),
            options,
            whitespace: WhitespacePattern::new(is_whitespace, LineBreaks::Js),
            patterns: TokenizerPatterns::new(options),
            in_html_comment: false,
            has_char_escapes: false,
        }
    }

    pub fn tokenize(&mut self) -> Tokens {
        self.input.restart();
        tokenizer::tokenize(self)
    }

    fn create_token(&self, kind: TokenType, text: String) -> Token {
        Token::new(
            kind,
            text,
            self.whitespace.newline_count,
            self.whitespace.whitespace_before_token.clone(),
        )
    }

    /// Tries each kind of token in jsbeautifier's order.
    fn read_token(&mut self, c: char, tokens: &Tokens, previous: TokenId) -> Option<Token> {
        if let Some(token) = self.read_non_javascript(c, tokens) {
            return Some(token);
        }
        if let Some(token) = self.read_string(c) {
            return Some(token);
        }
        let d = self.input.peek(1);
        if let Some(token) = self.read_pair(c, d) {
            return Some(token);
        }
        if let Some(token) = self.read_word(tokens.get(previous)) {
            return Some(token);
        }
        if let Some(token) = self.read_singles(c) {
            return Some(token);
        }
        if let Some(token) = self.read_comment(c) {
            return Some(token);
        }
        if let Some(token) = self.read_regexp(c, tokens, previous) {
            return Some(token);
        }
        if let Some(token) = self.read_xml(c, tokens, previous) {
            return Some(token);
        }
        self.read_punctuation()
    }

    fn read_singles(&mut self, c: char) -> Option<Token> {
        let kind = match c {
            '(' | '[' => TokenType::StartExpr,
            ')' | ']' => TokenType::EndExpr,
            '{' => TokenType::StartBlock,
            '}' => TokenType::EndBlock,
            ';' => TokenType::Semicolon,
            '.' if self.input.peek(1).is_some_and(|d| !is_digit(d) && d != '.') => TokenType::Dot,
            ',' => TokenType::Comma,
            _ => return None,
        };
        let token = self.create_token(kind, c.to_string());
        self.input.next();
        Some(token)
    }

    /// `#{` (the record type hack of issue #2062).
    fn read_pair(&mut self, c: char, d: Option<char>) -> Option<Token> {
        if c == '#' && d == Some('{') {
            let token = self.create_token(TokenType::StartBlock, "#{".to_string());
            self.input.next();
            self.input.next();
            return Some(token);
        }
        None
    }

    fn read_word(&mut self, previous: &Token) -> Option<Token> {
        let resulting_string = self.patterns.identifier.read(&mut self.input);
        if !resulting_string.is_empty() {
            let resulting_string = LineBreaks::Js.normalize(&resulting_string);
            let after_property_access = previous.kind == TokenType::Dot
                || (previous.kind == TokenType::Reserved
                    && (previous.text == "set" || previous.text == "get"));
            if !after_property_access && is_reserved_word(&resulting_string) {
                if (resulting_string == "in" || resulting_string == "of")
                    && (previous.kind == TokenType::Word || previous.kind == TokenType::String)
                {
                    // in and of are operators, need to hack
                    return Some(self.create_token(TokenType::Operator, resulting_string));
                }
                return Some(self.create_token(TokenType::Reserved, resulting_string));
            }
            return Some(self.create_token(TokenType::Word, resulting_string));
        }

        let resulting_string = self.patterns.number.read(&mut self.input);
        if !resulting_string.is_empty() {
            return Some(self.create_token(TokenType::Word, resulting_string));
        }
        None
    }

    fn read_comment(&mut self, c: char) -> Option<Token> {
        if c != '/' {
            return None;
        }
        match self.input.peek(1) {
            Some('*') => {
                let mut comment = self.patterns.block_comment.read(&mut self.input);
                let directives = directives::get_directives(&comment);
                if directives.as_ref().and_then(|d| d.get("ignore")) == Some("start") {
                    comment.push_str(&directives::read_ignored(&mut self.input));
                }
                let comment = LineBreaks::Js.normalize(&comment);
                let mut token = self.create_token(TokenType::BlockComment, comment);
                token.directives = directives;
                Some(token)
            }
            Some('/') => {
                let comment = self.patterns.comment.read(&mut self.input);
                Some(self.create_token(TokenType::Comment, comment))
            }
            _ => None,
        }
    }

    fn read_string(&mut self, c: char) -> Option<Token> {
        if !matches!(c, '`' | '\'' | '"') {
            return None;
        }
        let mut resulting_string = String::new();
        resulting_string.extend(self.input.next());
        self.has_char_escapes = false;

        if c == '`' {
            resulting_string.push_str(&self.parse_string('`', true, Some("${")));
        } else {
            resulting_string.push_str(&self.parse_string(c, false, None));
        }

        if self.has_char_escapes && self.options.unescape_strings {
            resulting_string = unescape_string(&resulting_string);
        }

        if self.input.peek(0) == Some(c) {
            resulting_string.extend(self.input.next());
        }

        let resulting_string = LineBreaks::Js.normalize(&resulting_string);
        Some(self.create_token(TokenType::String, resulting_string))
    }

    fn read_regexp(&mut self, c: char, tokens: &Tokens, previous: TokenId) -> Option<Token> {
        if c != '/' || !allow_regexp_or_xml(tokens, previous) {
            return None;
        }
        let mut resulting_string = String::new();
        resulting_string.extend(self.input.next());
        let mut esc = false;
        let mut in_char_class = false;
        while self.input.has_next()
            && (esc || in_char_class || self.input.peek(0) != Some(c))
            && !self.input.test_char(is_js_newline, 0)
        {
            let ch = self.input.peek(0).expect("has_next");
            resulting_string.push(ch);
            if !esc {
                esc = ch == '\\';
                if ch == '[' {
                    in_char_class = true;
                } else if ch == ']' {
                    in_char_class = false;
                }
            } else {
                esc = false;
            }
            self.input.next();
        }

        if self.input.peek(0) == Some(c) {
            resulting_string.extend(self.input.next());
            // Regular expressions may have modifiers /regexp/MOD, so fetch
            // those too. Only [gim] are valid, but if the user puts in
            // garbage, do what we can to take it.
            resulting_string.push_str(&self.input.read(
                Some(&Pat::Func(acorn::identifier)),
                None,
                false,
            ));
        }
        Some(self.create_token(TokenType::String, resulting_string))
    }

    /// `self._patterns.xml.read_match()`: the e4x pattern at the cursor,
    /// moving past it, with its groups as strings.
    fn read_xml_match(&mut self) -> Option<XmlMatch> {
        if !self.input.has_next() {
            return None;
        }
        let (text, start) = self.input.utf8_at_cursor();
        let caps = XML_REGEXP.match_at(text, start, text.len())?;
        let group = |i: usize| caps.text(text, i).map(str::to_string);
        let found = XmlMatch {
            whole: group(0).unwrap_or_default(),
            end_tag: group(1).unwrap_or_default(),
            name: group(2).unwrap_or_default(),
            last: group(caps.spans.len() - 1),
        };
        let end = caps.whole().end;
        self.input.seek_byte(end);
        Some(found)
    }

    fn read_xml(&mut self, c: char, tokens: &Tokens, previous: TokenId) -> Option<Token> {
        if !(self.options.e4x && c == '<' && allow_regexp_or_xml(tokens, previous)) {
            return None;
        }
        // Handle e4x xml literals.
        let mut xml_str = String::new();
        let first = self.read_xml_match();
        let first = first.filter(|m| m.end_tag.is_empty())?;
        let root_tag = trim_curly(&first.name);
        let is_curly_root = root_tag.starts_with('{');
        let mut depth: i64 = 0;
        let mut current = Some(first);
        while let Some(m) = &current {
            let is_end_tag = !m.end_tag.is_empty();
            let tag_name = &m.name;
            let is_singleton_tag =
                m.last.as_deref() != Some("") || tag_name.starts_with("![CDATA[");
            // Python tests the truthiness of the trimmed name here, not
            // its equality with the root tag.
            if !is_singleton_tag
                && (*tag_name == root_tag || (is_curly_root && !trim_curly(tag_name).is_empty()))
            {
                if is_end_tag {
                    depth -= 1;
                } else {
                    depth += 1;
                }
            }
            xml_str.push_str(&m.whole);
            if depth <= 0 {
                break;
            }
            current = self.read_xml_match();
        }

        // If we didn't close correctly, keep unformatted.
        if current.is_none() && self.input.has_next() {
            let rest = self.input.read_until(&Pat::Class(|_| false), false);
            xml_str.push_str(&rest);
        }

        let xml_str = LineBreaks::Js.normalize(&xml_str);
        Some(self.create_token(TokenType::String, xml_str))
    }

    fn read_non_javascript(&mut self, c: char, tokens: &Tokens) -> Option<Token> {
        if c == '#' {
            // she-bang
            if tokens.is_empty() {
                let resulting_string = self.patterns.shebang.read(&mut self.input);
                if !resulting_string.is_empty() {
                    let text = format!("{}\n", py_strip(&resulting_string));
                    return Some(self.create_token(TokenType::Unknown, text));
                }
            }

            // Handles extendscript #includes.
            let resulting_string = self.patterns.include.read(&mut self.input);
            if !resulting_string.is_empty() {
                let text = format!("{}\n", py_strip(&resulting_string));
                return Some(self.create_token(TokenType::Unknown, text));
            }

            self.input.next();

            // Spidermonkey-specific sharp variables for circular references.
            let mut sharp = String::from("#");
            if self.input.has_next() && self.input.test_char(|c| c.is_ascii_digit(), 0) {
                let mut c;
                loop {
                    c = self.input.next().expect("has_next");
                    sharp.push(c);
                    if !self.input.has_next() || c == '#' || c == '=' {
                        break;
                    }
                }
                if c != '#' {
                    if self.input.peek(0) == Some('[') && self.input.peek(1) == Some(']') {
                        sharp.push_str("[]");
                        self.input.next();
                        self.input.next();
                    } else if self.input.peek(0) == Some('{') && self.input.peek(1) == Some('}') {
                        sharp.push_str("{}");
                        self.input.next();
                        self.input.next();
                    }
                }
                return Some(self.create_token(TokenType::Word, sharp));
            }

            self.input.back();
        } else if c == '<' && tokens.is_empty() {
            if !self
                .patterns
                .html_comment_start
                .read(&mut self.input)
                .is_empty()
            {
                let mut text = String::from("<!--");
                while self.input.has_next() && !self.input.test_char(is_js_newline, 0) {
                    text.extend(self.input.next());
                }
                self.in_html_comment = true;
                return Some(self.create_token(TokenType::Comment, text));
            }
        } else if c == '-'
            && self.in_html_comment
            && !self
                .patterns
                .html_comment_end
                .read(&mut self.input)
                .is_empty()
        {
            self.in_html_comment = false;
            return Some(self.create_token(TokenType::Comment, "-->".to_string()));
        }
        None
    }

    fn read_punctuation(&mut self) -> Option<Token> {
        let resulting_string = self.patterns.punct.read(&mut self.input);
        if resulting_string.is_empty() {
            return None;
        }
        let kind = match resulting_string.as_str() {
            "=" => TokenType::Equals,
            "?." => TokenType::Dot,
            _ => TokenType::Operator,
        };
        Some(self.create_token(kind, resulting_string))
    }

    fn parse_string(
        &mut self,
        delimiter: char,
        allow_unescaped_newlines: bool,
        start_sub: Option<&'static str>,
    ) -> String {
        // Python recurses into each `${ ... }` of a template literal and
        // each template literal inside one, appending what the inner call
        // returns. This loop keeps the nesting on a stack of its own and
        // appends everything to one string, in the same order, so that
        // deep nesting neither overflows the stack nor copies the inner
        // text once per level.
        let mut stack: Vec<(char, Option<&'static str>)> = vec![(delimiter, start_sub)];
        let mut resulting_string = self.read_string_pattern(delimiter);
        while let Some(&(delimiter, start_sub)) = stack.last() {
            let n = match self.input.next() {
                Some(n) if n == delimiter || (!allow_unescaped_newlines && is_js_newline(n)) => {
                    self.input.back();
                    None
                }
                other => other,
            };
            let Some(n) = n else {
                // The end of this level: back in the enclosing level, the
                // closing character (if any) is read with it.
                stack.pop();
                if let Some(&(outer, _)) = stack.last() {
                    resulting_string.extend(self.input.next());
                    let text = self.read_string_pattern(outer);
                    resulting_string.push_str(&text);
                }
                continue;
            };
            resulting_string.push(n);
            if n == '\\' && self.input.has_next() {
                let current_char = self.input.peek(0);
                if current_char == Some('x') || current_char == Some('u') {
                    self.has_char_escapes = true;
                } else if current_char == Some('\r') && self.input.peek(1) == Some('\n') {
                    self.input.next();
                }
                resulting_string.extend(self.input.next());
            } else if let Some(start_sub) = start_sub {
                let mut next = n.to_string();
                if start_sub == "${" && n == '$' && self.input.peek(0) == Some('{') {
                    let brace = self.input.next().expect("peeked");
                    next.push(brace);
                    resulting_string.push(brace);
                }
                if start_sub == next {
                    let inner = if delimiter == '`' {
                        ('}', Some("`"))
                    } else {
                        ('`', Some("${"))
                    };
                    stack.push(inner);
                    let text = self.read_string_pattern(inner.0);
                    resulting_string.push_str(&text);
                    continue;
                }
            }
            let text = self.read_string_pattern(delimiter);
            resulting_string.push_str(&text);
        }
        resulting_string
    }

    /// Reads the run of plain characters of a string with this delimiter
    /// (`}` for the expression inside a template literal).
    fn read_string_pattern(&mut self, delimiter: char) -> String {
        let pattern = match delimiter {
            '\'' => &self.patterns.single_quote,
            '"' => &self.patterns.double_quote,
            '`' => &self.patterns.template_text,
            _ => &self.patterns.template_expression,
        };
        pattern.read(&mut self.input)
    }
}

/// The groups of an e4x match the tokenizer looks at.
struct XmlMatch {
    whole: String,
    /// Group 1: `/` for a closing tag.
    end_tag: String,
    /// Group 2: the tag name.
    name: String,
    /// The last group: `/` for a self-closing tag.
    last: Option<String>,
}

/// `re.sub(r"^{\s+", "{", re.sub(r"\s+}$", "}", name))`
fn trim_curly(name: &str) -> String {
    use crate::beautify::core::chars::is_space;
    let mut s = name.to_string();
    // `\s+}$`: `$` also matches before a final newline.
    let (body, newline) = match s.strip_suffix('\n') {
        Some(body) if body.ends_with('}') => (body.to_string(), "\n"),
        _ => (s.clone(), ""),
    };
    if let Some(inner) = body.strip_suffix('}') {
        let trimmed = inner.trim_end_matches(is_space);
        if trimmed.len() < inner.len() {
            s = format!("{trimmed}}}{newline}");
        }
    }
    if let Some(rest) = s.strip_prefix('{') {
        let trimmed = rest.trim_start_matches(is_space);
        if trimmed.len() < rest.len() {
            s = format!("{{{trimmed}");
        }
    }
    s
}

/// Whether a `/` or `<` after `previous` starts a regular expression or an
/// e4x literal rather than an operator (`allowRegExOrXML`).
fn allow_regexp_or_xml(tokens: &Tokens, previous: TokenId) -> bool {
    let prev = tokens.get(previous);
    (prev.kind == TokenType::Reserved
        && matches!(
            prev.text.as_str(),
            "return" | "case" | "throw" | "else" | "do" | "typeof" | "yield"
        ))
        || (prev.kind == TokenType::EndExpr
            && prev.text == ")"
            && prev.opened.is_some_and(|opened| {
                tokens.get(opened).previous.is_some_and(|before| {
                    let before = tokens.get(before);
                    before.kind == TokenType::Reserved
                        && matches!(before.text.as_str(), "if" | "while" | "for")
                })
            }))
        || matches!(
            prev.kind,
            TokenType::Comment
                | TokenType::StartExpr
                | TokenType::StartBlock
                | TokenType::Start
                | TokenType::EndBlock
                | TokenType::Operator
                | TokenType::Equals
                | TokenType::Eof
                | TokenType::Semicolon
                | TokenType::Comma
        )
}

/// Decodes the printable `\xNN`, `\uNNNN` and `\u{N...}` escapes of a
/// string literal (the `unescape_strings` option).
fn unescape_string(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let hex_run = |from: usize| {
        (from..)
            .take_while(|&i| chars.get(i).is_some_and(char::is_ascii_hexdigit))
            .count()
    };
    let mut out = String::new();
    let mut pos = 0;
    while pos < chars.len() {
        // Keep any whitespace and non-slash characters, and slash pairs
        // (`([\s]|[^\\]|\\\\)+`).
        let start = pos;
        loop {
            if pos < chars.len() && chars[pos] != '\\' {
                pos += 1;
            } else if pos + 1 < chars.len() && chars[pos] == '\\' && chars[pos + 1] == '\\' {
                pos += 2;
            } else {
                break;
            }
        }
        out.extend(&chars[start..pos]);

        if chars.get(pos) != Some(&'\\') {
            continue;
        }
        pos += 1;

        // The escape after the backslash, as (whole text, hex digits).
        let matched: Option<(usize, usize, usize)> = match chars.get(pos) {
            Some('x') => (hex_run(pos + 1) >= 2).then_some((pos + 3, pos + 1, pos + 3)),
            Some('u') => {
                if hex_run(pos + 1) >= 4 {
                    Some((pos + 5, pos + 1, pos + 5))
                } else if chars.get(pos + 1) == Some(&'{') {
                    let n = hex_run(pos + 2);
                    (n > 0 && chars.get(pos + 2 + n) == Some(&'}')).then_some((
                        pos + 3 + n,
                        pos + 2,
                        pos + 2 + n,
                    ))
                } else {
                    None
                }
            }
            _ => {
                out.push('\\');
                if pos < chars.len() {
                    out.push(chars[pos]);
                    pos += 1;
                }
                continue;
            }
        };

        // If there's some error decoding, return the original string.
        let Some((end, hex_start, hex_end)) = matched else {
            return s.to_string();
        };
        let whole: String = chars[pos..end].iter().collect();
        let hex: String = chars[hex_start..hex_end].iter().collect();
        let escaped = u128::from_str_radix(&hex, 16).unwrap_or(u128::MAX);
        pos = end;

        if escaped > 0x7E && escaped <= 0xFF && whole.starts_with('x') {
            // Bail out on \x7f..\xff, leaving the whole string escaped, as
            // it's probably completely binary.
            return s.to_string();
        } else if !(0x20..=0x10FFFF).contains(&escaped) {
            // Leave 0x00...0x1f escaped, and keep an out of range escape.
            out.push('\\');
            out.push_str(&whole);
        } else if escaped == 0x22 || escaped == 0x27 || escaped == 0x5C {
            // Double quote, apostrophe, backslash: escape these.
            out.push('\\');
            out.push(char::from_u32(escaped as u32).expect("ASCII"));
        } else {
            match char::from_u32(escaped as u32) {
                Some(c) => out.push(c),
                // A lone surrogate, which Python keeps in its string but a
                // Rust string cannot hold. djLint writes files strictly (so
                // Python fails there) and prints with `backslashreplace`,
                // which shows the surrogate as `\udxxx`: that is what is
                // written here.
                None => out.push_str(&format!("\\u{escaped:04x}")),
            }
        }
    }
    out
}

impl TokenSource for Tokenizer<'_> {
    fn get_next_token(
        &mut self,
        tokens: &mut Tokens,
        previous: TokenId,
        _open_token: Option<TokenId>,
    ) -> TokenId {
        self.whitespace.read(&mut self.input);

        let token = match self.input.peek(0) {
            None => self.create_token(TokenType::Eof, String::new()),
            Some(c) => match self.read_token(c, tokens, previous) {
                Some(token) => token,
                None => {
                    let text = self.input.next().map(String::from).unwrap_or_default();
                    self.create_token(TokenType::Unknown, text)
                }
            },
        };
        tokens.alloc(token)
    }

    fn is_comment(&self, token: &Token) -> bool {
        matches!(
            token.kind,
            TokenType::Comment | TokenType::BlockComment | TokenType::Unknown
        )
    }

    fn is_opening(&self, token: &Token) -> bool {
        matches!(token.kind, TokenType::StartBlock | TokenType::StartExpr)
    }

    fn is_closing(&self, token: &Token, open: &Token) -> bool {
        matches!(token.kind, TokenType::EndBlock | TokenType::EndExpr)
            && matches!(
                (token.text.as_str(), open.text.as_str()),
                ("]", "[") | (")", "(") | ("}", "{")
            )
    }
}
