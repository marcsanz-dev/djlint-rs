//! The tokenizing loop shared by the tokenizers
//! (`jsbeautifier/core/tokenizer.py`).

use super::token::{Token, TokenId, TokenType, Tokens};

/// What a concrete tokenizer provides to the shared loop.
pub trait TokenSource {
    /// Reads the next token (after its whitespace) and stores it in
    /// `tokens`' arena. `tokens`' stream holds the tokens read so far.
    fn get_next_token(
        &mut self,
        tokens: &mut Tokens,
        previous: TokenId,
        open_token: Option<TokenId>,
    ) -> TokenId;

    /// Whether a token is a comment, to be attached to the token after it.
    fn is_comment(&self, token: &Token) -> bool;

    /// Whether a token opens a bracketed group.
    fn is_opening(&self, token: &Token) -> bool;

    /// Whether a token closes the group `open` opened.
    fn is_closing(&self, token: &Token, open: &Token) -> bool;
}

/// Reads every token up to and including the end-of-file token.
pub fn tokenize(source: &mut impl TokenSource) -> Tokens {
    let mut tokens = Tokens::new();
    let mut previous = tokens.alloc(Token::new(
        TokenType::Start,
        String::new(),
        0,
        String::new(),
    ));
    let mut open_token: Option<TokenId> = None;
    let mut open_stack: Vec<Option<TokenId>> = Vec::new();

    while tokens.get(previous).kind != TokenType::Eof {
        let current = get_next_token_with_comments(source, &mut tokens, previous, open_token);

        if source.is_opening(tokens.get(current)) {
            open_stack.push(open_token);
            open_token = Some(current);
        } else if let Some(open) = open_token
            && source.is_closing(tokens.get(current), tokens.get(open))
        {
            tokens.get_mut(current).opened = Some(open);
            tokens.get_mut(open).closed = Some(current);
            open_token = open_stack.pop().flatten();
            tokens.get_mut(current).parent = open_token;
        }

        tokens.add(current);
        previous = current;
    }
    tokens
}

fn get_next_token_with_comments(
    source: &mut impl TokenSource,
    tokens: &mut Tokens,
    previous: TokenId,
    open_token: Option<TokenId>,
) -> TokenId {
    let mut current = source.get_next_token(tokens, previous, open_token);

    if source.is_comment(tokens.get(current)) {
        let mut comments = Vec::new();
        while source.is_comment(tokens.get(current)) {
            comments.push(current);
            current = source.get_next_token(tokens, previous, open_token);
        }
        if !comments.is_empty() {
            tokens.get_mut(current).comments_before = Some(comments);
        }
    }

    let token = tokens.get_mut(current);
    token.parent = open_token;
    token.previous = Some(previous);
    tokens.get_mut(previous).next = Some(current);
    current
}
