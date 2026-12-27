//! Twig authoring features: completion, code actions, formatting, and macro
//! signature help.

pub mod codeaction;
pub mod completion;
pub mod formatting;
pub mod signature;

use std::sync::Arc;

use swlsp_ide::{Domain, Registrar, Services};
use swlsp_ide_php_support::ServicesPhpExt as _;
use swlsp_lsp::WorkspaceEditHost;
use swlsp_twig::VersioningService;

pub const DOMAIN: Domain = Domain {
    id: "twig-completion",
    register,
};

fn versioning(server: &Registrar<'_>, s: &Services) -> Option<Arc<VersioningService>> {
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
    register_completions(server, s);
    register_actions(server, s);

    let twig = s.require::<swlsp_twig::TwigIndexer>();
    server.formatting(Arc::new(crate::formatting::TwigProvider::new()));
    server.signature_help(Arc::new(crate::signature::TwigMacroSignatureProvider::new(
        twig,
    )));
}

fn register_completions(server: &Registrar<'_>, s: &Services) {
    use crate::completion::*;

    let php = || s.php();
    let twig = s.require::<swlsp_twig::TwigIndexer>();
    let twig_components = s.require::<swlsp_twigcomponent::Index>();
    let extensions = s.require::<swlsp_extension::ExtensionIndexer>();
    server.completion(Arc::new(TwigMacroCompletionProvider::new(Some(
        twig.clone(),
    ))));
    server.completion(Arc::new(TwigEnumCompletionProvider::new(php())));
    server.completion(Arc::new(
        PhpAttributeCompletionProvider::new(php()).with_language_levels(s.php_language_levels()),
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

fn register_actions(server: &Registrar<'_>, s: &Services) {
    let php = || s.php();
    let twig = s.require::<swlsp_twig::TwigIndexer>();
    let translations = s.require::<swlsp_translation::Index>();
    let versioning = versioning(server, s);
    let host: Arc<dyn WorkspaceEditHost> = Arc::new(server.server.downgrade());

    server.action(Arc::new(codeaction::TwigCodeActionProvider::new(
        versioning,
    )));
    server.action(Arc::new(codeaction::TwigTypesProvider::new(
        twig.clone(),
        php(),
        server.server.downgrade(),
    )));
    let template_generator = Arc::new(codeaction::TwigTemplateGeneratorProvider::new(Some(twig)));
    server.action(template_generator.clone());
    server.command(template_generator);
    server.action(Arc::new(
        codeaction::TwigExtensionAttributeCodeActionProvider::new(php()),
    ));
    let translation_extractor = Arc::new(codeaction::TwigTranslationExtractProvider::new(
        Some(translations),
        Some(host),
    ));
    server.action(translation_extractor.clone());
    server.command(translation_extractor);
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
