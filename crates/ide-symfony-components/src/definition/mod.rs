//! Go-to-definition providers of the Symfony components domain.

mod asset;
mod doctrine;
mod environment;
mod event;
mod http_client;
mod messenger;
mod serializer;
mod validation;

pub use asset::*;
pub use doctrine::*;
pub use environment::*;
pub use event::*;
pub use http_client::*;
pub use messenger::*;
pub use serializer::*;
pub use validation::*;

#[allow(unused_imports)]
pub(crate) use swlsp_ide_php_support::definition::{common, php_common};

#[cfg(test)]
mod tests;
