//! Shopware-specific semantic extensions layered on top of the
//! framework-neutral PHP engine: Shopware version resolution and PHP call
//! type inference.

mod constraint;
mod small_entities;
mod supported;
mod type_extension;
mod version;

pub use constraint::constraint_lower_bound;
pub use small_entities::{SMALL_ENTITIES, entity_name_from_identifier, small_entities};
pub use supported::{SupportedVersions, minimum_php};
pub use type_extension::PhpTypeExtension;
pub use version::{ResolvedVersion, VersionError, VersionResolver, VersionSource};
