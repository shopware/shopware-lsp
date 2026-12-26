//! Symfony completion.

use std::sync::Arc;

use crate::completion::*;
use swlsp_ide::{Registrar, Services};
use swlsp_symfony::IndexedResourcePaths;

pub(crate) fn register(server: &Registrar<'_>, s: &Services) {
    let php = || s.php();
    let services = s.require::<swlsp_symfony::ServiceIndex>();
    let routes = s.require::<swlsp_symfony::RouteIndexer>();
    server.completion(Arc::new(ResponseConstantCompletionProvider::new(php())));
    server.completion(Arc::new(HttpClientCompletionProvider::new(php())));
    server.completion(Arc::new(ConsoleHelperCompletionProvider::new(php())));
    server.completion(Arc::new(ConsoleCompletionProvider::new(
        s.require::<swlsp_console::Index>(),
        php(),
    )));
    server.completion(Arc::new(DoctrineCompletionProvider::new(
        s.require::<swlsp_doctrine::Index>(),
        php(),
    )));
    server.completion(Arc::new(AssetCompletionProvider::new(
        s.require::<swlsp_asset::Index>(),
        php(),
    )));
    server.completion(Arc::new(EventCompletionProvider::new(
        s.require::<swlsp_event::Index>(),
        php(),
        Some(services.clone()),
    )));
    server.completion(Arc::new(MessengerCompletionProvider::new(
        php(),
        Some(s.require::<swlsp_messenger::Index>()),
    )));
    server.completion(Arc::new(EnvironmentCompletionProvider::new(
        s.require::<swlsp_environment::Index>(),
    )));
    server.completion(Arc::new(SymfonyConfigCompletionProvider::new(
        s.require::<swlsp_symfonyconfig::Index>(),
    )));
    server.completion(Arc::new(YamlServiceAuthoringCompletionProvider::new(
        s.php.project(),
    )));
    server.completion(Arc::new(YamlRouteAuthoringCompletionProvider::new(Some(
        routes.clone(),
    ))));
    server.completion(Arc::new(ValidationCompletionProvider::new(php())));
    server.completion(Arc::new(ServiceCompletionProvider::new(
        Some(services.clone()),
        php(),
    )));
    server.completion(Arc::new(TranslationCompletionProvider::new(
        Some(s.require::<swlsp_translation::Index>()),
        php(),
    )));
    server.completion(Arc::new(ControllerCompletionProvider::new(
        php(),
        Some(services),
        Some(routes.clone()),
    )));
    server.completion(Arc::new(RouteCompletionProvider::new(routes, php())));
    let paths: Arc<dyn IndexedResourcePaths> = s.paths.clone();
    server.completion(Arc::new(BundleResourceCompletionProvider::new(
        php(),
        Some(paths),
    )));
}
