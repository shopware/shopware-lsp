use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, PoisonError, RwLock};

use serde::{Deserialize, Serialize};
use swlsp_store::{
    DataIndexer, Indexer, Mutation, ParsedFile, Prepared, PreparingIndexer, Result, Store,
    TransactionalClearer, TransactionalRemover,
};
use swlsp_textutil::{eq_ignore_case, lowercase};
use swlsp_uriutil::filepath;

use crate::option::ConfigOption;
use crate::options::Options;
use crate::parser::{Definition, ROOT, Root, definition_in_php, may_declare_options, roots_in_php};

/// What one file declares.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub file: String,
    pub roots: Vec<Root>,
    #[serde(default)]
    pub definition: Option<Definition>,
}

const GLOB_OPTIONS: glob::MatchOptions = glob::MatchOptions {
    case_sensitive: true,
    require_literal_separator: true,
    require_literal_leading_dot: false,
};

/// Adds what `definition` in `file` declares for the root `name`.
fn merge(options: &mut Vec<ConfigOption>, definition: &Definition, name: &str, file: &str) {
    let file: Arc<str> = file.into();
    let mut known: HashMap<Vec<String>, usize> = options
        .iter()
        .enumerate()
        .map(|(index, option)| (option.path.clone(), index))
        .collect();
    for option in definition.options.iter() {
        let mut option = option.clone();
        if let Some(root) = option.path.first_mut() {
            name.clone_into(root);
        }
        if let Some(deprecation) = &mut option.deprecation {
            deprecation.message = deprecation.message.replace(ROOT, name);
        }
        if let Some(&index) = known.get(&option.path) {
            let known = &mut options[index];
            known.open |= option.open;
            known.extra_keys.append(&mut option.extra_keys);
            continue;
        }
        option.file = Some(file.clone());
        known.insert(option.path.clone(), options.len());
        options.push(option);
    }
}

type PathSet = Arc<RwLock<HashSet<String>>>;

pub struct Index {
    records: DataIndexer<Record>,
    paths: PathSet,
}

impl Index {
    pub fn new(config_dir: impl AsRef<Path>, store: Option<&Store>) -> Result<Self> {
        let records = DataIndexer::repository(
            config_dir.as_ref().join("symfony_config.db"),
            "symfony.configuration.roots",
            store,
        )?;
        let paths = match records.get_all_file_paths() {
            Ok(paths) => paths,
            Err(error) => {
                let _ = records.close();
                return Err(error);
            }
        };
        Ok(Self {
            records,
            paths: Arc::new(RwLock::new(paths.into_iter().collect())),
        })
    }

    /// Roots named `name` (case-insensitive), sorted by file and start.
    pub fn roots(&self, name: &str) -> Result<Vec<Root>> {
        if name.is_empty() {
            return Ok(Vec::new());
        }
        let records = self.records.get_all_values_view()?;
        let mut result: Vec<Root> = records
            .iter()
            .flat_map(|record| &record.roots)
            .filter(|root| eq_ignore_case(&root.name, name))
            .cloned()
            .collect();
        result.sort_by(|left, right| {
            left.file
                .cmp(&right.file)
                .then(left.range.start().cmp(&right.range.start()))
        });
        Ok(result)
    }

    /// Every root name (the last spelling wins per case-folded name), sorted
    /// case-insensitively.
    pub fn names(&self) -> Result<Vec<String>> {
        let records = self.records.get_all_values_view()?;
        let mut seen: BTreeMap<String, String> = BTreeMap::new();
        for root in records.iter().flat_map(|record| &record.roots) {
            if !root.name.is_empty() {
                seen.insert(lowercase(&root.name), root.name.clone());
            }
        }
        Ok(seen.into_values().collect())
    }

    /// The options of the bundles that declare the root `name`.
    pub fn options(&self, name: &str) -> Result<Options> {
        let mut roots = self.roots(name)?;
        for root in &mut roots {
            if !root.imports.is_empty() {
                self.add_imported_options(root)?;
            }
        }
        Ok(Options::new(roots))
    }

    /// Merges the options of the files that `root` imports into its own.
    fn add_imported_options(&self, root: &mut Root) -> Result<()> {
        let records = self.records.get_all_values_view()?;
        let mut options = root.options.to_vec();
        let mut seen = HashSet::new();
        let mut pending = root.imports.clone();
        while let Some(import) = pending.pop() {
            if !seen.insert(import.clone()) {
                continue;
            }
            let pattern = import
                .contains(['*', '?', '['])
                .then(|| glob::Pattern::new(&import).ok())
                .flatten();
            let mut found = false;
            for record in records.iter() {
                let imported = match &pattern {
                    Some(pattern) => pattern.matches_with(&record.file, GLOB_OPTIONS),
                    None => filepath::same_path(&record.file, &import),
                };
                let Some(definition) = record.definition.as_ref().filter(|_| imported) else {
                    continue;
                };
                found = true;
                pending.extend(definition.imports.iter().cloned());
                merge(&mut options, definition, &root.name, &record.file);
            }
            if !found && let Some(root) = options.first_mut() {
                // Nobody knows what the file would add.
                root.open = true;
            }
        }
        options.sort_by(|left, right| left.path.cmp(&right.path));
        root.options = options.into();
        Ok(())
    }

    fn has_path(&self, path: &str) -> bool {
        self.paths
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(path)
    }

    fn publish(
        &self,
        mutation: Option<&Mutation>,
        update: impl FnOnce(&mut HashSet<String>) + Send + 'static,
    ) -> Result<()> {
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

    fn remove_paths(&self, paths: &[String], mutation: Option<&Mutation>) -> Result<()> {
        let paths = paths.to_vec();
        self.publish(mutation, move |set| {
            for path in &paths {
                set.remove(path);
            }
        })
    }
}

struct PreparedRecord(Option<Record>);

impl Index {
    fn extract(&self, file: &ParsedFile) -> Option<PreparedRecord> {
        if file.extension() != ".php" {
            return None;
        }
        let path = file.path();
        let source = file.source();
        let declares = may_declare_options(source);
        if !declares && !self.has_path(path) {
            return None;
        }
        let (roots, definition) = file
            .syntax_tree()
            .filter(|_| declares)
            .map(|tree| {
                let root = tree.root();
                (roots_in_php(path, &root), definition_in_php(path, &root))
            })
            .unwrap_or_default();
        let record = (!roots.is_empty() || definition.is_some()).then(|| Record {
            file: path.to_owned(),
            roots,
            definition,
        });
        Some(PreparedRecord(record))
    }

    fn persist(&self, file: &ParsedFile, prepared: &PreparedRecord) -> Result<()> {
        let path = file.path();
        let present = prepared.0.is_some();
        self.records.batch_save_items_in(
            file.mutation(),
            [(
                path,
                prepared.0.iter().map(|record| ("configuration", record)),
            )],
        )?;
        let path = path.to_owned();
        self.publish(file.mutation(), move |set| {
            if present {
                set.insert(path);
            } else {
                set.remove(&path);
            }
        })
    }
}

impl Indexer for Index {
    fn id(&self) -> &str {
        "symfony.configuration"
    }

    fn index(&self, file: &ParsedFile) -> Result<()> {
        let Some(prepared) = self.extract(file) else {
            return Ok(());
        };
        self.persist(file, &prepared)
    }

    fn removed_files(&self, paths: &[String]) -> Result<()> {
        self.records.batch_delete_by_file_paths(paths)?;
        self.remove_paths(paths, None)
    }

    fn close(&self) -> Result<()> {
        self.records.close()
    }

    fn clear(&self) -> Result<()> {
        self.records.clear()?;
        self.publish(None, HashSet::clear)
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

impl PreparingIndexer for Index {
    fn prepare(&self, file: &ParsedFile) -> Result<Option<Prepared>> {
        Ok(self
            .extract(file)
            .map(|prepared| Box::new(prepared) as Prepared))
    }

    fn index_prepared(&self, file: &ParsedFile, prepared: Option<&Prepared>) -> Result<()> {
        let Some(prepared) = prepared.and_then(|value| value.downcast_ref::<PreparedRecord>())
        else {
            return Ok(());
        };
        self.persist(file, prepared)
    }
}

impl TransactionalRemover for Index {
    fn removed_files_in(&self, paths: &[String], mutation: &Mutation) -> Result<()> {
        self.records
            .batch_delete_by_file_paths_in(Some(mutation), paths)?;
        self.remove_paths(paths, Some(mutation))
    }
}

impl TransactionalClearer for Index {
    fn clear_in(&self, mutation: &Mutation) -> Result<()> {
        self.records.clear_in(Some(mutation))?;
        self.publish(Some(mutation), HashSet::clear)
    }
}

impl swlsp_store::Revisioned for Index {
    fn revision(&self) -> u64 {
        self.records.revision()
    }
}
