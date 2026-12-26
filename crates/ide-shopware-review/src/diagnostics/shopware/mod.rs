//! Shopware Store review, PHP, Admin API contract, Storefront JS, services.xml
//! and theme analyzers.

mod admin_api_contract;
mod app_layout;
mod app_manifest;
mod debug_output;
mod decoration;
mod disk_stamp;
mod json_keys;
mod migration_timestamp;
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
pub use app_layout::{AppLayoutAnalyzer, AppLocator};
pub use app_manifest::AppManifestAnalyzer;
pub(crate) use debug_output::DebugOutput;
pub use decoration::ShopwareDecorationAnalyzer;
pub(crate) use migration_timestamp::MigrationTimestamps;
pub(crate) use php_api_contract::{ApiAction, ApiController, api_controller};
pub use php_local::*;
pub use php_migration_step::{MIGRATION_STEP_CODES, ShopwareMigrationStepAnalyzer};
pub use php_routes::{ROUTE_CODES, ShopwareRouteAnalyzer};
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
pub use store_composer::{ShopwareStoreComposerAnalyzer, StoreComplianceResolver};
pub use store_theme::StoreThemeAnalyzer;
pub use storefront_js::{STOREFRONT_JAVASCRIPT_CODES, StorefrontJavaScriptAnalyzer};
pub use theme::{IconProvider, ThemeAnalyzer};
