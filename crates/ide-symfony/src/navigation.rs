//! Symfony definitions, references, hovers and code lenses.

use std::sync::Arc;

use swlsp_ide::{Registrar, Services};
use swlsp_ide_php_support::ServicesPhpExt as _;

pub(crate) fn register(server: &Registrar<'_>, s: &Services) {
    definitions(server, s);
    references(server, s);
    hovers(server, s);
    code_lenses(server, s);
}

fn definitions(server: &Registrar<'_>, s: &Services) {
    use crate::definition::*;

    let php = || s.php();
    let services = s.require::<swlsp_symfony::ServiceIndex>();
    server.definition(Arc::new(ContainerConstantDefinitionProvider::new(php())));
    server.definition(Arc::new(ConsoleHelperDefinitionProvider::new(php())));
    server.definition(Arc::new(ConsoleDefinitionProvider::new(
        Some(s.require::<swlsp_console::Index>()),
        php(),
    )));
    server.definition(Arc::new(SymfonyConfigDefinitionProvider::new(Some(
        s.require::<swlsp_symfonyconfig::Index>(),
    ))));
    // Service definitions from XML service references.
    server.definition(Arc::new(ServiceDefinitionProvider::new(
        Some(services.clone()),
        php(),
    )));
    server.definition(Arc::new(RouteDefinitionProvider::new(
        Some(s.require::<swlsp_symfony::RouteIndexer>()),
        php(),
    )));
    server.definition(Arc::new(ControllerDefinitionProvider::new(
        Some(services),
        php(),
    )));
    server.definition(Arc::new(TranslationDefinitionProvider::new(
        Some(s.require::<swlsp_translation::Index>()),
        php(),
    )));
}

fn references(server: &Registrar<'_>, s: &Services) {
    use crate::reference::*;

    let php = || s.php();
    let route_usage = s.require::<swlsp_symfony::RouteUsageIndexer>();
    server.references(Arc::new(ControllerReferenceProvider::new(
        Some(route_usage.clone()),
        Some(s.require::<swlsp_symfony::ServiceIndex>()),
        php(),
    )));
    server.references(Arc::new(RouteReferenceProvider::new(
        s.require::<swlsp_symfony::RouteIndexer>(),
        route_usage,
        php(),
    )));
}

fn hovers(server: &Registrar<'_>, s: &Services) {
    use crate::hover::*;

    let php = || s.php();
    let root = || s.root.clone();
    let services = s.require::<swlsp_symfony::ServiceIndex>();
    server.hover(Arc::new(ConsoleHelperHoverProvider::new(php())));
    server.hover(Arc::new(ConsoleHoverProvider::new(
        root(),
        Some(s.require::<swlsp_console::Index>()),
        php(),
    )));
    server.hover(Arc::new(RouteHoverProvider::new(
        Some(s.require::<swlsp_symfony::RouteIndexer>()),
        php(),
    )));
    server.hover(Arc::new(ControllerHoverProvider::new(
        Some(services),
        php(),
    )));
    server.hover(Arc::new(SymfonyConfigHoverProvider::new(
        s.require::<swlsp_symfonyconfig::Index>(),
        php(),
    )));
    server.hover(Arc::new(TranslationHoverProvider::new(
        root(),
        Some(s.require::<swlsp_translation::Index>()),
        php(),
    )));
}

fn code_lenses(server: &Registrar<'_>, s: &Services) {
    use crate::codelens::*;

    let php = || s.php();
    let services = s.require::<swlsp_symfony::ServiceIndex>();
    let routes = s.require::<swlsp_symfony::RouteIndexer>();
    server.code_lens(Arc::new(PhpServiceCodeLensProvider::new(
        php(),
        Some(services.clone()),
    )));
    server.code_lens(Arc::new(SymfonyConfigCodeLensProvider::new(Some(
        s.require::<swlsp_symfonyconfig::Index>(),
    ))));
    server.code_lens(Arc::new(RouteResourceCodeLensProvider::new(
        Some(routes.clone()),
        php(),
    )));
    server.code_lens(Arc::new(RouteEndpointCodeLensProvider::new(
        Some(services.clone()),
        php(),
    )));
    server.code_lens(Arc::new(ConsoleCommandCodeLensProvider::new(
        s.root.clone(),
    )));
    server.code_lens(Arc::new(ControllerRelatedCodeLensProvider::new(
        Some(s.require::<swlsp_symfony::RouteUsageIndexer>()),
        Some(services.clone()),
        php(),
    )));
    server.code_lens(Arc::new(ServiceRelatedCodeLensProvider::new(
        Some(services),
        php(),
    )));
}
