//! Typed workspace services owned by the composition root (`swlsp-app`).
//!
//! [`Workspace::services`](crate::Workspace::services) exposes this concrete
//! struct for composition and integration tests, while [`WorkspaceServices::to_ide_services`]
//! populates the type-erased [`swlsp_ide::Services`] registry passed to the
//! domain crates.

use std::collections::BTreeSet;
use std::sync::Arc;

use swlsp_ide::Services;
use swlsp_indexer::{FileScanner, WorkspaceSymbolCatalog};
use swlsp_lsp::RenameProvider;
use swlsp_lsp_phpsemantic::Provider as PhpFeatures;
use swlsp_php::PhpIndex;
use swlsp_shopware::ResolvedVersion;

/// Every domain index and service constructed for a workspace. Indexes of
/// disabled structural domains (`scss`, `administration`) are `None`.
#[derive(Clone)]
pub struct WorkspaceServices {
    pub root: String,
    pub paths: Arc<FileScanner>,
    pub symbols: Arc<WorkspaceSymbolCatalog>,
    pub php: PhpIndex,
    pub php_features: Arc<PhpFeatures>,
    pub php_language_levels: Arc<swlsp_php::LanguageLevels>,
    pub services: Arc<swlsp_symfony::ServiceIndex>,
    pub routes: Arc<swlsp_symfony::RouteIndexer>,
    pub route_usage: Arc<swlsp_symfony::RouteUsageIndexer>,
    pub console: Arc<swlsp_console::Index>,
    pub events: Arc<swlsp_event::Index>,
    pub messenger: Arc<swlsp_messenger::Index>,
    pub environment: Arc<swlsp_environment::Index>,
    pub configuration: Arc<swlsp_symfonyconfig::Index>,
    pub serializer: Arc<swlsp_serializer::Index>,
    pub doctrine: Arc<swlsp_doctrine::Index>,
    pub assets: Arc<swlsp_asset::Index>,
    pub styles: Option<Arc<swlsp_style::Index>>,
    pub twig: Arc<swlsp_twig::TwigIndexer>,
    pub twig_versioning: Arc<swlsp_twig::VersioningService>,
    pub twig_components: Arc<swlsp_twigcomponent::Index>,
    pub snippets: Arc<swlsp_snippet::SnippetIndexer>,
    pub translations: Arc<swlsp_translation::Index>,
    pub features: Arc<swlsp_feature::FeatureIndexer>,
    pub system_config: Arc<swlsp_systemconfig::SystemConfigIndexer>,
    pub theme: Arc<swlsp_theme::ThemeConfigIndexer>,
    pub extensions: Arc<swlsp_extension::ExtensionIndexer>,
    pub extension_config: Arc<swlsp_extension::ConfigIndex>,
    pub admin: Option<Arc<swlsp_admin::AdminComponentIndexer>>,
    pub admin_api_requests: Option<Arc<swlsp_admin::ApiRequestIndex>>,
    pub dal: Arc<swlsp_shopware_dal::Index>,
    pub entity_schema_sources: Arc<swlsp_shopware_entityschema::SourceIndex>,
    pub app_scripts: Arc<swlsp_appscript::Index>,
    pub shopware_version: ResolvedVersion,
    pub supported_versions: swlsp_shopware::SupportedVersions,
    pub small_entities: Arc<BTreeSet<String>>,
    pub php_declare_on_opening_tag: bool,
    pub php_line_width: Option<u32>,
}

impl WorkspaceServices {
    pub fn php(&self) -> Option<PhpIndex> {
        Some(self.php.clone())
    }

    pub fn entity_catalog(&self) -> swlsp_shopware_entityschema::IndexedCatalog {
        let readiness: Arc<dyn swlsp_store::IndexReadiness> = self.symbols.clone();
        swlsp_shopware_entityschema::IndexedCatalog::new(
            self.php.clone(),
            Some(self.entity_schema_sources.clone()),
            Some(readiness),
        )
    }

    /// Projects the concrete workspace services into the domain-agnostic
    /// [`swlsp_ide::Services`] registry.
    pub fn to_ide_services(&self) -> Services {
        let php_rename: Arc<dyn RenameProvider> = self.php_features.clone();
        let mut ide = Services::new(
            self.root.clone(),
            self.paths.clone(),
            self.symbols.clone(),
            php_rename,
            self.small_entities.clone(),
            self.php_declare_on_opening_tag,
            self.php_line_width,
        );
        ide.insert_value(self.php.clone());
        ide.insert(self.php_language_levels.clone());
        ide.insert(self.php_features.clone());
        ide.insert(self.services.clone());
        ide.insert(self.routes.clone());
        ide.insert_value(swlsp_admin::AdminApiRoutes(Arc::new(
            RouteIndexerAdminAdapter(self.routes.clone()),
        )));
        ide.insert(self.route_usage.clone());
        ide.insert(self.console.clone());
        ide.insert(self.events.clone());
        ide.insert(self.messenger.clone());
        ide.insert(self.environment.clone());
        ide.insert(self.configuration.clone());
        ide.insert(self.serializer.clone());
        ide.insert(self.doctrine.clone());
        ide.insert(self.assets.clone());
        ide.insert_option(self.styles.clone());
        ide.insert(self.twig.clone());
        ide.insert_value(swlsp_ide_php_support::analytics::TwigTemplates(Arc::new(
            TwigIndexerAnalyticsAdapter(self.twig.clone()),
        )));
        ide.insert(self.twig_versioning.clone());
        ide.insert_value(swlsp_ide_twig::commands::StorefrontSourceFetcher(Arc::new(
            swlsp_http_fetch::fetch_storefront_file,
        )));
        ide.insert(self.twig_components.clone());
        ide.insert(self.snippets.clone());
        ide.insert(self.translations.clone());
        ide.insert(self.features.clone());
        ide.insert(self.system_config.clone());
        ide.insert(self.theme.clone());
        ide.insert(self.extensions.clone());
        ide.insert(self.extension_config.clone());
        ide.insert_option(self.admin.clone());
        ide.insert_option(self.admin_api_requests.clone());
        ide.insert(self.dal.clone());
        ide.insert(self.entity_schema_sources.clone());
        ide.insert(self.app_scripts.clone());
        ide.insert_value(self.shopware_version);
        ide.insert_value(self.supported_versions.clone());
        ide
    }
}

struct RouteIndexerAdminAdapter(Arc<swlsp_symfony::RouteIndexer>);

impl swlsp_admin::AdminApiRouteLookup for RouteIndexerAdminAdapter {
    fn revision(&self) -> u64 {
        self.0.revision()
    }

    fn routes(&self) -> swlsp_store::Result<Vec<swlsp_admin::AdminApiRoute>> {
        let routes = self.0.get_routes_view()?;
        Ok(routes
            .iter()
            .map(|route| swlsp_admin::AdminApiRoute {
                path: route.path.clone(),
                methods: route.methods.clone(),
                file_path: route.file_path.clone(),
                line: route.line,
            })
            .collect())
    }
}

struct TwigIndexerAnalyticsAdapter(Arc<swlsp_twig::TwigIndexer>);

impl swlsp_ide_php_support::analytics::TwigTemplateLookup for TwigIndexerAnalyticsAdapter {
    fn rendered_templates_in(
        &self,
        path: &str,
    ) -> Result<
        Vec<swlsp_ide_php_support::analytics::RenderedTemplateRef>,
        swlsp_ide::analytics::BoxError,
    > {
        let references = self.0.get_template_references_by_path(path)?;
        Ok(references
            .into_iter()
            .filter(|reference| {
                matches!(
                    reference.kind,
                    swlsp_twig::TemplateReferenceKind::Render
                        | swlsp_twig::TemplateReferenceKind::Attribute
                )
            })
            .map(
                |reference| swlsp_ide_php_support::analytics::RenderedTemplateRef {
                    template: reference.template,
                    range: reference.range,
                },
            )
            .collect())
    }

    fn template_file_paths(
        &self,
        rel_path: &str,
    ) -> Result<Vec<String>, swlsp_ide::analytics::BoxError> {
        let files = self.0.get_twig_files_by_rel_path(rel_path)?;
        Ok(files.into_iter().map(|file| file.path).collect())
    }
}
