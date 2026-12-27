//! Find-references providers of the Symfony components domain.

mod asset;
mod doctrine;
mod environment;
mod event;
mod messenger;
mod serializer;

pub use asset::AssetReferenceProvider;
pub use doctrine::DoctrineReferenceProvider;
pub use environment::EnvironmentReferenceProvider;
pub use event::EventReferenceProvider;
pub use messenger::MessengerReferenceProvider;
pub use serializer::SerializerReferenceProvider;

#[allow(unused_imports)]
pub(crate) use swlsp_ide::reference::*;
pub(crate) use swlsp_ide_php_support::reference::*;

#[cfg(test)]
mod tests;
