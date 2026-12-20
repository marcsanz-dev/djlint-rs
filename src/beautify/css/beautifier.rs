//! The css beautifier (`cssbeautifier/css/beautifier.py`).
//!
//! A character-level state machine, translated statement by statement.

use super::options::CssOptions;
use crate::beautify::core::chars::{LineBreaks, is_space, leading_blanks, py_rstrip};
use crate::beautify::core::directives;
use crate::beautify::core::inputscanner::InputScanner;
use crate::beautify::core::output::Output;
use crate::beautify::core::pattern::{Pat, lit_at};

/// At-rules whose body is a block of rules or declarations.
const NESTED_AT_RULE: &[&str] = &[
    "page",
    "font-face",
    "keyframes",
    "media",
    "supports",
    "document",
];
/// At-rules whose body holds only rulesets.
const CONDITIONAL_GROUP_RULE: &[&str] = &["media", "supports", "document"];
/// Properties whose values keep their line breaks.
const NON_SEMICOLON_NEWLINE_PROPERTY: &[&str] = &["grid-template-areas", "grid-template"];

/// `\/\*(?:[\s\S]*?)((?:\*\/)|$)`: a block comment, to its end or to the
/// end of the text (where `$` also matches before a final newline).
fn block_comment(text: &[char], pos: usize) -> Option<usize> {
    let start = lit_at(text, pos, "/*")?;
    (start..=text.len()).find_map(|i| {
        lit_at(text, i, "*/").or_else(|| {
            let at_end = i == text.len() || (i + 1 == text.len() && text[i] == '\n');
            at_end.then_some(i)
        })
    })
}

/// `\/\/(?:[^\n\r\u2028\u2029]*)`
fn line_comment(text: &[char], pos: usize) -> Option<usize> {
    let start = lit_at(text, pos, "//")?;
    let len = text[start..]
        .iter()
        .take_while(|&&c| !matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
        .count();
    Some(start + len)
}

/// `[: ,;{}()[\]\/='\"]`: what ends a variable or at-rule name.
fn is_name_end(c: char) -> bool {
    matches!(
        c,
        ':' | ' ' | ',' | ';' | '{' | '}' | '(' | ')' | '[' | ']' | '/' | '=' | '\'' | '"'
    )
}

/// Beautifies css with cssbeautifier's rules.
pub fn beautify(source: &str, options: &CssOptions) -> String {
    if options.base.disabled {
        return source.to_string();
    }
    let mut options = options.clone();
    if options.base.eol == "auto" {
        options.base.eol = LineBreaks::Css.first(source).unwrap_or("\n").to_string();
    }

    // Newline parsing is inconsistent; this brute force normalizes the
    // input newlines.
    let source = LineBreaks::Css.normalize(source);
    let output = Output::new(&options.base, leading_blanks(&source));
    let mut beautifier = Beautifier {
        input: InputScanner::new(&source),
        output,
        options,
        indent_level: 0,
        nested_level: 0,
    };
    beautifier.run()
}

struct Beautifier {
    input: InputScanner,
    output: Output,
    options: CssOptions,
    indent_level: i64,
    nested_level: i64,
}

impl Beautifier {
    /// Reads up to and including the first of `end_chars` or a newline,
    /// skipping escaped characters.
    fn eat_string(&mut self, end_chars: &str) -> String {
        let mut result = String::new();
        let mut ch = self.input.next();
        while let Some(c) = ch {
            result.push(c);
            if c == '\\' {
                result.extend(self.input.next());
            } else if end_chars.contains(c) || c == '\n' {
                break;
            }
            ch = self.input.next();
        }
        result
    }

    /// Skips the whitespace at the cursor. With `allow_at_least_one_newline`
    /// each newline is output, but only the first one if newlines are not
    /// preserved.
    fn eat_whitespace(&mut self, allow_at_least_one_newline: bool) -> bool {
        let result = self.input.peek(0).is_some_and(is_space);
        let mut newline_count = 0;
        while self.input.peek(0).is_some_and(is_space) {
            let ch = self.input.next();
            if allow_at_least_one_newline
                && ch == Some('\n')
                && (newline_count == 0 || newline_count < self.options.base.max_preserve_newlines)
            {
                newline_count += 1;
                self.output.add_new_line(true);
            }
        }
        result
    }

    /// A nested pseudo-class inside a rule: the next special character
    /// found opens a new block.
    fn found_nested_pseudo_class(&self) -> bool {
        let mut open_paren = 0;
        let mut i = 1;
        while let Some(ch) = self.input.peek(i) {
            match ch {
                '{' => return true,
                // Pseudo-classes can contain ().
                '(' => open_paren += 1,
                ')' => {
                    if open_paren == 0 {
                        return false;
                    }
                    open_paren -= 1;
                }
                ';' | '}' => return false,
                _ => {}
            }
            i += 1;
        }
        false
    }

    fn indent(&mut self) {
        self.indent_level += 1;
    }

    fn outdent(&mut self) {
        if self.indent_level > 0 {
            self.indent_level -= 1;
        }
    }

    fn preserve_single_space(&mut self, is_after_space: bool) {
        if is_after_space {
            self.output.space_before_token = true;
        }
    }

    fn print_string(&mut self, output_string: &str) {
        self.output.set_indent(self.indent_level, 0);
        self.output.non_breaking_space = true;
        self.output.add_token(output_string);
    }

    fn run(&mut self) -> String {
        let mut paren_level = 0;
        let mut inside_rule = false;
        let mut inside_property_value = false;
        let mut entering_conditional_group = false;
        let mut inside_non_nested_at_rule = false;
        let mut inside_scss_map = false;
        let mut top_character = String::new();
        let mut inside_non_semicolon_values = false;

        loop {
            let whitespace = self.input.read(Some(&Pat::Run(is_space)), None, false);
            let is_after_space = !whitespace.is_empty();
            let previous_ch = std::mem::take(&mut top_character);
            let Some(first) = self.input.next() else {
                break;
            };
            let mut ch = first.to_string();
            if first == '\\' && self.input.has_next() {
                ch.extend(self.input.next());
            }
            top_character = ch.clone();

            if ch == "/" && self.input.peek(0) == Some('*') {
                // A /* css comment */ always starts on a new line. This
                // handles a block comment right after a property on the
                // same line, or minified code.
                self.output.add_new_line(false);
                self.input.back();
                let mut comment = self
                    .input
                    .read(Some(&Pat::Func(block_comment)), None, false);

                // Handle the ignore directive.
                let directives = directives::get_directives(&comment);
                if directives.as_ref().and_then(|d| d.get("ignore")) == Some("start") {
                    comment.push_str(&directives::read_ignored(&mut self.input));
                }

                self.print_string(&comment);

                // Ensures any new lines following the comment are preserved.
                self.eat_whitespace(true);

                // Block comments are followed by a new line so they don't
                // share a line with other properties.
                self.output.add_new_line(false);
            } else if ch == "/" && self.input.peek(0) == Some('/') {
                // A // single line comment keeps the space before it on the
                // same line as a rule.
                self.output.space_before_token = true;
                self.input.back();
                let comment = self.input.read(Some(&Pat::Func(line_comment)), None, false);
                self.print_string(&comment);

                // Ensures any new lines following the comment are preserved.
                self.eat_whitespace(true);
            } else if ch == "$" {
                self.preserve_single_space(is_after_space);
                self.print_string(&ch);

                // Strip the trailing space, for the hash property check.
                let mut variable = self.input.peek_until_after(&Pat::Class(is_name_end));

                if variable.ends_with([':', ' ']) {
                    // A variable or pseudo-class: add it and insert one
                    // space before continuing.
                    variable = py_rstrip(&self.eat_string(": ")).to_string();
                    self.print_string(&variable);
                    self.output.space_before_token = true;
                }

                // Might be a sass variable.
                if paren_level == 0 && variable.contains(':') {
                    inside_property_value = true;
                    self.indent();
                }
            } else if ch == "@" {
                self.preserve_single_space(is_after_space);

                // Deal with less property mixins @{...}.
                if self.input.peek(0) == Some('{') {
                    let text = format!("{ch}{}", self.eat_string("}"));
                    self.print_string(&text);
                } else {
                    self.print_string(&ch);
                    // Strip the trailing space, for the hash property check.
                    let mut variable_or_rule =
                        self.input.peek_until_after(&Pat::Class(is_name_end));

                    if variable_or_rule.ends_with([':', ' ']) {
                        // A variable or pseudo-class: add it and insert one
                        // space before continuing.
                        variable_or_rule = py_rstrip(&self.eat_string(": ")).to_string();
                        self.print_string(&variable_or_rule);
                        self.output.space_before_token = true;
                    }

                    if paren_level == 0 && variable_or_rule.contains(':') {
                        // Might be a less variable.
                        inside_property_value = true;
                        self.indent();
                    } else if NESTED_AT_RULE.contains(&variable_or_rule.as_str()) {
                        // Might be a nesting at-rule.
                        self.nested_level += 1;
                        if CONDITIONAL_GROUP_RULE.contains(&variable_or_rule.as_str()) {
                            entering_conditional_group = true;
                        }
                    } else if paren_level == 0 && !inside_property_value {
                        // Might be a non-nested at-rule.
                        inside_non_nested_at_rule = true;
                    }
                }
            } else if ch == "#" && self.input.peek(0) == Some('{') {
                self.preserve_single_space(is_after_space);
                let text = format!("{ch}{}", self.eat_string("}"));
                self.print_string(&text);
            } else if ch == "{" {
                if inside_property_value {
                    inside_property_value = false;
                    self.outdent();
                }

                // A non-nested at-rule becomes nested.
                inside_non_nested_at_rule = false;

                if entering_conditional_group {
                    // When entering conditional groups, only rulesets are
                    // allowed.
                    entering_conditional_group = false;
                    inside_rule = self.indent_level >= self.nested_level;
                } else {
                    // Otherwise, declarations are also allowed.
                    inside_rule = self.indent_level >= self.nested_level - 1;
                }

                if self.options.newline_between_rules
                    && inside_rule
                    && self
                        .output
                        .previous_line()
                        .is_some_and(|line| !line.is_empty() && line.item(-1) != "{")
                {
                    self.output.ensure_empty_line_above("/", ",");
                }

                self.output.space_before_token = true;

                // The different order of print_string and indent is needed
                // to indent the '{' correctly.
                if self.options.brace_style == "expand" {
                    self.output.add_new_line(false);
                    self.print_string(&ch);
                    self.indent();
                    self.output.set_indent(self.indent_level, 0);
                } else {
                    if previous_ch == "(" {
                        // Inside a mixin whose first parameter is an object.
                        self.output.space_before_token = false;
                    } else if previous_ch != "," {
                        self.indent();
                    }
                    self.print_string(&ch);
                }

                self.eat_whitespace(true);
                self.output.add_new_line(false);
            } else if ch == "}" {
                self.outdent();
                self.output.add_new_line(false);
                if previous_ch == "{" {
                    self.output.trim(true);
                }
                if inside_property_value {
                    self.outdent();
                    inside_property_value = false;
                }
                self.print_string(&ch);
                inside_rule = false;
                if self.nested_level != 0 {
                    self.nested_level -= 1;
                }

                self.eat_whitespace(true);
                self.output.add_new_line(false);

                if self.options.newline_between_rules
                    && !self.output.just_added_blankline()
                    && self.input.peek(0) != Some('}')
                {
                    self.output.add_new_line(true);
                }
                if self.input.peek(0) == Some(')') {
                    self.output.trim(true);
                    if self.options.brace_style == "expand" {
                        self.output.add_new_line(true);
                    }
                }
            } else if ch == ":" {
                if NON_SEMICOLON_NEWLINE_PROPERTY
                    .iter()
                    .any(|property| self.input.look_back(property))
                {
                    inside_non_semicolon_values = true;
                }

                if (inside_rule || entering_conditional_group)
                    && !(self.input.look_back("&") || self.found_nested_pseudo_class())
                    && !self.input.look_back("(")
                    && !inside_non_nested_at_rule
                    && paren_level == 0
                {
                    // The 'property: value' delimiter, which could be in a
                    // conditional group query.
                    self.print_string(":");
                    if !inside_property_value {
                        inside_property_value = true;
                        self.output.space_before_token = true;
                        self.eat_whitespace(true);
                        self.indent();
                    }
                } else {
                    // Sass/less parent references and sass nested
                    // pseudo-classes don't use a space. A space before a
                    // pseudo-class or pseudo-element means "in any child",
                    // so it is preserved.
                    if self.input.look_back(" ") {
                        self.output.space_before_token = true;
                    }
                    if self.input.peek(0) == Some(':') {
                        // pseudo-element
                        self.input.next();
                        self.print_string("::");
                    } else {
                        // pseudo-class
                        self.print_string(":");
                    }
                }
            } else if ch == "\"" || ch == "'" {
                let preserve_quote_space = previous_ch == "\"" || previous_ch == "'";
                self.preserve_single_space(preserve_quote_space || is_after_space);
                let text = format!("{ch}{}", self.eat_string(&ch));
                self.print_string(&text);
                self.eat_whitespace(true);
            } else if ch == ";" {
                inside_non_semicolon_values = false;
                if paren_level == 0 {
                    if inside_property_value {
                        self.outdent();
                        inside_property_value = false;
                    }
                    inside_non_nested_at_rule = false;
                    self.print_string(&ch);
                    self.eat_whitespace(true);

                    // This keeps single line comments on the same line.
                    // Block comments are also affected, but a new line is
                    // always output before one inside that section.
                    if self.input.peek(0) != Some('/') {
                        self.output.add_new_line(false);
                    }
                } else {
                    self.print_string(&ch);
                    self.eat_whitespace(true);
                    self.output.space_before_token = true;
                }
            } else if ch == "(" {
                // May be a url.
                if self.input.look_back("url") {
                    self.print_string(&ch);
                    self.eat_whitespace(false);
                    paren_level += 1;
                    self.indent();
                    match self.input.next() {
                        Some(')' | '"' | '\'') => self.input.back(),
                        Some(c) => {
                            let text = format!("{c}{}", self.eat_string(")"));
                            self.print_string(&text);
                            if paren_level != 0 {
                                paren_level -= 1;
                                self.outdent();
                            }
                        }
                        None => {}
                    }
                } else {
                    // A look back is not an accurate solution; tokens would
                    // be needed to confirm without whitespace.
                    let space_needed = self.input.look_back("with");
                    self.preserve_single_space(is_after_space || space_needed);
                    self.print_string(&ch);

                    // Handle a scss/sass map.
                    if inside_property_value
                        && previous_ch == "$"
                        && self.options.selector_separator_newline
                    {
                        self.output.add_new_line(false);
                        inside_scss_map = true;
                    } else {
                        self.eat_whitespace(false);
                        paren_level += 1;
                        self.indent();
                    }
                }
            } else if ch == ")" {
                if paren_level != 0 {
                    paren_level -= 1;
                    self.outdent();
                }
                if inside_scss_map
                    && self.input.peek(0) == Some(';')
                    && self.options.selector_separator_newline
                {
                    inside_scss_map = false;
                    self.outdent();
                    self.output.add_new_line(false);
                }
                self.print_string(&ch);
            } else if ch == "," {
                self.print_string(&ch);
                self.eat_whitespace(true);
                if self.options.selector_separator_newline
                    && (!inside_property_value || inside_scss_map)
                    && paren_level == 0
                    && !inside_non_nested_at_rule
                {
                    self.output.add_new_line(false);
                } else {
                    self.output.space_before_token = true;
                }
            } else if (ch == ">" || ch == "+" || ch == "~")
                && !inside_property_value
                && paren_level == 0
            {
                // Handle combinator spacing.
                if self.options.space_around_combinator {
                    self.output.space_before_token = true;
                    self.print_string(&ch);
                    self.output.space_before_token = true;
                } else {
                    self.print_string(&ch);
                    // Squash extra whitespace.
                    self.eat_whitespace(false);
                }
            } else if ch == "]" {
                self.print_string(&ch);
            } else if ch == "[" {
                self.preserve_single_space(is_after_space);
                self.print_string(&ch);
            } else if ch == "=" {
                // No whitespace before or after.
                self.eat_whitespace(false);
                self.print_string("=");
            } else if ch == "!" && !self.input.look_back("\\") {
                // !important
                self.output.space_before_token = true;
                self.print_string(&ch);
            } else {
                let preserve_after_space = previous_ch == "\"" || previous_ch == "'";
                self.preserve_single_space(preserve_after_space || is_after_space);
                self.print_string(&ch);

                if !self.output.just_added_newline()
                    && self.input.peek(0) == Some('\n')
                    && inside_non_semicolon_values
                {
                    self.output.add_new_line(false);
                }
            }
        }

        let eol = self.options.base.eol.clone();
        self.output.get_code(&eol)
    }
}
