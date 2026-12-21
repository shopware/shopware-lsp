//! Compact, SQLite FTS-backed workspace symbol catalog. Interactive queries
//! do not need to restore any language-specific object graph.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use swlsp_syntax::TextRange;

use crate::error::{CancelToken, Error, Result, ResultExt};
use crate::store::lock;
use crate::{Mutation, ParsedFile, Store};

mod storage;

use storage::{
    ContainerLeafIndex, SymbolText, decode_workspace_symbol_aliases,
    encode_workspace_symbol_aliases, index_text_into, intern_container, intern_domain,
    load_container_names,
};
pub(crate) use storage::{identifier_words, workspace_symbol_leaf_name};
#[cfg(test)]
use storage::{workspace_symbol_index_text, workspace_symbol_search_text};

/// The numeric LSP `SymbolKind` values, without coupling persistence to the
/// protocol crate.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct WorkspaceSymbolKind(pub i32);

impl WorkspaceSymbolKind {
    pub const FILE: Self = Self(1);
    pub const MODULE: Self = Self(2);
    pub const NAMESPACE: Self = Self(3);
    pub const PACKAGE: Self = Self(4);
    pub const CLASS: Self = Self(5);
    pub const METHOD: Self = Self(6);
    pub const PROPERTY: Self = Self(7);
    pub const FIELD: Self = Self(8);
    pub const CONSTRUCTOR: Self = Self(9);
    pub const ENUM: Self = Self(10);
    pub const INTERFACE: Self = Self(11);
    pub const FUNCTION: Self = Self(12);
    pub const VARIABLE: Self = Self(13);
    pub const CONSTANT: Self = Self(14);
    pub const STRING: Self = Self(15);
    pub const NUMBER: Self = Self(16);
    pub const BOOLEAN: Self = Self(17);
    pub const ARRAY: Self = Self(18);
    pub const OBJECT: Self = Self(19);
    pub const KEY: Self = Self(20);
    pub const NULL: Self = Self(21);
    pub const ENUM_MEMBER: Self = Self(22);
    pub const STRUCT: Self = Self(23);
    pub const EVENT: Self = Self(24);
    pub const OPERATOR: Self = Self(25);
    pub const TYPE_PARAMETER: Self = Self(26);
}

// Priorities apply after textual relevance: equally good type matches sort
// above members and framework aliases.
pub const WORKSPACE_SYMBOL_PRIORITY_FRAMEWORK_MEMBER: i32 = 50;
pub const WORKSPACE_SYMBOL_PRIORITY_PHP_MEMBER: i32 = 60;
pub const WORKSPACE_SYMBOL_PRIORITY_FRAMEWORK: i32 = 70;
pub const WORKSPACE_SYMBOL_PRIORITY_PHP_GLOBAL: i32 = 80;
pub const WORKSPACE_SYMBOL_PRIORITY_PHP_TYPE: i32 = 100;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WorkspaceSymbolPosition {
    pub line: i32,
    pub character: i32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WorkspaceSymbolRange {
    pub start: WorkspaceSymbolPosition,
    pub end: WorkspaceSymbolPosition,
}

impl WorkspaceSymbolRange {
    /// Converts a byte range of `file` to zero-based UTF-16 positions. An
    /// empty range at offset zero is the "unknown" range.
    pub fn from_text(file: &ParsedFile, range: TextRange) -> Self {
        if range == TextRange::default() {
            return Self::default();
        }
        let index = file.line_index();
        let (start_line, start_character) = index.position_utf16(range.start().into());
        let (end_line, end_character) = index.position_utf16(range.end().into());
        Self {
            start: WorkspaceSymbolPosition {
                line: start_line as i32,
                character: start_character as i32,
            },
            end: WorkspaceSymbolPosition {
                line: end_line as i32,
                character: end_character as i32,
            },
        }
    }

    /// Converts the one-based lines of legacy framework records into
    /// zero-based LSP positions.
    pub fn at_line(line: i32) -> Self {
        let position = WorkspaceSymbolPosition {
            line: line.max(1) - 1,
            character: 0,
        };
        Self {
            start: position,
            end: position,
        }
    }
}

/// The language-neutral persisted workspace symbol. Aliases are searchable
/// but not returned to LSP clients.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceSymbol {
    pub name: String,
    pub container_name: String,
    pub aliases: Vec<String>,
    /// The declaration's location when it differs from the owning document.
    pub path: String,
    pub domain: String,
    pub kind: WorkspaceSymbolKind,
    pub priority: i32,
    pub range: WorkspaceSymbolRange,
}

/// All symbols owned by one source path.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceSymbolDocument {
    pub path: String,
    pub symbols: Vec<WorkspaceSymbol>,
}

/// A symbol with its pre-encoded compact alias payload prepared ahead of the
/// SQLite write transaction.
#[derive(Debug, Clone)]
pub(crate) struct WorkspaceSymbolRow {
    symbol: WorkspaceSymbol,
    aliases: String,
}

impl WorkspaceSymbolRow {
    /// The rows of `symbols`; unnamed symbols are not catalogued.
    pub(crate) fn of_all(symbols: impl IntoIterator<Item = WorkspaceSymbol>) -> Vec<Self> {
        symbols
            .into_iter()
            .filter(|symbol| !symbol.name.is_empty())
            .map(|symbol| Self {
                aliases: encode_workspace_symbol_aliases(
                    &symbol.name,
                    &symbol.container_name,
                    &symbol.aliases,
                ),
                symbol,
            })
            .collect()
    }
}

/// The rows owned by one source path, in two runs so the scanner can append
/// prepared rows to the ones an indexer published while writing.
pub(crate) struct WorkspaceSymbolRows<'a> {
    pub path: &'a str,
    pub rows: [&'a [WorkspaceSymbolRow]; 2],
}

#[derive(Debug, Clone, Default)]
pub struct WorkspaceSymbolQueryOptions {
    pub excluded_domains: Vec<String>,
}

const WORKSPACE_SYMBOL_SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS workspace_symbol_containers (
        id INTEGER PRIMARY KEY,
        parent_id INTEGER NOT NULL,
        sep INTEGER NOT NULL,
        segment TEXT NOT NULL,
        UNIQUE(parent_id, sep, segment)
    );
    CREATE TABLE IF NOT EXISTS workspace_symbol_domains (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL UNIQUE
    );
    CREATE TABLE IF NOT EXISTS workspace_symbols (
        id INTEGER PRIMARY KEY,
        owner_id INTEGER NOT NULL,
        file_path TEXT NOT NULL DEFAULT '',
        name TEXT NOT NULL,
        container_id INTEGER NOT NULL DEFAULT 0,
        aliases TEXT NOT NULL DEFAULT '',
        domain_id INTEGER NOT NULL DEFAULT 0,
        kind INTEGER NOT NULL,
        priority INTEGER NOT NULL,
        start_line INTEGER NOT NULL,
        start_character INTEGER NOT NULL,
        end_line INTEGER NOT NULL,
        end_character INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_workspace_symbols_owner
        ON workspace_symbols(owner_id);
    CREATE VIRTUAL TABLE IF NOT EXISTS workspace_symbols_fts USING fts5(
        search_text,
        content='',
        detail=none,
        columnsize=0,
        tokenize='unicode61'
    );
    CREATE TABLE IF NOT EXISTS workspace_symbol_meta (
        key TEXT PRIMARY KEY,
        value INTEGER NOT NULL
    );
";

/// The candidate order of queries. Its keys arrive in random order, so a
/// cold index builds it once at the end instead of maintaining it per row
/// (see [`WorkspaceSymbolCatalog::begin_bulk_population`]).
const PRIORITY_INDEX: &str = "CREATE INDEX IF NOT EXISTS idx_workspace_symbols_priority
    ON workspace_symbols(priority DESC, name)";
const DELETE_BATCH_SIZE: usize = 128;

enum Backend {
    Store(Store),
    ReadOnly(Mutex<Option<Connection>>),
}

/// The workspace symbol catalog stored in the shared workspace store.
pub struct WorkspaceSymbolCatalog {
    backend: Backend,
    bulk: AtomicBool,
    bulk_dirty: AtomicBool,
    /// The priority index was dropped for the current bulk population.
    index_deferred: AtomicBool,
}

impl std::fmt::Debug for WorkspaceSymbolCatalog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkspaceSymbolCatalog")
            .field("bulk", &self.bulk.load(Ordering::Relaxed))
            .finish()
    }
}

impl WorkspaceSymbolCatalog {
    /// Creates (or migrates) the catalog in a writable store.
    pub fn new(store: &Store) -> Result<Self> {
        store
            .write(|mutation| {
                mutation.with_connection(|connection| {
                    let connection = connection.connection();
                    if catalog_uses_legacy_schema(connection)? {
                        connection.execute_batch(
                            "DROP TABLE IF EXISTS workspace_symbols_fts;
                             DROP TABLE IF EXISTS workspace_symbols;
                             DROP TABLE IF EXISTS workspace_symbol_containers;
                             DROP TABLE IF EXISTS workspace_symbol_domains;
                             DROP TABLE IF EXISTS workspace_symbol_meta;",
                        )?;
                    }
                    connection.execute_batch(WORKSPACE_SYMBOL_SCHEMA)?;
                    // Also restores the index an interrupted cold run dropped.
                    connection.execute_batch(PRIORITY_INDEX)?;
                    Ok(())
                })
            })
            .context("initialize workspace symbol catalog")?;
        Ok(Self {
            backend: Backend::Store(store.clone()),
            bulk: AtomicBool::new(false),
            bulk_dirty: AtomicBool::new(false),
            index_deferred: AtomicBool::new(false),
        })
    }

    /// Opens an existing catalog read-only without creating or migrating it,
    /// for lightweight CLI reads before a workspace exists.
    pub fn open_read_only(db_path: impl AsRef<Path>) -> Result<Self> {
        let connection = Connection::open_with_flags(
            db_path.as_ref(),
            OpenFlags::SQLITE_OPEN_READ_ONLY
                | OpenFlags::SQLITE_OPEN_NO_MUTEX
                | OpenFlags::SQLITE_OPEN_URI,
        )
        .context("open workspace symbol catalog")?;
        connection
            .execute_batch("PRAGMA query_only=1")
            .context("open workspace symbol catalog")?;
        let tables: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master
                 WHERE type = 'table' AND name IN ('workspace_symbols_fts', 'workspace_symbol_containers', 'workspace_symbol_domains')",
                [],
                |row| row.get(0),
            )
            .context("inspect workspace symbol catalog")?;
        if tables < 3
            || catalog_uses_legacy_schema(&connection)
                .context("inspect workspace symbol catalog")?
        {
            return Err(Error::msg("workspace symbol catalog is not initialized"));
        }
        Ok(Self {
            backend: Backend::ReadOnly(Mutex::new(Some(connection))),
            bulk: AtomicBool::new(false),
            bulk_dirty: AtomicBool::new(false),
            index_deferred: AtomicBool::new(false),
        })
    }

    /// Closes a read-only catalog's own connection. A store-backed catalog
    /// does not own its store.
    pub fn close(&self) -> Result<()> {
        if let Backend::ReadOnly(connection) = &self.backend
            && let Some(connection) = lock(connection).take()
        {
            connection
                .close()
                .map_err(|(_, error)| Error::from(error))?;
        }
        Ok(())
    }

    fn read<R>(&self, operation: impl FnOnce(&Connection) -> Result<R>) -> Result<R> {
        match &self.backend {
            Backend::Store(store) => store.read(operation),
            Backend::ReadOnly(connection) => {
                let connection = lock(connection);
                let connection = connection
                    .as_ref()
                    .ok_or_else(|| Error::msg("workspace symbol catalog is closed"))?;
                operation(connection)
            }
        }
    }

    fn store(&self) -> Result<&Store> {
        match &self.backend {
            Backend::Store(store) => Ok(store),
            Backend::ReadOnly(_) => {
                Err(Error::msg("writable workspace symbol catalog is required"))
            }
        }
    }

    fn in_mutation(
        &self,
        cancel: &CancelToken,
        operation: impl FnOnce(&Mutation) -> Result<()>,
    ) -> Result<()> {
        let mutation = self.store()?.begin_mutation(cancel)?;
        if let Err(error) = operation(&mutation) {
            let rollback = mutation.rollback().err();
            return Err(Error::join([Some(error), rollback].into_iter().flatten())
                .expect("at least one error"));
        }
        mutation.commit()
    }

    /// Defers FTS maintenance while a cold index writes many small file
    /// transactions; [`end_bulk_population`](Self::end_bulk_population)
    /// builds the inverted index once. Populating an empty catalog also
    /// defers the priority index.
    pub fn begin_bulk_population(&self) {
        self.bulk_dirty.store(false, Ordering::Release);
        self.bulk.store(true, Ordering::Release);
        let deferred = self.defer_priority_index().unwrap_or(false);
        self.index_deferred.store(deferred, Ordering::Release);
    }

    /// Drops the priority index of an empty catalog. A populated catalog
    /// keeps it: rebuilding it would cost a warm start more than the few
    /// changed files save.
    fn defer_priority_index(&self) -> Result<bool> {
        let Ok(store) = self.store() else {
            return Ok(false);
        };
        let empty = self.read(|connection| {
            connection
                .query_row(
                    "SELECT NOT EXISTS (SELECT 1 FROM workspace_symbols)",
                    [],
                    |row| row.get::<_, bool>(0),
                )
                .context("inspect workspace symbol catalog")
        })?;
        if !empty {
            return Ok(false);
        }
        store.write(|mutation| {
            mutation.with_connection(|connection| {
                connection
                    .connection()
                    .execute_batch("DROP INDEX IF EXISTS idx_workspace_symbols_priority")
                    .context("defer workspace symbol priority index")
            })
        })?;
        Ok(true)
    }

    /// Forces the deferred FTS rebuild even when the run indexes no file: an
    /// interrupted run leaves the catalog populated but unrebuilt.
    pub fn require_bulk_rebuild(&self) {
        self.bulk_dirty.store(true, Ordering::Release);
    }

    pub fn end_bulk_population(&self, cancel: &CancelToken) -> Result<()> {
        if self.store().is_err() {
            return Ok(());
        }
        self.bulk.store(false, Ordering::Release);
        let dirty = self.bulk_dirty.swap(false, Ordering::AcqRel);
        let deferred = self.index_deferred.swap(false, Ordering::AcqRel);
        if !dirty && !deferred {
            return Ok(());
        }
        self.in_mutation(cancel, |mutation| {
            mutation.with_connection(|connection| {
                let connection = connection.connection();
                if deferred {
                    connection
                        .execute_batch(PRIORITY_INDEX)
                        .context("build workspace symbol priority index")?;
                }
                if dirty {
                    rebuild_fts(connection)?;
                }
                Ok(())
            })
        })
    }

    /// Whether the catalog describes a complete index generation.
    pub fn ready(&self) -> Result<bool> {
        self.read(|connection| {
            let value: Option<i64> = connection
                .query_row(
                    "SELECT value FROM workspace_symbol_meta WHERE key = 'ready'",
                    [],
                    |row| row.get(0),
                )
                .map(Some)
                .or_else(|error| match error {
                    rusqlite::Error::QueryReturnedNoRows => Ok(None),
                    other => Err(other),
                })
                .context("query workspace symbol readiness")?;
            Ok(value.is_some_and(|value| value != 0))
        })
    }

    pub fn set_ready(&self, cancel: &CancelToken, ready: bool) -> Result<()> {
        self.in_mutation(cancel, |mutation| self.set_ready_in(mutation, ready))
    }

    pub fn set_ready_in(&self, mutation: &Mutation, ready: bool) -> Result<()> {
        mutation.with_connection(|connection| {
            connection
                .prepare_cached(
                    "INSERT INTO workspace_symbol_meta(key, value) VALUES('ready', ?)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                )?
                .execute([i64::from(ready)])?;
            Ok(())
        })
    }

    pub fn replace_files(
        &self,
        cancel: &CancelToken,
        files: &[WorkspaceSymbolDocument],
    ) -> Result<()> {
        if files.is_empty() {
            return Ok(());
        }
        self.store()?;
        self.in_mutation(cancel, |mutation| self.replace_files_in(mutation, files))
    }

    pub fn delete_files(&self, cancel: &CancelToken, paths: &[String]) -> Result<()> {
        if paths.is_empty() {
            return Ok(());
        }
        self.store()?;
        self.in_mutation(cancel, |mutation| self.delete_files_in(mutation, paths))
    }

    pub fn clear(&self, cancel: &CancelToken) -> Result<()> {
        self.store()?;
        if self.bulk.load(Ordering::Acquire) {
            self.bulk_dirty.store(true, Ordering::Release);
        }
        self.in_mutation(cancel, |mutation| self.clear_in(mutation))
    }

    /// Replaces every document's symbols inside `mutation`.
    pub fn replace_files_in(
        &self,
        mutation: &Mutation,
        files: &[WorkspaceSymbolDocument],
    ) -> Result<()> {
        self.replace_documents_in(mutation, files, None)
    }

    /// Names currently published by one domain for the supplied owners.
    /// Reconciliation can skip unchanged rows, including on a warm start.
    pub fn domain_names(
        &self,
        domain: &str,
        paths: &[&str],
    ) -> Result<HashMap<String, Vec<String>>> {
        if paths.is_empty() {
            return Ok(HashMap::new());
        }
        self.read(|connection| {
            let mut names = HashMap::<String, Vec<String>>::with_capacity(paths.len());
            for &path in paths {
                names.entry(path.to_owned()).or_default();
            }
            let Some(domain_id) = lookup_domain_id(connection, domain)? else {
                return Ok(names);
            };
            for batch in paths.chunks(500) {
                let placeholders = vec!["?"; batch.len()].join(",");
                let mut statement = connection.prepare_cached(&format!(
                    "SELECT p.path, s.name
                     FROM paths p
                     JOIN workspace_symbols s ON s.owner_id = p.id
                     WHERE p.path IN ({placeholders}) AND s.domain_id = ?"
                ))?;
                let mut params: Vec<&dyn rusqlite::ToSql> = Vec::with_capacity(batch.len() + 1);
                for path in batch {
                    params.push(path);
                }
                params.push(&domain_id);
                let mut rows = statement.query(params.as_slice())?;
                while let Some(row) = rows.next()? {
                    let path = row.get_ref(0)?.as_str().map_err(rusqlite::Error::from)?;
                    let name: String = row.get(1)?;
                    if let Some(values) = names.get_mut(path) {
                        values.push(name);
                    }
                }
            }
            for values in names.values_mut() {
                values.sort();
            }
            Ok(names)
        })
    }

    /// Update one contributor's rows without removing other symbols owned
    /// by the same files (for example blocks inside a template).
    pub fn replace_domain(
        &self,
        cancel: &CancelToken,
        domain: &str,
        files: &[WorkspaceSymbolDocument],
    ) -> Result<()> {
        if files.is_empty() {
            return Ok(());
        }
        if files
            .iter()
            .flat_map(|file| &file.symbols)
            .any(|symbol| symbol.domain != domain)
        {
            return Err(Error::msg("workspace symbol domain mismatch"));
        }
        self.in_mutation(cancel, |mutation| {
            self.replace_documents_in(mutation, files, Some(domain))
        })
    }

    fn replace_documents_in(
        &self,
        mutation: &Mutation,
        files: &[WorkspaceSymbolDocument],
        domain: Option<&str>,
    ) -> Result<()> {
        let rows: Vec<Vec<WorkspaceSymbolRow>> = files
            .iter()
            .map(|file| WorkspaceSymbolRow::of_all(file.symbols.iter().cloned()))
            .collect();
        let files: Vec<WorkspaceSymbolRows<'_>> = files
            .iter()
            .zip(&rows)
            .map(|(file, rows)| WorkspaceSymbolRows {
                path: &file.path,
                rows: [rows.as_slice(), &[]],
            })
            .collect();
        self.replace_domain_rows_in(mutation, &files, domain)
    }

    /// Replaces every document's symbols inside `mutation` with rows whose
    /// derived columns were computed ahead of the transaction.
    pub(crate) fn replace_rows_in(
        &self,
        mutation: &Mutation,
        files: &[WorkspaceSymbolRows<'_>],
    ) -> Result<()> {
        self.replace_domain_rows_in(mutation, files, None)
    }

    fn replace_domain_rows_in(
        &self,
        mutation: &Mutation,
        files: &[WorkspaceSymbolRows<'_>],
        domain: Option<&str>,
    ) -> Result<()> {
        let paths: Vec<&str> = files
            .iter()
            .map(|file| file.path)
            .filter(|path| !path.is_empty())
            .collect();
        let bulk = self.bulk.load(Ordering::Acquire);
        if bulk && !paths.is_empty() {
            self.bulk_dirty.store(true, Ordering::Release);
        }
        self.delete_domain_in(mutation, &paths, domain)?;

        mutation.with_connection(|connection| {
            let mut containers: HashMap<&str, i64> = HashMap::new();
            let mut domains: HashMap<&str, i64> = HashMap::new();
            let mut text = SymbolText::default();
            for file in files {
                if file.path.is_empty() || file.rows.iter().all(|rows| rows.is_empty()) {
                    continue;
                }
                let owner_id = connection.path_id(file.path)?;
                let raw = connection.connection();
                for row in file.rows.iter().flat_map(|rows| rows.iter()) {
                    let symbol = &row.symbol;
                    let location_path = if symbol.path == file.path {
                        ""
                    } else {
                        symbol.path.as_str()
                    };
                    let container_id =
                        intern_container(raw, &mut containers, &symbol.container_name)?;
                    let domain_id = intern_domain(raw, &mut domains, &symbol.domain)?;
                    raw.prepare_cached(WORKSPACE_SYMBOL_INSERT)?
                        .execute(rusqlite::params![
                            owner_id,
                            location_path,
                            symbol.name,
                            container_id,
                            row.aliases,
                            domain_id,
                            i64::from(symbol.kind.0),
                            i64::from(symbol.priority),
                            i64::from(symbol.range.start.line.max(0)),
                            i64::from(symbol.range.start.character.max(0)),
                            i64::from(symbol.range.end.line.max(0)),
                            i64::from(symbol.range.end.character.max(0)),
                        ])
                        .context("insert workspace symbol")?;
                    if !bulk {
                        let rowid = raw.last_insert_rowid();
                        let leaf = workspace_symbol_leaf_name(&symbol.container_name);
                        let search_text =
                            index_text_into(&mut text, &symbol.name, leaf, &row.aliases);
                        raw.prepare_cached(WORKSPACE_SYMBOL_FTS_INSERT)?
                            .execute(rusqlite::params![rowid, search_text])
                            .context("index workspace symbol")?;
                    }
                }
            }
            Ok(())
        })
    }

    /// Deletes the symbols owned by `paths` inside `mutation`.
    pub fn delete_files_in<S: AsRef<str>>(&self, mutation: &Mutation, paths: &[S]) -> Result<()> {
        self.delete_domain_in(mutation, paths, None)
    }

    fn delete_domain_in<S: AsRef<str>>(
        &self,
        mutation: &Mutation,
        paths: &[S],
        domain: Option<&str>,
    ) -> Result<()> {
        if paths.is_empty() {
            return Ok(());
        }
        let bulk = self.bulk.load(Ordering::Acquire);
        mutation.release_paths();
        mutation.with_connection(|connection| {
            let domain_id = match domain {
                Some(domain) => match lookup_domain_id(connection.connection(), domain)? {
                    Some(id) => Some(id),
                    None => return Ok(()),
                },
                None => None,
            };
            let filter = if domain_id.is_some() {
                " AND domain_id = ?"
            } else {
                ""
            };
            let mut text = SymbolText::default();
            for batch in paths.chunks(DELETE_BATCH_SIZE) {
                let placeholders = vec!["?"; batch.len()].join(",");
                let mut arguments: Vec<rusqlite::types::Value> =
                    Vec::with_capacity(batch.len() + usize::from(domain_id.is_some()));
                arguments.extend(batch.iter().map(|path| path.as_ref().to_owned().into()));
                if let Some(id) = domain_id {
                    arguments.push(id.into());
                }
                if !bulk {
                    let existing: Vec<(i64, String, i64, String)> = {
                        let mut select = connection.prepare_cached(&format!(
                            "SELECT id, name, container_id, aliases
                             FROM workspace_symbols
                             WHERE owner_id IN (SELECT id FROM paths WHERE path IN ({placeholders})){filter}"
                        ))?;
                        let rows = select.query_map(
                            rusqlite::params_from_iter(arguments.iter()),
                            |row| {
                                Ok((
                                    row.get::<_, i64>(0)?,
                                    row.get::<_, String>(1)?,
                                    row.get::<_, i64>(2)?,
                                    row.get::<_, String>(3)?,
                                ))
                            },
                        )?;
                        rows.collect::<rusqlite::Result<Vec<_>>>()
                            .context("read workspace symbols for FTS removal")?
                    };
                    if !existing.is_empty() {
                        let container_ids: Vec<i64> =
                            existing.iter().map(|&(_, _, container_id, _)| container_id).collect();
                        let containers = load_container_names(connection.connection(), &container_ids)?;
                        let mut delete_fts =
                            connection.prepare_cached(WORKSPACE_SYMBOL_FTS_DELETE)?;
                        for (id, name, container_id, aliases) in &existing {
                            let container = containers
                                .get(container_id)
                                .map(String::as_str)
                                .unwrap_or("");
                            let leaf = workspace_symbol_leaf_name(container);
                            let search_text = index_text_into(&mut text, name, leaf, aliases);
                            delete_fts
                                .execute(rusqlite::params![id, search_text])
                                .context("delete workspace symbol search rows")?;
                        }
                    }
                }
                connection
                    .prepare_cached(&format!("DELETE FROM workspace_symbols WHERE owner_id IN (SELECT id FROM paths WHERE path IN ({placeholders})){filter}"))?
                    .execute(rusqlite::params_from_iter(arguments.iter()))
                    .context("delete workspace symbols")?;
            }
            Ok(())
        })
    }

    pub fn clear_in(&self, mutation: &Mutation) -> Result<()> {
        mutation.release_paths();
        mutation.with_connection(|connection| {
            connection.connection().execute_batch(
                "INSERT INTO workspace_symbols_fts(workspace_symbols_fts) VALUES('delete-all');
                 DELETE FROM workspace_symbols;
                 DELETE FROM workspace_symbol_containers;
                 DELETE FROM workspace_symbol_domains;
                 DELETE FROM workspace_symbol_meta;",
            )?;
            Ok(())
        })
    }

    pub fn query(&self, query: &str, limit: usize) -> Result<Vec<WorkspaceSymbol>> {
        self.query_with_options(query, limit, &WorkspaceSymbolQueryOptions::default())
    }

    /// Ranked symbols matching `query`: FTS candidates ordered by priority,
    /// re-ranked by textual relevance, then priority, name, container, path.
    pub fn query_with_options(
        &self,
        query: &str,
        limit: usize,
        options: &WorkspaceSymbolQueryOptions,
    ) -> Result<Vec<WorkspaceSymbol>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let query = query.trim();
        let candidate_limit = (limit.saturating_mul(8)).clamp(1000, 8000) as i64;
        let matched = if query.is_empty() {
            String::new()
        } else {
            let matched = workspace_symbol_match_query(query);
            if matched.is_empty() {
                return Ok(Vec::new());
            }
            matched
        };
        let excluded_domains = normalize_excluded_domains(&options.excluded_domains);

        let mut ranked: Vec<(usize, WorkspaceSymbol)> = self
            .read(|connection| {
                let excluded_ids = lookup_domain_ids(connection, &excluded_domains)?;
                let mut sql = String::from(
                    "SELECT s.name, s.container_id, s.aliases,
                        CASE WHEN s.file_path = '' THEN o.path ELSE s.file_path END,
                        COALESCE(d.name, ''), s.kind, s.priority, s.start_line, s.start_character,
                        s.end_line, s.end_character
                    FROM workspace_symbols s
                    JOIN paths o ON o.id = s.owner_id
                    LEFT JOIN workspace_symbol_domains d ON d.id = s.domain_id",
                );
                let mut arguments: Vec<rusqlite::types::Value> = Vec::new();
                if matched.is_empty() {
                    if !excluded_ids.is_empty() {
                        sql.push_str(" WHERE s.domain_id NOT IN (");
                        sql.push_str(&vec!["?"; excluded_ids.len()].join(","));
                        sql.push(')');
                        arguments.extend(excluded_ids.into_iter().map(Into::into));
                    }
                } else {
                    sql.push_str(
                        " JOIN workspace_symbols_fts ON workspace_symbols_fts.rowid = s.id
                          WHERE workspace_symbols_fts MATCH ?",
                    );
                    arguments.push(matched.clone().into());
                    if !excluded_ids.is_empty() {
                        sql.push_str(" AND s.domain_id NOT IN (");
                        sql.push_str(&vec!["?"; excluded_ids.len()].join(","));
                        sql.push(')');
                        arguments.extend(excluded_ids.into_iter().map(Into::into));
                    }
                }
                // Ties (same name) are broken by location so results do not depend
                // on storage order.
                sql.push_str(
                    " ORDER BY s.priority DESC, s.name, o.path, s.file_path, s.start_line, s.start_character, s.id LIMIT ?",
                );
                arguments.push(candidate_limit.into());

                struct RawSymbolRow {
                    name: String,
                    container_id: i64,
                    encoded_aliases: String,
                    path: String,
                    domain: String,
                    kind: i32,
                    priority: i32,
                    range: WorkspaceSymbolRange,
                }

                let mut statement = connection.prepare_cached(&sql)?;
                let raw_rows: Vec<RawSymbolRow> = statement
                    .query_map(rusqlite::params_from_iter(arguments), |row| {
                        Ok(RawSymbolRow {
                            name: row.get(0)?,
                            container_id: row.get(1)?,
                            encoded_aliases: row.get(2)?,
                            path: row.get(3)?,
                            domain: row.get(4)?,
                            kind: row.get(5)?,
                            priority: row.get(6)?,
                            range: WorkspaceSymbolRange {
                                start: WorkspaceSymbolPosition {
                                    line: row.get(7)?,
                                    character: row.get(8)?,
                                },
                                end: WorkspaceSymbolPosition {
                                    line: row.get(9)?,
                                    character: row.get(10)?,
                                },
                            },
                        })
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                let container_ids: Vec<i64> = raw_rows
                    .iter()
                    .map(|row| row.container_id)
                    .filter(|&id| id > 0)
                    .collect();
                let containers = load_container_names(connection, &container_ids)?;
                Ok(raw_rows
                    .into_iter()
                    .map(|row| {
                        let container_name = containers
                            .get(&row.container_id)
                            .cloned()
                            .unwrap_or_default();
                        let aliases = decode_workspace_symbol_aliases(
                            &row.encoded_aliases,
                            &row.name,
                            &container_name,
                        );
                        WorkspaceSymbol {
                            name: row.name,
                            container_name,
                            aliases,
                            path: row.path,
                            domain: row.domain,
                            kind: WorkspaceSymbolKind(row.kind),
                            priority: row.priority,
                            range: row.range,
                        }
                    })
                    .collect::<Vec<_>>())
            })
            .context("query workspace symbols")?
            .into_iter()
            .map(|symbol| (workspace_symbol_text_score(query, &symbol), symbol))
            .collect();
        ranked.sort_by(|(left_score, left), (right_score, right)| {
            left_score
                .cmp(right_score)
                .then_with(|| right.priority.cmp(&left.priority))
                .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
                .then_with(|| left.container_name.cmp(&right.container_name))
                .then_with(|| left.path.cmp(&right.path))
        });
        ranked.truncate(limit);
        Ok(ranked.into_iter().map(|(_, symbol)| symbol).collect())
    }
}

const WORKSPACE_SYMBOL_INSERT: &str = "INSERT INTO workspace_symbols(
        owner_id, file_path, name, container_id, aliases, domain_id,
        kind, priority, start_line, start_character, end_line, end_character
    ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)";

const WORKSPACE_SYMBOL_FTS_INSERT: &str =
    "INSERT INTO workspace_symbols_fts(rowid, search_text) VALUES (?, ?)";

const WORKSPACE_SYMBOL_FTS_DELETE: &str = "INSERT INTO workspace_symbols_fts(workspace_symbols_fts, rowid, search_text) VALUES('delete', ?, ?)";

fn rebuild_fts(connection: &Connection) -> Result<()> {
    connection
        .execute_batch(
            "INSERT INTO workspace_symbols_fts(workspace_symbols_fts) VALUES('delete-all')",
        )
        .context("clear workspace symbol FTS")?;
    let containers = ContainerLeafIndex::load(connection)?;
    let mut select =
        connection.prepare("SELECT id, name, container_id, aliases FROM workspace_symbols")?;
    let mut insert = connection.prepare_cached(WORKSPACE_SYMBOL_FTS_INSERT)?;
    let mut text = SymbolText::default();
    let mut leaf_scratch = String::new();
    let mut rows = select.query([])?;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        let name = row.get_ref(1)?.as_str().map_err(rusqlite::Error::from)?;
        let container_id: i64 = row.get(2)?;
        let aliases = row.get_ref(3)?.as_str().map_err(rusqlite::Error::from)?;
        let leaf = containers.leaf_name(container_id, &mut leaf_scratch);
        let search_text = index_text_into(&mut text, name, leaf, aliases);
        insert
            .execute(rusqlite::params![id, search_text])
            .context("rebuild workspace symbol FTS")?;
    }
    connection
        .execute_batch(
            "INSERT INTO workspace_symbols_fts(workspace_symbols_fts) VALUES('optimize')",
        )
        .context("optimize workspace symbol FTS")?;
    Ok(())
}

fn normalize_excluded_domains(domains: &[String]) -> Vec<String> {
    let mut ordered: Vec<String> = domains
        .iter()
        .map(|domain| domain.trim())
        .filter(|domain| !domain.is_empty())
        .map(str::to_owned)
        .collect();
    ordered.sort();
    ordered.dedup();
    ordered
}

fn lookup_domain_id(connection: &Connection, domain: &str) -> Result<Option<i64>> {
    if domain.is_empty() {
        return Ok(Some(0));
    }
    let mut statement =
        connection.prepare_cached("SELECT id FROM workspace_symbol_domains WHERE name = ?1")?;
    match statement.query_row([domain], |row| row.get::<_, i64>(0)) {
        Ok(id) => Ok(Some(id)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(error) => Err(Error::from(error)),
    }
}

fn lookup_domain_ids(connection: &Connection, domains: &[String]) -> Result<Vec<i64>> {
    if domains.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = vec!["?"; domains.len()].join(",");
    let mut statement = connection.prepare_cached(&format!(
        "SELECT id FROM workspace_symbol_domains WHERE name IN ({placeholders})"
    ))?;
    let rows = statement.query_map(
        rusqlite::params_from_iter(domains.iter().map(String::as_str)),
        |row| row.get::<_, i64>(0),
    )?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(Error::from)
}

fn workspace_symbol_text_score(query: &str, symbol: &WorkspaceSymbol) -> usize {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return 4;
    }
    let mut best = 5;
    let values = [symbol.name.as_str(), symbol.container_name.as_str()]
        .into_iter()
        .chain(symbol.aliases.iter().map(String::as_str));
    for value in values {
        let value = value.to_lowercase();
        let score = if value == query {
            0
        } else if value.starts_with(&query) {
            1
        } else if value.contains(&query) {
            2
        } else {
            3
        };
        best = best.min(score);
    }
    best
}

fn workspace_symbol_match_query(query: &str) -> String {
    let terms = identifier_words(query);
    if terms.is_empty() {
        return String::new();
    }
    if query
        .chars()
        .all(|character| character.is_alphabetic() || character.is_numeric())
    {
        return format!("{}*", terms.concat().to_lowercase());
    }
    // Identifier words never contain FTS operators or punctuation, so each
    // can use SQLite's unquoted prefix form.
    terms
        .iter()
        .map(|term| format!("{}*", term.to_lowercase()))
        .collect::<Vec<_>>()
        .join(" AND ")
}

#[cfg(test)]
mod tests;

/// Whether the catalog predates the compact schema (interned containers,
/// domains, and contentless FTS5) and must be rebuilt.
fn catalog_uses_legacy_schema(connection: &Connection) -> rusqlite::Result<bool> {
    let mut statement = connection.prepare("PRAGMA table_info(workspace_symbols)")?;
    let names = statement.query_map([], |row| row.get::<_, String>(1))?;
    let mut has_columns = false;
    let mut has_container_id = false;
    let mut has_domain_id = false;
    for name in names {
        has_columns = true;
        match name?.as_str() {
            "container_id" => has_container_id = true,
            "domain_id" => has_domain_id = true,
            _ => {}
        }
    }
    if has_columns && (!has_container_id || !has_domain_id) {
        return Ok(true);
    }
    let fts_sql: Option<String> = connection
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'workspace_symbols_fts'",
            [],
            |row| row.get(0),
        )
        .map(Some)
        .or_else(|error| match error {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            other => Err(other),
        })?;
    Ok(fts_sql.is_some_and(|sql| !sql.to_ascii_lowercase().contains("fts5")))
}
