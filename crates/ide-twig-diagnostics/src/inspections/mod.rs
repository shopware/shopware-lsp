//! Inspections of the Twig domain: each declares its languages and
//! codes, runs analyzers of [`crate::diagnostics`] and binds quick fixes.

mod help;
mod twig;

use std::sync::Arc;

use swlsp_ide::inspections::analyzer_inspection as analyzer;
use swlsp_ide::{Registrar, Services};
use swlsp_ide_php_support::ServicesPhpExt as _;
pub use twig::*;
// The shared inspection contract, so the inspections find it beside themselves.
#[allow(unused_imports)]
pub(crate) use swlsp_ide::inspections::*;

use crate::diagnostics::{self, DeclaredAnalyzer};

fn member_deprecations(
    analyzer: diagnostics::TwigMemberDeprecationAnalyzer,
) -> Arc<dyn swlsp_lsp::Inspection> {
    Arc::new(BoundInspection {
        definition: diagnostics::TwigMemberDeprecationAnalyzer::INSPECTION.definition(),
        analyzers: vec![Arc::new(analyzer)],
        fixes: vec![Arc::new(RewriteNodeFix)],
        bind: None,
    })
}

pub(crate) fn register(server: &Registrar<'_>, s: &Services) {
    let php = || s.php();
    let twig_index = s.require::<swlsp_twig::TwigIndexer>();
    let twig_components = s.require::<swlsp_twigcomponent::Index>();
    let twig_versioning = s.require::<swlsp_twig::VersioningService>();
    let translations = s.require::<swlsp_translation::Index>();
    let twig = || Some(twig_index.clone());
    let add = |inspection| server.inspection(inspection);

    add(analyzer(diagnostics::TwigEnumAnalyzer::new(php())));
    add(analyzer(diagnostics::TwigDeprecationAnalyzer::new(twig())));
    server.rule_help("twig.markup", help::MARKUP);
    server.rule_help("twig", help::TWIG);
    add(analyzer(diagnostics::TwigMarkupAnalyzer::new()));
    add(analyzer(diagnostics::TwigMemberMissingAnalyzer::new(
        twig(),
        php(),
    )));
    add(member_deprecations(
        diagnostics::TwigMemberDeprecationAnalyzer::new(twig(), php()),
    ));
    add(analyzer(diagnostics::TwigMemberCallAnalyzer::new(
        twig(),
        php(),
    )));
    add(new_twig_null_access(twig(), php()));
    add(new_twig_undefined_variable(twig(), php()));
    add(new_twig_dump_type(twig(), php()));
    add(new_include(twig_index.clone(), php()));
    add(new_template(&s.root, twig(), php()));
    add(analyzer(diagnostics::TwigRenderBlockAnalyzer::new(
        twig(),
        php(),
    )));
    add(analyzer(diagnostics::TwigMacroAnalyzer::new(twig())));
    add(new_component_props(
        twig_components.clone(),
        twig_index.clone(),
        php(),
    ));
    add(analyzer(diagnostics::TwigComponentAnalyzer::new(Some(
        twig_components.clone(),
    ))));
    add(analyzer(diagnostics::LiveComponentEventAnalyzer::new(
        Some(twig_components),
    )));
    add(new_twig_versioning(Some(twig_versioning)));
    for inspection in new_translation_inspections(
        translations,
        php(),
        server
            .domain_enabled("shopware.snippets")
            .then(|| s.require::<swlsp_snippet::SnippetIndexer>()),
    ) {
        add(inspection);
    }
}
