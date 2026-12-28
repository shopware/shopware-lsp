//! Go-to-definition providers.

mod import;
mod mixin;
mod style_class;
mod variable;

pub use import::ImportDefinitionProvider;
pub use mixin::MixinDefinitionProvider;
pub use style_class::*;
pub use variable::VariableDefinitionProvider;
// What the definition providers of all domains share.
#[allow(unused_imports)]
pub(crate) use swlsp_ide::definition::*;

#[cfg(test)]
mod tests;
