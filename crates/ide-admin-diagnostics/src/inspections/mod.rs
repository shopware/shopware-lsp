//! Inspections of the Administration domain: each declares its languages and
//! codes, runs analyzers of [`crate::diagnostics`] and binds quick fixes.

mod admin;
mod help;

pub use admin::*;
use swlsp_ide::{Registrar, Services};
// The shared inspection contract, so the inspections find it beside themselves.
#[allow(unused_imports)]
pub(crate) use swlsp_ide::inspections::*;

pub(crate) fn register(server: &Registrar<'_>, s: &Services) {
    let admin = s.get::<swlsp_admin::AdminComponentIndexer>();
    let supported_versions = s.value::<swlsp_shopware::SupportedVersions>().clone();
    let snippets = s.require::<swlsp_snippet::SnippetIndexer>();
    let routes = s.value::<swlsp_admin::AdminApiRoutes>().0.clone();
    server.rule_help("admin", help::ADMIN);
    for inspection in
        admin_inspections_with_snippets(admin.clone(), supported_versions.clone(), Some(snippets))
    {
        server.inspection(inspection);
    }
    server.inspection(analyzer_inspection(crate::diagnostics::Project::new(
        crate::diagnostics::RoutePrivilege(admin),
    )));
    server.inspection(new_admin_component_loading(supported_versions));
    server.inspection(new_admin_api_routes(Some(routes)));
}
