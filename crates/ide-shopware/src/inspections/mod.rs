//! Inspections of the Shopware DAL, App Script and snippet domain.

mod help;
mod shopware;

pub use shopware::*;
use swlsp_ide::inspections::analyzer_inspection as analyzer;
use swlsp_ide::{Registrar, Services};
use swlsp_ide_php_support::ServicesPhpExt as _;
// The shared inspection contract, so the inspections find it beside themselves.
#[allow(unused_imports)]
pub(crate) use swlsp_ide::inspections::*;

use std::sync::Arc;

use crate::diagnostics;

pub(crate) fn register(
    server: &Registrar<'_>,
    s: &Services,
    criteria: &crate::dal_criteria::CriteriaEntities,
    config: Option<Arc<crate::script_config::ScriptConfig>>,
    xml: Arc<crate::script_xml::ScriptXml>,
) {
    let php = || s.php();
    let add = |inspection| server.inspection(inspection);
    let extensions = s.require::<swlsp_extension::ExtensionIndexer>();
    let dal = s.require::<swlsp_shopware_dal::Index>();
    let snippets = s.require::<swlsp_snippet::SnippetIndexer>();
    let app_scripts = s.require::<swlsp_appscript::Index>();

    server.rule_help("shopware.dalDefinition", help::DAL_DEFINITION);
    server.rule_help("shopware.project", help::PROJECT);

    add(analyzer(diagnostics::DalEntityAnalyzer::new(Some(
        dal.clone(),
    ))));
    add(filter_inspection(diagnostics::DalFieldAnalyzer(
        criteria.clone(),
    )));
    add(analyzer(diagnostics::DalDefinitionAnalyzer::new(
        php(),
        Some(dal.clone()),
    )));
    add(new_snippet_files());
    add(new_theme_texts(crate::theme_texts::Themes {
        index: s.require::<swlsp_theme::ThemeConfigIndexer>(),
        versions: s.value::<swlsp_shopware::SupportedVersions>().clone(),
    }));
    add(hint_inspection(diagnostics::Project::new(
        diagnostics::CoreSnippets(snippets),
    )));
    add(new_admin_dataset(diagnostics::AdminDataset {
        dal,
        extensions: extensions.clone(),
    }));
    add(new_app_script(
        diagnostics::AppScriptAnalyzer::new(Some(app_scripts), Some(extensions)).with_resources(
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
