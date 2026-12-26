//! Shopware-specific semantic extensions layered on top of the
//! framework-neutral PHP engine: Shopware version resolution and PHP call
//! type inference.

pub mod search_result;
mod small_entities;
mod supported;
mod type_extension;
mod version;

pub use small_entities::{SMALL_ENTITIES, entity_name_from_identifier, small_entities};
pub use supported::{SupportedVersions, minimum_php};
pub use swlsp_php_project::constraint_lower_bound;
pub use type_extension::PhpTypeExtension;
pub use version::{ResolvedVersion, VersionError, VersionResolver, VersionSource};

pub const ENTITY_REPOSITORY_CLASS: &str =
    r"Shopware\Core\Framework\DataAbstractionLayer\EntityRepository";
pub const SALES_CHANNEL_REPOSITORY_CLASS: &str =
    r"Shopware\Core\System\SalesChannel\Entity\SalesChannelRepository";

/// Whether two PHP namespaces belong to the same Composer package (prefix
/// relation or same `Vendor\Package` root).
pub fn same_php_namespace_package(left: &str, right: &str) -> bool {
    let left = left.trim().trim_start_matches('\\');
    let right = right.trim().trim_start_matches('\\');
    if left.is_empty() || right.is_empty() {
        return left == right;
    }
    if left == right
        || left
            .strip_prefix(right)
            .is_some_and(|rest| rest.starts_with('\\'))
        || right
            .strip_prefix(left)
            .is_some_and(|rest| rest.starts_with('\\'))
    {
        return true;
    }
    php_package_root(left) == php_package_root(right)
}

fn php_package_root(namespace: &str) -> &str {
    let mut parts = namespace.splitn(3, '\\');
    let first = parts.next().unwrap_or_default();
    match parts.next() {
        Some(second) => &namespace[..first.len() + 1 + second.len()],
        None => namespace,
    }
}
