//! The Shopware domain: the data abstraction layer, snippets, feature
//! flags, system configuration, themes, extensions and app scripts.

mod admin_module;
pub mod api_service;
pub mod codeaction;
pub mod commands;
pub mod completion;
mod dal_criteria;
pub mod definition;
pub mod diagnostics;
mod extension_config;
pub mod formatting;
pub mod hover;
pub mod inlay;
pub mod inspections;
mod php_repository;
pub mod scaffold;
mod script_criteria;
pub mod symbol;

use std::sync::Arc;

use dal_criteria::{Catalog, CriteriaEntities};
use script_criteria::{AggregationNames, ScriptCriteria};
use swlsp_ide::occurrences::OccurrenceProvider;
use swlsp_ide::{Domain, Registrar, Services};

pub use extension_config::register_extension_config_document_observer;

pub const DOMAIN: Domain = Domain {
    id: "shopware",
    register,
};

fn register(server: &Registrar<'_>, s: &Services) {
    if server.domain_enabled("shopware") {
        register_extension_config_document_observer(server, &s.extension_config);
    }
    let catalog = Arc::new(Catalog::new(s.dal.clone(), Some(server.server.downgrade())));
    let services = server
        .domain_enabled("symfony.services")
        .then(|| s.services.clone());
    let repositories = Arc::new(php_repository::RepositoryResolver::new(
        s.php.clone(),
        services.clone(),
        server.server.downgrade(),
    ));
    if server.domain_enabled("shopware.dal") {
        dal_criteria::observer::register(
            server,
            catalog.clone(),
            repositories.clone(),
            services.clone(),
        );
    }
    let scripts = (server.domain_enabled("shopware.dal")
        && server.domain_enabled("shopware.appScripts"))
    .then(|| {
        Arc::new(ScriptCriteria::new(
            catalog.clone(),
            s.twig.clone(),
            s.php(),
        ))
    });
    let criteria = CriteriaEntities {
        catalog,
        repositories: Some(repositories),
        admin: s.admin.clone(),
        scripts,
    };
    inspections::register(server, s, &criteria);
    completion(server, s, criteria.clone());
    navigation(server, s, criteria);

    server.action(Arc::new(codeaction::SnippetCodeActionProvider::new(Some(
        s.snippets.clone(),
    ))));
    server.action(Arc::new(codeaction::SnippetCopyCodeActionProvider::new()));
    server.action(Arc::new(codeaction::SnippetSyncCodeActionProvider::new(
        Arc::new(server.server.downgrade()),
    )));

    let edit_host: Arc<dyn commands::EditHost> = Arc::new(server.server.downgrade());
    server.command(Arc::new(commands::SnippetCommandProvider::new(
        Some(s.snippets.clone()),
        edit_host,
    )));
    server.command(Arc::new(commands::ExtensionCommandProvider::new(
        s.extensions.clone(),
    )));
    let api_services = Arc::new(api_service::ApiServiceProvider::new(
        s.php(),
        s.extensions.clone(),
        s.admin_api_requests.clone(),
        Some(Arc::new(server.server.downgrade())),
    ));
    server.action(api_services.clone());
    let admin_modules = Arc::new(admin_module::AdminModuleActionProvider::new(
        s.dal.clone(),
        s.extensions.clone(),
        Arc::new(server.server.downgrade()),
    ));
    server.action(admin_modules.clone());
    server.command(admin_modules);
    server.command(api_services);
    let mut scaffolds = crate::scaffold::Provider::new(
        &s.root,
        s.php(),
        Some(s.console.clone()),
        Some(s.dal.clone()),
    );
    scaffolds.set_entity_catalog(Arc::new(s.entity_catalog()));
    server.command(Arc::new(scaffolds));

    server.formatting(Arc::new(crate::formatting::BiomeProvider));

    server.inlay_hint(Arc::new(crate::inlay::SnippetPreviewProvider::new(
        s.snippets.clone(),
    )));
    server.workspace_symbol_source(Arc::new(crate::symbol::DalWorkspaceSymbolProvider::new(
        Some(s.dal.clone()),
    )));
}

fn completion(server: &Registrar<'_>, s: &Services, criteria: CriteriaEntities) {
    use crate::completion::*;

    server.completion(Arc::new(SnippetCompletionProvider::new(Some(
        s.snippets.clone(),
    ))));
    server.completion(Arc::new(FeatureCompletionProvider::new(s.features.clone())));
    server.completion(Arc::new(admin_module::AdminModuleCompletionProvider::new(
        admin_module::Generator::new(
            Arc::new(s.entity_catalog()),
            s.dal.clone(),
            s.supported_versions.clone(),
        ),
        Arc::new(admin_module::AdminIcons::new(s.root.clone())),
    )));
    server.completion(Arc::new(DalCompletionProvider { criteria }));
    server.completion(Arc::new(SystemConfigCompletionProvider::new(
        s.system_config.clone(),
        s.php(),
    )));
    server.completion(Arc::new(ThemeCompletionProvider::new(s.theme.clone())));
}

fn navigation(server: &Registrar<'_>, s: &Services, criteria: CriteriaEntities) {
    use crate::definition::*;
    use crate::hover::{DalHoverProvider, SnippetHoverProvider};

    if let Some(scripts) = &criteria.scripts {
        let names = Arc::new(OccurrenceProvider(AggregationNames(scripts.clone())));
        server.document_highlight(names.clone());
        server.references(names.clone());
        server.rename(names);
    }

    server.definition(Arc::new(SnippetDefinitionProvider::new(Some(
        s.snippets.clone(),
    ))));
    server.definition(Arc::new(FeatureDefinitionProvider::new(Some(
        s.features.clone(),
    ))));
    server.definition(Arc::new(DalDefinitionProvider {
        criteria: Some(criteria.clone()),
    }));
    server.definition(Arc::new(SystemConfigDefinitionProvider::new(
        Some(s.system_config.clone()),
        s.php(),
    )));
    server.definition(Arc::new(ThemeDefinitionProvider::new(Some(
        s.theme.clone(),
    ))));
    server.hover(Arc::new(SnippetHoverProvider::new(
        s.root.clone(),
        s.snippets.clone(),
    )));
    server.hover(Arc::new(DalHoverProvider {
        criteria: Some(criteria),
    }));
}
