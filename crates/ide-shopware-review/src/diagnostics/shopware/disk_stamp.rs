//! Revisions for files analyzers read from disk: a stamp changes when the
//! file appears, disappears or is rewritten.

use std::hash::{DefaultHasher, Hash, Hasher};

/// A hash of the file's size and modification time, or of its absence.
pub(crate) fn file_stamp(path: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    path.hash(&mut hasher);
    std::fs::metadata(path)
        .ok()
        .map(|metadata| (metadata.len(), metadata.modified().ok()))
        .hash(&mut hasher);
    hasher.finish()
}
