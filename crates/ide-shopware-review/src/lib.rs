//! Shopware Store review, PHP semantic/local rules, Admin API contracts and
//! service generation, routes, migration steps, storefront JS and services.xml
//! inspections.

pub mod api_service;
pub mod diagnostics;
pub mod inspections;

use std::sync::Arc;

use swlsp_ide::{Domain, Registrar, Services};
use swlsp_ide_php_support::ServicesPhpExt as _;

pub const DOMAIN: Domain = Domain {
    id: "shopware-review",
    register,
};

fn register(server: &Registrar<'_>, s: &Services) {
    let extensions = s.require::<swlsp_extension::ExtensionIndexer>();
    let admin_api_requests = s.get::<swlsp_admin::ApiRequestIndex>();

    inspections::register(server, s);

    let api_services = Arc::new(api_service::ApiServiceProvider::new(
        s.php(),
        extensions,
        admin_api_requests,
        Some(Arc::new(server.server.downgrade())),
    ));
    let client_tags = Arc::new(api_service::ClientTagProvider::new(
        s.php(),
        s.require::<swlsp_symfony::RouteIndexer>(),
    ));
    server.completion(client_tags.clone());
    server.definition(client_tags);
    server.action(api_services.clone());
    server.command(api_services);
}
