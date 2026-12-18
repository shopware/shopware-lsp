//! Feeds generated container and route metadata through the workspace
//! scanner, including transactional publication and deletion. Only selected
//! cache files are admitted; cache pools and generated container classes
//! remain excluded.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use swlsp_indexer::{
    DataIndexer, Indexer, Mutation, ParsedFile, Prepared, PreparingIndexer, Result, Store,
    SupplementalPathIndexer, SupplementalSyntaxIndexer, TransactionalClearer, TransactionalRemover,
};

use crate::compiled_route_catalog::{
    CompiledRouteCatalog, is_compiled_route_file_name, parse_compiled_routes_tree,
};
use crate::container_catalog::{ContainerCatalog, is_compiled_container_file_name};
use crate::model::{ContainerTwigComponent, ContainerTwigGlobal, Parameter, Route, Service};
use crate::twig_components::parse_xml_twig_components_tree;
use crate::twig_globals::parse_xml_twig_globals_tree;
use crate::util::{base_name, clean_path, dir_path, join_path};
use crate::xml_services::parse_xml_services_tree;

/// One persisted compiled catalog file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CompiledCatalogRecord {
    pub path: String,
    pub modified: i64,
    pub services: Vec<Service>,
    pub parameters: Vec<Parameter>,
    pub globals: Vec<ContainerTwigGlobal>,
    pub components: Vec<ContainerTwigComponent>,
    pub routes: Vec<Route>,
}

enum Target {
    Container(Arc<ContainerCatalog>),
    Routes(Arc<CompiledRouteCatalog>),
}

#[derive(Default)]
struct CatalogState {
    /// Persisted compiled catalog paths -> modification timestamp (ns).
    /// Only the single winning catalog is loaded into `target`.
    entries: HashMap<String, i64>,
    /// Path currently published into `target`, if any.
    active: Option<String>,
}

struct Shared {
    target: Target,
    repository: DataIndexer<CompiledCatalogRecord>,
    state: Mutex<CatalogState>,
}

pub struct CompiledCatalogIndex {
    /// `<root>/var` and `<root>/app`, cleaned.
    bases: [String; 2],
    /// `<root>/var/cache` and `<root>/app/cache`, cleaned. Precomputed: the
    /// scanner asks about every workspace path that no language claims.
    caches: [String; 2],
    id: String,
    shared: Arc<Shared>,
}

impl CompiledCatalogIndex {
    /// The compiled container index publishing into `catalog`.
    pub fn new_container(
        root: &str,
        cache: impl AsRef<Path>,
        catalog: Arc<ContainerCatalog>,
        store: Option<&Store>,
    ) -> Result<Self> {
        Self::new(
            root,
            cache,
            "symfony.compiled_container",
            Target::Container(catalog),
            store,
        )
    }

    /// The compiled route index publishing into `catalog`.
    pub fn new_routes(
        root: &str,
        cache: impl AsRef<Path>,
        catalog: Arc<CompiledRouteCatalog>,
        store: Option<&Store>,
    ) -> Result<Self> {
        Self::new(
            root,
            cache,
            "symfony.compiled_routes",
            Target::Routes(catalog),
            store,
        )
    }

    fn new(
        root: &str,
        cache: impl AsRef<Path>,
        id: &str,
        target: Target,
        store: Option<&Store>,
    ) -> Result<Self> {
        let repository: DataIndexer<CompiledCatalogRecord> =
            DataIndexer::repository(cache.as_ref().join("compiled.db"), id, store)?;
        let is_routes = matches!(target, Target::Routes(_));
        let mut entries = HashMap::new();
        let mut best: Option<CompiledCatalogRecord> = None;
        if let Err(error) = repository.visit_all_values(|record| {
            entries.insert(record.path.clone(), record.modified);
            let better = match &best {
                None => true,
                Some(current) => compare_candidates(
                    is_routes,
                    &record.path,
                    record.modified,
                    &current.path,
                    current.modified,
                )
                .is_lt(),
            };
            if better {
                best = Some(record);
            }
            Ok(())
        }) {
            let _ = repository.close();
            return Err(error);
        }
        let active = best.as_ref().map(|record| record.path.clone());
        let shared = Arc::new(Shared {
            target,
            repository,
            state: Mutex::new(CatalogState { entries, active }),
        });
        shared.publish_record(best.unwrap_or_default());
        Ok(Self {
            bases: ["var", "app"].map(|parent| join_path(&[root, parent])),
            caches: ["var", "app"].map(|parent| join_path(&[root, parent, "cache"])),
            id: id.to_owned(),
            shared,
        })
    }

    fn is_container(&self) -> bool {
        matches!(self.shared.target, Target::Container(_))
    }

    fn is_cache(&self, path: &str) -> bool {
        self.caches.iter().any(|cache| cache == path)
    }

    /// `var`, `app`, their `cache` directories and the directories directly
    /// below those caches.
    fn should_enter(&self, path: &str) -> bool {
        let path = clean_cow(path);
        self.bases.iter().any(|base| *base == path)
            || self.is_cache(&path)
            || self.is_cache(&dir_path(&path))
    }

    /// Compiled catalogs live in a directory directly below a cache
    /// (`var/cache/<env>/<file>`).
    fn should_index(&self, path: &str) -> bool {
        let path = clean_cow(path);
        let Some(directory) = parent(&path) else {
            return false;
        };
        if !parent(directory).is_some_and(|cache| self.is_cache(cache)) {
            return false;
        }
        let path = path.as_ref();
        if self.is_container() {
            return is_compiled_container_file_name(base_name(path));
        }
        is_compiled_route_file_name(base_name(path))
    }

    fn prepare_record(&self, file: &ParsedFile) -> Option<CompiledCatalogRecord> {
        let path = file.path();
        if !self.should_index(path) {
            return None;
        }
        let mut record = CompiledCatalogRecord {
            path: path.to_owned(),
            ..CompiledCatalogRecord::default()
        };
        if let Ok(metadata) = std::fs::metadata(path)
            && let Ok(modified) = metadata.modified()
        {
            record.modified = match modified.duration_since(std::time::UNIX_EPOCH) {
                Ok(duration) => duration.as_nanos() as i64,
                Err(error) => -(error.duration().as_nanos() as i64),
            };
        }
        if !self.is_container() {
            record.routes = parse_compiled_routes_tree(path, file.syntax_tree());
            return Some(record);
        }
        let tree = file.syntax_tree()?;
        let (services, parameters) = parse_xml_services_tree(path, Some(tree), file.line_index());
        record.services = services;
        record.parameters = parameters;
        record.globals = parse_xml_twig_globals_tree(path, Some(tree));
        record.components = parse_xml_twig_components_tree(path, Some(tree));
        Some(record)
    }

    fn after(
        &self,
        mutation: Option<&Mutation>,
        update: impl FnOnce(&Shared, &mut CatalogState) + Send + 'static,
    ) -> Result<()> {
        let shared = self.shared.clone();
        let publish = move || {
            let mut state = shared.state.lock().unwrap_or_else(PoisonError::into_inner);
            update(&shared, &mut state);
        };
        match mutation {
            Some(mutation) => mutation.after_commit(publish),
            None => {
                publish();
                Ok(())
            }
        }
    }
}

fn compare_candidates(
    is_routes: bool,
    a_path: &str,
    a_modified: i64,
    b_path: &str,
    b_modified: i64,
) -> std::cmp::Ordering {
    let dev = |path: &str| base_name(&dir_path(path)).starts_with("dev");
    if !is_routes {
        // A development container, then the newest one: a project may only
        // have compiled its test or static-analysis kernel.
        dev(b_path)
            .cmp(&dev(a_path))
            .then_with(|| b_modified.cmp(&a_modified))
            .then_with(|| a_path.cmp(b_path))
    } else {
        let modern = |path: &str| base_name(path) == "url_generating_routes.php";
        dev(b_path)
            .cmp(&dev(a_path))
            .then_with(|| modern(b_path).cmp(&modern(a_path)))
            .then_with(|| b_modified.cmp(&a_modified))
            .then_with(|| a_path.cmp(b_path))
    }
}

impl Shared {
    fn best_path(&self, entries: &HashMap<String, i64>) -> Option<String> {
        let is_routes = matches!(self.target, Target::Routes(_));
        let mut best: Option<(&str, i64)> = None;
        for (path, &modified) in entries {
            let better = match best {
                None => true,
                Some((best_path, best_modified)) => {
                    compare_candidates(is_routes, path, modified, best_path, best_modified).is_lt()
                }
            };
            if better {
                best = Some((path.as_str(), modified));
            }
        }
        best.map(|(path, _)| path.to_owned())
    }

    fn publish_winner(&self, state: &mut CatalogState, winner: Option<String>) {
        let Some(winner_path) = winner else {
            state.active = None;
            self.publish_record(CompiledCatalogRecord::default());
            return;
        };
        match self.repository.load_values_by_path(&winner_path) {
            Ok(mut records) => match records.pop() {
                Some(record) => {
                    state.active = Some(record.path.clone());
                    self.publish_record(record);
                }
                None => {
                    state.active = None;
                    self.publish_record(CompiledCatalogRecord::default());
                }
            },
            Err(error) => {
                log::warn!("failed to load compiled catalog {winner_path}: {error}");
            }
        }
    }

    fn publish_record(&self, record: CompiledCatalogRecord) {
        match &self.target {
            Target::Routes(catalog) => catalog.publish(&record.path, record.routes),
            Target::Container(catalog) => {
                let mut state = catalog.write();
                state.container_path = record.path;
                state.container_exists = !state.container_path.is_empty();
                state.services = record
                    .services
                    .into_iter()
                    .map(|service| (service.id.clone(), service))
                    .collect();
                state.parameters = record
                    .parameters
                    .into_iter()
                    .map(|parameter| (parameter.name.clone(), parameter))
                    .collect();
                state.twig_globals = record.globals;
                state.twig_components = record.components;
                state.revision += 1;
            }
        }
    }
}

impl Indexer for CompiledCatalogIndex {
    fn id(&self) -> &str {
        &self.id
    }

    fn index(&self, file: &ParsedFile) -> Result<()> {
        let prepared = self.prepare(file)?;
        self.index_prepared(file, prepared.as_ref())
    }

    fn removed_files(&self, paths: &[String]) -> Result<()> {
        self.remove(paths, None)
    }

    fn close(&self) -> Result<()> {
        self.shared.repository.close()
    }

    fn clear(&self) -> Result<()> {
        self.clear_records(None)
    }

    fn as_preparing(&self) -> Option<&dyn PreparingIndexer> {
        Some(self)
    }

    fn as_supplemental_path(&self) -> Option<&dyn SupplementalPathIndexer> {
        Some(self)
    }

    fn as_supplemental_syntax(&self) -> Option<&dyn SupplementalSyntaxIndexer> {
        Some(self)
    }

    fn as_transactional_remover(&self) -> Option<&dyn TransactionalRemover> {
        Some(self)
    }

    fn as_transactional_clearer(&self) -> Option<&dyn TransactionalClearer> {
        Some(self)
    }
}

impl CompiledCatalogIndex {
    fn remove(&self, paths: &[String], mutation: Option<&Mutation>) -> Result<()> {
        self.shared
            .repository
            .batch_delete_by_file_paths_in(mutation, paths)?;
        let paths = paths.to_vec();
        self.after(mutation, move |shared, state| {
            for path in &paths {
                state.entries.remove(path);
            }
            let winner = shared.best_path(&state.entries);
            if winner != state.active {
                shared.publish_winner(state, winner);
            }
        })
    }

    fn clear_records(&self, mutation: Option<&Mutation>) -> Result<()> {
        self.shared.repository.clear_in(mutation)?;
        self.after(mutation, |shared, state| {
            state.entries.clear();
            shared.publish_winner(state, None);
        })
    }
}

impl PreparingIndexer for CompiledCatalogIndex {
    fn prepare(&self, file: &ParsedFile) -> Result<Option<Prepared>> {
        Ok(self
            .prepare_record(file)
            .map(|record| Box::new(record) as Prepared))
    }

    fn index_prepared(&self, file: &ParsedFile, prepared: Option<&Prepared>) -> Result<()> {
        let Some(record) = prepared.and_then(|value| value.downcast_ref::<CompiledCatalogRecord>())
        else {
            return Ok(());
        };
        let path = file.path().to_owned();
        self.shared.repository.batch_save_items_in(
            file.mutation(),
            [(path.as_str(), [(path.as_str(), record)])],
        )?;
        let modified = record.modified;
        self.after(file.mutation(), move |shared, state| {
            state.entries.insert(path.clone(), modified);
            let winner = shared.best_path(&state.entries);
            if winner.as_deref() == Some(path.as_str()) || winner != state.active {
                shared.publish_winner(state, winner);
            }
        })
    }
}

impl SupplementalPathIndexer for CompiledCatalogIndex {
    fn should_enter_directory(&self, path: &str) -> bool {
        self.should_enter(path)
    }

    fn should_index_path(&self, path: &str) -> bool {
        self.should_index(path)
    }
}

impl SupplementalSyntaxIndexer for CompiledCatalogIndex {
    fn should_preparse_path(&self, path: &str) -> bool {
        self.should_index(path)
    }
}

impl TransactionalRemover for CompiledCatalogIndex {
    fn removed_files_in(&self, paths: &[String], mutation: &Mutation) -> Result<()> {
        self.remove(paths, Some(mutation))
    }
}

impl TransactionalClearer for CompiledCatalogIndex {
    fn clear_in(&self, mutation: &Mutation) -> Result<()> {
        self.clear_records(Some(mutation))
    }
}

/// `path` cleaned, borrowed when already clean (scanner paths are).
fn clean_cow(path: &str) -> Cow<'_, str> {
    let clean = path.starts_with('/')
        && (path.len() == 1 || !path.ends_with('/'))
        && !path
            .split('/')
            .skip(1)
            .any(|part| part.is_empty() || part == "." || part == "..");
    if clean || path == "/" {
        Cow::Borrowed(path)
    } else {
        Cow::Owned(clean_path(path))
    }
}

/// The parent of a clean absolute path, without allocating.
fn parent(path: &str) -> Option<&str> {
    match path.rfind('/') {
        Some(0) if path.len() > 1 => Some("/"),
        Some(0) | None => None,
        Some(index) => Some(&path[..index]),
    }
}
