//! Inspections of the Administration domain: each declares its languages and
//! codes, runs analyzers of [`crate::diagnostics`] and binds quick fixes.

mod admin;
mod help;

pub use admin::*;

use std::path::Path;

use swlsp_ide::{Registrar, Services};
// The shared inspection contract, so the inspections find it beside themselves.
#[allow(unused_imports)]
pub(crate) use swlsp_ide::inspections::*;

pub(crate) fn register(server: &Registrar<'_>, s: &Services) {
    server.rule_help("admin", help::ADMIN);
    let client = server.server.downgrade();
    let root = s.root.clone();
    let admin_analyzer =
        crate::diagnostics::AdminAnalyzer::new(s.admin.clone()).with_notice(move |message| {
            // An open document may be checked before the first index is done.
            if !administration_is_installed(Path::new(&root)) {
                client.notice(message);
            }
        });
    for inspection in admin_inspections_with_snippets(
        s.admin.clone(),
        s.supported_versions.clone(),
        Some(s.snippets.clone()),
        admin_analyzer,
    ) {
        server.inspection(inspection);
    }
    server.inspection(analyzer_inspection(crate::diagnostics::Project::new(
        crate::diagnostics::RoutePrivilege(s.admin.clone()),
    )));
    server.inspection(new_admin_api_routes(Some(s.routes.clone())));
}

/// Whether the core Administration is in the project: a package of its own,
/// part of `shopware/platform`, or the Shopware repository itself.
fn administration_is_installed(root: &Path) -> bool {
    [
        "vendor/shopware/administration",
        "vendor/shopware/platform/src/Administration",
        "src/Administration",
    ]
    .iter()
    .any(|directory| root.join(directory).is_dir())
}
