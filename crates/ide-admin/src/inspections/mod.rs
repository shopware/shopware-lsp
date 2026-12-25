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
    server.rule_help("admin", help::ADMIN);
    for inspection in admin_inspections_with_snippets(
        s.admin.clone(),
        s.supported_versions.clone(),
        Some(s.snippets.clone()),
    ) {
        server.inspection(inspection);
    }
    server.inspection(analyzer_inspection(crate::diagnostics::Project::new(
        crate::diagnostics::RoutePrivilege(s.admin.clone()),
    )));
    server.inspection(new_admin_component_loading(s.supported_versions.clone()));
    server.inspection(new_admin_api_routes(Some(s.routes.clone())));
}
