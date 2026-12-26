//! Symfony code actions and commands.

use std::sync::Arc;

use crate::analytics;
use crate::codeaction;
use crate::commands;
use swlsp_ide::{Registrar, Services};

pub(crate) fn register(server: &Registrar<'_>, s: &Services) {
    let php = || s.php();
    let services = s.require::<swlsp_symfony::ServiceIndex>();
    let routes = s.require::<swlsp_symfony::RouteIndexer>();
    let console = s.require::<swlsp_console::Index>();
    let twig = s.require::<swlsp_twig::TwigIndexer>();
    server.action(Arc::new(codeaction::EventListenerContextProvider::new(
        php(),
    )));
    server.action(Arc::new(codeaction::ServiceTagCodeActionProvider::new(
        php(),
    )));
    server.action(Arc::new(
        codeaction::XmlServiceSuggestionCodeActionProvider::new(Some(services.clone()), php()),
    ));
    server.action(Arc::new(
        codeaction::PropertyServiceCodeActionProvider::new(php(), Some(services.clone()))
            .with_language_levels(s.php_language_levels.clone()),
    ));
    // Offers its generators as code actions and runs them as commands.
    let generators = Arc::new(codeaction::SymfonyGeneratorProvider::new(
        php(),
        Some(services.clone()),
    ));
    server.action(generators.clone());
    server.command(generators);
    server.action(Arc::new(
        codeaction::InvokableCommandMigrationCodeActionProvider::new(php()),
    ));
    server.action(Arc::new(
        codeaction::CommandInvokeParameterCodeActionProvider::new(php()),
    ));
    server.action(Arc::new(codeaction::RouteAttributeCodeActionProvider::new(
        php(),
    )));
    server.action(Arc::new(
        codeaction::RouteActionParameterCodeActionProvider::new(),
    ));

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
