//! `check` with a baseline: findings that are already known are hidden, and
//! `--update-baseline` records those there are.
//!
//! A baseline belongs to one directory: an extension of a Shopware project,
//! or the workspace. An extension keeps its own, so that the file it commits
//! is also found when CI puts it into a Shopware project.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use swlsp_projectconfig::{BASELINE_RELATIVE_PATH, Baseline};
use swlsp_uriutil::filepath;

use crate::CliError;
use crate::only::Selection;
use crate::session::DiagnosticOutput;
use crate::workspace_commands::code_text;

const EXTENSION_DIRECTORIES: [&str; 3] = ["custom/plugins", "custom/static-plugins", "custom/apps"];

/// The baselines of one `check` run, by the directory they belong to.
pub(crate) struct Baselines {
    root: String,
    /// Siblings share the same ancestor search for the duration of a check.
    owners: HashMap<PathBuf, String>,
    known: BTreeMap<String, Baseline>,
    hidden: usize,
    /// Known findings that are gone.
    gone: usize,
}

impl Baselines {
    /// Loads the baselines of `files`, all below `root` or outside of it.
    pub(crate) fn load(root: &str, files: &[String]) -> Result<Self, CliError> {
        let mut baselines = Self {
            root: root.to_owned(),
            owners: HashMap::new(),
            known: BTreeMap::new(),
            hidden: 0,
            gone: 0,
        };
        let owners: BTreeSet<String> = files
            .iter()
            .filter_map(|file| baselines.owner(file))
            .collect();
        for owner in owners {
            let path = file_of(&owner);
            let text = match std::fs::read_to_string(&path) {
                Ok(text) => text,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(CliError::fail(format!("read {path}: {error}"))),
            };
            let baseline = Baseline::decode(&text)
                .map_err(|error| CliError::fail(format!("read {path}: {error}")))?;
            baselines.known.insert(owner, baseline);
        }
        Ok(baselines)
    }

    /// The directory whose baseline covers `file`: the nearest one that has
    /// a baseline, otherwise the extension the file is in, otherwise the
    /// workspace root. `None` outside of the workspace.
    fn owner(&mut self, file: &str) -> Option<String> {
        let parent = Path::new(file).parent()?;
        if let Some(owner) = self.owners.get(parent) {
            return Some(owner.clone());
        }
        let owner = self.find_owner(file, parent)?;
        self.owners.insert(parent.to_owned(), owner.clone());
        Some(owner)
    }

    fn find_owner(&self, file: &str, parent: &Path) -> Option<String> {
        let relative = filepath::to_slash(&filepath::rel_within(&self.root, file)?);
        let existing = parent
            .ancestors()
            .map(|directory| directory.to_string_lossy().into_owned())
            .take_while(|directory| filepath::rel_within(&self.root, directory).is_some())
            .find(|directory| Path::new(&file_of(directory)).is_file());
        if existing.is_some() {
            return existing;
        }
        let extension = EXTENSION_DIRECTORIES.iter().find_map(|directory| {
            let (name, _) = relative
                .strip_prefix(directory)?
                .strip_prefix('/')?
                .split_once('/')?;
            Some(filepath::join(&[self.root.as_str(), directory, name]))
        });
        Some(extension.unwrap_or_else(|| self.root.clone()))
    }

    /// Removes the known findings of `file`. A rule with more findings than
    /// the baseline has keeps all of them: which one is new is unknown.
    pub(crate) fn hide(
        &mut self,
        file: &str,
        findings: &mut Vec<DiagnosticOutput>,
        only: Option<&Selection>,
    ) {
        if self.known.is_empty() {
            return;
        }
        let Some(known) = self.owner(file).and_then(|owner| {
            let path = relative_path(&owner, file)?;
            self.known.get(&owner)?.files.get(&path)
        }) else {
            return;
        };
        let counts = count(findings.iter());
        for (rule, known) in known {
            if only.is_some_and(|only| !only.contains(rule)) {
                continue;
            }
            let current = counts.get(rule).copied().unwrap_or_default();
            self.gone += known.saturating_sub(current);
        }
        let before = findings.len();
        findings.retain(|finding| {
            let rule = rule(finding);
            counts[&rule] > known.get(&rule).copied().unwrap_or_default()
        });
        self.hidden += before - findings.len();
    }

    /// What was hidden and what the baseline has too much, for below the
    /// summary.
    pub(crate) fn summary(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if self.hidden > 0 {
            lines.push(format!(
                "{} hidden by the baseline (--no-baseline shows them)",
                problems(self.hidden)
            ));
        }
        if self.gone > 0 {
            lines.push(format!(
                "{} of the baseline no longer found (--update-baseline removes them)",
                problems(self.gone)
            ));
        }
        lines
    }

    /// Replaces what the baselines know about the checked files, and drops
    /// files that no longer exist. With `only`, other rules keep their
    /// numbers. Returns one line per baseline.
    pub(crate) fn update(
        mut self,
        checked: &[String],
        findings: &[DiagnosticOutput],
        only: Option<&Selection>,
    ) -> Result<Vec<String>, CliError> {
        let mut by_file: BTreeMap<String, Vec<&DiagnosticOutput>> = BTreeMap::new();
        for finding in findings {
            let path = swlsp_uriutil::path(&finding.uri).unwrap_or_else(|_| finding.uri.clone());
            by_file.entry(path).or_default().push(finding);
        }
        let mut owners = BTreeSet::new();
        for file in checked {
            let Some((owner, path)) = self
                .owner(file)
                .and_then(|owner| relative_path(&owner, file).map(|path| (owner, path)))
            else {
                return Err(CliError::fail(format!(
                    "{file} is outside of the workspace {}: it has no baseline",
                    self.root
                )));
            };
            let baseline = self.known.entry(owner.clone()).or_default();
            owners.insert(owner);
            let mut rules = baseline.files.remove(&path).unwrap_or_default();
            rules.retain(|rule, _| only.is_some_and(|only| !only.contains(rule)));
            rules.extend(count(by_file.get(file).into_iter().flatten().copied()));
            if !rules.is_empty() {
                baseline.files.insert(path, rules);
            }
        }
        let mut lines = Vec::new();
        for owner in owners {
            let baseline = self.known.entry(owner.clone()).or_default();
            baseline
                .files
                .retain(|path, _| Path::new(&owner).join(path).exists());
            let path = file_of(&owner);
            let failed = |error| CliError::fail(format!("write {path}: {error}"));
            if baseline.files.is_empty() {
                match std::fs::remove_file(&path) {
                    Ok(()) => lines.push(format!("Removed {path}: no problems left")),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(failed(error)),
                }
                continue;
            }
            let directory = filepath::join(&[owner.as_str(), ".config"]);
            std::fs::create_dir_all(directory).map_err(failed)?;
            std::fs::write(&path, baseline.encode()).map_err(failed)?;
            let total = baseline.files.values().flat_map(BTreeMap::values).sum();
            lines.push(format!("Wrote {} to {path}", problems(total)));
        }
        if lines.is_empty() {
            lines.push("No problems: no baseline is needed".to_owned());
        }
        Ok(lines)
    }
}

fn file_of(owner: &str) -> String {
    filepath::join(&[owner, BASELINE_RELATIVE_PATH])
}

fn relative_path(owner: &str, file: &str) -> Option<String> {
    filepath::rel_within(owner, file).map(|path| filepath::to_slash(&path))
}

fn rule(finding: &DiagnosticOutput) -> String {
    finding
        .diagnostic
        .code
        .as_ref()
        .map_or_else(|| "shopware-lsp".to_owned(), code_text)
}

fn count<'a>(findings: impl IntoIterator<Item = &'a DiagnosticOutput>) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for finding in findings {
        *counts.entry(rule(finding)).or_default() += 1;
    }
    counts
}

fn problems(count: usize) -> String {
    let noun = if count == 1 { "problem" } else { "problems" };
    format!("{} {noun}", swlsp_textutil::number::grouped(count))
}
