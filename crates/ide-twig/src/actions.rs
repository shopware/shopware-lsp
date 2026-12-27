//! Twig commands and analytics catalogs.

use std::sync::Arc;

use crate::analytics;
use crate::commands;
use swlsp_ide::{Registrar, Services};
use swlsp_ide_php_support::ServicesPhpExt as _;

pub(crate) fn register(server: &Registrar<'_>, s: &Services) {
    let php = || s.php();
    let twig = s.require::<swlsp_twig::TwigIndexer>();
    let twig_components = s.require::<swlsp_twigcomponent::Index>();
    let extensions = s.require::<swlsp_extension::ExtensionIndexer>();
    let routes = s.require::<swlsp_symfony::RouteIndexer>();
    let services = s.require::<swlsp_symfony::ServiceIndex>();
    let versioning = crate::versioning(server, s);
    let edit_host: Arc<dyn commands::EditHost> = Arc::new(server.server.downgrade());

    server.command(Arc::new(commands::TwigCommandProvider::with_fetcher(
        &s.root,
        Some(extensions),
        versioning,
        edit_host,
        s.get::<commands::StorefrontSourceFetcher>()
            .map(|fetcher| (*fetcher).clone()),
    )));
    server.command(Arc::new(analytics::TwigExtensionCatalogProvider::new(
        Some(twig.clone()),
        php(),
    )));
    server.command(Arc::new(analytics::TwigTemplateUsageCatalogProvider::new(
        &s.root,
        Some(twig.clone()),
        php(),
        Some(routes),
        Some(services),
        Some(twig_components.clone()),
    )));
    server.command(Arc::new(analytics::TwigComponentCatalogProvider::new(
        Some(twig_components.clone()),
    )));
    server.command(Arc::new(
        analytics::TwigTemplateVariableCatalogProvider::new(
            &s.root,
            Some(twig),
            php(),
            Some(twig_components),
        ),
    ));
}
