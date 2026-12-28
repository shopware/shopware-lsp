//! A change in the repository binding or definition invalidates the cached
//! diagnostics of the query even when its own text has not changed.
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, LazyLock, Mutex};

use swlsp_ide::Registrar;
use swlsp_language::LanguageId;
use swlsp_lsp::{DocumentObserver, TextDocument};
use swlsp_symfony::{ConstructorBindings, ServiceIndex, is_php_service_config_candidate};

use super::Catalog;
use crate::php_repository::RepositoryResolver;

#[derive(Default)]
struct Tracked {
    definition: bool,
    options: Option<bool>,
    bindings: Option<Arc<BTreeMap<String, ConstructorBindings>>>,
}

#[derive(Clone, Copy, Default)]
struct Dependency {
    bindings: bool,
    options: bool,
    definition: bool,
}

impl Dependency {
    fn affects(self, doc: &TextDocument) -> bool {
        let source = doc.source();
        match doc.language {
            Some(LanguageId::Php) => {
                ((self.definition || self.options) && source.contains("Filter"))
                    || ((self.bindings || self.definition || self.options)
                        && super::php::has_criteria_calls(source))
                    || ((self.bindings || self.definition)
                        && crate::dal_write::has_write_calls(source))
            }
            Some(LanguageId::JavaScript | LanguageId::Vue) => {
                (self.definition || (self.options && source.contains("equals")))
                    && source.contains("repositoryFactory")
            }
            Some(LanguageId::Twig) => {
                (self.definition
                    || (self.options
                        && (source.contains("writer")
                            || source.contains("filter")
                            || source.contains("query")
                            || source.contains("queries"))))
                    && doc.uri.contains("scripts")
                    && swlsp_uriutil::path(&doc.uri)
                        .is_ok_and(|path| swlsp_twig::is_script_path(&path))
            }
            _ => false,
        }
    }
}

pub(crate) fn register(
    server: &Registrar<'_>,
    catalog: Arc<Catalog>,
    repositories: Arc<RepositoryResolver>,
    services: Option<Arc<ServiceIndex>>,
) {
    catalog.mark_observed();
    repositories.mark_observed();
    let lsp = server.server.downgrade();
    // Retain what a file used to supply, so deleting the last declaration
    // or closing an unsaved file also refreshes its consumers.
    let active = Arc::new(Mutex::new(HashMap::<String, Tracked>::new()));
    let update = move |uri: &str, document: Option<&TextDocument>| {
        let Some(lsp) = lsp.upgrade() else { return };
        let mut current = Tracked::default();
        if let Some(doc) = document {
            let Ok(path) = swlsp_uriutil::path(uri) else {
                return;
            };
            current.definition =
                doc.language == Some(LanguageId::Php) && catalog.overlays_definition(&path, doc);
            if doc.language == Some(LanguageId::Php) {
                // Opening a buffer can hide an indexed declaration. Track
                // removals as well as edits to enum cases and class constants.
                // Keep the observer cheap on ordinary PHP edits. This is
                // just an invalidation hint, binding resolves the values.
                static CANDIDATE: LazyLock<swlsp_textutil::FoldAsciiMatcher> =
                    LazyLock::new(|| {
                        swlsp_textutil::FoldAsciiMatcher::new(&[
                            "enum", "const ", "const\t", "const\n", "const\r", "const/",
                        ])
                    });
                current.options = Some(CANDIDATE.contains_str(doc.source()));
            }
            if let Some(index) = &services {
                let candidate = index.has_constructor_bindings(&path)
                    || match doc.language {
                        Some(LanguageId::Xml | LanguageId::Yaml) => {
                            doc.source().contains(".repository")
                        }
                        Some(LanguageId::Php) => {
                            is_php_service_config_candidate(doc.source())
                                && doc.source().contains(".repository")
                        }
                        _ => false,
                    };
                if candidate {
                    current.bindings =
                        Some(doc.memoized_analysis(Arc::as_ptr(index) as usize, 0, || {
                            doc.root()
                                .map(|root| {
                                    ConstructorBindings::in_document(&path, &root, doc.line_index())
                                })
                                .unwrap_or_default()
                        }));
                }
            }
        }
        let Ok(mut active) = active.lock() else {
            return;
        };
        let previous =
            if current.definition || current.bindings.is_some() || current.options.is_some() {
                active.insert(
                    uri.to_owned(),
                    Tracked {
                        definition: current.definition,
                        options: current.options,
                        bindings: current.bindings.clone(),
                    },
                )
            } else {
                active.remove(uri)
            };
        drop(active);

        let def_changed = current.definition || previous.as_ref().is_some_and(|old| old.definition);
        let bindings_changed =
            current.bindings != previous.as_ref().and_then(|old| old.bindings.clone());
        let old_options = previous.as_ref().and_then(|old| old.options);
        let options_changed = current.options != old_options || current.options == Some(true);
        if options_changed {
            catalog.options.bump_live();
        }
        if def_changed {
            catalog.bump_live();
        }
        if bindings_changed {
            repositories.bump_live();
        }
        if !lsp.initialization_options().cli_mode
            && (def_changed || bindings_changed || options_changed)
        {
            let dependency = Dependency {
                bindings: bindings_changed,
                options: options_changed,
                definition: def_changed,
            };
            lsp.refresh_open_document_diagnostics(|other| {
                other.uri != uri && dependency.affects(other)
            });
        }
    };
    let opened = update.clone();
    server.document_observer(
        "dalCriteria",
        DocumentObserver {
            did_open_or_change: Some(Arc::new(move |doc| {
                if matches!(
                    doc.language,
                    Some(LanguageId::Php | LanguageId::Xml | LanguageId::Yaml)
                ) {
                    opened(&doc.uri, Some(doc));
                }
            })),
            did_close: Some(Arc::new(move |uri| update(uri, None))),
        },
    );
}
