//! Shopware analyzers: syntax-local and semantic PHP rules, decoration,
//! Store metadata (composer.json, app manifest, theme.json, app file
//! layout), snippet file consistency, entity snapshots, DAL entity names and
//! definitions, services.xml deprecation, app scripts and theme icons.
//!
//! The semantic PHP rules share one analyzer and one tree walk
//! (`php_semantic`); `php_conventions`, `php_http` and `php_filesystem` hold
//! its rules by subject.

mod admin_api_contract;
mod admin_dataset;
mod app_layout;
mod app_manifest;
mod app_script;
mod app_script_criteria;
mod app_script_writer;
mod asset_dependency;
mod dal_definition;
mod dal_entity;
mod dal_field;
mod decoration;
mod disk_stamp;
mod entity_snapshot;
mod json_keys;
mod migration_timestamp;
pub(crate) use migration_timestamp::MigrationTimestamps;
mod debug_output;
mod php_api_contract;
mod php_conventions;
mod php_filesystem;
mod php_http;
mod php_listeners;
mod php_local;
mod php_migration_step;
mod php_preflight;
mod php_routes;
mod php_semantic;
mod php_store;
mod services_xml;
pub(crate) use debug_output::DebugOutput;
mod snippet_collision;
mod snippet_files;
pub(crate) use snippet_collision::CoreSnippets;
mod store_composer;
mod store_icon;
mod store_license;
mod store_metadata;
mod store_theme;
mod storefront_js;
mod theme;
mod util;

#[cfg(test)]
mod tests;

pub use admin_api_contract::{ADMIN_API_CONTRACT_CODES, AdminApiContractAnalyzer};
pub(crate) use admin_dataset::{
    AdminDataset, MISSING as DATASET_MISSING, UNFILTERED as DATASET_UNFILTERED,
};
pub use app_layout::{AppLayoutAnalyzer, AppLocator};
pub use app_manifest::AppManifestAnalyzer;
pub use app_script::AppScriptAnalyzer;
pub(crate) use app_script_criteria::AppScriptCriteria;
pub(crate) use app_script_writer::AppScriptWriter;
pub(crate) use asset_dependency::ASSET_DEPENDENCY;
pub use asset_dependency::AssetDependencyAnalyzer;
pub use dal_definition::DalDefinitionAnalyzer;
pub use dal_entity::DalEntityAnalyzer;
pub(crate) use dal_field::DalFieldAnalyzer;
pub use decoration::ShopwareDecorationAnalyzer;
pub use entity_snapshot::EntitySnapshotAnalyzer;
pub(crate) use json_keys::{pair_key, pair_value, pairs, root_object};
pub(crate) use php_api_contract::{ApiAction, ApiController, api_controller};
pub use php_local::*;
pub use php_migration_step::{MIGRATION_STEP_CODES, ShopwareMigrationStepAnalyzer};
pub use php_routes::{ROUTE_CODES, ShopwareRouteAnalyzer};
pub(crate) use php_semantic::same_php_namespace_package;
pub use php_semantic::{
    SHOPWARE_PHP_CONCRETE_DECORATOR_EXTENSION_CODE, SHOPWARE_PHP_DEFAULT_CONTEXT_CODE,
    SHOPWARE_PHP_EMPTY_RESPONSE_CODE, SHOPWARE_PHP_INTERNAL_CLASS_EXTENSION_CODE,
    SHOPWARE_PHP_INTERNAL_FUNCTION_CALL_CODE, SHOPWARE_PHP_INTERNAL_METHOD_CALL_CODE,
    SHOPWARE_PHP_LOCAL_WRITE_CODE, SHOPWARE_PHP_REPOSITORY_IN_LOOP_CODE,
    SHOPWARE_PHP_ROUTE_LISTENER_CODE, SHOPWARE_PHP_SCHEDULED_TASK_INTERVAL_CODE,
    SHOPWARE_PHP_SESSION_CONSTRUCTOR_CODE, SHOPWARE_PHP_SESSION_PAYMENT_HANDLER_CODE,
    SHOPWARE_PHP_SESSION_STORE_API_CODE, SHOPWARE_PHP_SYMFONY_COOKIE_CODE,
    SHOPWARE_PHP_SYSTEM_CONFIG_SALES_CHANNEL_CODE, SHOPWARE_PHP_USER_STORE_TOKEN_CODE,
    ShopwarePhpSemanticAnalyzer,
};
pub(crate) use services_xml::is_local_xml_resource;
pub use services_xml::{
    ROUTES_XML_DEPRECATED_CODE, SERVICES_XML_DEPRECATED_CODE, ServicesXmlDeprecationAnalyzer,
    ServicesXmlDeprecationPayload, ServicesXmlImportAnalyzer, ServicesXmlImportPayload,
};
pub use snippet_files::SnippetFileAnalyzer;
pub(crate) use snippet_files::{
    MISSING_CODE as SNIPPET_FILE_MISSING_CODE, is_snippet_file, main_snippet_file,
    translated_snippet_files,
};

pub use store_composer::{ShopwareStoreComposerAnalyzer, StoreComplianceResolver};
pub use store_theme::StoreThemeAnalyzer;
pub use storefront_js::{STOREFRONT_JAVASCRIPT_CODES, StorefrontJavaScriptAnalyzer};
pub use theme::{IconProvider, ThemeAnalyzer};
