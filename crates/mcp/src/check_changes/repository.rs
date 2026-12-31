//! What git says about the working tree: which files differ from a revision
//! and what they held there.

use std::path::Path;
use std::process::Command;

use swlsp_uriutil::filepath;

/// Directories whose entries are often repositories of their own, ignored by
/// the repository of the shop.
const EXTENSION_DIRECTORIES: [&str; 3] = ["custom/plugins", "custom/static-plugins", "custom/apps"];

/// The tree without files, the base of a repository without commits.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

#[derive(Debug, thiserror::Error)]
pub(super) enum GitError {
    #[error("run git: {0}")]
    Spawn(#[source] std::io::Error),
    #[error("git: {0}")]
    Failed(String),
    #[error("{0} is not a revision of this repository")]
    UnknownRevision(String),
}

/// A checkout, seen from `directory`, which is its root or below it.
pub(super) struct Repository {
    pub directory: String,
}

/// A file that differs from the base.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct ChangedFile {
    pub path: String,
    /// Where the base has the file: elsewhere for a renamed file, nowhere for
    /// a new one.
    pub base_path: Option<String>,
    pub deleted: bool,
}

impl Repository {
    /// The repositories with files below `directory`: the one it belongs to
    /// and those of single extensions.
    pub fn below(directory: &str) -> Vec<Self> {
        let mut directories = Vec::new();
        if Path::new(directory)
            .ancestors()
            .any(|ancestor| ancestor.join(".git").exists())
        {
            directories.push(directory.to_owned());
        }
        for extensions in EXTENSION_DIRECTORIES {
            let Ok(entries) = std::fs::read_dir(Path::new(directory).join(extensions)) else {
                continue;
            };
            directories.extend(
                entries
                    .filter_map(Result::ok)
                    .map(|entry| entry.path())
                    .filter(|path| path.join(".git").exists())
                    .map(|path| filepath::clean(&path.to_string_lossy())),
            );
        }
        directories.sort();
        directories
            .into_iter()
            .map(|directory| Self { directory })
            .collect()
    }

    fn git(&self, arguments: &[&str]) -> Result<Vec<u8>, GitError> {
        let output = Command::new("git")
            // Only reads, also next to a git command of the user.
            .args(["--no-optional-locks", "-c", "core.fsmonitor=false"])
            .args(arguments)
            .current_dir(&self.directory)
            .output()
            .map_err(GitError::Spawn)?;
        if output.status.success() {
            return Ok(output.stdout);
        }
        let error = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        Err(GitError::Failed(error))
    }

    /// The commit to compare with: the newest one `revision` and the checkout
    /// share, so that commits added to a main branch meanwhile do not count.
    pub fn base(&self, revision: &str) -> Result<String, GitError> {
        let id = |output: Vec<u8>| String::from_utf8_lossy(&output).trim().to_owned();
        let commit = format!("{revision}^{{commit}}");
        match self.git(&[
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &commit,
        ]) {
            Ok(commit) => {
                let commit = id(commit);
                Ok(self
                    .git(&["merge-base", "HEAD", &commit])
                    .map_or(commit, id))
            }
            Err(GitError::Failed(error)) if error.is_empty() => {
                if revision == "HEAD" {
                    return Ok(EMPTY_TREE.to_owned());
                }
                Err(GitError::UnknownRevision(revision.to_owned()))
            }
            Err(error) => Err(error),
        }
    }

    /// The files that differ from `base`, new ones included unless git
    /// ignores them.
    pub fn changed_files(&self, base: &str) -> Result<Vec<ChangedFile>, GitError> {
        let differences = self.git(&[
            "diff",
            "--name-status",
            "-z",
            "--find-renames",
            "--relative",
            "--no-ext-diff",
            base,
            "--",
        ])?;
        let mut files = self.parse_status(&differences);
        let new = self.git(&["ls-files", "--others", "--exclude-standard", "-z"])?;
        // A directory is another repository.
        files.extend(
            fields(&new)
                .filter(|name| !name.ends_with('/'))
                .map(|name| ChangedFile {
                    path: self.absolute(&name),
                    base_path: None,
                    deleted: false,
                }),
        );
        Ok(files)
    }

    fn parse_status(&self, output: &[u8]) -> Vec<ChangedFile> {
        let mut files = Vec::new();
        let mut fields = fields(output);
        while let (Some(status), Some(name)) = (fields.next(), fields.next()) {
            let path = self.absolute(&name);
            files.push(match status.as_bytes().first() {
                Some(b'A') => ChangedFile {
                    path,
                    base_path: None,
                    deleted: false,
                },
                Some(b'R' | b'C') => {
                    let Some(name) = fields.next() else { break };
                    ChangedFile {
                        path: self.absolute(&name),
                        base_path: Some(path),
                        deleted: false,
                    }
                }
                status => ChangedFile {
                    base_path: Some(path.clone()),
                    path,
                    deleted: status == Some(&b'D'),
                },
            });
        }
        files
    }

    fn absolute(&self, name: &str) -> String {
        filepath::join(&[self.directory.as_str(), name])
    }

    /// What `path` held in `base`.
    pub fn content(&self, base: &str, path: &str) -> Option<String> {
        let relative = filepath::to_slash(&filepath::rel(&self.directory, path).ok()?);
        let content = self
            .git(&["show", "--no-textconv", &format!("{base}:./{relative}")])
            .ok()?;
        Some(String::from_utf8_lossy(&content).into_owned())
    }
}

/// The NUL-separated fields of a `-z` output.
fn fields(output: &[u8]) -> impl Iterator<Item = String> + '_ {
    output
        .split(|byte| *byte == 0)
        .filter(|field| !field.is_empty())
        .map(|field| String::from_utf8_lossy(field).into_owned())
}
