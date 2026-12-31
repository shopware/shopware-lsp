//! The Shopware domain: the data abstraction layer, snippets, feature
//! flags, system configuration, themes, extensions and app scripts.

pub mod codeaction;
pub mod commands;
pub mod completion;
mod dal_criteria;
mod dal_write;
pub mod definition;
pub mod diagnostics;
mod extension_config;
pub mod hover;
pub mod inlay;
pub mod inspections;
mod php_repository;
mod script_config;
mod script_criteria;
mod script_writer;
mod script_xml;
pub mod symbol;
mod theme_texts;

use std::sync::Arc;

use dal_criteria::{Catalog, CriteriaEntities};
use script_criteria::{AggregationNames, ScriptCriteria};
use swlsp_ide::occurrences::OccurrenceProvider;
use swlsp_ide::{Domain, Registrar, Services};
use swlsp_ide_php_support::ServicesPhpExt as _;

pub use extension_config::register_extension_config_document_observer;

pub const DOMAIN: Domain = Domain {
    id: "shopware",
    register,
};

fn register(server: &Registrar<'_>, s: &Services) {
    let dal = s.require::<swlsp_shopware_dal::Index>();
    let extensions = s.require::<swlsp_extension::ExtensionIndexer>();
    let extension_config = s.require::<swlsp_extension::ConfigIndex>();
    let snippets = s.require::<swlsp_snippet::SnippetIndexer>();
    let system_config = s.require::<swlsp_systemconfig::SystemConfigIndexer>();
    let admin = s.get::<swlsp_admin::AdminComponentIndexer>();

    if server.domain_enabled("shopware") {
        register_extension_config_document_observer(server, &extension_config);
    }
    let catalog = Arc::new(Catalog::with_php(
        dal.clone(),
        Some(server.server.downgrade()),
        Some(s.php_index()),
    ));
    let services = server
        .domain_enabled("symfony.services")
        .then(|| s.require::<swlsp_symfony::ServiceIndex>());
    let repositories = Arc::new(php_repository::RepositoryResolver::new(
        s.php_index(),
        services.clone(),
        server.server.downgrade(),
    ));
    let scripts = (server.domain_enabled("shopware.dal")
        && server.domain_enabled("shopware.appScripts"))
    .then(|| {
        Arc::new(ScriptCriteria::new(
            catalog.clone(),
            s.require::<swlsp_twig::TwigIndexer>(),
            s.php(),
        ))
    });
    let xml = Arc::new(script_xml::ScriptXml::default());
    let writer = scripts.as_ref().map(|_| {
        Arc::new(script_writer::ScriptWriter {
            catalog: catalog.clone(),
            extensions: extensions.clone(),
            xml: xml.clone(),
        })
    });
    if server.domain_enabled("shopware.dal") {
        server.command(Arc::new(commands::DalEntityCatalogProvider::new(
            s.root.clone(),
            catalog.clone(),
        )));
        dal_criteria::observer::register(server, catalog.clone(), repositories.clone(), services);
    }
    let criteria = CriteriaEntities {
        writer,
        catalog,
        repositories: Some(repositories),
        admin,
        scripts,
        versions: s.value::<swlsp_shopware::SupportedVersions>().clone(),
    };
    if server.domain_enabled("shopware.appScripts") {
        xml.register(server);
    }
    let config = (server.domain_enabled("shopware.appScripts")
        && server.domain_enabled("shopware.systemConfig"))
    .then(|| {
        Arc::new(script_config::ScriptConfig {
            index: system_config.clone(),
            extensions: extensions.clone(),
            xml: xml.clone(),
        })
    });
    if let Some(provider) = &config {
        server.completion(provider.clone());
        server.definition(provider.clone());
        server.hover(provider.clone());
    }
    inspections::register(server, s, &criteria, config, xml);
    completion(server, s, criteria.clone());
    navigation(server, s, criteria);

    server.action(Arc::new(codeaction::SnippetCodeActionProvider::new(Some(
        snippets.clone(),
    ))));
    server.action(Arc::new(codeaction::SnippetCopyCodeActionProvider::new()));
    server.action(Arc::new(codeaction::SnippetSyncCodeActionProvider::new(
        Arc::new(server.server.downgrade()),
    )));

    let edit_host: Arc<dyn commands::EditHost> = Arc::new(server.server.downgrade());
    server.command(Arc::new(commands::SnippetCommandProvider::new(
        Some(snippets.clone()),
        edit_host,
    )));
    server.command(Arc::new(commands::ExtensionCommandProvider::new(
        extensions,
    )));

    server.inlay_hint(Arc::new(crate::inlay::SnippetPreviewProvider::new(
        snippets,
    )));
    server.workspace_symbol_source(Arc::new(crate::symbol::DalWorkspaceSymbolProvider::new(
        Some(dal),
    )));
}

fn completion(server: &Registrar<'_>, s: &Services, criteria: CriteriaEntities) {
    use crate::completion::*;

    server.completion(Arc::new(SnippetCompletionProvider::new(Some(
        s.require::<swlsp_snippet::SnippetIndexer>(),
    ))));
    server.completion(Arc::new(FeatureCompletionProvider::new(
        s.require::<swlsp_feature::FeatureIndexer>(),
    )));
    if server.domain_enabled("shopware.dal") {
        server.completion(Arc::new(DalCompletionProvider { criteria }));
    }
    server.completion(Arc::new(SystemConfigCompletionProvider::new(
        s.require::<swlsp_systemconfig::SystemConfigIndexer>(),
        s.php(),
    )));
    server.completion(Arc::new(ThemeCompletionProvider::new(
        s.require::<swlsp_theme::ThemeConfigIndexer>(),
    )));
}

fn navigation(server: &Registrar<'_>, s: &Services, criteria: CriteriaEntities) {
    use crate::definition::*;
    use crate::hover::{DalHoverProvider, SnippetHoverProvider};

    let snippets = s.require::<swlsp_snippet::SnippetIndexer>();
    if let Some(scripts) = &criteria.scripts {
        let names = Arc::new(OccurrenceProvider(AggregationNames(scripts.clone())));
        server.document_highlight(names.clone());
        server.references(names.clone());
        server.rename(names);
    }

    server.definition(Arc::new(SnippetDefinitionProvider::new(Some(
        snippets.clone(),
    ))));
    server.definition(Arc::new(FeatureDefinitionProvider::new(Some(
        s.require::<swlsp_feature::FeatureIndexer>(),
    ))));
    server.definition(Arc::new(DalDefinitionProvider {
        criteria: Some(criteria.clone()),
    }));
    server.definition(Arc::new(SystemConfigDefinitionProvider::new(
        Some(s.require::<swlsp_systemconfig::SystemConfigIndexer>()),
        s.php(),
    )));
    server.definition(Arc::new(ThemeDefinitionProvider::new(Some(
        s.require::<swlsp_theme::ThemeConfigIndexer>(),
    ))));
    server.hover(Arc::new(SnippetHoverProvider::new(
        s.root.clone(),
        snippets,
    )));
    server.hover(Arc::new(DalHoverProvider {
        criteria: Some(criteria),
    }));
}
