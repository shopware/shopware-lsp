//! Caller lookup overlays the reference index with the open documents.
use super::{DYNAMIC_INCLUDE_KEY, TwigIndexer, read, write};
use crate::path::clean;
use crate::{TemplateReference, computed_includes, include_matches, twig_template_references};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, RwLock,
        atomic::{AtomicU64, Ordering},
    },
};
use swlsp_syntax::{SyntaxNode, Tree};

struct Live {
    tree: Tree,
    direct: Vec<TemplateReference>,
    computed: Vec<TemplateReference>,
}

#[derive(Default)]
pub(super) struct Callers {
    live: RwLock<BTreeMap<String, Live>>,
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
            let root = tree.root();
            let live = Live {
                tree: tree.clone(),
                direct: twig_template_references(&path, &root),
                computed: computed_includes(&path, &root),
            };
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
        let matches =
            |r: &&TemplateReference| names.iter().any(|name| include_matches(&r.template, name));
        if patterns {
            references.extend(self.computed_references().iter().filter(matches).cloned());
        }
        if live {
            let open = read(&self.callers.live);
            references.retain(|r| !open.contains_key(&clean(&r.file_path)));
            for doc in open.values() {
                references.extend(doc.direct.iter().filter(matches).cloned());
                if patterns {
                    references.extend(doc.computed.iter().filter(matches).cloned());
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
