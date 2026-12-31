mod entity_pages;
mod entity_schema;
mod entity_spec_completion;
mod shopware;
mod symfony;
mod test_setup;

use std::path::Path;

/// Creates a directory symlink. On Windows without Developer Mode or elevation
/// this returns `false` so local unprivileged test runs can skip symlink checks.
pub(super) fn try_symlink_dir(original: impl AsRef<Path>, link: impl AsRef<Path>) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(original, link).unwrap();
        true
    }
    #[cfg(windows)]
    {
        const ERROR_PRIVILEGE_NOT_HELD: i32 = 1314;
        match std::os::windows::fs::symlink_dir(original, link) {
            Ok(()) => true,
            Err(error)
                if error.kind() == std::io::ErrorKind::PermissionDenied
                    || error.raw_os_error() == Some(ERROR_PRIVILEGE_NOT_HELD) =>
            {
                false
            }
            Err(error) => panic!("create directory symlink: {error}"),
        }
    }
}

use serde::Serialize;
use serde_json::Value;
use swlsp_lsp::Context;
use swlsp_php::PhpIndex;
use swlsp_store::{Indexer, ParsedFile};

pub(super) fn ctx() -> Context {
    Context::background()
}

pub(super) fn path_string(path: impl AsRef<Path>) -> String {
    path.as_ref().to_string_lossy().into_owned()
}

pub(super) fn raw<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap()
}

pub(super) fn write(path: impl AsRef<Path>, content: &str) {
    let path = path.as_ref();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

pub(super) fn php_index(cache: &Path) -> PhpIndex {
    PhpIndex::open(cache, None).unwrap()
}

pub(super) fn index_source(indexer: &dyn Indexer, path: impl AsRef<Path>, source: &str) {
    indexer
        .index(&ParsedFile::new(
            path_string(path),
            source.as_bytes().to_vec(),
        ))
        .unwrap();
}

/// Concatenates every inserted text of a workspace edit.
pub(super) fn edit_text(edit: &swlsp_lsp_protocol::WorkspaceEdit) -> String {
    let mut text = String::new();
    for change in &edit.document_changes {
        for edit in &change.edits {
            text.push_str(&edit.new_text);
        }
    }
    text
}
