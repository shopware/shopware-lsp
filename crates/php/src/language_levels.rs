//! Package-local syntax targets, independent of the installed runtime stubs.
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use swlsp_indexer::{
    DataIndexer, Indexer, Mutation, ParsedFile, Prepared, PreparingIndexer, Result, Store,
    TransactionalClearer, TransactionalRemover,
};
use swlsp_php_project::Version;
use swlsp_uriutil::filepath;

type Level = Option<(i64, i64)>;
type Snapshot = Arc<[(String, Level)]>;

/// Called with the package directory whose effective PHP minimum changed.
pub type ChangeCallback = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Default)]
struct Cache {
    snapshot: RwLock<Option<((u64, u64), Snapshot)>>,
    live: RwLock<BTreeMap<String, Level>>,
    live_revision: AtomicU64,
    changed: RwLock<Option<ChangeCallback>>,
}

/// Every manifest establishes a package boundary, even without a known minimum.
pub struct LanguageLevels {
    levels: DataIndexer<Level>,
    resolve: fn(&[u8]) -> Option<Version>,
    cache: Cache,
}

impl LanguageLevels {
    pub fn new(store: &Store, resolve: fn(&[u8]) -> Option<Version>) -> Result<Self> {
        Ok(Self {
            levels: DataIndexer::in_store(store, "php.language_levels")?,
            resolve,
            cache: Cache::default(),
        })
    }

    pub fn is_manifest(path: &str) -> bool {
        filepath::base_name(path) == "composer.json"
    }

    pub fn set_on_change(&self, changed: Option<ChangeCallback>) {
        *self
            .cache
            .changed
            .write()
            .unwrap_or_else(|error| error.into_inner()) = changed;
    }

    /// Applies an unsaved editor buffer for a `composer.json` manifest over
    /// the persisted generation and notifies listeners only when the package's
    /// effective target changes.
    pub fn update_live_document(&self, path: &str, content: &[u8]) {
        if !Self::is_manifest(path) {
            return;
        }
        let directory = filepath::dir(&filepath::clean_cow(path));
        let level = (self.resolve)(content).map(|v| (v.major, v.minor));
        let previous = self.effective_entry(&directory);
        {
            let mut live = self
                .cache
                .live
                .write()
                .unwrap_or_else(|error| error.into_inner());
            live.insert(directory.clone(), level);
            self.cache.live_revision.fetch_add(1, Ordering::AcqRel);
        }
        if previous != Some(level) {
            self.notify(&directory);
        }
    }

    /// Removes the unsaved editor overlay for a closed `composer.json`
    /// manifest so lookups fall back to the indexed disk state.
    pub fn remove_live_document(&self, path: &str) {
        if !Self::is_manifest(path) {
            return;
        }
        let directory = filepath::dir(&filepath::clean_cow(path));
        let removed = {
            let mut live = self
                .cache
                .live
                .write()
                .unwrap_or_else(|error| error.into_inner());
            let removed = live.remove(&directory);
            if removed.is_some() {
                self.cache.live_revision.fetch_add(1, Ordering::AcqRel);
            }
            removed
        };
        if let Some(previous) = removed
            && self.effective_entry(&directory) != Some(previous)
        {
            self.notify(&directory);
        }
    }

    pub fn minimum_for(&self, file: &Path) -> Result<Option<Version>> {
        let Some(path) = file.to_str() else {
            return Ok(None);
        };
        self.minimum_for_path(path)
    }

    pub fn minimum_for_path(&self, file: &str) -> Result<Option<Version>> {
        let packages = self.snapshot()?;
        if packages.is_empty() {
            return Ok(None);
        }
        let cleaned = filepath::clean_cow(file);
        for directory in ancestors(&cleaned) {
            if let Ok(index) = packages.binary_search_by(|(root, _)| root.as_str().cmp(directory)) {
                return Ok(packages[index]
                    .1
                    .map(|(major, minor)| Version::new(major, minor, 0)));
            }
        }
        Ok(None)
    }

    pub fn minimum_for_uri(&self, uri: &str) -> Option<Version> {
        let path = swlsp_uriutil::path(uri).ok()?;
        self.minimum_for_path(&path).ok().flatten()
    }

    fn effective_entry(&self, directory: &str) -> Option<Level> {
        let packages = self.snapshot().ok()?;
        packages
            .binary_search_by(|(root, _)| root.as_str().cmp(directory))
            .ok()
            .map(|index| packages[index].1)
    }

    fn notify(&self, directory: &str) {
        let callback = self
            .cache
            .changed
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .clone();
        if let Some(callback) = callback {
            callback(directory);
        }
    }

    fn snapshot(&self) -> Result<Snapshot> {
        let version = self.current_version();
        {
            let cached = self
                .cache
                .snapshot
                .read()
                .unwrap_or_else(|error| error.into_inner());
            if let Some((cached_version, snapshot)) = cached.as_ref()
                && *cached_version == version
            {
                return Ok(snapshot.clone());
            }
        }
        // Read revisions before querying storage and live overlays so any
        // concurrent commit or edit forces the next caller to rebuild.
        let version = self.current_version();
        let mut entries: Vec<(String, Level)> = Vec::new();
        self.levels.visit_all_key_values(|key, level| {
            if entries.last().is_none_or(|(last, _)| last != &key) {
                entries.push((key, level));
            }
            Ok(())
        })?;
        {
            let live = self
                .cache
                .live
                .read()
                .unwrap_or_else(|error| error.into_inner());
            for (directory, &level) in live.iter() {
                match entries.binary_search_by(|(root, _)| root.as_str().cmp(directory.as_str())) {
                    Ok(index) => entries[index].1 = level,
                    Err(index) => entries.insert(index, (directory.clone(), level)),
                }
            }
        }
        let built: Snapshot = entries.into();
        let mut cached = self
            .cache
            .snapshot
            .write()
            .unwrap_or_else(|error| error.into_inner());
        if cached
            .as_ref()
            .is_none_or(|(old, _)| old.0 <= version.0 && old.1 <= version.1)
        {
            *cached = Some((version, built.clone()));
        }
        Ok(built)
    }

    fn current_version(&self) -> (u64, u64) {
        (
            self.levels.revision(),
            self.cache.live_revision.load(Ordering::Acquire),
        )
    }
}

/// Ancestor directories of a cleaned path, from innermost to outermost,
/// matching [`filepath::dir`] without per-step allocations.
fn ancestors(cleaned: &str) -> impl Iterator<Item = &str> {
    let volume_len = filepath::volume_name_len(cleaned);
    let mut current = cleaned;
    let mut done = false;
    std::iter::from_fn(move || {
        if done || current.is_empty() {
            return None;
        }
        let bytes = current.as_bytes();
        let mut index = bytes.len();
        while index > volume_len && !filepath::is_path_separator(bytes[index - 1]) {
            index -= 1;
        }
        let next = if index == volume_len {
            if volume_len > 2 {
                &current[..volume_len]
            } else if volume_len == 0 {
                "."
            } else {
                done = true;
                return None;
            }
        } else if index == volume_len + 1 {
            &current[..index]
        } else {
            &current[..index - 1]
        };
        if next == current {
            done = true;
            return None;
        }
        current = next;
        if current == "." || current.len() <= volume_len + 1 {
            done = true;
        }
        Some(current)
    })
}

impl PreparingIndexer for LanguageLevels {
    fn prepare(&self, file: &ParsedFile) -> Result<Option<Prepared>> {
        if file.extension() != ".json" || !Self::is_manifest(file.path()) {
            return Ok(None);
        }
        let level = (self.resolve)(file.content()).map(|v| (v.major, v.minor));
        Ok(Some(Box::new(level)))
    }

    fn index_prepared(&self, file: &ParsedFile, prepared: Option<&Prepared>) -> Result<()> {
        let Some(level) = prepared.and_then(|value| value.downcast_ref::<Level>()) else {
            return Ok(());
        };
        let directory = filepath::dir(&filepath::clean_cow(file.path()));
        self.levels.batch_save_items_in(
            file.mutation(),
            [(file.path(), [(directory.as_str(), level)])],
        )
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
    use std::sync::Mutex;

    use super::*;

    #[test]
    fn nearest_manifest_survives_restart_and_tracks_changes_and_removal() {
        let cache = tempfile::tempdir().unwrap();
        let path = cache.path().join("indexes.db");
        let open = || {
            let store = Store::open(&path).unwrap();
            let index = LanguageLevels::new(&store, |bytes| {
                swlsp_php_project::constraint_lower_bound(std::str::from_utf8(bytes).ok()?)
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
        // Non-canonical paths normalize to the same package lookup.
        assert_eq!(
            index
                .minimum_for_path("/app/package//src/../src/Example.php")
                .unwrap(),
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

    #[test]
    fn live_overlays_override_disk_notify_only_on_change_and_restore_on_close() {
        let cache = tempfile::tempdir().unwrap();
        let store = Store::open(cache.path().join("indexes.db")).unwrap();
        let index = LanguageLevels::new(&store, |bytes| {
            swlsp_php_project::constraint_lower_bound(std::str::from_utf8(bytes).ok()?)
        })
        .unwrap();
        let notified: Arc<Mutex<Vec<String>>> = Arc::default();
        let log = notified.clone();
        index.set_on_change(Some(Arc::new(move |dir| {
            log.lock().unwrap().push(dir.to_owned());
        })));

        let manifest = "/app/package/composer.json";
        let package_dir = filepath::dir(manifest);
        let file = "/app/package/src/Example.php";
        index
            .index(&ParsedFile::from_source(manifest, "8.2"))
            .unwrap();

        // Same resolved version does not trigger a refresh.
        index.update_live_document(manifest, b"8.2");
        assert!(notified.lock().unwrap().is_empty());

        // Changing the live manifest overrides disk immediately.
        index.update_live_document(manifest, b"8.1");
        assert_eq!(
            index.minimum_for_path(file).unwrap(),
            Some(Version::new(8, 1, 0))
        );
        assert_eq!(*notified.lock().unwrap(), [package_dir.as_str()]);

        // Closing restores the persisted disk snapshot.
        index.remove_live_document(manifest);
        assert_eq!(
            index.minimum_for_path(file).unwrap(),
            Some(Version::new(8, 2, 0))
        );
        assert_eq!(
            *notified.lock().unwrap(),
            [package_dir.as_str(), package_dir.as_str()]
        );

        index.close().unwrap();
        store.close().unwrap();
    }

    #[test]
    fn ancestors_matches_repeated_filepath_dir() {
        for sample in [
            "/app/package/src/Example.php",
            "/Example.php",
            "src/Example.php",
            "Example.php",
            "/",
        ] {
            let cleaned = filepath::clean(sample);
            let mut expected = Vec::new();
            let mut current = cleaned.clone();
            loop {
                let next = filepath::dir(&current);
                if next == current {
                    break;
                }
                expected.push(next.clone());
                current = next;
            }
            let actual: Vec<&str> = ancestors(&cleaned).collect();
            assert_eq!(actual, expected, "{sample}");
        }
    }
}
