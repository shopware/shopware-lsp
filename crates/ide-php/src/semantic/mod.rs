//! PHP symbols and embedded JSON, CSS selector and XPath tokens.

mod embedded;
mod symbols;

pub(crate) use symbols::PhpSymbolProvider;

pub use embedded::{
    EmbeddedCssProvider, EmbeddedJsonProvider, EmbeddedLanguageProvider, EmbeddedXPathProvider,
};
// What the semantic providers of all domains share.
pub(crate) use swlsp_ide::semantic::*;

#[cfg(test)]
mod tests;
