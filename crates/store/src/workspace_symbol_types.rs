//! Language-neutral workspace symbol types and narrow persistence-layer
//! capability traits implemented by `swlsp-indexer`.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use swlsp_syntax::TextRange;

use crate::ParsedFile;
use crate::error::{CancelToken, Result};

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

#[derive(Debug, Clone, Default)]
pub struct WorkspaceSymbolQueryOptions {
    pub excluded_domains: Vec<String>,
}

/// Narrow sink used by [`crate::Indexer::refresh_workspace_symbols`] so domain
/// indexers do not depend on the full FTS catalog implementation.
pub trait WorkspaceSymbolSink: Send + Sync {
    /// Names currently published by one domain for the supplied owners.
    fn domain_names(&self, domain: &str, paths: &[&str]) -> Result<HashMap<String, Vec<String>>>;

    /// Update one contributor's rows without removing other symbols owned by
    /// the same files.
    fn replace_domain(
        &self,
        cancel: &CancelToken,
        domain: &str,
        files: &[WorkspaceSymbolDocument],
    ) -> Result<()>;
}

/// Reports whether the workspace index has completed at least one full pass.
pub trait IndexReadiness: Send + Sync {
    fn ready(&self) -> Result<bool>;
}

/// Indexed workspace paths below a directory (implemented by the scanner).
pub trait ResourcePathLookup: Send + Sync {
    fn resource_paths(&self, directory: &str, limit: usize) -> Result<Vec<String>>;
}
