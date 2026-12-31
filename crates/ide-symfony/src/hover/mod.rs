//! Hover providers.
//!
//! Every provider builds Markdown from byte ranges and converts byte
//! ranges to UTF-16 positions only when building the protocol range.

mod console;
mod console_helper;
mod controller;
mod route;
mod symfony_config;
mod translation;

pub use console::ConsoleHoverProvider;
pub use console_helper::ConsoleHelperHoverProvider;
pub use controller::ControllerHoverProvider;
pub use route::RouteHoverProvider;
pub use symfony_config::SymfonyConfigHoverProvider;
pub use translation::TranslationHoverProvider;
// What the hover providers of all domains share.
#[allow(unused_imports)]
pub(crate) use swlsp_ide::hover::*;
pub(crate) use swlsp_ide_php_support::hover::*;

#[cfg(test)]
mod tests;
