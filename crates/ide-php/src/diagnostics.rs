//! PHP inspections.

mod class_import;
mod class_name;
mod implement_methods;
mod match_arms;

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use swlsp_ide::inspections::{BoundInspection, DeclaredAnalyzer};
use swlsp_ide::{Registrar, Services};
use swlsp_ide_php_support::ServicesPhpExt as _;
use swlsp_language::LanguageId;
use swlsp_lsp::{DocumentObserver, TextDocument};
use swlsp_lsp_phpsemantic::Provider as PhpFeatures;
use swlsp_php::LanguageLevels;
use swlsp_uriutil::filepath;

/// Adapts the PHP semantic provider to the analyzer interface.
struct PhpSemanticAnalyzer(Arc<PhpFeatures>);

impl swlsp_ide::diagnostics::ProblemAnalyzer for PhpSemanticAnalyzer {
    fn analyze(
        &self,
        ctx: &swlsp_lsp::Context,
        document: &Arc<swlsp_lsp::TextDocument>,
    ) -> Result<Vec<swlsp_lsp::Problem>, swlsp_lsp::BoxError> {
        self.0.analyze(ctx, document)
    }

    fn input_revision(&self, document: &swlsp_lsp::TextDocument) -> Option<u64> {
        // Package targets can move in either direction, so adding them to
        // a growing PHP index revision could hide simultaneous changes.
        let mut revision = DefaultHasher::new();
        swlsp_ide::diagnostics::inputs(&self.0.index()).hash(&mut revision);
        self.0
            .language_level(&document.uri)
            .map(|v| (v.major, v.minor))
            .hash(&mut revision);
        Some(revision.finish())
    }
}

impl swlsp_ide::diagnostics::DeclaredAnalyzer for PhpSemanticAnalyzer {
    const INSPECTION: swlsp_lsp::InspectionSpec = swlsp_lsp_phpsemantic::INSPECTION;
}

fn path_within_directory(path: &str, directory: &str) -> bool {
    let path = filepath::clean_cow(path);
    let directory = filepath::clean_cow(directory);
    if directory.as_ref() == "." {
        return true;
    }
    path.as_ref() == directory.as_ref()
        || (path.len() > directory.len()
            && path.starts_with(directory.as_ref())
            && (directory
                .as_bytes()
                .last()
                .is_some_and(|&byte| filepath::is_path_separator(byte))
                || filepath::is_path_separator(path.as_bytes()[directory.len()])))
}

fn register_language_levels_observer(server: &Registrar<'_>, levels: &Arc<LanguageLevels>) {
    // Weak handles: callbacks live inside the server itself.
    let lsp = server.server.downgrade();
    levels.set_on_change(Some(Arc::new(move |directory: &str| {
        let Some(lsp) = lsp.upgrade() else {
            return;
        };
        lsp.refresh_open_document_diagnostics(|document: &TextDocument| {
            document.language == Some(LanguageId::Php)
                && swlsp_uriutil::path(&document.uri)
                    .is_ok_and(|path| path_within_directory(&path, directory))
        });
    })));
    let open_lsp = server.server.downgrade();
    let open_levels = levels.clone();
    let close_levels = levels.clone();
    server.document_observer(
        "phpLanguageLevels",
        DocumentObserver {
            did_open_or_change: Some(Arc::new(move |document: &Arc<TextDocument>| {
                if open_lsp
                    .upgrade()
                    .is_none_or(|lsp| lsp.initialization_options().cli_mode)
                {
                    return;
                }
                let Ok(path) = swlsp_uriutil::path(&document.uri) else {
                    return;
                };
                if LanguageLevels::is_manifest(&path) {
                    open_levels.update_live_document(&path, document.source().as_bytes());
                }
            })),
            did_close: Some(Arc::new(move |uri: &str| {
                if let Ok(path) = swlsp_uriutil::path(uri)
                    && LanguageLevels::is_manifest(&path)
                {
                    close_levels.remove_live_document(&path);
                }
            })),
        },
    );
}

pub(crate) fn register(server: &Registrar<'_>, s: &Services) {
    register_language_levels_observer(server, &s.php_language_levels());
    server.rule_help("php", crate::inspections::help::PHP);
    server.inspection(semantic_inspection(s.require::<PhpFeatures>()));
    server.inspection(crate::inspections::new_php_imports(s.php()));
    server.inspection(Arc::new(crate::inspections::UselessVariable));
    server.inspection(crate::inspections::new_use_constant(s.php()));
}

fn semantic_inspection(features: Arc<PhpFeatures>) -> Arc<dyn swlsp_lsp::Inspection> {
    Arc::new(BoundInspection {
        definition: PhpSemanticAnalyzer::INSPECTION.definition(),
        fixes: vec![
            Arc::new(class_name::CorrectClassName(features.clone())),
            Arc::new(class_import::ImportClass(features.clone())),
            Arc::new(implement_methods::ImplementMethods(features.clone())),
            Arc::new(match_arms::MatchFix::Add(features.clone())),
            Arc::new(match_arms::MatchFix::Remove(features.clone())),
        ],
        analyzers: vec![Arc::new(PhpSemanticAnalyzer(features))],
        bind: None,
    })
}

#[cfg(test)]
mod tests;
