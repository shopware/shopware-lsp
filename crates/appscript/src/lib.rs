//! Shopware app-script hooks and facade availability.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use swlsp_indexer::{
    DataIndexer, Error, Indexer, Mutation, ParsedFile, Prepared, PreparingIndexer, Result, Store,
    TransactionalClearer, TransactionalRemover,
};
mod extract;
mod registrations;
mod resolve;
use extract::extract_scripts;
pub use resolve::{script_hook_name, script_path, valid_script_relative};

/// A script hook class (`*Hook`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hook {
    pub name: String,
    pub class: String,
    pub parent: String,
    pub file: String,
    pub line: u32,
    pub service_factories: Vec<String>,
    /// Function hook classes selected by a block in an interface hook.
    pub functions: Vec<String>,
    pub function_name: String,
}

/// A script facade factory (`*HookFactory` / `*FacadeFactory`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Facade {
    pub name: String,
    pub class: String,
    pub file: String,
    pub line: u32,
    pub parent: String,
    /// Concrete class when factory() unconditionally constructs the facade.
    pub implementation: String,
    /// Available to every hook (the ACL facade).
    pub default: bool,
}

/// Indexes script hooks and facades from PHP classes.
pub struct Index {
    hooks: DataIndexer<Hook>,
    facades: DataIndexer<Facade>,
    registrations: DataIndexer<Vec<String>>,
}

/// The facades available to one hook, keyed by facade name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HookServices {
    /// Absent if there is no single matching hook class.
    pub hook: Option<Hook>,
    pub services: BTreeMap<String, Facade>,
    /// `false` for unknown hooks so diagnostics can avoid false positives.
    pub found: bool,
}

impl Index {
    pub fn new(config_dir: impl AsRef<Path>, store: Option<&Store>) -> Result<Self> {
        let dir = config_dir.as_ref();
        let hooks = DataIndexer::repository(
            dir.join("app_script_hooks.db"),
            "shopware.app_script.hooks",
            store,
        )?;
        let facades = match DataIndexer::repository(
            dir.join("app_script_facades.db"),
            "shopware.app_script.facades",
            store,
        ) {
            Ok(facades) => facades,
            Err(error) => {
                let _ = hooks.close();
                return Err(error);
            }
        };
        let registrations = match DataIndexer::repository(
            dir.join("app_script_registrations.db"),
            "shopware.app_script.registrations",
            store,
        ) {
            Ok(registrations) => registrations,
            Err(error) => {
                let _ = hooks.close();
                let _ = facades.close();
                return Err(error);
            }
        };
        Ok(Self {
            hooks,
            facades,
            registrations,
        })
    }

    pub fn hooks(&self) -> Result<Arc<[Hook]>> {
        self.hooks.get_all_values_view()
    }

    pub fn facades(&self) -> Result<Arc<[Facade]>> {
        self.facades.get_all_values_view()
    }

    /// Stores extracted hooks and facades.
    fn persist(&self, file: &ParsedFile, prepared: &PreparedScripts) -> Result<()> {
        let Some(extracted) = &prepared.0 else {
            return Ok(());
        };
        let path = file.path();
        let hooks = extracted
            .hooks
            .iter()
            .map(|(key, hook)| (key.as_str(), hook));
        self.hooks
            .batch_save_items_in(file.mutation(), [(path, hooks)])?;
        let facades = extracted
            .facades
            .iter()
            .map(|(key, facade)| (key.as_str(), facade));
        self.facades
            .batch_save_items_in(file.mutation(), [(path, facades)])?;
        self.registrations.batch_save_items_in(
            file.mutation(),
            [(
                path,
                extracted
                    .registrations
                    .iter()
                    .map(|(key, hooks)| (key.as_str(), hooks)),
            )],
        )
    }
}

/// Hooks and facades extracted from one file; `None` leaves the file alone.
struct PreparedScripts(Option<ExtractedScripts>);

#[derive(Default)]
struct ExtractedScripts {
    hooks: Vec<(String, Hook)>,
    facades: Vec<(String, Facade)>,
    registrations: Vec<(String, Vec<String>)>,
}

impl Indexer for Index {
    fn id(&self) -> &str {
        "shopware.app_script"
    }

    fn index(&self, file: &ParsedFile) -> Result<()> {
        self.persist(file, &extract_scripts(file))
    }

    fn removed_files(&self, paths: &[String]) -> Result<()> {
        join([
            self.hooks.batch_delete_by_file_paths(paths),
            self.facades.batch_delete_by_file_paths(paths),
            self.registrations.batch_delete_by_file_paths(paths),
        ])
    }

    fn close(&self) -> Result<()> {
        join([
            self.hooks.close(),
            self.facades.close(),
            self.registrations.close(),
        ])
    }

    fn clear(&self) -> Result<()> {
        join([
            self.hooks.clear(),
            self.facades.clear(),
            self.registrations.clear(),
        ])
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
        Ok(Some(Box::new(extract_scripts(file))))
    }

    fn index_prepared(&self, file: &ParsedFile, prepared: Option<&Prepared>) -> Result<()> {
        match prepared.and_then(|value| value.downcast_ref::<PreparedScripts>()) {
            Some(prepared) => self.persist(file, prepared),
            None => self.index(file),
        }
    }
}

impl TransactionalRemover for Index {
    fn removed_files_in(&self, paths: &[String], mutation: &Mutation) -> Result<()> {
        join([
            self.hooks
                .batch_delete_by_file_paths_in(Some(mutation), paths),
            self.facades
                .batch_delete_by_file_paths_in(Some(mutation), paths),
            self.registrations
                .batch_delete_by_file_paths_in(Some(mutation), paths),
        ])
    }
}

impl TransactionalClearer for Index {
    fn clear_in(&self, mutation: &Mutation) -> Result<()> {
        join([
            self.hooks.clear_in(Some(mutation)),
            self.facades.clear_in(Some(mutation)),
            self.registrations.clear_in(Some(mutation)),
        ])
    }
}

fn join(results: [Result<()>; 3]) -> Result<()> {
    match Error::join(results.into_iter().filter_map(Result::err)) {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// Advanced by every committed change to hooks, facades or script registrations.
impl swlsp_indexer::Revisioned for Index {
    fn revision(&self) -> u64 {
        self.hooks.revision() + self.facades.revision() + self.registrations.revision()
    }
}

#[cfg(test)]
mod tests;
