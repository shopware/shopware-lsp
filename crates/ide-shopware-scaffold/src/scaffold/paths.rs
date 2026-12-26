//! Filesystem path and file helpers for scaffold targets.

use std::io;

pub(crate) use swlsp_uriutil::filepath::{
    abs, base, clean, dir, ext, join, rel, rel_within, to_slash,
};

/// `path` with every symbolic link resolved and Windows verbatim prefixes
/// stripped, or `None` when it does not exist or cannot be resolved.
pub(crate) fn canonical_path(path: &str) -> Option<String> {
    swlsp_uriutil::filepath::canonicalize(path).ok()
}

/// Resolves symlinks in `path`, or in its nearest existing ancestor when
/// `path` does not exist yet, preserving the trailing non-existent segments.
pub(crate) fn resolved_directory_path(path: &str) -> String {
    let path = clean(path);
    let mut probe = path.clone();
    let mut suffix: Vec<String> = Vec::new();
    loop {
        if std::fs::symlink_metadata(&probe).is_ok() {
            if let Some(mut resolved) = canonical_path(&probe) {
                for part in suffix.iter().rev() {
                    resolved = join(&[&resolved, part]);
                }
                return clean(&resolved);
            }
            break;
        }
        let parent = dir(&probe);
        if parent == probe {
            break;
        }
        suffix.push(base(&probe));
        probe = parent;
    }
    path
}

/// A failed filesystem operation on `path`.
#[derive(Debug, thiserror::Error)]
#[error("cannot {action} {path}: {source}")]
pub(crate) struct FileError {
    action: &'static str,
    path: String,
    #[source]
    source: io::Error,
}

impl FileError {
    pub(crate) fn new(action: &'static str, path: &str, source: io::Error) -> Self {
        Self {
            action,
            path: path.to_owned(),
            source,
        }
    }
}

pub(crate) enum Stat {
    Exists(std::fs::Metadata),
    Missing,
    Failed(io::Error),
}

/// The metadata of `path`, telling a missing path apart from other failures.
pub(crate) fn stat(path: &str) -> Stat {
    match std::fs::metadata(path) {
        Ok(metadata) => Stat::Exists(metadata),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Stat::Missing,
        Err(error) => Stat::Failed(error),
    }
}

/// The content of `path` (invalid UTF-8 replaced), or `None` when it does
/// not exist.
pub(crate) fn read_file(path: &str) -> Result<Option<String>, FileError> {
    match std::fs::read(path) {
        Ok(content) => Ok(Some(String::from_utf8_lossy(&content).into_owned())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(FileError::new("read", path, error)),
    }
}
