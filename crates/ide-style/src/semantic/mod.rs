//! Semantic tokens for the SCSS names whose meaning the syntax does not show.
//!
//! [`ScssSymbolProvider`] marks parameters, local variables, theme fields,
//! defined mixins and functions, and what comes from an installed package.
//! The other names keep the color of the editor's grammar.

mod symbols;

pub use symbols::ScssSymbolProvider;

#[cfg(test)]
mod tests;
