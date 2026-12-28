//! Rename provider for SCSS variables, parameters, mixins and functions.

mod rename;

pub use rename::ScssRenameProvider;
// What the refactor providers of all domains share.
#[allow(unused_imports)]
pub(crate) use swlsp_ide::refactor::*;

#[cfg(test)]
mod tests;
