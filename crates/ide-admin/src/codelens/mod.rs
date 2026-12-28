//! Code lenses of the Administration domain.

mod admin_component;
mod block_collision;

pub use admin_component::AdminComponentCodeLensProvider;
pub use block_collision::AdminBlockCollisionCodeLensProvider;

#[cfg(test)]
mod tests;
