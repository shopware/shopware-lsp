//! Hover providers.

mod variable;

pub use variable::VariableHoverProvider;
// What the hover providers of all domains share.
#[allow(unused_imports)]
pub(crate) use swlsp_ide::hover::*;

#[cfg(test)]
mod tests;
