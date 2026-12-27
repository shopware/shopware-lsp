//! Go-to-definition providers.

mod console;
mod console_helper;
mod container_constant;
mod controller;
mod route;
mod service;
mod symfony_config;
mod translation;

pub use console::*;
pub use console_helper::*;
pub use container_constant::*;
pub use controller::*;
pub use route::*;
pub use service::*;
pub use symfony_config::*;
pub use translation::*;
// What the definition providers of all domains share.
#[allow(unused_imports)]
pub(crate) use swlsp_ide_php_support::definition::{common, php_common};

#[cfg(test)]
mod tests;
