//! The same DAL definitions serve criteria requests and diagnostics.
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use swlsp_language::LanguageId;
use swlsp_lsp::{Context, TextDocument, WeakServer};
use swlsp_shopware_dal::{Definition, Index};
use swlsp_syntax::LineIndex;
use swlsp_uriutil::filepath::normalized_key;

pub(crate) struct Catalog {
    pub(super) index: Arc<Index>,
    pub(crate) options: super::options::OptionResolver,
    server: Option<WeakServer>,
    cached: Mutex<Option<Arc<Snapshot>>>,
    live_revision: AtomicU64,
    observed: AtomicBool,
}

struct LiveDefinitions {
    definitions: Vec<Definition>,
    lines: Arc<LineIndex>,
}

pub(crate) struct Snapshot {
    revision: u64,
    live: BTreeMap<String, Arc<LiveDefinitions>>,
    pub(crate) definitions: Vec<Definition>,
    fields: OnceLock<Vec<Suggestion>>,
    associations: OnceLock<Vec<Suggestion>>,
}

impl Snapshot {
    pub(crate) fn live_lines(&self, path: &str) -> Option<&LineIndex> {
        self.live
            .get(&normalized_key(path))
            .map(|doc| doc.lines.as_ref())
    }
}

pub(crate) struct Suggestion {
    pub name: String,
    pub association: bool,
    pub detail: String,
}

impl Snapshot {
    /// Unscoped completion merges every definition. Build each list only
    /// on demand and keep cursor ranges out of the shared snapshot.
    pub(crate) fn suggestions(&self, ctx: &Context, associations_only: bool) -> &[Suggestion] {
        let cache = if associations_only {
            &self.associations
        } else {
            &self.fields
        };
        if let Some(items) = cache.get() {
            return items;
        }
        let Some(items) = collect_suggestions(ctx, &self.definitions, associations_only) else {
            return &[];
        };
        cache.get_or_init(|| items)
    }
}

fn collect_suggestions(
    ctx: &Context,
    definitions: &[Definition],
    associations_only: bool,
) -> Option<Vec<Suggestion>> {
    #[derive(Default)]
    struct Candidate<'a> {
        association: bool,
        types: BTreeSet<&'a str>,
        entities: BTreeSet<&'a str>,
    }
    let mut candidates: BTreeMap<&str, Candidate<'_>> = BTreeMap::new();
    for definition in definitions {
        if ctx.is_cancelled() {
            return None;
        }
        for field in &definition.fields {
            if associations_only && !field.association {
                continue;
            }
            let current = candidates.entry(&field.name).or_default();
            current.association |= field.association;
            current.types.insert(&field.type_);
            current.entities.insert(&definition.name);
        }
    }
    Some(
        candidates
            .into_iter()
            .map(|(name, current)| {
                let types: Vec<&str> = current.types.into_iter().collect();
                let mut detail = types.join(" | ");
                if current.entities.len() <= 3 {
                    let entities: Vec<&str> = current.entities.into_iter().collect();
                    detail.push_str(" · ");
                    detail.push_str(&entities.join(", "));
                } else {
                    detail.push_str(&format!(" · {} entities", current.entities.len()));
                }
                Suggestion {
                    name: name.to_owned(),
                    association: current.association,
                    detail,
                }
            })
            .collect(),
    )
}

impl Catalog {
    pub(crate) fn new(index: Arc<Index>, server: Option<WeakServer>) -> Self {
        Self::with_php(index, server, None)
    }

    pub(crate) fn with_php(
        index: Arc<Index>,
        server: Option<WeakServer>,
        php: Option<swlsp_php::PhpIndex>,
    ) -> Self {
        Self {
            index,
            options: super::options::OptionResolver::new(php, server.clone()),
            server,
            cached: Mutex::default(),
            live_revision: AtomicU64::new(0),
            observed: AtomicBool::new(false),
        }
    }

    pub(super) fn mark_observed(&self) {
        self.observed.store(true, Ordering::Release);
    }

    pub(super) fn bump_live(&self) {
        self.live_revision.fetch_add(1, Ordering::AcqRel);
    }

    // Track unsaved DAL definition overlays through `live_revision` when the
    // observer is active, so ordinary open PHP files still cache diagnostics.
    pub(crate) fn input_revision(&self) -> Option<u64> {
        if self.observed.load(Ordering::Acquire) {
            return Some(
                self.index
                    .revision()
                    .wrapping_add(self.live_revision.load(Ordering::Acquire)),
            );
        }
        let has_php = self
            .server
            .iter()
            .flat_map(WeakServer::open_documents)
            .any(|doc| doc.language == Some(LanguageId::Php));
        (!has_php).then(|| self.index.revision())
    }

    pub(super) fn overlays_definition(&self, path: &str, doc: &TextDocument) -> bool {
        self.overlay(path, doc, self.index.revision()).is_some()
    }

    fn overlay(
        &self,
        path: &str,
        doc: &TextDocument,
        revision: u64,
    ) -> Arc<Option<Arc<LiveDefinitions>>> {
        // The document owns the memo. A reopened file with the same
        // version number still gets a fresh extraction.
        doc.memoized_analysis(Arc::as_ptr(&self.index) as usize, revision, || {
            let definitions = self
                .index
                .live_definitions(path, &doc.root()?, doc.line_index())
                .ok()??;
            Some(Arc::new(LiveDefinitions {
                definitions,
                lines: doc.line_index_arc().clone(),
            }))
        })
    }

    pub(crate) fn snapshot(&self, ctx: &Context) -> Option<Arc<Snapshot>> {
        if ctx.is_cancelled() {
            return None;
        }
        let mut cache = self.cached.lock().ok()?;
        if ctx.is_cancelled() {
            return None;
        }
        let revision = self.index.revision();
        let mut live = BTreeMap::new();
        for doc in self.server.iter().flat_map(WeakServer::open_documents) {
            if ctx.is_cancelled() {
                return None;
            }
            if doc.language != Some(LanguageId::Php) {
                continue;
            }
            let Ok(path) = swlsp_uriutil::path(&doc.uri) else {
                continue;
            };
            let overlay = self.overlay(&path, &doc, revision);
            if let Some(overlay) = overlay.as_ref() {
                live.insert(normalized_key(&path), overlay.clone());
            }
        }

        if let Some(cached) = cache.as_ref()
            && cached.revision == revision
            && cached.live.len() == live.len()
            && live.iter().all(|(path, doc)| {
                cached
                    .live
                    .get(path)
                    .is_some_and(|old| Arc::ptr_eq(old, doc))
            })
        {
            return Some(cached.clone());
        }
        let replacements = live
            .iter()
            .map(|(path, doc)| (path.as_str(), doc.definitions.as_slice()))
            .collect();
        let definitions = self.index.extended_definitions_with(&replacements).ok()?;
        let snapshot = Arc::new(Snapshot {
            revision,
            live,
            definitions,
            fields: OnceLock::new(),
            associations: OnceLock::new(),
        });
        if self.index.revision() == revision {
            *cache = Some(snapshot.clone());
        }
        Some(snapshot)
    }
}

#[test]
fn concurrent_readers_share_one_snapshot_per_revision() {
    use swlsp_indexer::{Indexer, ParsedFile};

    let cache = tempfile::tempdir().unwrap();
    let index = Arc::new(Index::new(cache.path(), None).unwrap());
    let catalog = Catalog::new(index.clone(), None);
    let read = || catalog.snapshot(&Context::background()).unwrap();
    let read_together = || {
        std::thread::scope(|scope| {
            let other = scope.spawn(read);
            let current = read();
            assert!(Arc::ptr_eq(&current, &other.join().unwrap()));
            current
        })
    };
    let empty = read_together();
    let path = "/project/src/BookDefinition.php";
    index
        .index(&ParsedFile::from_source(
            path,
            "<?php
        class BookDefinition extends EntityDefinition {
            const ENTITY_NAME = 'book';
            public function defineFields(){return new FieldCollection([new IdField('id','id')]);}
        }",
        ))
        .unwrap();
    let added = read_together();
    assert!(empty.definitions.is_empty());
    assert_eq!(added.definitions[0].name, "book");
    let ctx = Context::background();
    let fields = added.suggestions(&ctx, false);
    assert!(fields.iter().any(|field| field.name == "id"));
    assert!(std::ptr::eq(fields, read().suggestions(&ctx, false)));
    assert!(added.suggestions(&ctx, true).is_empty());
    index.removed_files(&[path.to_owned()]).unwrap();
    let removed = read_together();
    assert!(removed.definitions.is_empty());
    assert!(removed.suggestions(&ctx, false).is_empty());
    assert_eq!(added.definitions[0].name, "book");
    index.close().unwrap();
}
