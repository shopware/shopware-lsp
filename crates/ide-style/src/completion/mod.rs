//! Completion providers.

mod callable;
mod variable;

pub use callable::CallableCompletionProvider;
pub use variable::VariableCompletionProvider;
// What the completion providers of all domains share.
#[allow(unused_imports)]
pub(crate) use swlsp_ide::completion::*;

#[cfg(test)]
mod tests;
