//! Shopware migration and Criteria ID-filter inspections and quick fixes.

mod cookies;
mod help;
mod migration;

pub use cookies::{COOKIE_PROVIDER_FIX_ID, new_cookie_provider};
pub use migration::*;
use swlsp_ide::{Registrar, Services};
use swlsp_ide_php_support::ServicesPhpExt as _;
// The shared inspection contract, so the inspections find it beside themselves.
#[allow(unused_imports)]
pub(crate) use swlsp_ide::inspections::*;

pub(crate) fn register(server: &Registrar<'_>, s: &Services) {
    let php = s.php();
    let supported_versions = s.value::<swlsp_shopware::SupportedVersions>().clone();
    server.rule_help("shopware.announced", help::ANNOUNCED);
    server.rule_help("shopware.migration", help::MIGRATION);
    server.rule_help("shopware.criteria", help::CRITERIA);
    for inspection in new_shopware_migration_inspections(php, supported_versions.clone()) {
        server.inspection(inspection);
    }
    server.inspection(new_shopware_criteria());
    server.inspection(new_cookie_provider(
        s.require::<swlsp_symfony::ServiceIndex>(),
        supported_versions,
    ));
}
