//! Package-local syntax targets, independent of the installed runtime stubs.
use std::path::Path;

use swlsp_indexer::{
    DataIndexer, Indexer, Mutation, ParsedFile, Prepared, PreparingIndexer, Result, Store,
    TransactionalClearer, TransactionalRemover,
};
use swlsp_php_project::Version;

type Level = Option<(i64, i64)>;

/// Every manifest establishes a package boundary, even without a known minimum.
pub struct LanguageLevels {
    levels: DataIndexer<Level>,
    resolve: fn(&[u8]) -> Option<Version>,
}

impl LanguageLevels {
    pub fn new(store: &Store, resolve: fn(&[u8]) -> Option<Version>) -> Result<Self> {
        Ok(Self {
            levels: DataIndexer::in_store(store, "php.language_levels")?,
            resolve,
        })
    }

    pub fn minimum_for(&self, file: &Path) -> Result<Option<Version>> {
        // The sorted directory list is shared by all documents. Only query
        // values for a real package, never cache a miss per source directory.
        let packages = self.levels.get_all_keys_view()?;
        for directory in file.ancestors().skip(1) {
            let Some(key) = directory.to_str() else {
                continue;
            };
            if packages
                .binary_search_by(|root| root.as_str().cmp(key))
                .is_ok()
                && let Some(level) = self.levels.get_values_view(key)?.first()
            {
                return Ok(level.map(|(major, minor)| Version::new(major, minor, 0)));
            }
        }
        Ok(None)
    }
}

impl PreparingIndexer for LanguageLevels {
    fn prepare(&self, file: &ParsedFile) -> Result<Option<Prepared>> {
        if file.extension() != ".json" || !Path::new(file.path()).ends_with("composer.json") {
            return Ok(None);
        }
        let level = (self.resolve)(file.content()).map(|v| (v.major, v.minor));
        Ok(Some(Box::new(level)))
    }

    fn index_prepared(&self, file: &ParsedFile, prepared: Option<&Prepared>) -> Result<()> {
        let Some(level) = prepared.and_then(|value| value.downcast_ref::<Level>()) else {
            return Ok(());
        };
        let Some(directory) = Path::new(file.path()).parent().and_then(Path::to_str) else {
            return Ok(());
        };
        self.levels
            .batch_save_items_in(file.mutation(), [(file.path(), [(directory, level)])])
    }
}

impl Indexer for LanguageLevels {
    fn id(&self) -> &str {
        "php.language_levels"
    }

    fn index(&self, file: &ParsedFile) -> Result<()> {
        self.index_prepared(file, self.prepare(file)?.as_ref())
    }

    fn removed_files(&self, paths: &[String]) -> Result<()> {
        self.levels.batch_delete_by_file_paths(paths)
    }

    fn clear(&self) -> Result<()> {
        self.levels.clear()
    }

    fn close(&self) -> Result<()> {
        self.levels.close()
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

impl TransactionalRemover for LanguageLevels {
    fn removed_files_in(&self, paths: &[String], mutation: &Mutation) -> Result<()> {
        self.levels
            .batch_delete_by_file_paths_in(Some(mutation), paths)
    }
}

impl TransactionalClearer for LanguageLevels {
    fn clear_in(&self, mutation: &Mutation) -> Result<()> {
        self.levels.clear_in(Some(mutation))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_manifest_survives_restart_and_tracks_changes_and_removal() {
        let cache = tempfile::tempdir().unwrap();
        let path = cache.path().join("indexes.db");
        let open = || {
            let store = Store::open(&path).unwrap();
            let index = LanguageLevels::new(&store, |bytes| {
                swlsp_php_project::parse_version_constraint(std::str::from_utf8(bytes).ok()?)
            })
            .unwrap();
            (store, index)
        };
        let (store, index) = open();
        let file = Path::new("/app/package/src/Example.php");
        let manifest = "/app/package/composer.json";
        index
            .index(&ParsedFile::from_source("/app/composer.json", "8.4"))
            .unwrap();
        assert_eq!(
            index.minimum_for(file).unwrap(),
            Some(Version::new(8, 4, 0))
        );
        index
            .index(&ParsedFile::from_source(manifest, "8.1"))
            .unwrap();
        assert_eq!(
            index.minimum_for(file).unwrap(),
            Some(Version::new(8, 1, 0))
        );
        index.close().unwrap();
        store.close().unwrap();
        let (store, index) = open();
        assert_eq!(
            index.minimum_for(file).unwrap(),
            Some(Version::new(8, 1, 0))
        );
        index
            .index(&ParsedFile::from_source(manifest, "{}"))
            .unwrap();
        assert_eq!(index.minimum_for(file).unwrap(), None);
        index.removed_files(&[manifest.to_owned()]).unwrap();
        assert_eq!(
            index.minimum_for(file).unwrap(),
            Some(Version::new(8, 4, 0))
        );
        index.close().unwrap();
        store.close().unwrap();
    }
}
