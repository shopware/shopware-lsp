//! Generic namespaced repository over the shared workspace store.
//!
//! Values are MessagePack-encoded with field names (so `#[serde(default)]`
//! and `skip_serializing_if` keep working) and stored per `(namespace,
//! path, key)`, with namespaces and paths interned as integer ids. Every write
//! replaces or removes complete source paths so file changes and deletions
//! cannot leave stale rows. Reads go through the store's WAL reader pool and
//! observe committed data only; decoded results are cached until a committed
//! mutation touches the repository.
//!
//! All SQLite, compression, mutation, and key/path-cache logic lives on the
//! non-generic [`RawDataIndexer`] so downstream crates do not monomorphize
//! `rusqlite` or SQL execution code per stored type `T`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use rusqlite::ToSql;
use rusqlite::types::ValueRef;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::{CancelToken, Error, Result, ResultExt};
use crate::store::{MutationCache, MutationConnection, lock, namespace_id};
use crate::{Mutation, Store, value_codec};

const MAX_POOLED_MESSAGE_PACK_BUFFER: usize = 1 << 20;
const DELETE_BATCH_SIZE: usize = 128;
const INSERT_SQL: &str = "INSERT INTO data (namespace, path_id, key, value) VALUES (?, ?, ?, ?)";

thread_local! {
    static ENCODE_BUFFER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Single non-inlined MessagePack encoder entry point per `T` so callers
/// (different batch iterator types and methods) do not duplicate `rmp_serde`
/// monomorphizations.
#[inline(never)]
fn encode_msgpack<T: Serialize + ?Sized>(buffer: &mut Vec<u8>, value: &T) -> Result<()> {
    crate::msgpack::write_named(buffer, value).map_err(|error| Error::Encode(error.0))
}

/// Single non-inlined MessagePack decoder entry point per `T`.
#[inline(never)]
fn decode_msgpack<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    crate::msgpack::from_slice(bytes).map_err(|error| Error::Decode(error.0))
}

/// Encodes `value` as repositories encode it before optional compression:
/// the bytes [`DataIndexer::visit_all_encoded_values`] yields.
pub fn encode_value<T: Serialize + ?Sized>(value: &T) -> Result<Vec<u8>> {
    let mut buffer = Vec::new();
    encode_msgpack(&mut buffer, value)?;
    Ok(buffer)
}

/// Decodes a persisted repository value, for example one visited through
/// [`DataIndexer::visit_all_encoded_values`].
#[inline(never)]
pub fn decode_value<T: DeserializeOwned>(encoded: &[u8]) -> Result<T> {
    let mut decoded: Option<T> = None;
    value_codec::with_decoded_dyn(encoded, &mut |bytes| {
        decoded = Some(decode_msgpack(bytes)?);
        Ok(())
    })?;
    Ok(decoded.expect("decoder callback always runs on Ok"))
}

/// Encodes into a reusable per-thread buffer, bounded so one huge value does
/// not pin its allocation for the lifetime of a worker thread.
fn with_encoded_dyn(
    compress: bool,
    encode: &mut dyn FnMut(&mut Vec<u8>) -> Result<()>,
    use_bytes: &mut dyn FnMut(&[u8]) -> Result<()>,
) -> Result<()> {
    ENCODE_BUFFER.with(|cell| {
        let mut owned;
        let mut borrowed = cell.try_borrow_mut();
        let buffer: &mut Vec<u8> = match borrowed.as_deref_mut() {
            Ok(buffer) => buffer,
            Err(_) => {
                owned = Vec::new();
                &mut owned
            }
        };
        buffer.clear();
        let result =
            encode(buffer).and_then(|()| value_codec::with_stored_dyn(buffer, compress, use_bytes));
        if buffer.capacity() > MAX_POOLED_MESSAGE_PACK_BUFFER {
            *buffer = Vec::new();
        }
        result
    })
}

/// Releases this thread's pooled encoding and decompression buffers.
pub fn clear_codec_buffers() {
    clear_message_pack_buffers();
}

/// Stable 128-bit fingerprint of a workspace file path for compact in-memory
/// membership tracking without retaining full path strings.
pub fn path_fingerprint(path: &str) -> u128 {
    xxhash_rust::xxh3::xxh3_128(path.as_bytes())
}

/// Releases this thread's pooled encoding buffers.
pub fn clear_message_pack_buffers() {
    ENCODE_BUFFER.with(|cell| {
        if let Ok(mut buffer) = cell.try_borrow_mut() {
            *buffer = Vec::new();
        }
    });
    value_codec::clear_buffers();
}

#[derive(Default)]
struct MetaCacheState {
    keys: Option<Arc<[String]>>,
    path_keys: HashMap<String, Arc<[String]>>,
    paths: Option<Arc<[String]>>,
}

struct MetaCache {
    state: Mutex<MetaCacheState>,
    /// Advanced after every committed change; see [`DataIndexer::revision`].
    revision: AtomicU64,
}

impl MetaCache {
    fn new() -> Self {
        Self {
            state: Mutex::new(MetaCacheState::default()),
            revision: AtomicU64::new(0),
        }
    }

    fn invalidate(&self) {
        *lock(&self.state) = MetaCacheState::default();
        self.revision.fetch_add(1, Ordering::AcqRel);
    }
}

struct ValueCacheState<T> {
    values: HashMap<String, Arc<[T]>>,
    all: Option<Arc<[T]>>,
    path_values: HashMap<String, Arc<[T]>>,
}

impl<T> Default for ValueCacheState<T> {
    fn default() -> Self {
        Self {
            values: HashMap::new(),
            all: None,
            path_values: HashMap::new(),
        }
    }
}

struct RepositoryCache<T> {
    meta: Arc<MetaCache>,
    values: Mutex<ValueCacheState<T>>,
}

impl<T> RepositoryCache<T> {
    fn new(meta: Arc<MetaCache>) -> Self {
        Self {
            meta,
            values: Mutex::new(ValueCacheState::default()),
        }
    }
}

impl<T: Send + Sync> MutationCache for RepositoryCache<T> {
    fn invalidate_mutation_cache(&self) {
        *lock(&self.values) = ValueCacheState::default();
        self.meta.invalidate();
    }
}

/// File name of the store shared by repositories that are opened without a
/// workspace store in the same directory.
pub const SHARED_REPOSITORY_STORE: &str = "repositories.db";

/// A store shared by every standalone repository of one directory; closed
/// (optimized and checkpointed) when the last of them closes.
struct SharedStore(Store);

impl Drop for SharedStore {
    fn drop(&mut self) {
        let _ = self.0.close();
    }
}

/// The open shared store of `directory`, or a new one.
fn shared_store(directory: &Path) -> Result<Arc<SharedStore>> {
    static STORES: OnceLock<Mutex<HashMap<PathBuf, Weak<SharedStore>>>> = OnceLock::new();
    let mut stores = lock(STORES.get_or_init(Mutex::default));
    stores.retain(|_, store| store.strong_count() > 0);
    if let Some(store) = stores.get(directory).and_then(Weak::upgrade) {
        return Ok(store);
    }
    let store = Arc::new(SharedStore(Store::open(
        directory.join(SHARED_REPOSITORY_STORE),
    )?));
    stores.insert(directory.to_path_buf(), Arc::downgrade(&store));
    Ok(store)
}

struct BatchWriter<'raw, 'conn, 'mc> {
    raw: &'raw RawDataIndexer,
    connection: &'mc mut MutationConnection<'conn>,
    delete: Option<rusqlite::CachedStatement<'conn>>,
    insert: Option<rusqlite::CachedStatement<'conn>>,
    changed: bool,
}

impl<'raw, 'conn, 'mc> BatchWriter<'raw, 'conn, 'mc> {
    fn delete_existing(&mut self, path_id: i64) -> Result<()> {
        if self.delete.is_none() {
            self.delete = Some(
                self.connection
                    .prepare_cached("DELETE FROM data WHERE namespace = ? AND path_id = ?")
                    .context("failed to prepare delete data statement")?,
            );
        }
        self.changed |= self
            .delete
            .as_mut()
            .expect("delete statement prepared above")
            .execute([self.raw.namespace_id, path_id])
            .context("failed to delete existing data")?
            > 0;
        Ok(())
    }

    fn begin_path(&mut self, file_path: &str, empty: bool) -> Result<Option<i64>> {
        if empty {
            let Some(path_id) = self
                .connection
                .lookup_existing_path_for_namespace(self.raw.namespace_id, file_path)?
            else {
                return Ok(None);
            };
            self.delete_existing(path_id)?;
            return Ok(None);
        }
        self.raw.register_namespace(self.connection)?;
        let (path_id, needs_delete) = self
            .connection
            .path_id_for_namespace_write(self.raw.namespace_id, file_path)?;
        if needs_delete {
            self.delete_existing(path_id)?;
        }
        Ok(Some(path_id))
    }

    fn insert_encoded(&mut self, path_id: i64, key: &str, data: &[u8]) -> Result<()> {
        if self.insert.is_none() {
            self.insert = Some(
                self.connection
                    .prepare_cached(INSERT_SQL)
                    .context("failed to prepare data statement")?,
            );
        }
        let statement = self
            .insert
            .as_mut()
            .expect("insert statement prepared above");
        self.changed = true;
        statement
            .execute(rusqlite::params![self.raw.namespace_id, path_id, key, data])
            .context("failed to save item")?;
        Ok(())
    }

    fn insert_with_encode(
        &mut self,
        path_id: i64,
        key: &str,
        encode: &mut dyn FnMut(&mut Vec<u8>) -> Result<()>,
    ) -> Result<()> {
        let compress = self.raw.compress_values;
        with_encoded_dyn(compress, encode, &mut |data| {
            self.insert_encoded(path_id, key, data)
        })
    }
}

/// Non-generic core of [`DataIndexer`]. Compiled once inside `swlsp-indexer`.
struct RawDataIndexer {
    store: Store,
    namespace: String,
    /// The interned namespace stored in every row.
    namespace_id: i64,
    /// Whether large values are LZ4-compressed (see `value_codec`).
    compress_values: bool,
    owns_store: bool,
    /// The directory store this standalone repository shares, released on
    /// close.
    shared: Mutex<Option<Arc<SharedStore>>>,
    closed: AtomicBool,
    meta: Arc<MetaCache>,
    mutation_cache: Arc<dyn MutationCache>,
}

impl RawDataIndexer {
    fn open_namespace(
        db_path: &Path,
        namespace: &str,
        meta: Arc<MetaCache>,
        mutation_cache: Arc<dyn MutationCache>,
    ) -> Result<Self> {
        let store = Store::open(db_path)?;
        match Self::in_store(&store, namespace, meta, mutation_cache) {
            Ok(mut index) => {
                index.owns_store = true;
                Ok(index)
            }
            Err(error) => {
                let _ = store.close();
                Err(error)
            }
        }
    }

    fn in_store(
        store: &Store,
        namespace: &str,
        meta: Arc<MetaCache>,
        mutation_cache: Arc<dyn MutationCache>,
    ) -> Result<Self> {
        if namespace.is_empty() {
            return Err(Error::msg("index namespace is required"));
        }
        Ok(Self {
            store: store.clone(),
            namespace: namespace.to_owned(),
            namespace_id: namespace_id(namespace),
            compress_values: true,
            owns_store: false,
            shared: Mutex::new(None),
            closed: AtomicBool::new(false),
            meta,
            mutation_cache,
        })
    }

    fn repository(
        db_path: &Path,
        namespace: &str,
        store: Option<&Store>,
        meta: Arc<MetaCache>,
        mutation_cache: Arc<dyn MutationCache>,
    ) -> Result<Self> {
        if let Some(store) = store {
            return Self::in_store(store, namespace, meta, mutation_cache);
        }
        let Some(directory) = db_path.parent() else {
            return Self::open_namespace(db_path, namespace, meta, mutation_cache);
        };
        let shared = shared_store(directory)?;
        let index = Self::in_store(&shared.0, namespace, meta, mutation_cache)?;
        *lock(&index.shared) = Some(shared);
        Ok(index)
    }

    fn check_mutation(&self, mutation: &Mutation) -> Result<()> {
        if self.store.same_store(mutation.store_inner()) {
            Ok(())
        } else {
            Err(Error::msg("index mutation belongs to a different store"))
        }
    }

    fn touch(&self, mutation: &Mutation) -> Result<()> {
        mutation.touch(self.mutation_cache.clone())
    }

    fn write_standalone(&self, operation: impl FnOnce(&Mutation) -> Result<()>) -> Result<()> {
        self.store.write(|mutation| {
            operation(mutation)?;
            self.touch(mutation)
        })
    }

    fn register_namespace(&self, connection: &mut MutationConnection<'_>) -> Result<()> {
        connection.ensure_namespace(self.namespace_id, &self.namespace)
    }

    fn save_item(
        &self,
        file_path: &str,
        key: &str,
        encode: &mut dyn FnMut(&mut Vec<u8>) -> Result<()>,
    ) -> Result<()> {
        self.write_standalone(|mutation| {
            mutation.with_connection(|connection| {
                self.register_namespace(connection)?;
                let (path_id, _) =
                    connection.path_id_for_namespace_write(self.namespace_id, file_path)?;
                let mut statement = connection.prepare_cached(INSERT_SQL)?;
                with_encoded_dyn(self.compress_values, encode, &mut |data| {
                    statement
                        .execute(rusqlite::params![self.namespace_id, path_id, key, data])
                        .context("failed to save item")?;
                    Ok(())
                })
            })
        })
    }

    fn encode_for_storage(
        &self,
        encode: &mut dyn FnMut(&mut Vec<u8>) -> Result<()>,
    ) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        with_encoded_dyn(self.compress_values, encode, &mut |data| {
            out.extend_from_slice(data);
            Ok(())
        })?;
        Ok(out)
    }

    fn batch_save_with(
        &self,
        mutation: Option<&Mutation>,
        run: &mut dyn FnMut(&mut BatchWriter<'_, '_, '_>) -> Result<()>,
    ) -> Result<()> {
        let mut execute = |mutation: &Mutation| -> Result<()> {
            let changed = mutation.with_connection(|connection| {
                let mut writer = BatchWriter {
                    raw: self,
                    connection,
                    delete: None,
                    insert: None,
                    changed: false,
                };
                run(&mut writer)?;
                Ok(writer.changed)
            })?;
            if changed {
                self.touch(mutation)?;
            }
            Ok(())
        };
        let Some(mutation) = mutation else {
            return self.store.write(execute);
        };
        self.check_mutation(mutation)?;
        execute(mutation)
    }

    fn batch_delete_by_file_paths_in(
        &self,
        mutation: Option<&Mutation>,
        file_paths: &[&str],
    ) -> Result<()> {
        if file_paths.is_empty() {
            return Ok(());
        }
        let execute = |mutation: &Mutation| -> Result<()> {
            if self.delete_in(mutation, file_paths)? {
                self.touch(mutation)?;
            }
            Ok(())
        };
        let Some(mutation) = mutation else {
            return self.store.write(execute);
        };
        self.check_mutation(mutation)?;
        execute(mutation)
    }

    fn delete_in(&self, mutation: &Mutation, file_paths: &[&str]) -> Result<bool> {
        mutation.release_paths();
        mutation.with_connection(|connection| {
            let mut deleted = 0;
            for batch in file_paths.chunks(DELETE_BATCH_SIZE) {
                let mut sql = in_clause_sql(
                    "DELETE FROM data WHERE namespace = ? AND path_id IN (SELECT id FROM paths WHERE path IN (",
                    batch.len(),
                );
                sql.push(')');
                let mut statement = connection
                    .prepare_cached(&sql)
                    .context("failed to prepare data deletion")?;
                let mut arguments: Vec<&dyn ToSql> = Vec::with_capacity(batch.len() + 1);
                arguments.push(&self.namespace_id);
                arguments.extend(batch.iter().map(|path| path as &dyn ToSql));
                deleted += statement
                    .execute(arguments.as_slice())
                    .context("failed to delete data")?;
            }
            Ok(deleted > 0)
        })
    }

    fn clear(&self) -> Result<()> {
        self.write_standalone(|mutation| {
            self.clear_rows(mutation)?;
            mutation.with_connection(|connection| {
                connection
                    .connection()
                    .execute_batch("PRAGMA incremental_vacuum")?;
                Ok(())
            })
        })
    }

    fn clear_in(&self, mutation: Option<&Mutation>) -> Result<()> {
        let Some(mutation) = mutation else {
            return self.clear();
        };
        self.check_mutation(mutation)?;
        self.clear_rows(mutation)?;
        self.touch(mutation)
    }

    fn clear_rows(&self, mutation: &Mutation) -> Result<()> {
        mutation.release_paths();
        mutation.with_connection(|connection| {
            connection
                .connection()
                .execute("DELETE FROM data WHERE namespace = ?", [self.namespace_id])?;
            Ok(())
        })
    }

    fn has_file_path_in(&self, mutation: Option<&Mutation>, file_path: &str) -> Result<bool> {
        const QUERY: &str = "SELECT 1 FROM data WHERE namespace = ? AND path_id = (SELECT id FROM paths WHERE path = ?) LIMIT 1";
        let run = |connection: &rusqlite::Connection| -> Result<bool> {
            let mut statement = connection.prepare_cached(QUERY)?;
            let exists = statement
                .exists(rusqlite::params![self.namespace_id, file_path])
                .context("failed to query file association")?;
            Ok(exists)
        };
        match mutation {
            None => self.store.read(run),
            Some(mutation) => {
                self.check_mutation(mutation)?;
                mutation.with_connection(|connection| run(connection.connection()))
            }
        }
    }

    fn visit_values_with_paths(
        &self,
        key: &str,
        visit: &mut dyn FnMut(String, &[u8]) -> Result<()>,
    ) -> Result<()> {
        self.store.read(|connection| {
            let mut statement = connection
                .prepare_cached(
                    "SELECT p.path, d.value FROM data d INDEXED BY idx_data_namespace_key
                     JOIN paths p ON p.id = d.path_id
                     WHERE d.namespace = ? AND d.key = ? ORDER BY p.path, d.rowid",
                )
                .context("failed to query values with paths")?;
            let mut rows = statement.query(rusqlite::params![self.namespace_id, key])?;
            while let Some(row) = rows.next()? {
                let path: String = row.get(0)?;
                match row.get_ref(1)? {
                    ValueRef::Blob(bytes) => visit(path, bytes)?,
                    other => {
                        return Err(Error::msg(format!(
                            "unexpected SQLite value type for data: {other:?}"
                        )));
                    }
                }
            }
            Ok(())
        })
    }

    fn query_value_blobs(
        &self,
        sql: &str,
        arguments: &[&dyn ToSql],
        skip_empty: bool,
        visit: &mut dyn FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        self.store.read(|connection| {
            let mut statement = connection
                .prepare_cached(sql)
                .context("failed to query data")?;
            let mut rows = statement.query(arguments)?;
            while let Some(row) = rows.next()? {
                let data = blob(row.get_ref(0)?);
                if skip_empty && data.is_empty() {
                    continue;
                }
                visit(data)?;
            }
            Ok(())
        })
    }

    fn visit_values_by_key(
        &self,
        key: &str,
        visit: &mut dyn FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        self.query_value_blobs(
            "SELECT d.value FROM data d INDEXED BY idx_data_namespace_key
             JOIN paths p ON p.id = d.path_id
             WHERE d.namespace = ? AND d.key = ? ORDER BY p.path, d.rowid",
            &[&self.namespace_id, &key],
            false,
            visit,
        )
    }

    fn visit_all_values_ordered(&self, visit: &mut dyn FnMut(&[u8]) -> Result<()>) -> Result<()> {
        self.query_value_blobs(
            // Paths drive the loop in path order, so the namespace's rows
            // come out sorted without a temporary sort of their values.
            "SELECT d.value FROM paths p CROSS JOIN data d
             ON d.namespace = ? AND d.path_id = p.id ORDER BY p.path, d.rowid",
            &[&self.namespace_id],
            true,
            visit,
        )
    }

    fn visit_values_by_path(
        &self,
        file_path: &str,
        visit: &mut dyn FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        self.query_value_blobs(
            "SELECT value FROM data WHERE namespace = ? AND path_id = (SELECT id FROM paths WHERE path = ?)",
            &[&self.namespace_id, &file_path],
            false,
            visit,
        )
    }

    fn visit_all_values_unordered(&self, visit: &mut dyn FnMut(&[u8]) -> Result<()>) -> Result<()> {
        self.query_value_blobs(
            "SELECT value FROM data WHERE namespace = ?",
            &[&self.namespace_id],
            true,
            visit,
        )
    }

    fn visit_all_key_values(
        &self,
        visit: &mut dyn FnMut(String, &[u8]) -> Result<()>,
    ) -> Result<()> {
        self.store.read(|connection| {
            let mut statement = connection.prepare_cached(
                "SELECT key, value FROM data INDEXED BY idx_data_namespace_key
                 WHERE namespace = ? ORDER BY key, rowid",
            )?;
            let mut rows = statement
                .query([self.namespace_id])
                .context("failed to query key values")?;
            while let Some(row) = rows.next()? {
                let data = blob(row.get_ref(1)?);
                if data.is_empty() {
                    continue;
                }
                let key: String = row.get(0)?;
                visit(key, data)?;
            }
            Ok(())
        })
    }

    fn visit_all_encoded_values(&self, visit: &mut dyn FnMut(&[u8]) -> Result<()>) -> Result<()> {
        self.store.read(|connection| {
            let mut statement = connection
                .prepare_cached("SELECT path_id, key, value FROM data WHERE namespace = ?")?;
            let mut rows = statement
                .query([self.namespace_id])
                .context("failed to query data")?;
            while let Some(row) = rows.next()? {
                let data = blob(row.get_ref(2)?);
                if data.is_empty() {
                    continue;
                }
                if let Err(error) = value_codec::with_decoded_dyn(data, visit) {
                    let path_id: i64 = row.get(0)?;
                    let key: String = row.get(1)?;
                    let file_path: String = connection
                        .query_row("SELECT path FROM paths WHERE id = ?", [path_id], |row| {
                            row.get(0)
                        })
                        .unwrap_or_else(|_| format!("#{path_id}"));
                    return Err(error.context(format!("visit encoded value {file_path} ({key})")));
                }
            }
            Ok(())
        })
    }

    fn visit_encoded_values_by_paths(
        &self,
        file_paths: &[&str],
        visit: &mut dyn FnMut(&str, &[u8]) -> Result<()>,
    ) -> Result<()> {
        if file_paths.is_empty() {
            return Ok(());
        }
        const SCAN_THRESHOLD: usize = 2048;
        self.store.read(|connection| {
            if file_paths.len() > SCAN_THRESHOLD {
                let wanted: std::collections::HashSet<&str> = file_paths.iter().copied().collect();
                let mut statement = connection.prepare_cached(
                    "SELECT p.path, d.key, d.value \
                     FROM data d \
                     JOIN paths p ON p.id = d.path_id \
                     WHERE d.namespace = ?",
                )?;
                let mut rows = statement
                    .query([self.namespace_id])
                    .context("failed to scan encoded values by paths")?;
                while let Some(row) = rows.next()? {
                    let path = match row.get_ref(0)? {
                        rusqlite::types::ValueRef::Text(bytes) => {
                            std::str::from_utf8(bytes).unwrap_or("")
                        }
                        _ => continue,
                    };
                    if !wanted.contains(path) {
                        continue;
                    }
                    let data = blob(row.get_ref(2)?);
                    if data.is_empty() {
                        continue;
                    }
                    if let Err(error) =
                        value_codec::with_decoded_dyn(data, &mut |decoded| visit(path, decoded))
                    {
                        let key: String = row.get(1)?;
                        return Err(error.context(format!("visit encoded value {path} ({key})")));
                    }
                }
                return Ok(());
            }
            let mut statement = connection.prepare_cached(
                "SELECT key, value FROM data WHERE namespace = ? AND path_id = (SELECT id FROM paths WHERE path = ?)",
            )?;
            for &file_path in file_paths {
                let mut rows = statement
                    .query(rusqlite::params![self.namespace_id, file_path])
                    .context("failed to query encoded values by path")?;
                while let Some(row) = rows.next()? {
                    let data = blob(row.get_ref(1)?);
                    if data.is_empty() {
                        continue;
                    }
                    if let Err(error) = value_codec::with_decoded_dyn(data, &mut |decoded| {
                        visit(file_path, decoded)
                    }) {
                        let key: String = row.get(0)?;
                        return Err(
                            error.context(format!("visit encoded value {file_path} ({key})"))
                        );
                    }
                }
            }
            Ok(())
        })
    }

    fn count_all_values(&self) -> Result<usize> {
        self.store.read(|connection| {
            let count: i64 = connection
                .prepare_cached("SELECT COUNT(*) FROM data WHERE namespace = ?")?
                .query_row([self.namespace_id], |row| row.get(0))
                .context("failed to count data")?;
            Ok(usize::try_from(count).unwrap_or_default())
        })
    }

    fn get_all_keys_view(&self) -> Result<Arc<[String]>> {
        let mut cache = lock(&self.meta.state);
        if let Some(keys) = &cache.keys {
            return Ok(keys.clone());
        }
        let keys: Arc<[String]> = self
            .query_strings(
                "SELECT DISTINCT key FROM data WHERE namespace = ? ORDER BY key",
                &[&self.namespace_id],
            )?
            .into();
        cache.keys = Some(keys.clone());
        Ok(keys)
    }

    fn get_all_keys_by_path(&self, file_path: &str) -> Result<Vec<String>> {
        let mut cache = lock(&self.meta.state);
        if let Some(keys) = cache.path_keys.get(file_path) {
            return Ok(keys.to_vec());
        }
        let keys = self.query_strings(
            "SELECT DISTINCT key FROM data WHERE namespace = ? AND path_id = (SELECT id FROM paths WHERE path = ?)",
            &[&self.namespace_id, &file_path],
        )?;
        cache
            .path_keys
            .insert(file_path.to_owned(), keys.clone().into());
        Ok(keys)
    }

    fn get_all_file_paths(&self) -> Result<Vec<String>> {
        {
            let cache = lock(&self.meta.state);
            if let Some(paths) = &cache.paths {
                return Ok(paths.to_vec());
            }
        }
        self.query_file_paths()
    }

    fn get_all_file_paths_view(&self) -> Result<Arc<[String]>> {
        let mut cache = lock(&self.meta.state);
        if let Some(paths) = &cache.paths {
            return Ok(paths.clone());
        }
        let paths: Arc<[String]> = self.query_file_paths()?.into();
        cache.paths = Some(paths.clone());
        Ok(paths)
    }

    fn visit_all_file_paths_unordered(&self, visit: &mut dyn FnMut(&str)) -> Result<()> {
        {
            let cache = lock(&self.meta.state);
            if let Some(paths) = &cache.paths {
                for path in paths.iter() {
                    visit(path);
                }
                return Ok(());
            }
        }
        self.store.read(|connection| {
            let mut statement = connection
                .prepare_cached(
                    "SELECT p.path
                     FROM (SELECT DISTINCT path_id FROM data INDEXED BY idx_data_namespace_path WHERE namespace = ?) d
                     JOIN paths p ON p.id = d.path_id",
                )
                .context("failed to query file paths")?;
            let mut rows = statement.query([self.namespace_id])?;
            while let Some(row) = rows.next()? {
                let path = row
                    .get_ref(0)?
                    .as_str()
                    .map_err(|error| Error::from(rusqlite::Error::from(error)))?;
                visit(path);
            }
            Ok(())
        })
    }

    fn query_file_paths(&self) -> Result<Vec<String>> {
        self.query_strings(
            "SELECT p.path
             FROM (SELECT DISTINCT path_id FROM data INDEXED BY idx_data_namespace_path WHERE namespace = ?) d
             JOIN paths p ON p.id = d.path_id
             ORDER BY p.path",
            &[&self.namespace_id],
        )
    }

    fn query_strings(&self, sql: &str, arguments: &[&dyn ToSql]) -> Result<Vec<String>> {
        self.store.read(|connection| {
            let mut statement = connection
                .prepare_cached(sql)
                .context("failed to query keys")?;
            let rows = statement.query_map(arguments, |row| row.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
                .map_err(Error::from)
        })
    }

    fn has_any_key_except_fold(&self, excluded: &[&str]) -> Result<bool> {
        let mut normalized: Vec<String> = excluded
            .iter()
            .map(|key| key.trim().to_lowercase())
            .filter(|key| !key.is_empty())
            .collect();
        normalized.sort();
        normalized.dedup();
        let cache = lock(&self.meta.state);
        if let Some(keys) = &cache.keys {
            return Ok(keys
                .iter()
                .any(|key| !normalized.contains(&key.to_lowercase())));
        }
        let mut sql = String::from("SELECT 1 FROM data WHERE namespace = ?");
        if !normalized.is_empty() {
            sql = in_clause_sql(&format!("{sql} AND LOWER(key) NOT IN ("), normalized.len());
        }
        sql.push_str(" LIMIT 1");
        let mut arguments: Vec<&dyn ToSql> = vec![&self.namespace_id];
        arguments.extend(normalized.iter().map(|key| key as &dyn ToSql));
        self.store.read(|connection| {
            let mut statement = connection.prepare_cached(&sql)?;
            statement
                .exists(arguments.as_slice())
                .context("failed to query key existence")
        })
    }

    fn close(&self) -> Result<()> {
        if self.closed.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        self.mutation_cache.invalidate_mutation_cache();
        if self.owns_store {
            return self.store.close();
        }
        // The last repository of a shared directory store closes it and
        // reports its error.
        let shared = lock(&self.shared).take();
        match shared.map(Arc::try_unwrap) {
            Some(Ok(shared)) => shared.0.close(),
            _ => Ok(()),
        }
    }
}

/// A namespaced repository storing values of type `T` per source path and key.
pub struct DataIndexer<T> {
    raw: RawDataIndexer,
    cache: Arc<RepositoryCache<T>>,
}

impl<T> std::fmt::Debug for DataIndexer<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DataIndexer")
            .field("namespace", &self.raw.namespace)
            .field("store", &self.raw.store)
            .finish()
    }
}

impl<T> DataIndexer<T>
where
    T: Serialize + DeserializeOwned + Send + Sync + 'static,
{
    fn build(
        make_raw: impl FnOnce(Arc<MetaCache>, Arc<dyn MutationCache>) -> Result<RawDataIndexer>,
    ) -> Result<Self> {
        let meta = Arc::new(MetaCache::new());
        let cache = Arc::new(RepositoryCache::new(meta.clone()));
        let raw = make_raw(meta, cache.clone())?;
        Ok(Self { raw, cache })
    }

    /// Opens an isolated store at `db_path` with the `default` namespace.
    pub fn open(db_path: impl AsRef<Path>) -> Result<Self> {
        Self::open_namespace(db_path, "default")
    }

    /// Opens an isolated store at `db_path` owned by the repository.
    pub fn open_namespace(db_path: impl AsRef<Path>, namespace: &str) -> Result<Self> {
        let db_path = db_path.as_ref();
        Self::build(|meta, cache| RawDataIndexer::open_namespace(db_path, namespace, meta, cache))
    }

    /// A namespaced repository in a shared workspace store.
    pub fn in_store(store: &Store, namespace: &str) -> Result<Self> {
        Self::build(|meta, cache| RawDataIndexer::in_store(store, namespace, meta, cache))
    }

    /// A repository in `store` when provided. Without one (standalone use,
    /// mostly tests), every repository of `db_path`'s directory shares one
    /// store ([`SHARED_REPOSITORY_STORE`]) instead of opening a database per
    /// repository; namespaces keep their data apart.
    pub fn repository(
        db_path: impl AsRef<Path>,
        namespace: &str,
        store: Option<&Store>,
    ) -> Result<Self> {
        let db_path = db_path.as_ref();
        Self::build(|meta, cache| {
            RawDataIndexer::repository(db_path, namespace, store, meta, cache)
        })
    }

    /// Stores values as encoded, for repositories whose values are already
    /// compressed and would only pay for a futile compression attempt.
    pub fn without_value_compression(mut self) -> Self {
        self.raw.compress_values = false;
        self
    }

    pub fn namespace(&self) -> &str {
        &self.raw.namespace
    }

    pub fn store(&self) -> &Store {
        &self.raw.store
    }

    /// Adds one item without removing the file's existing items.
    #[inline(never)]
    pub fn save_item(&self, file_path: &str, key: &str, item: &T) -> Result<()> {
        self.raw
            .save_item(file_path, key, &mut |buffer| encode_msgpack(buffer, item))
    }

    /// Replaces every listed source path with its items in a standalone
    /// transaction. An empty item list is a deliberate delete-only update.
    pub fn batch_save_items<P, I, K, V>(
        &self,
        items: impl IntoIterator<Item = (P, I)>,
    ) -> Result<()>
    where
        P: AsRef<str>,
        I: IntoIterator<Item = (K, V)>,
        K: AsRef<str>,
        V: std::borrow::Borrow<T>,
    {
        self.batch_save_items_in(None, items)
    }

    /// Encodes and optionally compresses `item` into the exact bytes persisted
    /// in SQLite. Call this on worker threads during preparation and pass the
    /// result to [`Self::batch_save_encoded_items_in`] so the single writer
    /// thread does no serialization or compression.
    #[inline(never)]
    pub fn encode_for_storage(&self, item: &T) -> Result<Vec<u8>> {
        self.raw
            .encode_for_storage(&mut |buffer| encode_msgpack(buffer, item))
    }

    #[inline(never)]
    fn write_item(
        writer: &mut BatchWriter<'_, '_, '_>,
        path_id: i64,
        key: &str,
        item: &T,
    ) -> Result<()> {
        writer.insert_with_encode(path_id, key, &mut |buffer| encode_msgpack(buffer, item))
    }

    /// Replaces every listed source path inside `mutation`, or in a standalone
    /// transaction for `None`, using pre-encoded bytes produced by
    /// [`Self::encode_for_storage`].
    pub fn batch_save_encoded_items_in<P, I, K, B>(
        &self,
        mutation: Option<&Mutation>,
        items: impl IntoIterator<Item = (P, I)>,
    ) -> Result<()>
    where
        P: AsRef<str>,
        I: IntoIterator<Item = (K, B)>,
        K: AsRef<str>,
        B: AsRef<[u8]>,
    {
        let mut items = Some(items);
        self.raw.batch_save_with(mutation, &mut |writer| {
            for (file_path, file_items) in items.take().expect("batch callback runs once") {
                let mut file_items = file_items.into_iter().peekable();
                let Some(path_id) =
                    writer.begin_path(file_path.as_ref(), file_items.peek().is_none())?
                else {
                    continue;
                };
                for (key, data) in file_items {
                    writer.insert_encoded(path_id, key.as_ref(), data.as_ref())?;
                }
            }
            Ok(())
        })
    }

    /// Replaces every listed source path inside `mutation`, or in a standalone
    /// transaction for `None`. Each path's existing rows are deleted before
    /// its items are inserted, so a path must appear at most once.
    pub fn batch_save_items_in<P, I, K, V>(
        &self,
        mutation: Option<&Mutation>,
        items: impl IntoIterator<Item = (P, I)>,
    ) -> Result<()>
    where
        P: AsRef<str>,
        I: IntoIterator<Item = (K, V)>,
        K: AsRef<str>,
        V: std::borrow::Borrow<T>,
    {
        let mut items = Some(items);
        self.raw.batch_save_with(mutation, &mut |writer| {
            for (file_path, file_items) in items.take().expect("batch callback runs once") {
                let mut file_items = file_items.into_iter().peekable();
                let Some(path_id) =
                    writer.begin_path(file_path.as_ref(), file_items.peek().is_none())?
                else {
                    continue;
                };
                for (key, item) in file_items {
                    Self::write_item(writer, path_id, key.as_ref(), item.borrow())?;
                }
            }
            Ok(())
        })
    }

    /// Deletes every item of `file_path`.
    pub fn delete_by_file_path(&self, file_path: &str) -> Result<()> {
        self.raw.batch_delete_by_file_paths_in(None, &[file_path])
    }

    /// Deletes every item of the given paths in one standalone transaction.
    pub fn batch_delete_by_file_paths<S: AsRef<str>>(&self, file_paths: &[S]) -> Result<()> {
        self.batch_delete_by_file_paths_in(None, file_paths)
    }

    pub fn batch_delete_by_file_paths_in<S: AsRef<str>>(
        &self,
        mutation: Option<&Mutation>,
        file_paths: &[S],
    ) -> Result<()> {
        if file_paths.is_empty() {
            return Ok(());
        }
        let paths: Vec<&str> = file_paths.iter().map(AsRef::as_ref).collect();
        self.raw.batch_delete_by_file_paths_in(mutation, &paths)
    }

    /// Removes the whole namespace in a standalone transaction and reclaims
    /// free pages.
    pub fn clear(&self) -> Result<()> {
        self.raw.clear()
    }

    pub fn clear_in(&self, mutation: Option<&Mutation>) -> Result<()> {
        self.raw.clear_in(mutation)
    }

    /// Reports whether any item is associated with `file_path`. Inside an
    /// active mutation the lookup uses that transaction and sees its
    /// preceding writes.
    pub fn has_file_path_in(&self, mutation: Option<&Mutation>, file_path: &str) -> Result<bool> {
        self.raw.has_file_path_in(mutation, file_path)
    }

    /// Returns every `(source_path, value)` pair for `key`, sorted by source
    /// path and row insertion order. Avoids repeating the file path inside the
    /// stored value payload when the caller needs both.
    #[inline(never)]
    pub fn get_values_with_paths(&self, key: &str) -> Result<Vec<(String, T)>> {
        let mut results = Vec::new();
        self.raw.visit_values_with_paths(key, &mut |path, bytes| {
            results.push((path, decode_value(bytes)?));
            Ok(())
        })?;
        Ok(results)
    }

    /// The immutable cached values for `key`. Read-heavy services use this
    /// view to avoid copying large catalogs for every request.
    #[inline(never)]
    pub fn get_values_view(&self, key: &str) -> Result<Arc<[T]>> {
        let mut cache = lock(&self.cache.values);
        if let Some(values) = cache.values.get(key) {
            return Ok(values.clone());
        }
        let mut decoded = Vec::new();
        self.raw.visit_values_by_key(key, &mut |bytes| {
            decoded.push(decode_value(bytes)?);
            Ok(())
        })?;
        let values: Arc<[T]> = decoded.into();
        cache.values.insert(key.to_owned(), values.clone());
        Ok(values)
    }

    /// The immutable cached repository catalog.
    #[inline(never)]
    pub fn get_all_values_view(&self) -> Result<Arc<[T]>> {
        let mut cache = lock(&self.cache.values);
        if let Some(values) = &cache.all {
            return Ok(values.clone());
        }
        let mut decoded = Vec::new();
        self.raw.visit_all_values_ordered(&mut |bytes| {
            decoded.push(decode_value(bytes)?);
            Ok(())
        })?;
        let values: Arc<[T]> = decoded.into();
        cache.all = Some(values.clone());
        Ok(values)
    }

    /// The immutable snapshot of one source file's values.
    #[inline(never)]
    pub fn get_values_by_path_view(&self, file_path: &str) -> Result<Arc<[T]>> {
        let mut cache = lock(&self.cache.values);
        if let Some(values) = cache.path_values.get(file_path) {
            return Ok(values.clone());
        }
        let mut decoded = Vec::new();
        self.raw.visit_values_by_path(file_path, &mut |bytes| {
            decoded.push(decode_value(bytes)?);
            Ok(())
        })?;
        let values: Arc<[T]> = decoded.into();
        cache
            .path_values
            .insert(file_path.to_owned(), values.clone());
        Ok(values)
    }

    /// Decodes every value without retaining the result in the repository
    /// cache, for startup restoration into a compact representation.
    pub fn visit_all_values(&self, mut visitor: impl FnMut(T) -> Result<()>) -> Result<()> {
        self.raw
            .visit_all_values_unordered(&mut |bytes| visitor(decode_value(bytes)?))
    }

    /// Decodes every `(key, value)` pair in bytewise key order without
    /// populating the repository cache.
    pub fn visit_all_key_values(
        &self,
        mut visitor: impl FnMut(String, T) -> Result<()>,
    ) -> Result<()> {
        self.raw
            .visit_all_key_values(&mut |key, bytes| visitor(key, decode_value(bytes)?))
    }

    /// Visits each encoded value without decoding or copying it. The slice is
    /// borrowed from the SQLite row and valid only during the call.
    pub fn visit_all_encoded_values(
        &self,
        mut visitor: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        self.raw.visit_all_encoded_values(&mut visitor)
    }

    /// Decodes the values of one source path without populating the repository
    /// cache, for callers that transfer ownership directly into another catalog.
    pub fn load_values_by_path(&self, file_path: &str) -> Result<Vec<T>> {
        let mut decoded = Vec::new();
        self.raw.visit_values_by_path(file_path, &mut |bytes| {
            decoded.push(decode_value(bytes)?);
            Ok(())
        })?;
        Ok(decoded)
    }

    /// Visits the encoded values of one source path without populating the
    /// path cache.
    pub fn visit_encoded_values_by_path(
        &self,
        file_path: &str,
        mut visitor: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        self.raw
            .visit_encoded_values_by_paths(&[file_path], &mut |_, bytes| visitor(bytes))
    }

    /// Visits the encoded values of several source paths in one read
    /// checkout without populating the path cache.
    pub fn visit_encoded_values_by_paths(
        &self,
        file_paths: &[&str],
        mut visitor: impl FnMut(&str, &[u8]) -> Result<()>,
    ) -> Result<()> {
        self.raw
            .visit_encoded_values_by_paths(file_paths, &mut visitor)
    }

    /// The number of values in this namespace.
    pub fn count_all_values(&self) -> Result<usize> {
        self.raw.count_all_values()
    }

    /// Every distinct key (cached).
    pub fn get_all_keys(&self) -> Result<Vec<String>> {
        self.get_all_keys_view().map(|keys| keys.to_vec())
    }

    /// Distinct keys in bytewise order, cached until the next mutation.
    pub fn get_all_keys_view(&self) -> Result<Arc<[String]>> {
        self.raw.get_all_keys_view()
    }

    /// Every distinct key of one source path (cached).
    pub fn get_all_keys_by_path(&self, file_path: &str) -> Result<Vec<String>> {
        self.raw.get_all_keys_by_path(file_path)
    }

    /// Every source path currently represented in the repository, sorted.
    ///
    /// Reuses an already-populated path view if present, but does not populate
    /// the cache itself so one-shot startup hydrations do not duplicate their
    /// own path sets in memory.
    pub fn get_all_file_paths(&self) -> Result<Vec<String>> {
        self.raw.get_all_file_paths()
    }

    /// Every source path currently represented in the repository, sorted
    /// (cached).
    pub fn get_all_file_paths_view(&self) -> Result<Arc<[String]>> {
        self.raw.get_all_file_paths_view()
    }

    /// Visits every source path currently represented in the repository in
    /// arbitrary order, without allocating a `String` per path or populating
    /// the path cache.
    pub fn visit_all_file_paths_unordered(&self, mut visit: impl FnMut(&str)) -> Result<()> {
        self.raw.visit_all_file_paths_unordered(&mut visit)
    }

    /// A counter advanced after every committed change to this repository.
    /// Memoize data derived from the repository under the revision read
    /// *before* deriving it: a change committed meanwhile then advances the
    /// revision past the memo instead of hiding behind it.
    pub fn revision(&self) -> u64 {
        self.raw.meta.revision.load(Ordering::Acquire)
    }

    /// Reports whether the repository contains a key other than the supplied
    /// case-insensitive exclusions, without materializing the key catalog.
    pub fn has_any_key_except_fold(&self, excluded: &[&str]) -> Result<bool> {
        self.raw.has_any_key_except_fold(excluded)
    }

    /// Invalidates caches and closes an owned store. Idempotent.
    pub fn close(&self) -> Result<()> {
        self.raw.close()
    }

    /// Starts a standalone mutation on this repository's store.
    pub fn begin_mutation(&self, cancel: &CancelToken) -> Result<Mutation> {
        self.raw.store.begin_mutation(cancel)
    }
}

impl<T> DataIndexer<T>
where
    T: Serialize + DeserializeOwned + Clone + Send + Sync + 'static,
{
    /// All items with `key` (copied from the cached view).
    pub fn get_values(&self, key: &str) -> Result<Vec<T>> {
        self.get_values_view(key).map(|values| values.to_vec())
    }

    /// All items of the namespace (copied from the cached view).
    pub fn get_all_values(&self) -> Result<Vec<T>> {
        self.get_all_values_view().map(|values| values.to_vec())
    }

    /// The items of one source path (copied from the cached view).
    pub fn get_values_by_path(&self, file_path: &str) -> Result<Vec<T>> {
        self.get_values_by_path_view(file_path)
            .map(|values| values.to_vec())
    }
}

fn blob(value: ValueRef<'_>) -> &[u8] {
    match value {
        ValueRef::Blob(bytes) | ValueRef::Text(bytes) => bytes,
        _ => &[],
    }
}

pub fn in_clause_sql(prefix: &str, count: usize) -> String {
    let mut sql = String::with_capacity(prefix.len() + count * 2 + 1);
    sql.push_str(prefix);
    for index in 0..count {
        if index != 0 {
            sql.push(',');
        }
        sql.push('?');
    }
    sql.push(')');
    sql
}
