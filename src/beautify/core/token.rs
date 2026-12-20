//! Tokens and token streams (`jsbeautifier/core/token.py`,
//! `tokenstream.py`).
//!
//! Python links tokens to each other (`previous`, `next`, `parent`,
//! `opened`, `closed`) by reference and mutates them after tokenizing (the
//! javascript beautifier retypes reserved words). Here every token lives in
//! one arena, `Tokens`, and the links are indices into it.

use super::directives::DirectiveMap;

/// The token types of the core tokenizer and the javascript tokenizer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenType {
    Start,
    Raw,
    Eof,
    StartExpr,
    EndExpr,
    StartBlock,
    EndBlock,
    Word,
    Reserved,
    Semicolon,
    String,
    Equals,
    Operator,
    Comma,
    BlockComment,
    Comment,
    Dot,
    Unknown,
}

/// The index of a token in its arena.
pub type TokenId = usize;

#[derive(Clone, Debug)]
pub struct Token {
    pub kind: TokenType,
    pub text: String,
    pub comments_before: Option<Vec<TokenId>>,
    pub newlines: usize,
    pub whitespace_before: String,
    pub parent: Option<TokenId>,
    pub next: Option<TokenId>,
    pub previous: Option<TokenId>,
    pub opened: Option<TokenId>,
    pub closed: Option<TokenId>,
    pub directives: Option<DirectiveMap>,
}

impl Token {
    pub fn new(kind: TokenType, text: String, newlines: usize, whitespace_before: String) -> Token {
        Token {
            kind,
            text,
            comments_before: None,
            newlines,
            whitespace_before,
            parent: None,
            next: None,
            previous: None,
            opened: None,
            closed: None,
            directives: None,
        }
    }
}

/// Every token of one run, and the stream of the ones the beautifier walks
/// (comments hang off the token after them).
#[derive(Default)]
pub struct Tokens {
    arena: Vec<Token>,
    stream: Vec<TokenId>,
    position: usize,
}

impl Tokens {
    pub fn new() -> Tokens {
        Tokens::default()
    }

    /// Stores a token in the arena (not in the stream).
    pub fn alloc(&mut self, token: Token) -> TokenId {
        self.arena.push(token);
        self.arena.len() - 1
    }

    /// Appends a stored token to the stream.
    pub fn add(&mut self, id: TokenId) {
        self.stream.push(id);
    }

    pub fn is_empty(&self) -> bool {
        self.stream.is_empty()
    }

    pub fn restart(&mut self) {
        self.position = 0;
    }

    pub fn next(&mut self) -> Option<TokenId> {
        let id = self.stream.get(self.position).copied()?;
        self.position += 1;
        Some(id)
    }

    /// The token `index` places after the cursor (negative looks back).
    pub fn peek(&self, index: isize) -> Option<TokenId> {
        let index = self.position as isize + index;
        if index >= 0 {
            self.stream.get(index as usize).copied()
        } else {
            None
        }
    }

    pub fn get(&self, id: TokenId) -> &Token {
        &self.arena[id]
    }

    pub fn get_mut(&mut self, id: TokenId) -> &mut Token {
        &mut self.arena[id]
    }
}
