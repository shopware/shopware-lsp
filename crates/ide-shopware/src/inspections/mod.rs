//! Inspections of the Shopware domain: each declares its languages and
//! codes, runs analyzers of [`crate::diagnostics`] and binds quick fixes.

mod help;
mod migration;
mod shopware;

pub use migration::*;
pub use shopware::*;
use swlsp_ide::inspections::analyzer_inspection as analyzer;
use swlsp_ide::{Registrar, Services};
// The shared inspection contract, so the inspections find it beside themselves.
#[allow(unused_imports)]
pub(crate) use swlsp_ide::inspections::*;

use crate::diagnostics;

use std::sync::Arc;

use crate::diagnostics::StoreComplianceResolver;

pub(crate) fn register(
    server: &Registrar<'_>,
    s: &Services,
    criteria: &crate::dal_criteria::CriteriaEntities,
    config: Option<Arc<crate::script_config::ScriptConfig>>,
    xml: Arc<crate::script_xml::ScriptXml>,
) {
    let php = || s.php();
    let add = |inspection| server.inspection(inspection);

    server.rule_help("shopware.storeReview", help::STORE_REVIEW);
    server.rule_help("shopware.dalDefinition", help::DAL_DEFINITION);
    server.rule_help("shopware.announced", help::ANNOUNCED);
    server.rule_help("shopware.migration", help::MIGRATION);
    server.rule_help("shopware.project", help::PROJECT);
    add(analyzer(diagnostics::ShopwarePhpLocalAnalyzer::new()));
    add(analyzer(
        diagnostics::ShopwarePhpSemanticAnalyzer::new(php())
            .with_versions(s.supported_versions.clone())
            .with_small_entities(s.small_entities.clone()),
    ));
    for inspection in new_shopware_migration_inspections(php(), s.supported_versions.clone()) {
        add(inspection);
    }
    add(analyzer(diagnostics::ThemeAnalyzer::new(
        &s.root,
        s.extensions.clone(),
    )));
    add(analyzer(diagnostics::DalEntityAnalyzer::new(Some(
        s.dal.clone(),
    ))));
    add(filter_inspection(diagnostics::DalFieldAnalyzer(
        criteria.clone(),
    )));
    add(analyzer(diagnostics::DalDefinitionAnalyzer::new(
        php(),
        Some(s.dal.clone()),
    )));
    add(new_shopware_criteria());
    add(new_shopware_routes(php()));
    add(new_shopware_migration_step(php()));
    add(new_migration_timestamps(php()));
    add(new_storefront_javascript(s.supported_versions.clone()));
    add(new_admin_api_contract(Some(s.routes.clone()), php()));
    add(analyzer(
        diagnostics::ShopwareDecorationAnalyzer::new(php()),
    ));
    let compliance: Arc<dyn StoreComplianceResolver> = s.extension_config.clone();
    add(shopware::new_store_composer(
        diagnostics::ShopwareStoreComposerAnalyzer::new(Some(compliance.clone()))
            .with_paths(s.paths.clone()),
    ));
    add(shopware::new_asset_dependency(
        diagnostics::AssetDependencyAnalyzer::new(s.paths.clone(), compliance.clone()),
    ));
    add(analyzer(diagnostics::AppManifestAnalyzer::new(Some(
        compliance.clone(),
    ))));
    add(analyzer(diagnostics::StoreThemeAnalyzer::new(Some(
        compliance.clone(),
    ))));
    add(analyzer(diagnostics::AppLayoutAnalyzer::new(
        s.extensions.clone(),
        Some(compliance),
    )));
    add(hint_inspection(diagnostics::DebugOutput));
    add(new_snippet_files());
    add(hint_inspection(diagnostics::Project::new(
        diagnostics::CoreSnippets(s.snippets.clone()),
    )));
    add(analyzer(diagnostics::EntitySnapshotAnalyzer::new(Some(
        Arc::new(s.entity_catalog()),
    ))));
    add(new_admin_dataset(diagnostics::AdminDataset {
        dal: s.dal.clone(),
        extensions: s.extensions.clone(),
    }));
    add(new_app_script(
        diagnostics::AppScriptAnalyzer::new(
            Some(s.app_scripts.clone()),
            Some(s.extensions.clone()),
        )
        .with_resources(
            criteria.scripts.as_ref().map(|_| criteria.catalog.clone()),
            config,
            xml,
        ),
    ));
    add(new_app_script_writer(diagnostics::AppScriptWriter(
        criteria.writer.clone(),
    )));
    add(filter_inspection(diagnostics::AppScriptCriteria(
        criteria.scripts.clone(),
    )));
    add(new_services_xml_migration());
    add(crate::admin_module::new_admin_module(
        crate::admin_module::Generator::new(
            Arc::new(s.entity_catalog()),
            s.dal.clone(),
            s.supported_versions.clone(),
        ),
    ));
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
