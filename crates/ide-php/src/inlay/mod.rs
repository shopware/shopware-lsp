//! Inlay hint providers.

mod arguments;
mod closure;
mod phpunit_provider;

pub(crate) use arguments::ArgumentHints;

pub use phpunit_provider::PhpUnitProviderProvider;
// What the inlay providers of all domains share.
#[allow(unused_imports)]
pub(crate) use swlsp_ide::inlay::*;

#[cfg(test)]
mod tests;
