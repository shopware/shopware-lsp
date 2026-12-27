//! Hover providers of the Symfony components domain.

mod asset;
mod doctrine;
mod environment;
mod event;
mod http_client;
mod messenger;
mod serializer;
mod validation;

pub use asset::AssetHoverProvider;
pub use doctrine::DoctrineHoverProvider;
pub use environment::EnvironmentHoverProvider;
pub use event::EventHoverProvider;
pub use http_client::HttpClientHoverProvider;
pub use messenger::MessengerHoverProvider;
pub use serializer::SerializerHoverProvider;
pub use validation::ValidationHoverProvider;

#[allow(unused_imports)]
pub(crate) use swlsp_ide::hover::*;
pub(crate) use swlsp_ide_php_support::hover::*;

#[cfg(test)]
mod tests;
