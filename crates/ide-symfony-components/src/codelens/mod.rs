//! Code lenses of the Symfony components domain.

mod messenger;
mod serializer;
mod validation;
mod vite;

pub use messenger::MessengerCodeLensProvider;
pub use serializer::SerializerCodeLensProvider;
pub use validation::ValidationCodeLensProvider;
pub use vite::ViteCodeLensProvider;

#[cfg(test)]
mod tests;
