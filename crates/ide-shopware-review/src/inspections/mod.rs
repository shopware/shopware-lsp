//! Inspections of the Shopware Store review domain.

mod help;
mod shopware;

pub use shopware::*;
use swlsp_ide::inspections::analyzer_inspection as analyzer;
use swlsp_ide::{Registrar, Services};
use swlsp_ide_php_support::ServicesPhpExt as _;
// The shared inspection contract, so the inspections find it beside themselves.
#[allow(unused_imports)]
pub(crate) use swlsp_ide::inspections::*;
pub(crate) use swlsp_ide_php_support::inspections::*;

use std::sync::Arc;

use crate::diagnostics::{self, StoreComplianceResolver};

pub(crate) fn register(server: &Registrar<'_>, s: &Services) {
    let php = || s.php();
    let add = |inspection| server.inspection(inspection);
    let supported_versions = s.value::<swlsp_shopware::SupportedVersions>().clone();
    let extensions = s.require::<swlsp_extension::ExtensionIndexer>();
    let routes = s.require::<swlsp_symfony::RouteIndexer>();
    let extension_config = s.require::<swlsp_extension::ConfigIndex>();

    server.rule_help("shopware.storeReview", help::STORE_REVIEW);
    server.rule_help("shopware.review", help::PROJECT);

    add(analyzer(diagnostics::ShopwarePhpLocalAnalyzer::new()));
    add(analyzer(
        diagnostics::ShopwarePhpSemanticAnalyzer::new(php())
            .with_versions(supported_versions.clone())
            .with_small_entities(s.small_entities.clone()),
    ));
    add(analyzer(diagnostics::ThemeAnalyzer::new(
        &s.root,
        extensions.clone(),
    )));
    add(new_shopware_routes(php()));
    add(new_shopware_migration_step(php()));
    add(new_migration_timestamps(php()));
    add(new_storefront_javascript(supported_versions));
    add(new_admin_api_contract(Some(routes), php()));
    add(analyzer(
        diagnostics::ShopwareDecorationAnalyzer::new(php()),
    ));
    let compliance: Arc<dyn StoreComplianceResolver> = extension_config;
    add(analyzer(
        diagnostics::ShopwareStoreComposerAnalyzer::new(Some(compliance.clone()))
            .with_paths(s.paths.clone()),
    ));
    add(analyzer(diagnostics::AppManifestAnalyzer::new(Some(
        compliance.clone(),
    ))));
    add(analyzer(diagnostics::StoreThemeAnalyzer::new(Some(
        compliance.clone(),
    ))));
    add(analyzer(diagnostics::AppLayoutAnalyzer::new(
        extensions,
        Some(compliance),
    )));
    add(hint_inspection(diagnostics::DebugOutput));
    add(new_services_xml_migration());
}

fn hint_inspection<A: diagnostics::DeclaredAnalyzer + 'static>(
    analyzer: A,
) -> Arc<dyn swlsp_lsp::Inspection> {
    let mut definition = A::INSPECTION.definition();
    for problem in &mut definition.problems {
        problem.default_severity = swlsp_lsp_protocol::DiagnosticSeverity::HINT;
    }
    Arc::new(inspection::BoundInspection {
        definition,
        analyzers: vec![Arc::new(analyzer)],
        fixes: Vec::new(),
        bind: None,
    })
}
