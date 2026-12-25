//! Caller lookup overlays the reference index with the open documents.
use super::{DYNAMIC_INCLUDE_KEY, TwigIndexer, read, write};
use crate::path::{clean, without_bundle};
use crate::struct_extension::{StructExtension, struct_extensions_in_document};
use crate::{
    TemplateReference, TemplateReferenceKind, TemplateVariableCatalog, computed_includes,
    include_matches,
};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, OnceLock, RwLock,
        atomic::{AtomicU64, Ordering},
    },
};
use swlsp_syntax::{SyntaxNode, Tree};

struct Live {
    path: String,
    tree: Tree,
    direct: OnceLock<Vec<TemplateReference>>,
    computed: OnceLock<Vec<TemplateReference>>,
    catalog: OnceLock<TemplateVariableCatalog>,
    extensions: OnceLock<Vec<StructExtension>>,
}

impl Live {
    fn new(path: String, tree: Tree) -> Self {
        Self {
            path,
            tree,
            direct: OnceLock::new(),
            computed: OnceLock::new(),
            catalog: OnceLock::new(),
            extensions: OnceLock::new(),
        }
    }

    fn direct(&self, index: &TwigIndexer) -> &[TemplateReference] {
        self.direct
            .get_or_init(|| index.twig_references(&self.path, &self.tree.root()))
    }

    fn computed(&self) -> &[TemplateReference] {
        self.computed
            .get_or_init(|| computed_includes(&self.path, &self.tree.root()))
    }

    fn catalog(&self) -> &TemplateVariableCatalog {
        self.catalog
            .get_or_init(|| TemplateVariableCatalog::in_document(&self.path, &self.tree.root()))
    }
}

#[derive(Default)]
pub(super) struct Callers {
    live: RwLock<BTreeMap<String, Arc<Live>>>,
    revision: AtomicU64,
    computed: RwLock<Option<(u64, Arc<Vec<TemplateReference>>)>>,
}

impl Callers {
    pub(super) fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }
}

impl TwigIndexer {
    pub fn set_open_template(&self, path: &str, tree: Option<&Tree>) {
        let path = clean(path);
        if let Some(tree) = tree {
            let live = Arc::new(Live::new(path.clone(), tree.clone()));
            write(&self.callers.live).insert(path, live);
        } else if write(&self.callers.live).remove(&path).is_none() {
            return;
        }
        self.callers.revision.fetch_add(1, Ordering::Release);
    }

    pub fn open_template(&self, path: &str) -> Option<Tree> {
        read(&self.callers.live)
            .get(&clean(path))
            .map(|doc| doc.tree.clone())
    }

    pub(super) fn open_template_catalog(&self, path: &str) -> Option<TemplateVariableCatalog> {
        let doc = read(&self.callers.live).get(&clean(path)).cloned()?;
        Some(doc.catalog().clone())
    }

    /// Direct open callers whose diagnostics can depend on this template.
    /// Compare the relative name as Shopware may replace a bundle namespace.
    pub fn open_include_callers(&self, path: &str) -> Vec<String> {
        let path = clean(path);
        let others: Vec<(String, Arc<Live>)> = {
            let open = read(&self.callers.live);
            if open.is_empty() || (open.len() == 1 && open.contains_key(&path)) {
                return Vec::new();
            }
            open.iter()
                .filter(|(caller, _)| **caller != path)
                .map(|(caller, doc)| (caller.clone(), doc.clone()))
                .collect()
        };
        let names = self.template_names(&path);
        others
            .into_iter()
            .filter(|(_, doc)| {
                doc.direct(self).iter().any(|r| {
                    matches!(
                        r.kind,
                        TemplateReferenceKind::Include | TemplateReferenceKind::Embed
                    ) && names
                        .iter()
                        .any(|name| without_bundle(name) == without_bundle(&r.template))
                })
            })
            .map(|(caller, _)| caller)
            .collect()
    }

    /// Replace the writers of open templates with their unsaved contents.
    pub(super) fn overlay_struct_extensions(
        &self,
        extensions: &mut Vec<StructExtension>,
        name: Option<&str>,
    ) {
        let docs: Vec<Arc<Live>> = {
            let open = read(&self.callers.live);
            extensions.retain(|e| !open.contains_key(&clean(&e.file_path)));
            open.values().cloned().collect()
        };
        for doc in docs {
            let found = doc
                .extensions
                .get_or_init(|| struct_extensions_in_document(&doc.path, &doc.tree.root()));
            extensions.extend(
                found
                    .iter()
                    .filter(|e| name.is_none_or(|name| e.name == name))
                    .cloned(),
            );
        }
    }

    pub(super) fn open_template_paths(&self) -> Vec<String> {
        read(&self.callers.live).keys().cloned().collect()
    }

    pub(crate) fn caller_root(&self, path: &str, live: bool) -> Option<SyntaxNode> {
        if live && let Some(doc) = read(&self.callers.live).get(&clean(path)) {
            return Some(doc.tree.root());
        }
        crate::context::load_template(path)
    }

    pub(super) fn computed_references(&self) -> Arc<Vec<TemplateReference>> {
        let revision = self.template_references.revision();
        if let Some((cached, refs)) = read(&self.callers.computed).as_ref()
            && *cached == revision
        {
            return refs.clone();
        }
        let Ok(catalogs) = self.template_references.get_values(DYNAMIC_INCLUDE_KEY) else {
            return Arc::default();
        };
        let references = Arc::new(
            catalogs
                .into_iter()
                .flat_map(|c| c.references)
                .collect::<Vec<_>>(),
        );
        *write(&self.callers.computed) = Some((revision, references.clone()));
        references
    }

    pub fn caller_references(
        &self,
        names: &[String],
        live: bool,
    ) -> swlsp_indexer::Result<Vec<TemplateReference>> {
        self.callers_for(names, live, true)
    }

    pub(super) fn callers_for(
        &self,
        names: &[String],
        live: bool,
        patterns: bool,
    ) -> swlsp_indexer::Result<Vec<TemplateReference>> {
        let mut references = self.get_template_references(names)?;
        let matches = |r: &&TemplateReference| {
            names.iter().any(|name| include_matches(&r.template, name))
                || r.response_view_alias()
                    .is_some_and(|alias| names.contains(&alias))
        };
        if patterns {
            references.extend(self.computed_references().iter().filter(matches).cloned());
        }
        if live {
            let docs: Vec<Arc<Live>> = {
                let open = read(&self.callers.live);
                references.retain(|r| !open.contains_key(&clean(&r.file_path)));
                open.values().cloned().collect()
            };
            for doc in docs {
                references.extend(doc.direct(self).iter().filter(matches).cloned());
                if patterns {
                    references.extend(doc.computed().iter().filter(matches).cloned());
                }
            }
        }
        references.sort_by_key(|r| {
            (
                r.template.contains('*'),
                r.file_path.clone(),
                r.range.start(),
            )
        });
        Ok(references)
    }
}
