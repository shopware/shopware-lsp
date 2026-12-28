//! Shopware scaffolding, entity schemas, administration CRUD modules and
//! extension point discovery.

mod admin_module;
pub mod diagnostics;
pub mod extension_points;
mod help;
mod inspections;
pub mod run_order;
pub mod scaffold;

use std::sync::Arc;

use swlsp_ide::inspections::analyzer_inspection as analyzer;
use swlsp_ide::{Domain, Registrar, Services};
use swlsp_ide_php_support::ServicesPhpExt as _;

pub const DOMAIN: Domain = Domain {
    id: "shopware-scaffold",
    register,
};

pub(crate) fn entity_catalog(s: &Services) -> swlsp_shopware_entityschema::IndexedCatalog {
    let readiness: Arc<dyn swlsp_store::IndexReadiness> = s.symbols.clone();
    swlsp_shopware_entityschema::IndexedCatalog::new(
        s.php_index(),
        Some(s.require::<swlsp_shopware_entityschema::SourceIndex>()),
        Some(readiness),
    )
}

fn register(server: &Registrar<'_>, s: &Services) {
    let dal = s.require::<swlsp_shopware_dal::Index>();
    let extensions = s.require::<swlsp_extension::ExtensionIndexer>();
    let supported_versions = s.value::<swlsp_shopware::SupportedVersions>().clone();
    let services = server
        .domain_enabled("symfony.services")
        .then(|| s.require::<swlsp_symfony::ServiceIndex>());

    server.rule_help("shopware.scaffold", help::SCAFFOLD);
    server.inspection(analyzer(diagnostics::EntitySnapshotAnalyzer::new(Some(
        Arc::new(entity_catalog(s)),
    ))));
    server.inspection(admin_module::new_admin_module(
        admin_module::Generator::new(
            Arc::new(entity_catalog(s)),
            dal.clone(),
            supported_versions.clone(),
        ),
    ));

    server.completion(Arc::new(admin_module::AdminModuleCompletionProvider::new(
        admin_module::Generator::new(
            Arc::new(entity_catalog(s)),
            dal.clone(),
            supported_versions.clone(),
        ),
        Arc::new(admin_module::AdminIcons::new(s.root.clone())),
    )));
    server.command(Arc::new(admin_module::AdminModuleGenerateProvider::new(
        s.root.clone(),
        admin_module::Generator::new(Arc::new(entity_catalog(s)), dal.clone(), supported_versions),
        Arc::new(server.server.downgrade()),
    )));

    if let Some(services) = &services {
        let extension_points = Arc::new(extension_points::ExtensionPointProvider::new(
            s.php_index(),
            Some(services.clone()),
            server
                .domain_enabled("symfony.routes")
                .then(|| s.require::<swlsp_symfony::RouteIndexer>()),
            Arc::new(server.server.downgrade()),
        ));
        server.action(extension_points.clone());
        server.command(extension_points);
        let run_order = Arc::new(run_order::RunOrderProvider::new(
            s.php_index(),
            services.clone(),
            server
                .domain_enabled("symfony.routes")
                .then(|| s.require::<swlsp_symfony::RouteIndexer>()),
            server
                .domain_enabled("symfony.events")
                .then(|| s.require::<swlsp_event::Index>()),
            extensions.clone(),
            Arc::new(server.server.downgrade()),
        ));
        server.code_lens(Arc::new(run_order.code_lenses()));
        server.action(run_order.clone());
        server.command(run_order);
    }

    let admin_modules = Arc::new(admin_module::AdminModuleActionProvider::new(
        dal.clone(),
        extensions,
        Arc::new(server.server.downgrade()),
    ));
    server.action(admin_modules.clone());
    server.command(admin_modules);

    let mut scaffolds = scaffold::Provider::new(
        &s.root,
        s.php(),
        Some(s.require::<swlsp_console::Index>()),
        Some(dal),
    );
    scaffolds.set_entity_catalog(Arc::new(entity_catalog(s)));
    server.command(Arc::new(scaffolds));
}
