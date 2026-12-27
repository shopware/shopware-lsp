//! Tests for Symfony component diagnostic analyzers.

mod asset_tests;
mod doctrine_tests;
mod event;
mod messenger_tests;
mod serializer_tests;
mod validation_tests;

use std::path::Path;
use std::sync::Arc;

use serde_json::Value;
use swlsp_lsp::Problem;
use swlsp_php::PhpIndex;
use swlsp_store::{Indexer, ParsedFile};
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

pub(super) fn p(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub(super) fn php_index(dir: &Path, files: &[(&str, &str)]) -> PhpIndex {
    let php = PhpIndex::open(dir, None).expect("php index");
    for (path, source) in files {
        php.index(&ParsedFile::new(*path, source.as_bytes().to_vec()))
            .expect("index php");
    }
    php
}

pub(super) fn payload(problem: &Problem) -> &serde_json::Map<String, Value> {
    problem
        .payload
        .as_ref()
        .and_then(Value::as_object)
        .expect("object payload")
}

pub(super) fn suggestions(problem: &Problem) -> Vec<String> {
    match problem
        .payload
        .as_ref()
        .and_then(|payload| payload.get("suggestions"))
    {
        Some(Value::Array(values)) => values
            .iter()
            .filter_map(|value| value.as_str().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    }
}
