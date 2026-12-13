//! Source of class-based DAL candidates.
//!
//! Only files which syntactically look like class-based definitions or
//! extensions retain their source; the semantic index proves the effective
//! subtype later. This keeps request paths off the disk.

use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, LazyLock, PoisonError, RwLock};

use serde::{Deserialize, Serialize};
use swlsp_indexer::{
    DataIndexer, Indexer, Mutation, ParsedFile, Prepared, PreparingIndexer, Store,
    TransactionalClearer, TransactionalRemover,
};
use swlsp_parser_php::query as phpquery;
use swlsp_syntax::SyntaxNode;
use swlsp_textutil::FoldAsciiMatcher;

use crate::model::short_class;
use crate::util::{qualify, trim_backslash};
use swlsp_uriutil::filepath;

pub const SOURCE_INDEX_ID: &str = "shopware.entity_schema.sources";

static SOURCE_CANDIDATE_MATCHER: LazyLock<FoldAsciiMatcher> = LazyLock::new(|| {
    FoldAsciiMatcher::new(&[
        "entitydefinition",
        "entityextension",
        "entity_name",
        "definefields",
        "getentityname",
        "getdefinitionclass",
        "extendfields",
        "modifyfields",
        "extendprotections",
        "defineprotections",
        "collect",
    ])
});

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SourceDocument {
    pub path: String,
    pub source: String,
    pub classes: Vec<String>,
}

pub struct SourceIndex {
    documents: DataIndexer<SourceDocument>,
    paths: Arc<RwLock<HashSet<String>>>,
}

struct PreparedSource(Option<SourceDocument>);

impl SourceIndex {
    pub fn new(config_dir: impl AsRef<Path>, store: Option<&Store>) -> swlsp_indexer::Result<Self> {
        let documents = DataIndexer::repository(
            config_dir.as_ref().join("shopware_entity_schema.db"),
            SOURCE_INDEX_ID,
            store,
        )?;
        let paths = documents
            .get_all_file_paths()
            .unwrap_or_default()
            .into_iter()
            .collect();
        Ok(SourceIndex {
            documents,
            paths: Arc::new(RwLock::new(paths)),
        })
    }

    fn has_path(&self, path: &str) -> bool {
        self.paths
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(path)
    }

    fn publish_paths(
        &self,
        mutation: Option<&Mutation>,
        update: impl FnOnce(&mut HashSet<String>) + Send + 'static,
    ) -> swlsp_indexer::Result<()> {
        let paths = self.paths.clone();
        let publish = move || update(&mut paths.write().unwrap_or_else(PoisonError::into_inner));
        match mutation {
            None => {
                publish();
                Ok(())
            }
            Some(mutation) => mutation.after_commit(publish),
        }
    }

    fn prepare_document(&self, file: &ParsedFile) -> Option<SourceDocument> {
        if file.extension() != ".php" {
            return None;
        }
        let source = file.source();
        if !SOURCE_CANDIDATE_MATCHER.contains_str(source) {
            return None;
        }
        let root = file.syntax_tree()?.root();
        let namespace = trim_backslash(&phpquery::namespace(&root)).to_owned();
        let classes: Vec<String> = phpquery::classes(&root)
            .iter()
            .filter(|class| class_based_source_candidate(class, source))
            .map(phpquery::class_name)
            .filter(|name| !name.is_empty())
            .map(|name| qualify(&namespace, &name))
            .collect();
        if classes.is_empty() {
            return None;
        }
        Some(SourceDocument {
            path: file.path().to_owned(),
            source: source.to_owned(),
            classes,
        })
    }

    /// The captured source of `path`, when it holds a DAL candidate.
    pub fn source(&self, path: &str) -> swlsp_indexer::Result<Option<String>> {
        if path.is_empty() {
            return Ok(None);
        }
        let path = filepath::clean(path);
        let documents = self.documents.get_values(&path)?;
        Ok(documents
            .into_iter()
            .find(|document| filepath::clean(&document.path) == path)
            .map(|document| document.source))
    }
}

pub(crate) fn class_based_source_candidate(class: &SyntaxNode, source: &str) -> bool {
    for parent in phpquery::class_extends(class) {
        if matches!(
            short_class(&parent),
            "EntityDefinition"
                | "MappingEntityDefinition"
                | "EntityTranslationDefinition"
                | "EntityExtension"
                | "BulkEntityExtension"
        ) {
            return true;
        }
    }
    let range = class.text_range();
    if source
        .get(usize::from(range.start())..usize::from(range.end()))
        .is_some_and(|text| text.contains("ENTITY_NAME"))
    {
        return true;
    }
    phpquery::methods(class).iter().any(|method| {
        matches!(
            phpquery::method_name(method).as_str(),
            "defineFields"
                | "getEntityName"
                | "getDefinitionClass"
                | "extendFields"
                | "modifyFields"
                | "extendProtections"
                | "defineProtections"
                | "collect"
        )
    })
}

impl Indexer for SourceIndex {
    fn id(&self) -> &str {
        SOURCE_INDEX_ID
    }

    fn index(&self, file: &ParsedFile) -> swlsp_indexer::Result<()> {
        let prepared = self.prepare(file)?;
        self.index_prepared(file, prepared.as_ref())
    }

    fn removed_files(&self, paths: &[String]) -> swlsp_indexer::Result<()> {
        self.documents.batch_delete_by_file_paths(paths)?;
        let removed = paths.to_vec();
        self.publish_paths(None, move |set| {
            for path in &removed {
                set.remove(path);
            }
        })
    }

    fn close(&self) -> swlsp_indexer::Result<()> {
        self.documents.close()
    }

    fn clear(&self) -> swlsp_indexer::Result<()> {
        self.documents.clear()?;
        self.publish_paths(None, HashSet::clear)
    }

    fn as_preparing(&self) -> Option<&dyn PreparingIndexer> {
        Some(self)
    }

    fn as_transactional_remover(&self) -> Option<&dyn TransactionalRemover> {
        Some(self)
    }

    fn as_transactional_clearer(&self) -> Option<&dyn TransactionalClearer> {
        Some(self)
    }
}

impl PreparingIndexer for SourceIndex {
    fn prepare(&self, file: &ParsedFile) -> swlsp_indexer::Result<Option<Prepared>> {
        if file.extension() != ".php" {
            return Ok(None);
        }
        let document = self.prepare_document(file);
        if document.is_none() && !self.has_path(file.path()) {
            return Ok(None);
        }
        Ok(Some(Box::new(PreparedSource(document))))
    }

    fn index_prepared(
        &self,
        file: &ParsedFile,
        prepared: Option<&Prepared>,
    ) -> swlsp_indexer::Result<()> {
        let Some(prepared) = prepared.and_then(|value| value.downcast_ref::<PreparedSource>())
        else {
            return Ok(());
        };
        let document = prepared.0.as_ref();
        let present = document.is_some();
        let path = file.path();
        // Saving an empty set clears records of a file that stopped being a
        // candidate.
        self.documents.batch_save_items_in(
            file.mutation(),
            [(path, document.into_iter().map(|document| (path, document)))],
        )?;
        let owned = path.to_owned();
        self.publish_paths(file.mutation(), move |set| {
            if present {
                set.insert(owned);
            } else {
                set.remove(&owned);
            }
        })
    }
}

impl TransactionalRemover for SourceIndex {
    fn removed_files_in(&self, paths: &[String], mutation: &Mutation) -> swlsp_indexer::Result<()> {
        self.documents
            .batch_delete_by_file_paths_in(Some(mutation), paths)?;
        let removed = paths.to_vec();
        self.publish_paths(Some(mutation), move |set| {
            for path in &removed {
                set.remove(path);
            }
        })
    }
}

impl TransactionalClearer for SourceIndex {
    fn clear_in(&self, mutation: &Mutation) -> swlsp_indexer::Result<()> {
        self.documents.clear_in(Some(mutation))?;
        self.publish_paths(Some(mutation), HashSet::clear)
    }
}

/// Advanced by every committed change to the indexed entity sources.
impl swlsp_indexer::Revisioned for SourceIndex {
    fn revision(&self) -> u64 {
        self.documents.revision()
    }
}
