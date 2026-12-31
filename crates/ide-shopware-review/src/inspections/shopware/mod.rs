//! Shopware review inspections with quick fixes.

mod admin_api_contract;
mod services_xml_migration;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use swlsp_lsp::Inspection;
use swlsp_php::PhpIndex;
use swlsp_shopware::SupportedVersions;

pub use admin_api_contract::{
    ADD_API_TYPE_MEMBER_FIX_ID, UPDATE_API_CLIENT_FIX_ID, new_admin_api_contract,
};
pub use services_xml_migration::{
    CONVERT_IMPORTED_SERVICES_XML_FIX_ID, CONVERT_SERVICES_XML_FIX_ID, new_services_xml_migration,
};

use crate::diagnostics::{
    MigrationTimestamps, Project, ShopwareMigrationStepAnalyzer, ShopwareRouteAnalyzer,
    StorefrontJavaScriptAnalyzer,
};
use crate::inspections::{analyzer_inspection, php_analyzer_inspection};

pub fn new_shopware_routes(php_index: Option<PhpIndex>) -> Arc<dyn Inspection> {
    php_analyzer_inspection(ShopwareRouteAnalyzer::new(php_index))
}

pub fn new_shopware_migration_step(php_index: Option<PhpIndex>) -> Arc<dyn Inspection> {
    analyzer_inspection(ShopwareMigrationStepAnalyzer::new(php_index))
}

pub(crate) fn new_migration_timestamps(index: Option<PhpIndex>) -> Arc<dyn Inspection> {
    analyzer_inspection(Project::new(MigrationTimestamps(index)))
}

pub fn new_storefront_javascript(versions: impl Into<SupportedVersions>) -> Arc<dyn Inspection> {
    analyzer_inspection(StorefrontJavaScriptAnalyzer::new(versions))
}
