//! Find-references providers.
//!
//! Providers holding a PHP index derive the request's memoized PHP semantic
//! state with [`php_context`] for PHP documents.

mod mixin;
mod style;
mod variable;

pub use mixin::MixinReferenceProvider;
pub use style::StyleClassReferenceProvider;
pub use variable::VariableReferenceProvider;
// What the reference providers of all domains share.
#[allow(unused_imports)]
pub(crate) use swlsp_ide::reference::*;

#[cfg(test)]
mod tests;
