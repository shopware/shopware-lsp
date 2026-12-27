//! Lossless, error-tolerant Twig + HTML parser, plus typed AST wrappers,
//! semantic queries and a formatter built on the resulting
//! [`swlsp_syntax::SyntaxNode`] tree.

pub mod ast;
pub mod formatter;
pub mod lexer;
mod parser;
pub mod query;
pub mod see;
pub mod syntax;

pub use parser::{parse, parse_green, parse_shared};

swlsp_syntax::inventory::submit! {
    swlsp_language::ParserSpec {
        language: swlsp_language::LanguageId::Twig,
        parse,
        parse_shared,
    }
}
