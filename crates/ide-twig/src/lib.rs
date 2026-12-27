//! The Twig domain: templates, blocks, macros, Twig components and the PHP
//! code that renders them.

mod actions;
pub mod analytics;
pub mod codelens;
pub mod commands;
mod component_props;
pub mod definition;
pub mod documentlink;
pub mod hover;
pub mod inlay;
mod locals;
mod navigation;
pub mod refactor;
pub mod reference;
pub mod semantic;
pub mod symbol;

use std::sync::Arc;

use swlsp_ide::{Domain, Registrar, Services};
use swlsp_ide_php_support::ServicesPhpExt as _;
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

struct ExtensionPathsAdapter(Arc<swlsp_extension::ExtensionIndexer>);

impl swlsp_theme::ExtensionPaths for ExtensionPathsAdapter {
    fn revision(&self) -> u64 {
        swlsp_store::Revisioned::revision(&self.0)
    }

    fn paths(&self) -> Vec<String> {
        self.0
            .get_all()
            .map(|all| all.iter().map(|ext| ext.path.clone()).collect())
            .unwrap_or_default()
    }
}

pub(crate) fn icon_provider(
    project_root: impl Into<String>,
    extensions: Arc<swlsp_extension::ExtensionIndexer>,
) -> swlsp_theme::IconProvider {
    swlsp_theme::IconProvider::new(project_root, Arc::new(ExtensionPathsAdapter(extensions)))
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
    navigation::register(server, s);
    actions::register(server, s);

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
        Some(twig.clone()),
        Some(configuration),
        s.php(),
    )));
    server.workspace_symbol_source(Arc::new(crate::symbol::TwigWorkspaceSymbolProvider::new(
        Some(twig),
    )));
    server.workspace_symbol_source(Arc::new(
        crate::symbol::TwigComponentWorkspaceSymbolProvider::new(Some(twig_components)),
    ));
}

#[cfg(test)]
pub(crate) fn set_component_test_deps(
    components: &swlsp_twigcomponent::Index,
    php: Option<swlsp_php::PhpIndex>,
    services: Option<Arc<swlsp_symfony::ServiceIndex>>,
    twig: Option<Arc<swlsp_twig::TwigIndexer>>,
) {
    struct TestServices(Arc<swlsp_symfony::ServiceIndex>);
    impl swlsp_twigcomponent::ServiceProvider for TestServices {
        fn revision(&self) -> u64 {
            swlsp_store::Revisioned::revision(self.0.as_ref())
        }
        fn compiled_twig_components(&self) -> Vec<swlsp_twigcomponent::CompiledComponent> {
            self.0
                .get_compiled_twig_components()
                .into_iter()
                .map(|c| swlsp_twigcomponent::CompiledComponent {
                    name: c.name,
                    class: c.class,
                    template: c.template,
                    template_from_method: c.template_from_method,
                    path: c.path,
                    name_range: c.name_range,
                    class_range: c.class_range,
                    template_range: c.template_range,
                })
                .collect()
        }
        fn services_by_tag(
            &self,
            tag: &str,
        ) -> swlsp_store::Result<Vec<swlsp_twigcomponent::TaggedService>> {
            let mut out = Vec::new();
            for id in self.0.get_services_by_tag(tag)? {
                if let Some(service) = self.0.get_service_by_id(&id)? {
                    out.push(swlsp_twigcomponent::TaggedService {
                        id: service.id,
                        class: service.class,
                        path: service.path,
                    });
                }
            }
            Ok(out)
        }
    }
    struct TestTemplates(Arc<swlsp_twig::TwigIndexer>);
    impl swlsp_twigcomponent::TemplateProvider for TestTemplates {
        fn revision(&self) -> u64 {
            swlsp_store::Revisioned::revision(self.0.as_ref())
        }
        fn template_catalog_revision(&self) -> u64 {
            self.0.template_catalog_revision()
        }
        fn shopware_component_bundles(&self) -> swlsp_store::Result<Vec<(String, String)>> {
            self.0.shopware_component_bundles()
        }
        fn template_files_by_rel_path(
            &self,
            rel_path: &str,
        ) -> swlsp_store::Result<Vec<swlsp_twigcomponent::TemplateFileInfo>> {
            Ok(self
                .0
                .get_twig_files_by_rel_path(rel_path)?
                .into_iter()
                .map(|file| swlsp_twigcomponent::TemplateFileInfo {
                    path: file.path,
                    blocks: file
                        .blocks
                        .into_values()
                        .map(|b| swlsp_twigcomponent::TemplateBlockInfo {
                            name: b.name,
                            line: b.line,
                        })
                        .collect(),
                })
                .collect())
        }
        fn template_names(&self, path: &str) -> Vec<String> {
            self.0.template_names(path)
        }
        fn all_template_files(&self) -> swlsp_store::Result<Vec<String>> {
            self.0.get_all_template_files()
        }
    }
    components.set_dependencies(
        php,
        services
            .map(|s| Arc::new(TestServices(s)) as Arc<dyn swlsp_twigcomponent::ServiceProvider>),
        twig.map(|t| Arc::new(TestTemplates(t)) as Arc<dyn swlsp_twigcomponent::TemplateProvider>),
    );
}
