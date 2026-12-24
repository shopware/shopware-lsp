//! Prop declarations can be edited in a different tab from the component call.
use std::collections::HashSet;
use std::sync::Arc;

use swlsp_ide::Registrar;
use swlsp_language::LanguageId;
use swlsp_lsp::{DocumentObserver, TextDocument};
use swlsp_twigcomponent::Index;

pub(super) fn register(server: &Registrar<'_>, components: &Arc<Index>) {
    let components = components.clone();
    let lsp = server.server.downgrade();
    let update =
        move |path: &str, source: Option<(&swlsp_syntax::Tree, Arc<swlsp_syntax::LineIndex>)>| {
            let affected = components.set_open_props(path, source);
            if !affected.is_empty()
                && let Some(lsp) = lsp.upgrade()
            {
                lsp.refresh_open_document_diagnostics(|doc| {
                    calls_affected_component(doc, path, &affected)
                });
            }
        };
    let opened = update.clone();
    server.document_observer(
        "twigComponentProps",
        DocumentObserver {
            did_open_or_change: Some(Arc::new(move |doc| {
                if matches!(doc.language, Some(LanguageId::Php | LanguageId::Twig))
                    && let Ok(path) = swlsp_uriutil::path(&doc.uri)
                {
                    opened(
                        &path,
                        doc.tree().map(|tree| (tree, doc.line_index_arc().clone())),
                    );
                }
            })),
            did_close: Some(Arc::new(move |uri| {
                if let Ok(path) = swlsp_uriutil::path(uri) {
                    update(&path, None);
                }
            })),
        },
    );
}

fn calls_affected_component(doc: &TextDocument, changed: &str, names: &HashSet<String>) -> bool {
    if doc.language != Some(LanguageId::Twig)
        || !swlsp_twigcomponent::has_component_calls(doc.source())
        || !names.iter().any(|name| doc.source().contains(name))
    {
        return false;
    }
    let (Ok(caller), Some(root)) = (swlsp_uriutil::path(&doc.uri), doc.root()) else {
        return false;
    };
    !swlsp_twig::same_path(&caller, changed)
        && swlsp_twigcomponent::usages_in_twig_view(&caller, &root)
            .iter()
            .any(|usage| names.contains(&usage.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_only_for_actual_calls_in_the_current_document() {
        let names = HashSet::from(["Card".to_owned()]);
        let calls = |source: &str| {
            let doc = TextDocument::new("file:///templates/page.html.twig", source, 1);
            calls_affected_component(&doc, "/templates/components/Card.html.twig", &names)
        };
        assert!(calls("<twig:Card />"));
        assert!(calls("{{ component('Card') }}"));
        assert!(calls("{% component 'Card' %}{% endcomponent %}"));
        assert!(!calls("{# <twig:Card /> #}<twig:CardList />"));
        assert!(!calls("{{ component(dynamicCard) }}"));
    }
}
