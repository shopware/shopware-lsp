//! Symfony commands and analytics catalogs.

use std::sync::Arc;

use crate::analytics;
use crate::commands;
use swlsp_ide::{Registrar, Services};
use swlsp_ide_php_support::ServicesPhpExt as _;

pub(crate) fn register(server: &Registrar<'_>, s: &Services) {
    let php = || s.php();
    let services = s.require::<swlsp_symfony::ServiceIndex>();
    let routes = s.require::<swlsp_symfony::RouteIndexer>();
    let console = s.require::<swlsp_console::Index>();
    let twig = s
        .value::<swlsp_ide_php_support::analytics::TwigTemplates>()
        .0
        .clone();

    server.command(Arc::new(commands::ConsoleCatalogProvider::new(
        console,
        Some(&s.root),
    )));
    server.command(Arc::new(analytics::RouteCatalogProvider::new(
        &s.root,
        Some(routes),
        Some(services.clone()),
        php(),
        Some(twig.clone()),
    )));
    server.command(Arc::new(analytics::ServiceLocatorProvider::new(
        Some(services),
        php(),
    )));
    server.command(Arc::new(analytics::ProfilerCatalogProvider::new(
        &s.root,
        php(),
        Some(twig),
    )));
}
