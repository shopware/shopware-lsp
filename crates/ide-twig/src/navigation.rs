//! Twig definitions, references, hovers and code lenses.

use std::sync::Arc;

use swlsp_ide::{Registrar, Services};
use swlsp_ide_php_support::ServicesPhpExt as _;

pub(crate) fn register(server: &Registrar<'_>, s: &Services) {
    let twig = s.require::<swlsp_twig::TwigIndexer>();
    let twig_components = s.require::<swlsp_twigcomponent::Index>();
    let routes = s.require::<swlsp_symfony::RouteIndexer>();
    let services = s.require::<swlsp_symfony::ServiceIndex>();
    definitions(server, s, &twig, &twig_components);
    references(server, s, &twig, &twig_components);
    hovers(server, s, &twig, &twig_components);
    server.code_lens(Arc::new(crate::codelens::TwigCodeLensProvider::new(Some(
        twig.clone(),
    ))));
    server.code_lens(Arc::new(
        crate::codelens::TwigComponentRelatedCodeLensProvider::new(Some(twig_components), s.php()),
    ));
    server.code_lens(Arc::new(
        crate::codelens::RelatedNavigationCodeLensProvider::new(
            Some(twig),
            s.php(),
            Some(routes),
            Some(services),
        ),
    ));
}

fn definitions(
    server: &Registrar<'_>,
    s: &Services,
    twig: &Arc<swlsp_twig::TwigIndexer>,
    twig_components: &Arc<swlsp_twigcomponent::Index>,
) {
    use crate::definition::*;

    let php = || s.php();
    let extensions = s.require::<swlsp_extension::ExtensionIndexer>();
    server.definition(Arc::new(TwigEnumDefinitionProvider::new(php())));
    server.definition(Arc::new(TwigConstantDefinitionProvider::new(
        php(),
        Some(twig.clone()),
    )));
    server.definition(Arc::new(TwigMacroDefinitionProvider::new(Some(
        twig.clone(),
    ))));
    server.definition(Arc::new(TwigComponentDefinitionProvider::new(
        Some(twig_components.clone()),
        php(),
    )));
    server.definition(Arc::new(LiveComponentEventDefinitionProvider::new(Some(
        twig_components.clone(),
    ))));
    server.definition(Arc::new(TwigIncludeParameterDefinitionProvider::new(
        Some(twig.clone()),
        php(),
    )));
    server.definition(Arc::new(TwigRenderBlockDefinitionProvider::new(
        Some(twig.clone()),
        php(),
    )));
    server.definition(Arc::new(TwigDefinitionProvider::new(
        s.root.clone(),
        Some(twig.clone()),
        Some(extensions),
        php(),
    )));
}

fn references(
    server: &Registrar<'_>,
    s: &Services,
    twig: &Arc<swlsp_twig::TwigIndexer>,
    twig_components: &Arc<swlsp_twigcomponent::Index>,
) {
    use crate::reference::*;

    let php = || s.php();
    server.references(Arc::new(TwigMacroReferenceProvider::new(Some(
        twig.clone(),
    ))));
    server.references(Arc::new(TwigTemplateReferenceProvider::new(Some(
        twig.clone(),
    ))));
    server.references(Arc::new(TwigConstantReferenceProvider::new(
        Some(twig.clone()),
        php(),
    )));
    server.references(Arc::new(
        TwigPhpReferenceProvider::new(Some(twig.clone()), php())
            .with_server(server.server.downgrade()),
    ));
    server.references(Arc::new(TwigComponentReferenceProvider::new(
        Some(twig_components.clone()),
        php(),
    )));
    server.references(Arc::new(LiveComponentEventReferenceProvider::new(Some(
        twig_components.clone(),
    ))));
}

fn hovers(
    server: &Registrar<'_>,
    s: &Services,
    twig: &Arc<swlsp_twig::TwigIndexer>,
    twig_components: &Arc<swlsp_twigcomponent::Index>,
) {
    use crate::hover::*;

    let php = || s.php();
    let root = || s.root.clone();
    let extensions = s.require::<swlsp_extension::ExtensionIndexer>();
    server.hover(Arc::new(TwigEnumHoverProvider::new(php())));
    server.hover(Arc::new(TwigConstantHoverProvider::new(
        php(),
        Some(twig.clone()),
    )));
    server.hover(Arc::new(TwigMacroHoverProvider::new(
        root(),
        Some(twig.clone()),
    )));
    server.hover(Arc::new(TwigComponentHoverProvider::new(
        root(),
        Some(twig_components.clone()),
    )));
    server.hover(Arc::new(LiveComponentEventHoverProvider::new(Some(
        twig_components.clone(),
    ))));
    server.hover(Arc::new(TwigIncludeParameterHoverProvider::new(
        root(),
        Some(twig.clone()),
        php(),
    )));
    server.hover(Arc::new(TwigRenderBlockHoverProvider::new(
        root(),
        Some(twig.clone()),
        php(),
    )));
    server.hover(Arc::new(
        TwigHoverProvider::new(root(), Some(extensions), php(), Some(twig.clone()))
            .with_server(server.server.downgrade()),
    ));
    if let Some(versioning) = crate::versioning(server, s) {
        server.hover(Arc::new(TwigVersioningHoverProvider::new(Some(versioning))));
    }
}
