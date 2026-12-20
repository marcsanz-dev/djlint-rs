//! The pieces both beautifiers share (`jsbeautifier/core/`): the input
//! scanner, patterns, tokens, the output builder and the common options.

pub mod chars;
pub mod directives;
pub mod inputscanner;
pub mod options;
pub mod output;
pub mod pattern;
#[rustfmt::skip]
pub mod tables;
pub mod templatablepattern;
pub mod token;
pub mod tokenizer;
pub mod whitespacepattern;
