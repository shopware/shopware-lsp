//! Tests of the Symfony analyzer group.

mod console_tests;
mod embedded_tests;

use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_php::PhpIndex;
use tempfile::TempDir;

pub(super) fn tempdir() -> TempDir {
    tempfile::tempdir().unwrap()
}

pub(super) fn open_php() -> (TempDir, PhpIndex) {
    let dir = tempdir();
    let index = PhpIndex::open(dir.path(), None).unwrap();
    (dir, index)
}

pub(super) fn index_file(indexer: &dyn Indexer, path: &str, source: &str) {
    indexer
        .index(&ParsedFile::new(path, source.as_bytes().to_vec()))
        .unwrap();
}
