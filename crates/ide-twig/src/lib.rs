//! The Twig domain: templates, blocks, macros, Twig components and the PHP
//! code that renders them.

mod actions;
pub mod analytics;
pub mod codeaction;
pub mod codelens;
pub mod commands;
pub mod completion;
mod component_props;
pub mod definition;
pub mod diagnostics;
pub mod documentlink;
pub mod formatting;
pub mod hover;
pub mod inlay;
pub mod inspections;
mod locals;
mod navigation;
pub mod refactor;
pub mod reference;
pub mod semantic;
pub mod signature;

use std::sync::Arc;

use swlsp_ide::{Domain, Registrar, Services};
use swlsp_language::LanguageId;
use swlsp_lsp::{RenameProvider, comment_suppression_reader};
use swlsp_twig::VersioningService;

pub const DOMAIN: Domain = Domain {
    id: "twig",
    register,
};

/// The Twig block versioning service, when its configuration domain is on.
pub(crate) fn versioning(server: &Registrar<'_>, s: &Services) -> Option<Arc<VersioningService>> {
    server
        .domain_enabled("shopware.twigVersioning")
        .then(|| s.require::<VersioningService>())
}

fn register(server: &Registrar<'_>, s: &Services) {
    let twig = s.require::<swlsp_twig::TwigIndexer>();
    let twig_components = s.require::<swlsp_twigcomponent::Index>();
    let configuration = s.require::<swlsp_symfonyconfig::Index>();
    if server.domain_enabled("symfony.twigComponents") {
        component_props::register(server, &twig_components);
    }
    server.suppressions(
        LanguageId::Twig,
        comment_suppression_reader(&[
            swlsp_parser_twig::syntax::TWIG_COMMENT,
            swlsp_parser_twig::syntax::HTML_COMMENT,
        ]),
    );
    let twig_observer = twig.clone();
    let lsp = server.server.downgrade();
    let update = move |path: &str, tree: Option<&swlsp_syntax::Tree>| {
        twig_observer.set_open_template(path, tree);
        let Some(lsp) = lsp.upgrade() else {
            return;
        };
        if lsp.initialization_options().cli_mode {
            return;
        }
        let callers = twig_observer.open_include_callers(path);
        if !callers.is_empty() {
            lsp.refresh_open_document_diagnostics(|doc| {
                doc.language == Some(LanguageId::Twig)
                    && swlsp_uriutil::path(&doc.uri).is_ok_and(|path| {
                        callers
                            .iter()
                            .any(|caller| swlsp_twig::same_path(caller, &path))
                    })
            });
        }
    };
    let opened = update.clone();
    server.document_observer(
        "twigCallers",
        swlsp_lsp::DocumentObserver {
            did_open_or_change: Some(Arc::new(move |doc| {
                if doc.language == Some(LanguageId::Twig)
                    && let Ok(path) = swlsp_uriutil::path(&doc.uri)
                {
                    opened(&path, doc.tree());
                }
            })),
            did_close: Some(Arc::new(move |uri| {
                if uri
                    .rsplit_once('.')
                    .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("twig"))
                    && let Ok(path) = swlsp_uriutil::path(uri)
                {
                    update(&path, None);
                }
            })),
        },
    );
    completion(server, s);
    navigation::register(server, s);
    inspections::register(server, s);
    actions::register(server, s);

    server.formatting(Arc::new(crate::formatting::TwigProvider::new()));
    server.signature_help(Arc::new(crate::signature::TwigMacroSignatureProvider::new(
        twig.clone(),
    )));
    if !server.framework_presentation() {
        // Renaming a PHP symbol also renames its uses in templates.
        let base: Arc<dyn RenameProvider> = s.php_rename.clone();
        let mut rename =
            crate::refactor::PhpTwigRenameProvider::new(Some(base), Some(twig.clone()), s.php());
        rename.server = Some(server.server.downgrade());
        server.rename(Arc::new(rename));
        if server.domain_enabled("twig") {
            server.document_highlight(Arc::new(locals::LOCALS));
            server.semantic_tokens(Arc::new(crate::semantic::TwigSymbolProvider::new(
                Some(twig.clone()),
                s.php(),
                Some(twig_components.clone()),
            )));
        }
    }
    server.file_rename(Arc::new(crate::refactor::TwigTemplateRenameProvider::new(
        Some(twig.clone()),
    )));
    server.inlay_hint(Arc::new(
        crate::inlay::TwigVariableProvider::new(s.php()).with_twig(Some(twig.clone())),
    ));
    server.inlay_hint(Arc::new(crate::inlay::LocalTypes(twig.clone(), s.php())));
    server.semantic_tokens(Arc::new(crate::semantic::TwigUxToolkitProvider::new()));
    server.document_link(Arc::new(crate::documentlink::RelatedProvider::new(
        Some(twig),
        Some(configuration),
        s.php(),
    )));
}

fn completion(server: &Registrar<'_>, s: &Services) {
    use crate::completion::*;

    let php = || s.php();
    let twig = s.require::<swlsp_twig::TwigIndexer>();
    let twig_components = s.require::<swlsp_twigcomponent::Index>();
    let extensions = s.require::<swlsp_extension::ExtensionIndexer>();
    server.completion(Arc::new(TwigMacroCompletionProvider::new(Some(
        twig.clone(),
    ))));
    server.completion(Arc::new(TwigEnumCompletionProvider::new(php())));
    // Attribute arguments naming Twig components, and container constants
    // in templates.
    server.completion(Arc::new(
        PhpAttributeCompletionProvider::new(php())
            .with_language_levels(s.php_language_levels.clone()),
    ));
    server.completion(Arc::new(ContainerConstantCompletionProvider::new(php())));
    server.completion(Arc::new(TwigConstantCompletionProvider::new(
        php(),
        Some(twig.clone()),
    )));
    server.completion(Arc::new(TwigComponentCompletionProvider::new(Some(
        twig_components.clone(),
    ))));
    server.completion(Arc::new(TwigComponentVariableCompletionProvider::new(
        Some(twig_components.clone()),
        php(),
    )));
    server.completion(Arc::new(TwigComponentPhpCompletionProvider::new()));
    server.completion(Arc::new(LiveComponentEventCompletionProvider::new(Some(
        twig_components,
    ))));
    server.completion(Arc::new(TwigIncludeParameterCompletionProvider::new(
        Some(twig.clone()),
        php(),
    )));
    server.completion(Arc::new(TwigRenderBlockCompletionProvider::new(
        Some(twig.clone()),
        php(),
    )));
    let mut twig_provider =
        TwigCompletionProvider::new(s.root.clone(), Some(twig), Some(extensions), php());
    if server.framework_presentation() {
        twig_provider = twig_provider.without_builtin_twig_completions();
    }
    server.completion(Arc::new(twig_provider));
}
