//! Symfony definitions, references, hovers and code lenses.

use std::sync::Arc;

use swlsp_ide::{Registrar, Services};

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
    server.definition(Arc::new(HttpClientDefinitionProvider::new(php())));
    server.definition(Arc::new(ConsoleHelperDefinitionProvider::new(php())));
    server.definition(Arc::new(ConsoleDefinitionProvider::new(
        Some(s.require::<swlsp_console::Index>()),
        php(),
    )));
    server.definition(Arc::new(DoctrineDefinitionProvider::new(
        Some(s.require::<swlsp_doctrine::Index>()),
        php(),
    )));
    server.definition(Arc::new(AssetDefinitionProvider::new(
        Some(s.require::<swlsp_asset::Index>()),
        php(),
    )));
    server.definition(Arc::new(EventDefinitionProvider::new(
        Some(s.require::<swlsp_event::Index>()),
        php(),
        Some(services.clone()),
    )));
    server.definition(Arc::new(MessengerDefinitionProvider::new(php())));
    server.definition(Arc::new(EnvironmentDefinitionProvider::new(Some(
        s.require::<swlsp_environment::Index>(),
    ))));
    server.definition(Arc::new(SymfonyConfigDefinitionProvider::new(Some(
        s.require::<swlsp_symfonyconfig::Index>(),
    ))));
    server.definition(Arc::new(SerializerDefinitionProvider::new(
        Some(s.require::<swlsp_serializer::Index>()),
        php(),
    )));
    server.definition(Arc::new(ValidationDefinitionProvider::new(php())));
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
    server.references(Arc::new(DoctrineReferenceProvider::new(
        Some(s.require::<swlsp_doctrine::Index>()),
        php(),
    )));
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
    server.references(Arc::new(EventReferenceProvider::new(
        Some(s.require::<swlsp_event::Index>()),
        php(),
    )));
    server.references(Arc::new(MessengerReferenceProvider::new(
        Some(s.require::<swlsp_messenger::Index>()),
        php(),
    )));
    server.references(Arc::new(EnvironmentReferenceProvider::new(Some(
        s.require::<swlsp_environment::Index>(),
    ))));
    server.references(Arc::new(SerializerReferenceProvider::new(
        Some(s.require::<swlsp_serializer::Index>()),
        php(),
    )));
    server.references(Arc::new(AssetReferenceProvider::new(
        Some(s.require::<swlsp_asset::Index>()),
        php(),
    )));
}

fn hovers(server: &Registrar<'_>, s: &Services) {
    use crate::hover::*;

    let php = || s.php();
    let root = || s.root.clone();
    let services = s.require::<swlsp_symfony::ServiceIndex>();
    server.hover(Arc::new(HttpClientHoverProvider::new(php())));
    server.hover(Arc::new(ConsoleHelperHoverProvider::new(php())));
    server.hover(Arc::new(ConsoleHoverProvider::new(
        root(),
        Some(s.require::<swlsp_console::Index>()),
        php(),
    )));
    server.hover(Arc::new(DoctrineHoverProvider::new(
        Some(s.require::<swlsp_doctrine::Index>()),
        php(),
    )));
    server.hover(Arc::new(AssetHoverProvider::new(
        root(),
        Some(s.require::<swlsp_asset::Index>()),
        php(),
    )));
    server.hover(Arc::new(EventHoverProvider::new(
        root(),
        Some(s.require::<swlsp_event::Index>()),
        php(),
        Some(services.clone()),
    )));
    server.hover(Arc::new(MessengerHoverProvider::new(
        php(),
        Some(s.require::<swlsp_messenger::Index>()),
    )));
    server.hover(Arc::new(EnvironmentHoverProvider::new(
        root(),
        Some(s.require::<swlsp_environment::Index>()),
    )));
    server.hover(Arc::new(SerializerHoverProvider::new(
        Some(s.require::<swlsp_serializer::Index>()),
        php(),
    )));
    server.hover(Arc::new(ValidationHoverProvider::new(php())));
    server.hover(Arc::new(RouteHoverProvider::new(
        Some(s.require::<swlsp_symfony::RouteIndexer>()),
        php(),
    )));
    server.hover(Arc::new(ControllerHoverProvider::new(
        Some(services),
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
    server.code_lens(Arc::new(SerializerCodeLensProvider::new(
        Some(s.require::<swlsp_serializer::Index>()),
        php(),
    )));
    server.code_lens(Arc::new(ValidationCodeLensProvider::new(
        php(),
        Some(s.require::<swlsp_translation::Index>()),
    )));
    server.code_lens(Arc::new(RelatedNavigationCodeLensProvider::new(
        Some(s.require::<swlsp_twig::TwigIndexer>()),
        php(),
        Some(routes),
        Some(services.clone()),
    )));
    server.code_lens(Arc::new(ControllerRelatedCodeLensProvider::new(
        Some(s.require::<swlsp_symfony::RouteUsageIndexer>()),
        Some(services.clone()),
        php(),
    )));
    server.code_lens(Arc::new(ViteCodeLensProvider::new(Some(
        s.require::<swlsp_asset::Index>(),
    ))));
    server.code_lens(Arc::new(MessengerCodeLensProvider::new(
        Some(s.require::<swlsp_messenger::Index>()),
        php(),
    )));
    server.code_lens(Arc::new(ServiceRelatedCodeLensProvider::new(
        Some(services),
        php(),
    )));
}
