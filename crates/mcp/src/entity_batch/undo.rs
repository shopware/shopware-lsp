//! Taking back the writes of a call that is refused half way.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use swlsp_cli_core::CliError;
use swlsp_lsp_protocol::WorkspaceEdit;

use super::super::scaffold::edit_uris;

/// What the touched files held before the first write.
#[derive(Default)]
pub(super) struct Undo {
    /// The content by path; `None` for a file that did not exist.
    files: BTreeMap<PathBuf, Option<Vec<u8>>>,
    directories: BTreeSet<PathBuf>,
}

impl Undo {
    pub(super) fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub(super) fn remember(&mut self, edit: &WorkspaceEdit) -> Result<(), CliError> {
        for uri in edit_uris(edit) {
            let path = swlsp_uriutil::path(uri)
                .map_err(|error| CliError::fail(format!("resolve {uri:?}: {error}")))?;
            let path = PathBuf::from(path);
            if self.files.contains_key(&path) {
                continue;
            }
            let content = match std::fs::read(&path) {
                Ok(content) => Some(content),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => {
                    return Err(CliError::fail(format!("read {}: {error}", path.display())));
                }
            };
            self.directories.extend(
                path.ancestors()
                    .skip(1)
                    .take_while(|directory| !directory.exists())
                    .map(Path::to_path_buf),
            );
            self.files.insert(path, content);
        }
        Ok(())
    }

    /// Returns the files that could not be restored.
    pub(super) fn restore(&self) -> Vec<String> {
        let mut left = Vec::new();
        for (path, content) in &self.files {
            let restored = match content {
                Some(content) => std::fs::write(path, content),
                None => match std::fs::remove_file(path) {
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    result => result,
                },
            };
            if let Err(error) = restored {
                left.push(format!("{} ({error})", path.display()));
            }
        }
        // Children sort after their parents. A directory that holds something
        // else by now stays.
        for directory in self.directories.iter().rev() {
            let _ = std::fs::remove_dir(directory);
        }
        left
    }

    pub(super) fn uris(&self) -> Vec<String> {
        self.files
            .keys()
            .map(|path| swlsp_uriutil::file_uri(&path.to_string_lossy()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_files_and_directories() {
        let root = tempfile::tempdir().unwrap();
        let changed = root.path().join("services.yaml");
        let created = root.path().join("src/Content/Post/Post.php");
        std::fs::write(&changed, "before").unwrap();
        let uri = |path: &Path| swlsp_uriutil::file_uri(&path.to_string_lossy());
        let edit = WorkspaceEdit {
            changes: [(uri(&changed), Vec::new()), (uri(&created), Vec::new())].into(),
            ..WorkspaceEdit::default()
        };
        let mut undo = Undo::default();
        undo.remember(&edit).unwrap();
        std::fs::create_dir_all(created.parent().unwrap()).unwrap();
        std::fs::write(&created, "new").unwrap();
        std::fs::write(&changed, "after").unwrap();
        // The first content counts, not the one of a later write.
        undo.remember(&edit).unwrap();
        assert!(undo.restore().is_empty());
        assert_eq!(std::fs::read_to_string(&changed).unwrap(), "before");
        assert!(!root.path().join("src").exists());
    }
}
