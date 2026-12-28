//! Completion providers.

mod callable;
mod extend;
mod import;
mod variable;

pub use callable::CallableCompletionProvider;
pub use extend::ExtendCompletionProvider;
pub use import::ImportCompletionProvider;
pub use variable::VariableCompletionProvider;
// What the completion providers of all domains share.
#[allow(unused_imports)]
pub(crate) use swlsp_ide::completion::*;

#[cfg(test)]
mod tests;
