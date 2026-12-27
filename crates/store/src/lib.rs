//! Workspace persistence, indexer contracts, and cache management.
//!
//! - [`Store`] is the single namespaced SQLite database of a workspace; a
//!   [`Mutation`] is its one coordinated write transaction.
//! - [`DataIndexer`] is the generic per-path repository on top of it.
//! - [`ParsedFile`] is the immutable per-file input shared across indexers.
//! - [`Indexer`] and its capability traits define the domain indexer contract.
//! - Cache resolution, versioning, listing, and clearing live here so both the
//!   LSP server and CLI can manage caches without loading workspace domains.

mod cache;
mod cache_manage;
mod dataindex;
mod error;
mod filetypes;
mod indexer;
mod msgpack;
mod parsed_file;
mod paths;
mod revisioned;
mod store;
mod value_codec;
mod version;
mod workspace_symbol_types;

pub use cache::{
    CACHE_DIR_ENV, CacheDirError, PlatformCacheDirError, project_cache_folder,
    project_cache_folder_in, user_cache_dir,
};
pub use cache_manage::{
    CacheEntry, CacheState, CacheUse, ClearError, ClearReport, ClearScope, caches_dir,
    clear_caches, list_caches,
};
pub use dataindex::{
    DataIndexer, clear_codec_buffers, decode_value, encode_value, path_fingerprint,
};
pub use error::{CancelToken, Error, Result, ResultExt};
pub use filetypes::{is_scanned_path, language_for_path};
pub use indexer::{
    BatchIndexer, Indexer, Prepared, PreparingIndexer, SupplementalPathIndexer,
    SupplementalSyntaxIndexer, TransactionalClearer, TransactionalRemover,
    WorkspaceSymbolContributor,
};
pub use parsed_file::ParsedFile;
pub use paths::should_skip_relative_path;
pub use revisioned::Revisioned;
pub use store::{Mutation, MutationCache, MutationConnection, Store};
pub use version::{
    INDEX_VERSION, cache_version_current, check_and_migrate_cache, check_and_migrate_configuration,
    index_version_marker,
};
pub use workspace_symbol_types::{
    IndexReadiness, ResourcePathLookup, WORKSPACE_SYMBOL_PRIORITY_FRAMEWORK,
    WORKSPACE_SYMBOL_PRIORITY_FRAMEWORK_MEMBER, WORKSPACE_SYMBOL_PRIORITY_PHP_GLOBAL,
    WORKSPACE_SYMBOL_PRIORITY_PHP_MEMBER, WORKSPACE_SYMBOL_PRIORITY_PHP_TYPE, WorkspaceSymbol,
    WorkspaceSymbolDocument, WorkspaceSymbolKind, WorkspaceSymbolPosition,
    WorkspaceSymbolQueryOptions, WorkspaceSymbolRange, WorkspaceSymbolSink,
};

/// Internal helpers shared with `swlsp-indexer`. Not a public API.
#[doc(hidden)]
pub mod internal {
    pub use crate::dataindex::{clear_message_pack_buffers, in_clause_sql};
    pub use crate::paths::{
        SEPARATOR, SEPARATOR_STR, clean, ext, has_ext_fold, join, path_within, relative_path_within,
    };
    pub use crate::store::{apply_pragmas, lock, read_lock, write_lock};
}

#[cfg(test)]
mod tests;
