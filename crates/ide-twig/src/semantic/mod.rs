//! Semantic token providers for Twig templates.
//!
//! - [`TwigSymbolProvider`] classifies Twig blocks, macros, imports, variables,
//!   parameters, filters, functions, tests, PHP-backed member accesses,
//!   `{% types %}` declarations and Twig components.
//! - [`TwigUxToolkitProvider`] colors `@prop`, `@block` and `@var` Twig
//!   comment annotations.

mod symbols;
mod twig_ux_toolkit;

pub use symbols::TwigSymbolProvider;
pub use twig_ux_toolkit::TwigUxToolkitProvider;
// What the semantic providers of all domains share.
#[allow(unused_imports)]
pub(crate) use swlsp_ide::semantic::*;

#[cfg(test)]
mod tests;
