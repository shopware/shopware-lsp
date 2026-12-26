//! Twig code actions and commands.

use std::sync::Arc;

use crate::analytics;
use crate::codeaction;
use crate::commands;
use swlsp_ide::{Registrar, Services};
use swlsp_lsp::WorkspaceEditHost;

pub(crate) fn register(server: &Registrar<'_>, s: &Services) {
    let php = || s.php();
    let twig = s.require::<swlsp_twig::TwigIndexer>();
    let twig_components = s.require::<swlsp_twigcomponent::Index>();
    let translations = s.require::<swlsp_translation::Index>();
    let extensions = s.require::<swlsp_extension::ExtensionIndexer>();
    let routes = s.require::<swlsp_symfony::RouteIndexer>();
    let services = s.require::<swlsp_symfony::ServiceIndex>();
    let versioning = crate::versioning(server, s);
    let host: Arc<dyn WorkspaceEditHost> = Arc::new(server.server.downgrade());
    let edit_host: Arc<dyn commands::EditHost> = Arc::new(server.server.downgrade());

    server.action(Arc::new(codeaction::TwigCodeActionProvider::new(
        versioning.clone(),
    )));
    server.action(Arc::new(codeaction::TwigTypesProvider::new(
        twig.clone(),
        php(),
        server.server.downgrade(),
    )));
    // These offer code actions and run them as commands.
    let template_generator = Arc::new(codeaction::TwigTemplateGeneratorProvider::new(Some(
        twig.clone(),
    )));
    server.action(template_generator.clone());
    server.command(template_generator);
    server.action(Arc::new(
        codeaction::TwigExtensionAttributeCodeActionProvider::new(php()),
    ));
    let translation_extractor = Arc::new(codeaction::TwigTranslationExtractProvider::new(
        Some(translations),
        Some(host),
    ));
    server.action(translation_extractor.clone());
    server.command(translation_extractor);

    server.command(Arc::new(commands::TwigCommandProvider::new(
        &s.root,
        Some(extensions),
        versioning,
        edit_host,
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
