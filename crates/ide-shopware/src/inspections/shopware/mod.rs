//! Shopware inspections with quick fixes beyond suggestions: PHP imports,
//! services.xml migration and app scripts.

mod admin_api_contract;
mod admin_dataset;
mod app_permission;
mod app_script;
mod app_script_writer;
mod asset_dependency;
mod choice;
mod migration_step;
pub(crate) mod routes;
mod services_xml_migration;
pub(crate) mod snippet_files;
mod storefront_js;

#[cfg(test)]
mod tests;

pub use admin_api_contract::{ADD_API_TYPE_MEMBER_FIX_ID, new_admin_api_contract};
pub(crate) use admin_dataset::new_admin_dataset;
pub use app_permission::ADD_APP_READ_PERMISSION_FIX_ID;
pub use app_script::new_app_script;
pub(crate) use app_script_writer::{ADD_REQUIRED_FIELDS, new_app_script_writer};
pub use asset_dependency::{
    REQUIRE_ASSET_DEPENDENCY_FIX_ID, REQUIRE_DEV_ASSET_DEPENDENCY_FIX_ID,
    SUGGEST_ASSET_DEPENDENCY_FIX_ID, new_asset_dependency, new_store_composer,
};
pub(crate) use choice::{
    CHANGE_FILTER_CHOICE, CHANGE_WRITER_CHOICE, ChoiceCorrection, filter_inspection,
};
pub(crate) use migration_step::new_migration_timestamps;
pub use migration_step::new_shopware_migration_step;
pub use routes::new_shopware_routes;
pub use services_xml_migration::{
    CONVERT_IMPORTED_SERVICES_XML_FIX_ID, CONVERT_SERVICES_XML_FIX_ID, new_services_xml_migration,
};
pub use snippet_files::{ADD_MISSING_SNIPPETS_FIX_ID, new_snippet_files};
pub use storefront_js::new_storefront_javascript;
