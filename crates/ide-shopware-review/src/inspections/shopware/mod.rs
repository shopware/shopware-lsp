//! Shopware review inspections with quick fixes.

mod admin_api_contract;
mod migration_step;
pub(crate) mod routes;
mod services_xml_migration;
mod storefront_js;

#[cfg(test)]
mod tests;

pub use admin_api_contract::{ADD_API_TYPE_MEMBER_FIX_ID, new_admin_api_contract};
pub(crate) use migration_step::new_migration_timestamps;
pub use migration_step::new_shopware_migration_step;
pub use routes::new_shopware_routes;
pub use services_xml_migration::{
    CONVERT_IMPORTED_SERVICES_XML_FIX_ID, CONVERT_SERVICES_XML_FIX_ID, new_services_xml_migration,
};
pub use storefront_js::new_storefront_javascript;
