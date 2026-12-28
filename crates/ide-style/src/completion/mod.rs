//! Completion providers.

mod mixin;

pub use mixin::MixinCompletionProvider;
// What the completion providers of all domains share.
#[allow(unused_imports)]
pub(crate) use swlsp_ide::completion::*;

#[cfg(test)]
mod tests;
