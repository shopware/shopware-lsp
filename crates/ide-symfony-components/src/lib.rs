//! Symfony component IDE features: Asset, Doctrine, Environment, Event,
//! HttpClient, Messenger, Serializer, and Validation.

pub mod codeaction;
pub mod codelens;
pub mod completion;
pub mod definition;
pub mod diagnostics;
pub mod hover;
pub mod inspections;
pub mod reference;

use std::sync::Arc;

use swlsp_ide::{Domain, Registrar, Services};
use swlsp_ide_php_support::ServicesPhpExt as _;

pub const DOMAIN: Domain = Domain {
    id: "symfony-components",
    register,
};

fn register(server: &Registrar<'_>, s: &Services) {
    let php = || s.php();
    let root = || s.root.clone();
    let services = s.require::<swlsp_symfony::ServiceIndex>();

    // Completions
    server.completion(Arc::new(completion::HttpClientCompletionProvider::new(
        php(),
    )));
    server.completion(Arc::new(completion::DoctrineCompletionProvider::new(
        s.require::<swlsp_doctrine::Index>(),
        php(),
    )));
    server.completion(Arc::new(completion::AssetCompletionProvider::new(
        s.require::<swlsp_asset::Index>(),
        php(),
    )));
    server.completion(Arc::new(completion::EventCompletionProvider::new(
        s.require::<swlsp_event::Index>(),
        php(),
        Some(services.clone()),
    )));
    server.completion(Arc::new(completion::MessengerCompletionProvider::new(
        php(),
        Some(s.require::<swlsp_messenger::Index>()),
    )));
    server.completion(Arc::new(completion::EnvironmentCompletionProvider::new(
        s.require::<swlsp_environment::Index>(),
    )));
    server.completion(Arc::new(completion::ValidationCompletionProvider::new(
        php(),
    )));

    // Definitions
    server.definition(Arc::new(definition::HttpClientDefinitionProvider::new(
        php(),
    )));
    server.definition(Arc::new(definition::DoctrineDefinitionProvider::new(
        Some(s.require::<swlsp_doctrine::Index>()),
        php(),
    )));
    server.definition(Arc::new(definition::AssetDefinitionProvider::new(
        Some(s.require::<swlsp_asset::Index>()),
        php(),
    )));
    server.definition(Arc::new(definition::EventDefinitionProvider::new(
        Some(s.require::<swlsp_event::Index>()),
        php(),
        Some(services.clone()),
    )));
    server.definition(Arc::new(
        definition::MessengerDefinitionProvider::new(php()),
    ));
    server.definition(Arc::new(definition::EnvironmentDefinitionProvider::new(
        Some(s.require::<swlsp_environment::Index>()),
    )));
    server.definition(Arc::new(definition::SerializerDefinitionProvider::new(
        Some(s.require::<swlsp_serializer::Index>()),
        php(),
    )));
    server.definition(Arc::new(definition::ValidationDefinitionProvider::new(
        php(),
    )));

    // References
    server.references(Arc::new(reference::DoctrineReferenceProvider::new(
        Some(s.require::<swlsp_doctrine::Index>()),
        php(),
    )));
    server.references(Arc::new(reference::EventReferenceProvider::new(
        Some(s.require::<swlsp_event::Index>()),
        php(),
    )));
    server.references(Arc::new(reference::MessengerReferenceProvider::new(
        Some(s.require::<swlsp_messenger::Index>()),
        php(),
    )));
    server.references(Arc::new(reference::EnvironmentReferenceProvider::new(
        Some(s.require::<swlsp_environment::Index>()),
    )));
    server.references(Arc::new(reference::SerializerReferenceProvider::new(
        Some(s.require::<swlsp_serializer::Index>()),
        php(),
    )));
    server.references(Arc::new(reference::AssetReferenceProvider::new(
        Some(s.require::<swlsp_asset::Index>()),
        php(),
    )));

    // Hovers
    server.hover(Arc::new(hover::HttpClientHoverProvider::new(php())));
    server.hover(Arc::new(hover::DoctrineHoverProvider::new(
        Some(s.require::<swlsp_doctrine::Index>()),
        php(),
    )));
    server.hover(Arc::new(hover::AssetHoverProvider::new(
        root(),
        Some(s.require::<swlsp_asset::Index>()),
        php(),
    )));
    server.hover(Arc::new(hover::EventHoverProvider::new(
        root(),
        Some(s.require::<swlsp_event::Index>()),
        php(),
        Some(services.clone()),
    )));
    server.hover(Arc::new(hover::MessengerHoverProvider::new(
        php(),
        Some(s.require::<swlsp_messenger::Index>()),
    )));
    server.hover(Arc::new(hover::EnvironmentHoverProvider::new(
        root(),
        Some(s.require::<swlsp_environment::Index>()),
    )));
    server.hover(Arc::new(hover::SerializerHoverProvider::new(
        Some(s.require::<swlsp_serializer::Index>()),
        php(),
    )));
    server.hover(Arc::new(hover::ValidationHoverProvider::new(php())));

    // Code lenses
    server.code_lens(Arc::new(codelens::SerializerCodeLensProvider::new(
        Some(s.require::<swlsp_serializer::Index>()),
        php(),
    )));
    server.code_lens(Arc::new(codelens::ValidationCodeLensProvider::new(
        php(),
        Some(s.require::<swlsp_translation::Index>()),
    )));
    server.code_lens(Arc::new(codelens::ViteCodeLensProvider::new(Some(
        s.require::<swlsp_asset::Index>(),
    ))));
    server.code_lens(Arc::new(codelens::MessengerCodeLensProvider::new(
        Some(s.require::<swlsp_messenger::Index>()),
        php(),
    )));

    // Code actions
    server.action(Arc::new(codeaction::EventListenerContextProvider::new(
        php(),
    )));

    // Inspections
    inspections::register(server, s);
}
