//! Diagnostics and inspections of the Twig domain.

pub mod diagnostics;
pub mod inspections;

use swlsp_ide::Domain;

pub const DOMAIN: Domain = Domain {
    id: "twig-diagnostics",
    register: inspections::register,
};

#[cfg(test)]
pub(crate) fn set_component_test_deps(
    components: &swlsp_twigcomponent::Index,
    php: Option<swlsp_php::PhpIndex>,
    twig: Option<std::sync::Arc<swlsp_twig::TwigIndexer>>,
) {
    struct TestTemplates(std::sync::Arc<swlsp_twig::TwigIndexer>);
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
        None,
        twig.map(|t| {
            std::sync::Arc::new(TestTemplates(t))
                as std::sync::Arc<dyn swlsp_twigcomponent::TemplateProvider>
        }),
    );
}
