//! Find-references providers.
//!
//! Providers holding a PHP index derive the request's memoized PHP semantic
//! state with [`php_context`] for PHP documents.

mod controller;
mod route;

pub use controller::ControllerReferenceProvider;
pub use route::RouteReferenceProvider;
// What the reference providers of all domains share.
#[allow(unused_imports)]
pub(crate) use swlsp_ide::reference::*;
pub(crate) use swlsp_ide_php_support::reference::*;

#[cfg(test)]
mod tests;
