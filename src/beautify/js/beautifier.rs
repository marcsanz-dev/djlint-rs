//! The javascript beautifier (`jsbeautifier/javascript/beautifier.py`).
//!
//! A line-by-line translation: the same handlers, conditions and order of
//! side effects, so the output is the Python package's. The Python flag
//! frames point at each other and are mutated through those references;
//! here they live in an arena (`frames`) and refer to each other by index.

use super::options::JsOptions;
use super::tokenizer::{Tokenizer, is_line_starter, is_positionable_operator};
use super::unpackers;
use crate::beautify::core::chars::{LineBreaks, leading_blanks, py_len, py_lstrip, py_strip};
use crate::beautify::core::output::Output;
use crate::beautify::core::token::{Token, TokenId, TokenType, Tokens};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    BlockStatement,
    Statement,
    ObjectLiteral,
    ArrayLiteral,
    ForInitializer,
    Conditional,
    Expression,
}

/// The index of a flag frame in the arena.
type FrameId = usize;

/// The state of one nesting level (`BeautifierFlags`).
#[derive(Clone)]
struct Flags {
    mode: Mode,
    parent: Option<FrameId>,
    last_token: TokenId,
    /// The text of the last word token, if any (`last_word`).
    last_word: Option<TokenId>,
    declaration_statement: bool,
    declaration_assignment: bool,
    multiline_frame: bool,
    inline_frame: bool,
    if_block: bool,
    else_block: bool,
    class_start_block: bool,
    do_block: bool,
    do_while: bool,
    import_block: bool,
    in_case: bool,
    in_case_statement: bool,
    case_body: bool,
    case_block: bool,
    indentation_level: i64,
    alignment: i64,
    line_indent_level: i64,
    start_line_index: usize,
    ternary_depth: i64,
}

impl Flags {
    fn new(mode: Mode, start_block: TokenId) -> Flags {
        Flags {
            mode,
            parent: None,
            last_token: start_block,
            last_word: None,
            declaration_statement: false,
            declaration_assignment: false,
            multiline_frame: false,
            inline_frame: false,
            if_block: false,
            else_block: false,
            class_start_block: false,
            do_block: false,
            do_while: false,
            import_block: false,
            in_case: false,
            in_case_statement: false,
            case_body: false,
            case_block: false,
            indentation_level: 0,
            alignment: 0,
            line_indent_level: 0,
            start_line_index: 0,
            ternary_depth: 0,
        }
    }
}

/// The words after which a statement starts on the same line
/// (`_special_word_set`).
const SPECIAL_WORDS: &[&str] = &[
    "case", "return", "do", "if", "throw", "else", "await", "break", "continue", "async",
];

/// Words that must not be separated from the expression after them
/// (`_newline_restricted_tokens`).
const NEWLINE_RESTRICTED: &[&str] = &["async", "break", "continue", "return", "throw", "yield"];

fn is_array(mode: Mode) -> bool {
    mode == Mode::ArrayLiteral
}

fn is_expression(mode: Mode) -> bool {
    matches!(
        mode,
        Mode::Expression | Mode::ForInitializer | Mode::Conditional
    )
}

/// Beautifies javascript with jsbeautifier's rules.
pub fn beautify(source: &str, options: &JsOptions) -> String {
    if options.base.disabled {
        return source.to_string();
    }
    let mut options = options.clone();
    if options.base.eol == "auto" {
        options.base.eol = LineBreaks::Js.first(source).unwrap_or("\n").to_string();
    }
    let output = Output::new(&options.base, leading_blanks(source));
    let source = unpackers::run(source);
    let mut tokens = Tokenizer::new(&source, &options).tokenize();
    let start_block = tokens.alloc(Token::new(
        TokenType::StartBlock,
        String::new(),
        0,
        String::new(),
    ));

    let mut beautifier = Beautifier {
        options,
        frames: Vec::new(),
        free_frames: Vec::new(),
        stored: Vec::new(),
        flags: None,
        previous_flags: 0,
        flag_store: Vec::new(),
        tokens,
        output,
        last_last_text: String::new(),
        start_block,
    };
    beautifier.run()
}

struct Beautifier {
    options: JsOptions,
    frames: Vec<Flags>,
    /// Frames nothing refers to any more, to be reused.
    free_frames: Vec<FrameId>,
    /// Whether each frame is in `flag_store` (a frame is there at most
    /// once), so that freeing a frame need not search the store.
    stored: Vec<bool>,
    flags: Option<FrameId>,
    previous_flags: FrameId,
    flag_store: Vec<FrameId>,
    tokens: Tokens,
    output: Output,
    /// The text of the token before the last one.
    last_last_text: String,
    /// The placeholder `{` a fresh frame starts with as its last token.
    start_block: TokenId,
}

impl Beautifier {
    fn run(&mut self) -> String {
        self.set_mode(Mode::BlockStatement);
        self.tokens.restart();
        while let Some(current) = self.tokens.next() {
            self.handle_token(current, false);
            self.last_last_text = self.text(self.f().last_token).to_string();
            self.fm().last_token = current;
        }
        let eol = self.options.base.eol.clone();
        self.output.get_code(&eol)
    }

    // ---- Accessors ----

    fn f(&self) -> &Flags {
        &self.frames[self.flags.expect("a mode is set")]
    }

    fn fm(&mut self) -> &mut Flags {
        let id = self.flags.expect("a mode is set");
        &mut self.frames[id]
    }

    fn pf(&self) -> &Flags {
        &self.frames[self.previous_flags]
    }

    fn parent(&self) -> &Flags {
        &self.frames[self.f().parent.expect("a frame has a parent")]
    }

    fn tok(&self, id: TokenId) -> &Token {
        self.tokens.get(id)
    }

    fn kind(&self, id: TokenId) -> TokenType {
        self.tokens.get(id).kind
    }

    fn text(&self, id: TokenId) -> &str {
        &self.tokens.get(id).text
    }

    fn last(&self) -> TokenId {
        self.f().last_token
    }

    fn last_text(&self) -> &str {
        self.text(self.last())
    }

    fn last_kind(&self) -> TokenType {
        self.kind(self.last())
    }

    fn last_word(&self) -> &str {
        self.f().last_word.map_or("", |id| self.text(id))
    }

    fn peek_text(&self, index: isize) -> &str {
        self.tokens.peek(index).map_or("", |id| self.text(id))
    }

    /// `reserved_word(token, word)`
    fn reserved_word(&self, id: Option<TokenId>, word: &str) -> bool {
        id.is_some_and(|id| self.kind(id) == TokenType::Reserved && self.text(id) == word)
    }

    /// `reserved_array(token, words)`
    fn reserved_array(&self, id: Option<TokenId>, words: &[&str]) -> bool {
        id.is_some_and(|id| self.kind(id) == TokenType::Reserved && words.contains(&self.text(id)))
    }

    fn handle_token(&mut self, current: TokenId, preserve_statement_flags: bool) {
        match self.kind(current) {
            TokenType::StartExpr => self.handle_start_expr(current),
            TokenType::EndExpr => self.handle_end_expr(current),
            TokenType::StartBlock => self.handle_start_block(current),
            TokenType::EndBlock => self.handle_end_block(current),
            TokenType::Word | TokenType::Reserved => self.handle_word(current),
            TokenType::Semicolon => self.handle_semicolon(current),
            TokenType::String => self.handle_string(current),
            TokenType::Equals => self.handle_equals(current),
            TokenType::Operator => self.handle_operator(current),
            TokenType::Comma => self.handle_comma(current),
            TokenType::BlockComment => self.handle_block_comment(current, preserve_statement_flags),
            TokenType::Comment => self.handle_comment(current, preserve_statement_flags),
            TokenType::Dot => self.handle_dot(current),
            TokenType::Eof => self.handle_eof(current),
            _ => self.handle_unknown(current, preserve_statement_flags),
        }
    }

    fn handle_whitespace_and_comments(&mut self, current: TokenId, preserve_statement_flags: bool) {
        let newlines = self.tok(current).newlines;
        let keep_whitespace = self.options.keep_array_indentation && is_array(self.f().mode);

        if let Some(comments) = self.tok(current).comments_before.clone() {
            for comment in comments {
                // The cleanest handling of inline comments is to treat them
                // as though they aren't there: just continue formatting.
                // Unknown tokens are handled the same way.
                self.handle_whitespace_and_comments(comment, preserve_statement_flags);
                self.handle_token(comment, preserve_statement_flags);
            }
        }

        if keep_whitespace {
            for i in 0..newlines {
                self.print_newline(i > 0, preserve_statement_flags);
            }
        } else {
            let mut newlines = newlines as i64;
            let max = self.options.base.max_preserve_newlines;
            if max != 0 && newlines > max {
                newlines = max;
            }
            if self.options.base.preserve_newlines && newlines > 1 {
                self.print_newline(false, preserve_statement_flags);
                for _ in 1..newlines {
                    self.print_newline(true, preserve_statement_flags);
                }
            }
        }
    }

    fn allow_wrap_or_preserved_newline(&mut self, current: TokenId, force_linewrap: bool) {
        // Never wrap the first token of a line.
        if self.output.just_added_newline() {
            return;
        }

        let mut should_preserve_or_force = (self.options.base.preserve_newlines
            && self.tok(current).newlines > 0)
            || force_linewrap;
        let last_is_operator = is_positionable_operator(self.last_text());
        let current_is_operator = is_positionable_operator(self.text(current));

        if last_is_operator || current_is_operator {
            let should_print_operator_newline = (last_is_operator
                && matches!(
                    self.options.operator_position.as_str(),
                    "before-newline" | "preserve-newline"
                ))
                || current_is_operator;
            should_preserve_or_force = should_preserve_or_force && should_print_operator_newline;
        }

        if should_preserve_or_force {
            self.print_newline(false, true);
        } else if self.options.base.wrap_line_length > 0 {
            if self.reserved_array(Some(self.last()), NEWLINE_RESTRICTED) {
                // These tokens should never have a newline inserted between
                // them and the following expression.
                return;
            }
            self.output.set_wrap_point();
        }
    }

    fn print_newline(&mut self, force_newline: bool, preserve_statement_flags: bool) {
        if !preserve_statement_flags {
            let last = self.last();
            let text = self.text(last);
            if text != ";"
                && text != ","
                && text != "="
                && (self.kind(last) != TokenType::Operator || text == "--" || text == "++")
            {
                let next_token = self.tokens.peek(0);
                while self.f().mode == Mode::Statement
                    && !(self.f().if_block && self.reserved_word(next_token, "else"))
                    && !self.f().do_block
                {
                    self.restore_mode();
                }
            }
        }

        if self.output.add_new_line(force_newline) {
            self.fm().multiline_frame = true;
        }
    }

    fn print_token_line_indentation(&mut self, current: TokenId) {
        if self.output.just_added_newline() {
            let token = self.tok(current);
            if self.options.keep_array_indentation
                && token.newlines > 0
                && (is_array(self.f().mode) || token.text == "[")
            {
                let whitespace = token.whitespace_before.clone();
                self.output.set_current_line_indent(-1, 0);
                self.output.current_line_mut().push(whitespace);
                self.output.space_before_token = false;
            } else if self
                .output
                .set_indent(self.f().indentation_level, self.f().alignment)
            {
                self.fm().line_indent_level = self.f().indentation_level;
            }
        }
    }

    fn print_token(&mut self, current: TokenId, s: Option<&str>) {
        if self.output.raw {
            let token = self.tok(current);
            let (newlines, whitespace, text) = (
                token.newlines,
                token.whitespace_before.clone(),
                token.text.clone(),
            );
            self.output.add_raw_token(newlines, &whitespace, &text);
            return;
        }

        if self.options.comma_first
            && self
                .tok(current)
                .previous
                .is_some_and(|p| self.kind(p) == TokenType::Comma)
            && self.output.just_added_newline()
            && self.output.previous_line().and_then(|l| l.last()) == Some(",")
        {
            // If the comma was already at the start of the line, pull back
            // onto that line and reprint the indentation.
            let popped = self.output.previous_line_mut().and_then(|l| l.pop());
            if self.output.previous_line().is_some_and(|l| l.is_empty()) {
                if let (Some(line), Some(popped)) = (self.output.previous_line_mut(), popped) {
                    line.push(popped);
                }
                self.output.trim(true);
                self.output.current_line_mut().pop();
                self.output.trim(false);
            }

            // Add the comma in front of the next token.
            self.print_token_line_indentation(current);
            self.output.add_token(",");
            self.output.space_before_token = true;
        }

        let s = match s {
            Some(s) => s.to_string(),
            None => self.text(current).to_string(),
        };
        self.print_token_line_indentation(current);
        self.output.non_breaking_space = true;
        self.output.add_token(&s);
        if self.output.previous_token_wrapped {
            self.fm().multiline_frame = true;
        }
    }

    fn indent(&mut self) {
        self.fm().indentation_level += 1;
        self.output
            .set_indent(self.f().indentation_level, self.f().alignment);
    }

    fn deindent(&mut self) {
        let level = self.f().indentation_level;
        let allow_deindent = level > 0
            && self
                .f()
                .parent
                .is_none_or(|p| level > self.frames[p].indentation_level);
        if allow_deindent {
            self.fm().indentation_level -= 1;
        }
        self.output
            .set_indent(self.f().indentation_level, self.f().alignment);
    }

    fn alloc_frame(&mut self, flags: Flags) -> FrameId {
        match self.free_frames.pop() {
            Some(id) => {
                self.frames[id] = flags;
                id
            }
            None => {
                self.frames.push(flags);
                self.stored.push(false);
                self.frames.len() - 1
            }
        }
    }

    /// Frees a frame that may have become unreachable. Live frames are
    /// the current one, the previous one, the stored ones (each live
    /// frame's parent is stored) and frame 0, the parent of the root.
    fn release_frame(&mut self, id: FrameId) {
        if id != 0 && Some(id) != self.flags && id != self.previous_flags && !self.stored[id] {
            self.free_frames.push(id);
        }
    }

    fn set_mode(&mut self, mode: Mode) {
        let old_previous = self.previous_flags;
        match self.flags {
            Some(flags) => {
                self.flag_store.push(flags);
                self.stored[flags] = true;
                self.previous_flags = flags;
            }
            None => {
                let base = Flags::new(mode, self.start_block);
                self.previous_flags = self.alloc_frame(base);
            }
        }

        let mut flags = Flags::new(mode, self.start_block);
        let base = &self.frames[self.previous_flags];
        let mut next_indent_level = base.indentation_level;
        if !self.output.just_added_newline() && base.line_indent_level > next_indent_level {
            next_indent_level = base.line_indent_level;
        }
        flags.parent = Some(self.previous_flags);
        flags.last_token = base.last_token;
        flags.last_word = base.last_word;
        flags.indentation_level = next_indent_level;
        flags.start_line_index = self.output.get_line_number();

        let (level, alignment) = (flags.indentation_level, flags.alignment);
        let id = self.alloc_frame(flags);
        self.flags = Some(id);
        self.release_frame(old_previous);
        self.output.set_indent(level, alignment);
    }

    fn restore_mode(&mut self) {
        if let Some(top) = self.flag_store.pop() {
            self.stored[top] = false;
            let old_previous = self.previous_flags;
            self.previous_flags = self.flags.expect("a mode is set");
            self.flags = Some(top);
            self.release_frame(old_previous);
            if self.pf().mode == Mode::Statement {
                self.remove_redundant_indentation(self.previous_flags);
            }
        }
        self.output
            .set_indent(self.f().indentation_level, self.f().alignment);
    }

    /// Removes one indent from each line of a frame that did not need it.
    /// This can make a line wrap too soon (the wrap points were computed
    /// with the indent), which is minor compared to ugly indentation.
    fn remove_redundant_indentation(&mut self, frame: FrameId) {
        let frame = &self.frames[frame];
        if frame.multiline_frame
            || frame.mode == Mode::ForInitializer
            || frame.mode == Mode::Conditional
        {
            return;
        }
        let start = frame.start_line_index;
        self.output.remove_indent(start);
    }

    fn start_of_object_property(&self) -> bool {
        self.parent().mode == Mode::ObjectLiteral
            && self.f().mode == Mode::Statement
            && ((self.last_text() == ":" && self.f().ternary_depth == 0)
                || self.reserved_array(Some(self.last()), &["get", "set"]))
    }

    fn start_of_statement(&mut self, current: TokenId) -> bool {
        let last = Some(self.last());
        let cur = self.tok(current);
        let start = (self.reserved_array(last, &["var", "let", "const"])
            && cur.kind == TokenType::Word)
            || self.reserved_word(last, "do")
            || (!(self.parent().mode == Mode::ObjectLiteral && self.f().mode == Mode::Statement)
                && self.reserved_array(last, NEWLINE_RESTRICTED)
                && cur.newlines == 0)
            || (self.reserved_word(last, "else")
                && !(self.reserved_word(Some(current), "if") && cur.comments_before.is_none()))
            || (self.last_kind() == TokenType::EndExpr
                && (self.pf().mode == Mode::ForInitializer || self.pf().mode == Mode::Conditional))
            || (self.last_kind() == TokenType::Word
                && self.f().mode == Mode::BlockStatement
                && !self.f().in_case
                && !(cur.text == "--" || cur.text == "++")
                && self.last_last_text != "function"
                && cur.kind != TokenType::Word
                && cur.kind != TokenType::Reserved)
            || (self.f().mode == Mode::ObjectLiteral
                && ((self.last_text() == ":" && self.f().ternary_depth == 0)
                    || self.reserved_array(last, &["get", "set"])));

        if !start {
            return false;
        }
        self.set_mode(Mode::Statement);
        self.indent();
        self.handle_whitespace_and_comments(current, true);

        // Issue #276: if starting a new statement with [if, for, while,
        // do], push to a new line: if (a) if (b) if(c) d(); else e(); else f();
        if !self.start_of_object_property() {
            let force = self.reserved_array(Some(current), &["do", "for", "if", "while"]);
            self.allow_wrap_or_preserved_newline(current, force);
        }
        true
    }

    fn handle_start_expr(&mut self, current: TokenId) {
        if !self.start_of_statement(current) {
            self.handle_whitespace_and_comments(current, false);
        }

        let mut next_mode = Mode::Expression;

        if self.text(current) == "[" {
            if self.last_kind() == TokenType::Word || self.last_text() == ")" {
                if self.reserved_array(Some(self.last()), super::tokenizer::LINE_STARTERS) {
                    self.output.space_before_token = true;
                }
                self.print_token(current, None);
                self.set_mode(next_mode);
                self.indent();
                if self.options.space_in_paren {
                    self.output.space_before_token = true;
                }
                return;
            }

            next_mode = Mode::ArrayLiteral;

            if is_array(self.f().mode)
                && (self.last_text() == "["
                    || (self.last_text() == ","
                        && (self.last_last_text == "]" || self.last_last_text == "}")))
            {
                // ], [ goes to a new line
                // }, [ goes to a new line
                if !self.options.keep_array_indentation {
                    self.print_newline(false, false);
                }
            }

            if !matches!(
                self.last_kind(),
                TokenType::StartExpr
                    | TokenType::EndExpr
                    | TokenType::Word
                    | TokenType::Operator
                    | TokenType::Dot
            ) {
                self.output.space_before_token = true;
            }
        } else {
            if self.last_kind() == TokenType::Reserved {
                let last_text = self.last_text();
                if last_text == "for" {
                    self.output.space_before_token = self.options.space_before_conditional;
                    next_mode = Mode::ForInitializer;
                } else if matches!(last_text, "if" | "while" | "switch") {
                    self.output.space_before_token = self.options.space_before_conditional;
                    next_mode = Mode::Conditional;
                } else if matches!(self.last_word(), "await" | "async") {
                    // Should be a space between await and an IIFE, or async
                    // and an arrow function.
                    self.output.space_before_token = true;
                } else if last_text == "import" && self.tok(current).whitespace_before.is_empty() {
                    self.output.space_before_token = false;
                } else if is_line_starter(last_text) || last_text == "catch" {
                    self.output.space_before_token = true;
                }
            } else if matches!(self.last_kind(), TokenType::Equals | TokenType::Operator) {
                // Support of this kind of newline preservation:
                // a = (b &&
                //     (c || d));
                if !self.start_of_object_property() {
                    self.allow_wrap_or_preserved_newline(current, false);
                }
            } else if self.last_kind() == TokenType::Word {
                self.output.space_before_token = false;
                // function name() vs function name ()
                // function* name() vs function* name ()
                // async name() vs async name ()
                // In ES6, method properties can be abbreviated:
                // var obj = {a() {}} vs var obj = { a () {}}
                // var obj = { * a() {}} vs var obj = { * a () {}}
                // peek starts at the next token, so -1 is the current one.
                let peek_back_two = self.tokens.peek(-3);
                if self.options.space_after_named_function
                    && let Some(back_two) = peek_back_two
                {
                    let peek_back_three = self.tokens.peek(-4);
                    let back_two_text = self.text(back_two);
                    if self.reserved_array(Some(back_two), &["async", "function"])
                        || (back_two_text == "*"
                            && self.reserved_array(peek_back_three, &["async", "function"]))
                    {
                        self.output.space_before_token = true;
                    } else if self.f().mode == Mode::ObjectLiteral {
                        let back_three_text = peek_back_three.map_or("", |id| self.text(id));
                        if (back_two_text == "{" || back_two_text == ",")
                            || (back_two_text == "*"
                                && (back_three_text == "{" || back_three_text == ","))
                        {
                            self.output.space_before_token = true;
                        }
                    } else if self.f().parent.is_some() && self.parent().class_start_block {
                        self.output.space_before_token = true;
                    }
                }
            } else {
                // Support preserving wrapped arrow function expressions
                // a.b('c',
                //     () => d.e
                // )
                self.allow_wrap_or_preserved_newline(current, false);
            }

            // function() vs function (), typeof() vs typeof ()
            // function*() vs function* (), yield*() vs yield* ()
            if (self.last_kind() == TokenType::Reserved
                && (self.last_word() == "function" || self.last_word() == "typeof"))
                || (self.last_text() == "*"
                    && (matches!(self.last_last_text.as_str(), "function" | "yield")
                        || (self.f().mode == Mode::ObjectLiteral
                            && matches!(self.last_last_text.as_str(), "{" | ","))))
            {
                self.output.space_before_token = self.options.space_after_anon_function;
            }
        }

        if self.last_text() == ";" || self.last_kind() == TokenType::StartBlock {
            self.print_newline(false, false);
        } else if matches!(
            self.last_kind(),
            TokenType::EndExpr | TokenType::StartExpr | TokenType::EndBlock | TokenType::Comma
        ) || self.last_text() == "."
        {
            // Do nothing on (( and )( and ][ and ]( and .(
            let force = self.tok(current).newlines > 0;
            self.allow_wrap_or_preserved_newline(current, force);
        }

        self.print_token(current, None);
        self.set_mode(next_mode);

        if self.options.space_in_paren {
            self.output.space_before_token = true;
        }

        // In all cases, if we newline while inside an expression it should
        // be indented.
        self.indent();
    }

    fn handle_end_expr(&mut self, current: TokenId) {
        // Statements inside expressions are not valid syntax, but
        // statements must all be closed when their container closes.
        while self.f().mode == Mode::Statement {
            self.restore_mode();
        }

        self.handle_whitespace_and_comments(current, false);

        if self.f().multiline_frame {
            let force = self.text(current) == "]"
                && is_array(self.f().mode)
                && !self.options.keep_array_indentation;
            self.allow_wrap_or_preserved_newline(current, force);
        }

        if self.options.space_in_paren {
            if self.last_kind() == TokenType::StartExpr && !self.options.space_in_empty_paren {
                // Empty parens are always "()" and "[]", not "( )" or "[ ]".
                self.output.space_before_token = false;
                self.output.trim(false);
            } else {
                self.output.space_before_token = true;
            }
        }

        self.deindent();
        self.print_token(current, None);
        self.restore_mode();

        self.remove_redundant_indentation(self.previous_flags);

        // do {} while () // no statement required after
        if self.f().do_while && self.pf().mode == Mode::Conditional {
            let previous = self.previous_flags;
            self.frames[previous].mode = Mode::Expression;
            self.fm().do_block = false;
            self.fm().do_while = false;
        }
    }

    fn handle_start_block(&mut self, current: TokenId) {
        self.handle_whitespace_and_comments(current, false);

        // Check if this is a BlockStatement that should be treated as an
        // ObjectLiteral.
        let next_token = self.tokens.peek(0);
        let second_token = self.tokens.peek(1);
        let next_text = self.peek_text(0).to_string();
        if self.last_word() == "switch" && self.last_kind() == TokenType::EndExpr {
            self.set_mode(Mode::BlockStatement);
            self.fm().in_case_statement = true;
        } else if self.f().case_body {
            self.set_mode(Mode::BlockStatement);
        } else if let Some(second) = second_token.filter(|&second| {
            let next_kind = next_token.map(|id| self.kind(id));
            (matches!(self.text(second), ":" | ",")
                && matches!(
                    next_kind,
                    Some(TokenType::String | TokenType::Word | TokenType::Reserved)
                ))
                || (matches!(next_text.as_str(), "get" | "set" | "...")
                    && matches!(self.kind(second), TokenType::Word | TokenType::Reserved))
        }) {
            // TypeScript is not supported, but it has not been broken for
            // a very long time; try to keep not breaking it.
            if matches!(self.last_last_text.as_str(), "class" | "interface")
                && !matches!(self.text(second), ":" | ",")
            {
                self.set_mode(Mode::BlockStatement);
            } else {
                self.set_mode(Mode::ObjectLiteral);
            }
        } else if self.last_kind() == TokenType::Operator && self.last_text() == "=>" {
            // arrow function: (param1, paramN) => { statements }
            self.set_mode(Mode::BlockStatement);
        } else if matches!(
            self.last_kind(),
            TokenType::Equals | TokenType::StartExpr | TokenType::Comma | TokenType::Operator
        ) || self
            .reserved_array(Some(self.last()), &["return", "throw", "import", "default"])
        {
            // Detecting shorthand function syntax is difficult by scanning
            // forward, so check the surrounding context. If the block is
            // being returned, imported, export default, passed as arg,
            // assigned with = or assigned in a nested object, treat as an
            // ObjectLiteral.
            self.set_mode(Mode::ObjectLiteral);
        } else {
            self.set_mode(Mode::BlockStatement);
        }

        if self.reserved_array(self.tok(self.last()).previous, &["class", "extends"]) {
            self.fm().class_start_block = true;
        }

        let empty_braces = next_token.is_some_and(|id| {
            let token = self.tok(id);
            token.comments_before.is_none() && token.text == "}"
        });
        let empty_anonymous_function = empty_braces
            && self.last_word() == "function"
            && self.last_kind() == TokenType::EndExpr;

        if self.options.brace_preserve_inline {
            // Search forward for a newline wanted inside this block.
            let mut index: isize = 0;
            self.fm().inline_frame = true;
            loop {
                index += 1;
                let Some(check) = self.tokens.peek(index - 1) else {
                    break;
                };
                let check_token = self.tok(check);
                let (newlines, kind, opened) =
                    (check_token.newlines, check_token.kind, check_token.opened);
                if newlines > 0 {
                    self.fm().inline_frame = false;
                }
                if kind == TokenType::Eof
                    || (kind == TokenType::EndBlock && opened == Some(current))
                {
                    break;
                }
            }
        }

        let brace_style = self.options.brace_style.as_str();
        if (brace_style == "expand" || (brace_style == "none" && self.tok(current).newlines > 0))
            && !self.f().inline_frame
        {
            if self.last_kind() != TokenType::Operator
                && (empty_anonymous_function
                    || self.last_kind() == TokenType::Equals
                    || (self.reserved_array(Some(self.last()), SPECIAL_WORDS)
                        && self.last_text() != "else"))
            {
                self.output.space_before_token = true;
            } else {
                self.print_newline(false, true);
            }
        } else {
            // collapse || inline_frame
            if is_array(self.pf().mode)
                && matches!(self.last_kind(), TokenType::StartExpr | TokenType::Comma)
            {
                // If we're preserving inline, allow a newline between the
                // comma and the next brace.
                if self.f().inline_frame {
                    self.allow_wrap_or_preserved_newline(current, false);
                    self.fm().inline_frame = true;
                    let multiline = self.f().multiline_frame;
                    let previous = self.previous_flags;
                    self.frames[previous].multiline_frame |= multiline;
                    self.fm().multiline_frame = false;
                } else if self.last_kind() == TokenType::Comma {
                    self.output.space_before_token = true;
                }
            } else if !matches!(self.last_kind(), TokenType::Operator | TokenType::StartExpr) {
                if matches!(
                    self.last_kind(),
                    TokenType::StartBlock | TokenType::Semicolon
                ) && !self.f().inline_frame
                {
                    self.print_newline(false, false);
                } else {
                    self.output.space_before_token = true;
                }
            }
        }

        self.print_token(current, None);
        self.indent();

        // Except for specific cases, open braces are followed by a new line.
        if !empty_braces && !(self.options.brace_preserve_inline && self.f().inline_frame) {
            self.print_newline(false, false);
        }
    }

    fn handle_end_block(&mut self, current: TokenId) {
        // Statements must all be closed when their container closes.
        self.handle_whitespace_and_comments(current, false);

        while self.f().mode == Mode::Statement {
            self.restore_mode();
        }

        let empty_braces = self.last_kind() == TokenType::StartBlock;

        // Try inline_frame (only set with brace preserve-inline) first.
        if self.f().inline_frame && !empty_braces {
            self.output.space_before_token = true;
        } else if self.options.brace_style == "expand" {
            if !empty_braces {
                self.print_newline(false, false);
            }
        } else if !empty_braces {
            // skip {}
            if is_array(self.f().mode) && self.options.keep_array_indentation {
                self.options.keep_array_indentation = false;
                self.print_newline(false, false);
                self.options.keep_array_indentation = true;
            } else {
                self.print_newline(false, false);
            }
        }

        self.restore_mode();
        self.print_token(current, None);
    }

    fn handle_word(&mut self, current: TokenId) {
        if self.kind(current) == TokenType::Reserved {
            let text = self.text(current);
            let mode = self.f().mode;
            let retype = (matches!(text, "set" | "get") && mode != Mode::ObjectLiteral)
                || (text == "import" && matches!(self.peek_text(0), "(" | "."))
                || (matches!(text, "as" | "from") && !self.f().import_block)
                || (mode == Mode::ObjectLiteral && self.peek_text(0) == ":");
            if retype {
                self.tokens.get_mut(current).kind = TokenType::Word;
            }
        }

        if self.start_of_statement(current) {
            // The conditional starts the statement if appropriate.
            if self.reserved_array(Some(self.last()), &["var", "let", "const"])
                && self.kind(current) == TokenType::Word
            {
                self.fm().declaration_statement = true;
            }
        } else if self.tok(current).newlines > 0
            && !is_expression(self.f().mode)
            && (self.last_kind() != TokenType::Operator
                || (self.last_text() == "--" || self.last_text() == "++"))
            && self.last_kind() != TokenType::Equals
            && (self.options.base.preserve_newlines
                || !self.reserved_array(Some(self.last()), &["var", "let", "const", "set", "get"]))
        {
            self.handle_whitespace_and_comments(current, false);
            self.print_newline(false, false);
        } else {
            self.handle_whitespace_and_comments(current, false);
        }

        if self.f().do_block && !self.f().do_while {
            if self.reserved_word(Some(current), "while") {
                // do {} ## while ()
                self.output.space_before_token = true;
                self.print_token(current, None);
                self.output.space_before_token = true;
                self.fm().do_while = true;
                return;
            } else {
                // do {} should always have while as the next word. If we
                // don't see the expected while, recover.
                self.print_newline(false, false);
                self.fm().do_block = false;
            }
        }

        // if may be followed by else, or not. Bare/inline ifs are tricky:
        // the modes need unwinding correctly in
        // if (a) if (b) c(); else d(); else e();
        if self.f().if_block {
            if !self.f().else_block && self.reserved_word(Some(current), "else") {
                self.fm().else_block = true;
            } else {
                while self.f().mode == Mode::Statement {
                    self.restore_mode();
                }
                self.fm().if_block = false;
            }
        }

        if self.f().in_case_statement && self.reserved_array(Some(current), &["case", "default"]) {
            self.print_newline(false, false);
            if !self.f().case_block && (self.f().case_body || self.options.jslint_happy) {
                self.deindent();
            }
            self.fm().case_body = false;
            self.print_token(current, None);
            self.fm().in_case = true;
            return;
        }

        if matches!(
            self.last_kind(),
            TokenType::Comma | TokenType::StartExpr | TokenType::Equals | TokenType::Operator
        ) && !self.start_of_object_property()
            && !(
                // The start of an object property is different for numeric
                // values with +/- prefix operators.
                matches!(self.last_text(), "+" | "-")
                    && self.last_last_text == ":"
                    && self.parent().mode == Mode::ObjectLiteral
            )
        {
            self.allow_wrap_or_preserved_newline(current, false);
        }

        if self.reserved_word(Some(current), "function") {
            if matches!(self.last_text(), "}" | ";")
                || (self.output.just_added_newline()
                    && !(matches!(self.last_text(), "(" | "[" | "{" | ":" | "=" | ",")
                        || self.last_kind() == TokenType::Operator))
            {
                // Make sure there is a nice clean space of at least one
                // blank line before a new function definition, except in
                // arrays.
                if !self.output.just_added_blankline()
                    && self.tok(current).comments_before.is_none()
                {
                    self.print_newline(false, false);
                    self.print_newline(true, false);
                }
            }

            if matches!(self.last_kind(), TokenType::Reserved | TokenType::Word) {
                let last = Some(self.last());
                // `declare` accommodates TypeScript declare function
                // formatting.
                if self.reserved_array(last, &["get", "set", "new", "export"])
                    || self.reserved_array(last, NEWLINE_RESTRICTED)
                    || (self.reserved_word(last, "default") && self.last_last_text == "export")
                    || self.last_text() == "declare"
                {
                    self.output.space_before_token = true;
                } else {
                    self.print_newline(false, false);
                }
            } else if self.last_kind() == TokenType::Operator || self.last_text() == "=" {
                // foo = function
                self.output.space_before_token = true;
            } else if !self.f().multiline_frame
                && (is_expression(self.f().mode) || is_array(self.f().mode))
            {
                // (function
            } else {
                self.print_newline(false, false);
            }

            self.print_token(current, None);
            self.fm().last_word = Some(current);
            return;
        }

        #[derive(PartialEq)]
        enum Prefix {
            None,
            Space,
            Newline,
        }
        let mut prefix = Prefix::None;

        if self.last_kind() == TokenType::EndBlock {
            if self.pf().inline_frame {
                prefix = Prefix::Space;
            } else if !self.reserved_array(Some(current), &["else", "catch", "finally", "from"])
                || matches!(self.options.brace_style.as_str(), "expand" | "end-expand")
                || (self.options.brace_style == "none" && self.tok(current).newlines > 0)
            {
                prefix = Prefix::Newline;
            } else {
                prefix = Prefix::Space;
                self.output.space_before_token = true;
            }
        } else if self.last_kind() == TokenType::Semicolon && self.f().mode == Mode::BlockStatement
        {
            // TODO: Should this be for STATEMENT as well?
            prefix = Prefix::Newline;
        } else if self.last_kind() == TokenType::Semicolon && is_expression(self.f().mode) {
            prefix = Prefix::Space;
        } else if self.last_kind() == TokenType::String {
            prefix = Prefix::Newline;
        } else if matches!(self.last_kind(), TokenType::Reserved | TokenType::Word)
            || (self.last_text() == "*"
                && (matches!(self.last_last_text.as_str(), "function" | "yield")
                    || (self.f().mode == Mode::ObjectLiteral
                        && matches!(self.last_last_text.as_str(), "{" | ","))))
        {
            prefix = Prefix::Space;
        } else if self.last_kind() == TokenType::StartBlock {
            prefix = if self.f().inline_frame {
                Prefix::Space
            } else {
                Prefix::Newline
            };
        } else if self.last_kind() == TokenType::EndExpr {
            self.output.space_before_token = true;
            prefix = Prefix::Newline;
        }

        if self.reserved_array(Some(current), super::tokenizer::LINE_STARTERS)
            && self.last_text() != ")"
        {
            if self.f().inline_frame || self.last_text() == "else " || self.last_text() == "export"
            {
                prefix = Prefix::Space;
            } else {
                prefix = Prefix::Newline;
            }
        }

        if self.reserved_array(Some(current), &["else", "catch", "finally"]) {
            let brace_style = self.options.brace_style.as_str();
            if (!(self.last_kind() == TokenType::EndBlock
                && self.pf().mode == Mode::BlockStatement)
                || brace_style == "expand"
                || brace_style == "end-expand"
                || (brace_style == "none" && self.tok(current).newlines > 0))
                && !self.f().inline_frame
            {
                self.print_newline(false, false);
            } else {
                self.output.trim(true);
                // If we trimmed and there's something other than a close
                // block before us, put a newline back in. Handles the
                // '} // comment' scenario.
                if self.output.current_line().last() != Some("}") {
                    self.print_newline(false, false);
                }
                self.output.space_before_token = true;
            }
        } else if prefix == Prefix::Newline {
            if self.reserved_array(Some(self.last()), SPECIAL_WORDS) {
                // no newline between return nnn
                self.output.space_before_token = true;
            } else if self.last_text() == "declare"
                && self.reserved_array(Some(current), &["var", "let", "const"])
            {
                // Accommodates TypeScript declare formatting.
                self.output.space_before_token = true;
            } else if self.last_kind() != TokenType::EndExpr {
                if (self.last_kind() != TokenType::StartExpr
                    || !self.reserved_array(Some(current), &["var", "let", "const"]))
                    && self.last_text() != ":"
                {
                    // No need to force a newline on VAR: for (var x = 0...
                    if self.reserved_word(Some(current), "if") && self.last_text() == "else" {
                        self.output.space_before_token = true;
                    } else {
                        self.print_newline(false, false);
                    }
                }
            } else if self.reserved_array(Some(current), super::tokenizer::LINE_STARTERS)
                && self.last_text() != ")"
            {
                self.print_newline(false, false);
            }
        } else if self.f().multiline_frame
            && is_array(self.f().mode)
            && self.last_text() == ","
            && self.last_last_text == "}"
        {
            // }, in lists get a newline
            self.print_newline(false, false);
        } else if prefix == Prefix::Space {
            self.output.space_before_token = true;
        }

        if self
            .tok(current)
            .previous
            .is_some_and(|p| matches!(self.kind(p), TokenType::Word | TokenType::Reserved))
        {
            self.output.space_before_token = true;
        }

        self.print_token(current, None);
        self.fm().last_word = Some(current);

        if self.kind(current) == TokenType::Reserved {
            match self.text(current) {
                "do" => self.fm().do_block = true,
                "if" => self.fm().if_block = true,
                "import" => self.fm().import_block = true,
                "from" if self.f().import_block => self.fm().import_block = false,
                _ => {}
            }
        }
    }

    fn handle_semicolon(&mut self, current: TokenId) {
        if self.start_of_statement(current) {
            // A semicolon can be the start (and end) of a statement.
            self.output.space_before_token = false;
        } else {
            self.handle_whitespace_and_comments(current, false);
        }

        let next_token = self.tokens.peek(0);
        while self.f().mode == Mode::Statement
            && !(self.f().if_block && self.reserved_word(next_token, "else"))
            && !self.f().do_block
        {
            self.restore_mode();
        }

        if self.f().import_block {
            self.fm().import_block = false;
        }

        self.print_token(current, None);
    }

    fn handle_string(&mut self, current: TokenId) {
        let token = self.tok(current);
        let is_template = token.text.starts_with('`');
        let previous_text = token.previous.map_or("", |p| self.text(p)).to_string();
        if is_template
            && token.newlines == 0
            && token.whitespace_before.is_empty()
            && (self.last_kind() == TokenType::Word || previous_text == ")")
        {
            // This conditional checks backtick strings and makes no changes.
        } else if self.start_of_statement(current) {
            // One difference: strings want at least a space before.
            self.output.space_before_token = true;
        } else {
            self.handle_whitespace_and_comments(current, false);
            if matches!(self.last_kind(), TokenType::Reserved | TokenType::Word)
                || self.f().inline_frame
            {
                self.output.space_before_token = true;
            } else if matches!(
                self.last_kind(),
                TokenType::Comma | TokenType::StartExpr | TokenType::Equals | TokenType::Operator
            ) {
                if !self.start_of_object_property() {
                    self.allow_wrap_or_preserved_newline(current, false);
                }
            } else if is_template
                && self.last_kind() == TokenType::EndExpr
                && matches!(previous_text.as_str(), "]" | ")")
                && self.tok(current).newlines == 0
            {
                self.output.space_before_token = true;
            } else {
                self.print_newline(false, false);
            }
        }

        self.print_token(current, None);
    }

    fn handle_equals(&mut self, current: TokenId) {
        if !self.start_of_statement(current) {
            self.handle_whitespace_and_comments(current, false);
        }

        if self.f().declaration_statement {
            // Just got an '=' in a var-line: different line breaking rules
            // will apply.
            self.fm().declaration_assignment = true;
        }

        self.output.space_before_token = true;
        self.print_token(current, None);
        self.output.space_before_token = true;
    }

    fn handle_comma(&mut self, current: TokenId) {
        self.handle_whitespace_and_comments(current, true);

        self.print_token(current, None);
        self.output.space_before_token = true;

        if self.f().declaration_statement {
            if is_expression(self.parent().mode) {
                // Do not break on comma: for (var a = 1, b = 2
                self.fm().declaration_assignment = false;
            }

            if self.f().declaration_assignment {
                self.fm().declaration_assignment = false;
                self.print_newline(false, true);
            } else if self.options.comma_first {
                // For comma-first, allow a newline before the comma to turn
                // into a newline after the comma, fixed up later.
                self.allow_wrap_or_preserved_newline(current, false);
            }
        } else if self.f().mode == Mode::ObjectLiteral
            || (self.f().mode == Mode::Statement && self.parent().mode == Mode::ObjectLiteral)
        {
            if self.f().mode == Mode::Statement {
                self.restore_mode();
            }

            if !self.f().inline_frame {
                self.print_newline(false, false);
            }
        } else if self.options.comma_first {
            // EXPR or DO_BLOCK. For comma-first, allow a newline before the
            // comma to turn into a newline after the comma, fixed up later.
            self.allow_wrap_or_preserved_newline(current, false);
        }
    }

    fn handle_operator(&mut self, current: TokenId) {
        let text = self.text(current).to_string();
        let is_generator_asterisk = text == "*"
            && (self.reserved_array(Some(self.last()), &["function", "yield"])
                || matches!(
                    self.last_kind(),
                    TokenType::StartBlock
                        | TokenType::Comma
                        | TokenType::EndBlock
                        | TokenType::Semicolon
                ));
        let is_unary = matches!(text.as_str(), "+" | "-")
            && (matches!(
                self.last_kind(),
                TokenType::StartBlock
                    | TokenType::StartExpr
                    | TokenType::Equals
                    | TokenType::Operator
            ) || is_line_starter(self.last_text())
                || self.last_text() == ",");

        if !self.start_of_statement(current) {
            let preserve_statement_flags = !is_generator_asterisk;
            self.handle_whitespace_and_comments(current, preserve_statement_flags);
        }

        // Hack for actionscript's import .*;
        if text == "*" && self.last_kind() == TokenType::Dot {
            self.print_token(current, None);
            return;
        }

        if text == "::" {
            // No spaces around the exotic namespacing syntax operator.
            self.print_token(current, None);
            return;
        }

        if matches!(text.as_str(), "-" | "+") && self.start_of_object_property() {
            // A numeric value with a +/- symbol in front as a property.
            self.print_token(current, None);
            return;
        }

        // Allow line wrapping between operators when operator_position is
        // set to before or preserve.
        if self.last_kind() == TokenType::Operator
            && matches!(
                self.options.operator_position.as_str(),
                "before-newline" | "preserve-newline"
            )
        {
            self.allow_wrap_or_preserved_newline(current, false);
        }

        if text == ":" && self.f().in_case {
            self.print_token(current, None);
            self.fm().in_case = false;
            self.fm().case_body = true;
            if self.tokens.peek(0).map(|id| self.kind(id)) != Some(TokenType::StartBlock) {
                self.indent();
                self.print_newline(false, false);
                self.fm().case_block = false;
            } else {
                self.output.space_before_token = true;
                self.fm().case_block = true;
            }
            return;
        }

        let mut space_before = true;
        let mut space_after = true;
        let mut in_ternary = false;

        if text == ":" {
            if self.f().ternary_depth == 0 {
                // A colon is invalid javascript outside of a ternary and an
                // object, but do our best to guess what was meant.
                space_before = false;
            } else {
                self.fm().ternary_depth -= 1;
                in_ternary = true;
            }
        } else if text == "?" {
            self.fm().ternary_depth += 1;
        }

        // Handle the operator_position option prior to any conflicting
        // logic.
        if !is_unary
            && !is_generator_asterisk
            && self.options.base.preserve_newlines
            && is_positionable_operator(&text)
        {
            let is_colon = text == ":";
            let is_ternary_colon = is_colon && in_ternary;
            let is_other_colon = is_colon && !in_ternary;

            match self.options.operator_position.as_str() {
                "before-newline" => {
                    // A colon outside a ternary takes no space before.
                    self.output.space_before_token = !is_other_colon;
                    self.print_token(current, None);
                    if !is_colon || is_ternary_colon {
                        self.allow_wrap_or_preserved_newline(current, false);
                    }
                    self.output.space_before_token = true;
                    return;
                }
                "after-newline" => {
                    // For anything but a colon, or a colon in a ternary,
                    // print a newline.
                    self.output.space_before_token = true;
                    if !is_colon || is_ternary_colon {
                        if self
                            .tokens
                            .peek(0)
                            .is_some_and(|id| self.tok(id).newlines > 0)
                        {
                            self.print_newline(false, true);
                        } else {
                            self.allow_wrap_or_preserved_newline(current, false);
                        }
                    } else {
                        self.output.space_before_token = false;
                    }
                    self.print_token(current, None);
                    self.output.space_before_token = true;
                    return;
                }
                "preserve-newline" => {
                    if !is_other_colon {
                        self.allow_wrap_or_preserved_newline(current, false);
                    }
                    // After a newline, or for a colon outside a ternary, no
                    // space before.
                    self.output.space_before_token =
                        !(self.output.just_added_newline() || is_other_colon);
                    self.print_token(current, None);
                    self.output.space_before_token = true;
                    return;
                }
                _ => {}
            }
        }

        if is_generator_asterisk {
            self.allow_wrap_or_preserved_newline(current, false);
            space_before = false;
            let next_token = self.tokens.peek(0);
            space_after = next_token
                .is_some_and(|id| matches!(self.kind(id), TokenType::Word | TokenType::Reserved));
        } else if text == "..." {
            self.allow_wrap_or_preserved_newline(current, false);
            space_before = self.last_kind() == TokenType::StartBlock;
            space_after = false;
        } else if matches!(text.as_str(), "--" | "++" | "!" | "~") || is_unary {
            if matches!(self.last_kind(), TokenType::Comma | TokenType::StartExpr) {
                self.allow_wrap_or_preserved_newline(current, false);
            }

            space_before = false;
            space_after = false;

            // http://www.ecma-international.org/ecma-262/5.1/#sec-7.9.1
            // If there is a newline between -- or ++ and anything else, it
            // should be preserved.
            let newlines = self.tok(current).newlines;
            if newlines > 0 && matches!(text.as_str(), "--" | "++" | "~") {
                let new_line_needed =
                    self.reserved_array(Some(self.last()), SPECIAL_WORDS) && newlines > 0;
                if new_line_needed && (self.pf().if_block || self.pf().else_block) {
                    self.restore_mode();
                }
                self.print_newline(new_line_needed, true);
            }

            if self.last_text() == ";" && is_expression(self.f().mode) {
                // for (;; ++i)
                //         ^^
                space_before = true;
            }

            if self.last_kind() == TokenType::Reserved {
                space_before = true;
            } else if self.last_kind() == TokenType::EndExpr {
                space_before = !(self.last_text() == "]" && matches!(text.as_str(), "--" | "++"));
            } else if self.last_kind() == TokenType::Operator {
                // a++ + ++b
                // a - -b
                let last_text = self.last_text();
                space_before = matches!(text.as_str(), "--" | "-" | "++" | "+")
                    && matches!(last_text, "--" | "-" | "++" | "+");
                // + and - are not unary when preceded by -- or ++
                // a-- + b
                // a * +b
                // a - -b
                if matches!(text.as_str(), "-" | "+") && matches!(last_text, "--" | "++") {
                    space_after = true;
                }
            }

            if ((self.f().mode == Mode::BlockStatement && !self.f().inline_frame)
                || self.f().mode == Mode::Statement)
                && matches!(self.last_text(), "{" | ";")
            {
                // { foo: --i }
                // foo(): --bar
                self.print_newline(false, false);
            }
        }

        if space_before {
            self.output.space_before_token = true;
        }

        self.print_token(current, None);

        if space_after {
            self.output.space_before_token = true;
        }
    }

    fn handle_block_comment(&mut self, current: TokenId, preserve_statement_flags: bool) {
        if self.output.raw {
            let token = self.tok(current);
            let (newlines, whitespace, text) = (
                token.newlines,
                token.whitespace_before.clone(),
                token.text.clone(),
            );
            let ends_preserve =
                token.directives.as_ref().and_then(|d| d.get("preserve")) == Some("end");
            self.output.add_raw_token(newlines, &whitespace, &text);
            if ends_preserve {
                // When testing the raw output behavior, a directive does not
                // turn it off (test_output_raw is never set here).
                self.output.raw = false;
            }
            return;
        }

        if let Some(directives) = self.tok(current).directives.clone() {
            self.print_newline(false, preserve_statement_flags);
            self.print_token(current, None);
            if directives.get("preserve") == Some("start") {
                self.output.raw = true;
            }
            self.print_newline(false, true);
            return;
        }

        // An inline block comment.
        let token = self.tok(current);
        if !LineBreaks::Js.any(&token.text) && token.newlines == 0 {
            self.output.space_before_token = true;
            self.print_token(current, None);
            self.output.space_before_token = true;
            return;
        }

        let text = token.text.clone();
        let last_indent = token.whitespace_before.clone();
        let lines = LineBreaks::Js.split(&text);
        let last_indent_length = py_len(&last_indent);

        // A block comment starts with a new line.
        self.print_newline(false, preserve_statement_flags);

        // The first line is always indented.
        self.print_token(current, Some(lines[0]));
        self.print_newline(false, preserve_statement_flags);

        if lines.len() > 1 {
            let lines = &lines[1..];
            // Python's `any(l for l in lines if ...)` tests the lines
            // themselves, so an empty line never counts against javadoc.
            let javadoc = !lines.iter().any(|l| {
                !l.is_empty() && (py_strip(l).is_empty() || !py_lstrip(l).starts_with('*'))
            });
            let starless = lines
                .iter()
                .all(|l| l.starts_with(last_indent.as_str()) || py_strip(l).is_empty());

            if javadoc {
                self.fm().alignment = 1;
            }

            for line in lines {
                if javadoc {
                    // javadoc: reformat and re-indent
                    self.print_token(current, Some(py_lstrip(line)));
                } else if starless && py_len(line) > last_indent_length {
                    // starless: re-indent non-empty content, avoiding trim
                    let rest: String = line.chars().skip(last_indent_length).collect();
                    self.print_token(current, Some(&rest));
                } else {
                    // Normal comments are output raw.
                    self.output.set_current_line_indent(-1, 0);
                    self.output.add_token(line);
                }

                // For comments on their own line or more than one line,
                // make sure there's a new line after.
                self.print_newline(false, preserve_statement_flags);
            }

            self.fm().alignment = 0;
        }
    }

    fn handle_comment(&mut self, current: TokenId, preserve_statement_flags: bool) {
        if self.tok(current).newlines > 0 {
            self.print_newline(false, preserve_statement_flags);
        } else {
            self.output.trim(true);
        }

        self.output.space_before_token = true;
        self.print_token(current, None);
        self.print_newline(false, preserve_statement_flags);
    }

    fn handle_dot(&mut self, current: TokenId) {
        if !self.start_of_statement(current) {
            self.handle_whitespace_and_comments(current, true);
        }

        // `re.search("^([0-9])+$", last_text)`
        let digits = self
            .last_text()
            .strip_suffix('\n')
            .unwrap_or(self.last_text());
        if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            self.output.space_before_token = true;
        }

        if self.reserved_array(Some(self.last()), SPECIAL_WORDS) {
            self.output.space_before_token = false;
        } else {
            // Allow preserved newlines before dots in general; force
            // newlines on dots after a close paren with
            // break_chained_methods (bar().baz()).
            let force = self.last_text() == ")" && self.options.break_chained_methods;
            self.allow_wrap_or_preserved_newline(current, force);
        }

        // Only unindent a chained method dot if it starts a new line;
        // otherwise the automatic extra indentation removal handles any
        // over indent.
        if self.options.unindent_chained_methods && self.output.just_added_newline() {
            self.deindent();
        }

        self.print_token(current, None);
    }

    fn handle_unknown(&mut self, current: TokenId, preserve_statement_flags: bool) {
        self.print_token(current, None);
        if self.text(current).ends_with('\n') {
            self.print_newline(false, preserve_statement_flags);
        }
    }

    fn handle_eof(&mut self, current: TokenId) {
        // Unwind any open statements.
        while self.f().mode == Mode::Statement {
            self.restore_mode();
        }
        self.handle_whitespace_and_comments(current, false);
    }
}
