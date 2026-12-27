//! Workspace indexing infrastructure.
//!
//! - [`Store`] and [`DataIndexer`] (re-exported from `swlsp-store`) provide the
//!   shared SQLite database and per-path repositories.
//! - [`FileScanner`] discovers files, detects changes, prepares them outside
//!   the transaction and persists each batch through one mutation. Its
//!   watcher is the only source of filesystem index events.
//! - [`WorkspaceSymbolCatalog`] is the FTS-backed workspace symbol search.

mod directory_roots;
mod path_exclusions;
mod phar_sources;
mod scanner;
mod scanner_index;
mod vendor_packages;
mod watcher;
mod workspace_symbols;

pub use path_exclusions::PathExclusions;
pub use scanner::{
    DEFAULT_MAX_FILE_SIZE_BYTES, FileScanner, FileScannerStats, FileSizeStats, IndexProgress,
    MAXIMUM_SOURCE_FILE_BYTES, SkippedFileStats,
};
pub use swlsp_store::*;
pub use vendor_packages::VendorPackages;
pub use workspace_symbols::WorkspaceSymbolCatalog;

#[cfg(test)]
pub(crate) use swlsp_store::internal as paths;

#[cfg(test)]
mod tests;
