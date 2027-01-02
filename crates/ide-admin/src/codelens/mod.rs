//! Code lenses of the Administration domain.

mod admin_component;
mod block_collision;
mod member_collision;
mod shared;

pub use admin_component::AdminComponentCodeLensProvider;
pub use block_collision::AdminBlockCollisionCodeLensProvider;
pub use member_collision::AdminMemberCollisionCodeLensProvider;

#[cfg(test)]
mod tests;
