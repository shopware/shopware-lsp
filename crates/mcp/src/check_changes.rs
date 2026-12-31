//! The check an agent runs before it finishes: what the files changed since
//! a git revision broke, in themselves and in files that refer to them.
//!
//! The index knows the project as it is now, not as it was. So a finding
//! counts as new
//!
//! - in a changed file, when the earlier content of that file does not have
//!   it, and
//! - in any other file, when it mentions something the change touched.
//!
//! Everything else is only counted, so that nothing disappears silently.

mod names;
mod repository;

use std::collections::{BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::json;
use swlsp_indexer::is_scanned_path;
use swlsp_lsp_protocol::{CodeAction, Diagnostic, DocumentSymbol, Position};
use swlsp_uriutil::filepath;

use self::names::{Mentions, TouchedNames, changed_lines, select, words};
use self::repository::{ChangedFile, GitError, Repository};
use super::ToolCall;
use super::tools::bounded_limit;
use swlsp_cli_core::dependencies::notices;
use swlsp_cli_core::features_write::action_kind;
use swlsp_cli_core::session::{
    CliDocument, CliSession, diagnostic_severity_value, text_document_params,
};
use swlsp_cli_core::workspace_commands::{
    code_text, diagnostic_severity, resolve_check_files_with_exclusions, severity_label,
};
use swlsp_cli_core::{Cancel, CliError};

pub(super) const TOOL: &str = "shopware_check_changes";

const DEFAULT_LIMIT: i64 = 50;
const MAXIMUM_LIMIT: i64 = 500;
/// How many files may mention a name before it stops telling anything.
const FILES_PER_NAME: usize = 60;
const MAXIMUM_DEPENDENTS: usize = 200;
/// The similarity from which git takes a file for renamed.
const RENAMED_SIMILARITY: f32 = 0.5;
const FIXES_PER_PROBLEM: usize = 3;

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Input {
    path: String,
    base: String,
    severity: String,
    max_results: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Output {
    base: String,
    severity: String,
    changed_files: Vec<Changed>,
    /// Files checked because they mention something the change touched.
    dependent_files: usize,
    total: usize,
    problems: Vec<Problem>,
    truncated: bool,
    /// Findings in the checked files that the change did not cause.
    earlier_problems: usize,
    notes: Vec<String>,
}

#[derive(Serialize)]
struct Changed {
    path: String,
    change: &'static str,
}

#[derive(Serialize)]
struct Problem {
    path: String,
    line: u32,
    column: u32,
    severity: String,
    code: String,
    message: String,
    /// The changed names the finding is about, where it is not in new code.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    concerns: Vec<String>,
    /// Titles for `shopware_apply_code_action` at this position.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    fixes: Vec<String>,
}

/// A changed file with its two contents. A deleted file has no current one,
/// a new file no earlier one.
struct Change {
    file: ChangedFile,
    before: Option<String>,
    after: Option<String>,
}

pub(super) fn run(runtime: &ToolCall<'_>, input: Input) -> Result<Output, CliError> {
    let path = match input.path.trim() {
        "" => ".",
        path => path,
    };
    let directory = runtime.resolve_path(path)?;
    if !std::path::Path::new(&directory).is_dir() {
        return Err(CliError::fail(format!("{path} is not a directory")));
    }
    let base = match input.base.trim() {
        "" => "HEAD",
        base => base,
    };
    let limit = bounded_limit(
        input.max_results,
        DEFAULT_LIMIT,
        MAXIMUM_LIMIT,
        "maxResults",
    )? as usize;
    let mut notes = Vec::new();
    let mut changes = changes(&directory, base, &mut notes)?;
    changes.sort_by(|left, right| left.file.path.cmp(&right.file.path));
    runtime.with_session(|session| {
        let severity = match input.severity.trim() {
            "" => session.configuration.severity.clone(),
            severity => severity.to_owned(),
        };
        let cutoff = diagnostic_severity(&severity)?;
        let files = resolve_check_files_with_exclusions(
            &session.cancel(),
            &runtime.root,
            std::slice::from_ref(&runtime.root),
            &session.configuration.exclude,
        )?;
        let checked: HashSet<&str> = files.iter().map(String::as_str).collect();
        changes.retain(|change| change.file.deleted || checked.contains(change.file.path.as_str()));
        index(session, &changes)?;
        let paths: Vec<String> = changes
            .iter()
            .map(|change| change.file.path.clone())
            .collect();
        notes.extend(notices(&runtime.root, &paths));

        let names = changes
            .iter()
            .map(|change| touched_names(session, change))
            .collect::<Result<Vec<_>, _>>()?;
        let changed: HashSet<&str> = changes
            .iter()
            .map(|change| change.file.path.as_str())
            .collect();
        let others: Vec<&str> = files
            .iter()
            .map(String::as_str)
            .filter(|file| !changed.contains(file))
            .collect();
        let mentions = mentions(&session.cancel(), &names, &others)?;
        let common: HashSet<&str> = mentions.too_common.iter().map(String::as_str).collect();

        let mut found = Findings::new(limit);
        for (position, change) in changes.iter().enumerate() {
            let mentioned = change.after.as_deref().map(words).into_iter().flatten().collect();
            // What changed here is no news here.
            let elsewhere = names
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != position)
                .map(|(_, names)| names);
            let concerns = Concerns::new(elsewhere, &mentioned, &common);
            check_changed_file(runtime, session, change, cutoff, &concerns, &mut found)?;
        }
        for path in &mentions.files {
            session.with_document(path, |document| {
                let mentioned = words(&document.source).collect();
                let concerns = Concerns::new(names.iter(), &mentioned, &common);
                let findings = session.diagnostics(document, cutoff)?;
                found.add(runtime, session, document, findings, |finding| {
                    concerns
                        .of(document, finding)
                        .map_or(Reason::Earlier, Reason::Concerns)
                })
            })?;
        }

        if !mentions.too_common.is_empty() {
            notes.push(format!(
                "Not every file that mentions these names was checked, because there are too many: {}. If one of them is something you changed, check its directory with shopware_diagnostics.",
                mentions.too_common.join(", ")
            ));
        }
        if changes.is_empty() {
            notes.push(format!(
                "No file this server checks differs from {base}. Pass base, for example the main branch, to check commits too."
            ));
        }
        Ok(Output {
            base: base.to_owned(),
            severity: severity.to_lowercase(),
            changed_files: changes
                .iter()
                .map(|change| Changed {
                    path: runtime.output_path(&change.file.path),
                    change: match (&change.before, &change.after) {
                        (_, None) => "deleted",
                        (None, _) => "added",
                        _ if change.file.base_path.as_ref() != Some(&change.file.path) => "renamed",
                        _ => "modified",
                    },
                })
                .collect(),
            dependent_files: mentions.files.len(),
            truncated: found.total > found.problems.len(),
            total: found.total,
            problems: found.problems,
            earlier_problems: found.earlier,
            notes,
        })
    })
}

/// The changed files of every repository below `directory`.
fn changes(
    directory: &str,
    revision: &str,
    notes: &mut Vec<String>,
) -> Result<Vec<Change>, CliError> {
    let repositories = Repository::below(directory);
    if repositories.is_empty() {
        return Err(CliError::fail(
            "no git repository here, so there is nothing to compare with; use shopware_diagnostics on the files you changed",
        ));
    }
    let mut result = Vec::new();
    let mut failure = None;
    let mut compared = false;
    for repository in &repositories {
        let files = repository
            .base(revision)
            .and_then(|base| Ok((repository.changed_files(&base)?, base)));
        let (files, base) = match files {
            Ok(found) => found,
            Err(error @ GitError::Spawn(_)) => return Err(CliError::fail(error.to_string())),
            Err(error) => {
                notes.push(format!("{} was not checked: {error}", repository.directory));
                failure.get_or_insert(error);
                continue;
            }
        };
        compared = true;
        for file in files.into_iter().filter(|file| is_scanned_path(&file.path)) {
            let after = if file.deleted {
                None
            } else {
                // Also skips what is no file, such as a submodule.
                let Ok(content) = std::fs::read(&file.path) else {
                    continue;
                };
                Some(String::from_utf8_lossy(&content).into_owned())
            };
            let before = file
                .base_path
                .as_ref()
                .and_then(|path| repository.content(&base, path))
                .map(|before| match &after {
                    // Git can store other line ends than it checks out.
                    Some(after) if after.contains("\r\n") && !before.contains("\r\n") => {
                        before.replace('\n', "\r\n")
                    }
                    _ => before,
                });
            result.push(Change {
                file,
                before,
                after,
            });
        }
    }
    pair_renamed(&mut result);
    match failure {
        Some(error) if !compared => Err(CliError::fail(error.to_string())),
        _ => Ok(result),
    }
}

/// Recognizes files that were moved without `git mv`, which git reports as a
/// deleted and a new one: the content is not new then.
fn pair_renamed(changes: &mut Vec<Change>) {
    let (mut deleted, mut kept): (Vec<_>, Vec<_>) = std::mem::take(changes)
        .into_iter()
        .partition(|change| change.after.is_none());
    for change in &mut kept {
        let (None, Some(after)) = (&change.before, &change.after) else {
            continue;
        };
        let extension = filepath::ext(&change.file.path);
        let closest = deleted
            .iter()
            .enumerate()
            .filter(|(_, gone)| filepath::ext(&gone.file.path) == extension)
            .filter_map(|(position, gone)| {
                let share = similarity(gone.before.as_deref()?, after);
                (share >= RENAMED_SIMILARITY).then_some((position, share))
            })
            .max_by(|left, right| left.1.total_cmp(&right.1));
        if let Some((position, _)) = closest {
            let gone = deleted.swap_remove(position);
            change.before = gone.before;
            change.file.base_path = Some(gone.file.path);
        }
    }
    kept.append(&mut deleted);
    *changes = kept;
}

/// The share of lines two contents have in common, from 0 to 1.
fn similarity(before: &str, after: &str) -> f32 {
    let (old, new) = (before.lines().count(), after.lines().count());
    // Not worth comparing when the length alone rules it out.
    let possible = 2.0 * old.min(new) as f32 / (old + new).max(1) as f32;
    if possible < RENAMED_SIMILARITY {
        return 0.0;
    }
    similar::TextDiff::from_lines(before, after).ratio()
}

/// Indexes the changed files now: the file watcher can still be waiting for
/// the last ones the agent wrote.
fn index(session: &CliSession, changes: &[Change]) -> Result<(), CliError> {
    let paths = changes.iter().flat_map(|change| {
        let moved = change
            .file
            .base_path
            .iter()
            .filter(|path| **path != change.file.path);
        std::iter::once(&change.file.path).chain(moved)
    });
    let uris: Vec<String> = paths.map(|path| swlsp_uriutil::file_uri(path)).collect();
    if !uris.is_empty() {
        session.call_raw("shopware/index/files", json!({"uris": uris}))?;
    }
    Ok(())
}

fn touched_names(session: &CliSession, change: &Change) -> Result<TouchedNames, CliError> {
    let base_path = change.file.base_path.as_ref();
    let symbols = |path: &str, source: &Option<String>| match source {
        Some(source) => symbols(session, path, source),
        None => Ok(Vec::new()),
    };
    let before = symbols(base_path.unwrap_or(&change.file.path), &change.before)?;
    let after = symbols(&change.file.path, &change.after)?;
    let mut names = TouchedNames::default();
    let before = (change.before.as_deref().unwrap_or_default(), &before[..]);
    let after = (change.after.as_deref().unwrap_or_default(), &after[..]);
    names.add(&change.file.path, before, after);
    // The old name of a file is gone.
    if let Some(path) = base_path.filter(|path| **path != change.file.path) {
        names.add(path, before, after);
    }
    Ok(names)
}

/// The outline of `source`; empty for a language without one.
fn symbols(
    session: &CliSession,
    path: &str,
    source: &str,
) -> Result<Vec<DocumentSymbol>, CliError> {
    let document = session.open_source(path.to_owned(), source.to_owned())?;
    let symbols = session.call::<Option<Vec<DocumentSymbol>>>(
        "textDocument/documentSymbol",
        text_document_params(&document.uri),
    );
    session.close_document(&document)?;
    Ok(symbols?.unwrap_or_default())
}

/// The files among `others` that mention a touched name.
fn mentions(
    cancel: &Cancel,
    names: &[TouchedNames],
    others: &[&str],
) -> Result<Mentions, CliError> {
    let wanted: HashSet<&str> = names.iter().flat_map(TouchedNames::wanted).collect();
    if wanted.is_empty() {
        return Ok(Mentions::default());
    }
    let mut found = Vec::new();
    for path in others {
        if cancel.is_cancelled() {
            return Err(CliError::cancelled());
        }
        // A file that went away meanwhile mentions nothing.
        let Ok(content) = std::fs::read(path) else {
            continue;
        };
        let content = String::from_utf8_lossy(&content);
        // The word in `wanted`, which outlives the content.
        let mentioned: BTreeSet<&str> = words(&content)
            .filter_map(|word| wanted.get(word).copied())
            .collect();
        if !mentioned.is_empty() {
            found.push(((*path).to_owned(), mentioned.into_iter().collect()));
        }
    }
    Ok(select(&found, FILES_PER_NAME, MAXIMUM_DEPENDENTS))
}

fn check_changed_file(
    runtime: &ToolCall<'_>,
    session: &CliSession,
    change: &Change,
    cutoff: i32,
    concerns: &Concerns<'_>,
    found: &mut Findings,
) -> Result<(), CliError> {
    let Some(after) = &change.after else {
        return Ok(());
    };
    let mut earlier = Vec::new();
    if let Some(before) = &change.before {
        let document = session.open_source(change.file.path.clone(), before.clone())?;
        let findings = session.diagnostics(&document, cutoff);
        session.close_document(&document)?;
        earlier = findings?;
    }
    let before = change.before.as_deref().unwrap_or_default();
    let new_lines = changed_lines(before, after).1;
    let document = session.open_source(change.file.path.clone(), after.clone())?;
    let result = session.diagnostics(&document, cutoff).and_then(|findings| {
        let known = known_findings(before, &earlier, after, &findings, &new_lines);
        found.add(runtime, session, &document, findings, |finding| {
            if !known.contains(&identity(finding)) {
                return Reason::New;
            }
            concerns
                .of(&document, finding)
                .map_or(Reason::Earlier, Reason::Concerns)
        })
    });
    session.close_document(&document)?;
    result
}

type Identity = (Position, Position, String, String);

fn identity(finding: &Diagnostic) -> Identity {
    let (code, message) = kind(finding);
    (
        finding.range.start,
        finding.range.end,
        code,
        message.to_owned(),
    )
}

fn kind(finding: &Diagnostic) -> (String, &str) {
    let code = finding.code.as_ref().map(code_text).unwrap_or_default();
    (code, &finding.message)
}

/// The findings the earlier content has as well. Lines move, so a finding is
/// recognized by its line's text first, and then by its message alone, where
/// those on changed lines are the new ones.
fn known_findings(
    before: &str,
    earlier: &[Diagnostic],
    after: &str,
    findings: &[Diagnostic],
    new_lines: &[u32],
) -> HashSet<Identity> {
    let (before, after): (Vec<&str>, Vec<&str>) =
        (before.lines().collect(), after.lines().collect());
    let line = |lines: &[&str], finding: &Diagnostic| {
        lines
            .get(finding.range.start.line as usize)
            .map(|line| line.trim().to_owned())
            .unwrap_or_default()
    };
    let mut left: HashMap<(String, &str), Vec<String>> = HashMap::new();
    for finding in earlier {
        left.entry(kind(finding))
            .or_default()
            .push(line(&before, finding));
    }
    let mut known = HashSet::new();
    let mut open = Vec::new();
    for finding in findings {
        let Some(lines) = left.get_mut(&kind(finding)) else {
            continue;
        };
        let text = line(&after, finding);
        match lines.iter().position(|earlier| *earlier == text) {
            Some(position) => {
                lines.swap_remove(position);
                known.insert(identity(finding));
            }
            None => open.push(finding),
        }
    }
    open.sort_by_key(|finding| new_lines.contains(&finding.range.start.line));
    for finding in open {
        if let Some(lines) = left.get_mut(&kind(finding))
            && lines.pop().is_some()
        {
            known.insert(identity(finding));
        }
    }
    known
}

/// Finds the touched names in findings.
struct Concerns<'a> {
    names: HashSet<&'a str>,
}

impl<'a> Concerns<'a> {
    /// The names that count in a file that mentions `mentioned`.
    fn new(
        names: impl Iterator<Item = &'a TouchedNames>,
        mentioned: &'a HashSet<&str>,
        common: &HashSet<&str>,
    ) -> Self {
        Self {
            names: names
                .flat_map(|names| names.concerning(mentioned))
                .filter(|name| !common.contains(name))
                .collect(),
        }
    }

    /// The names in the message or the marked text of `finding`.
    fn of(&self, document: &CliDocument, finding: &Diagnostic) -> Option<Vec<String>> {
        let marked = marked_text(&document.source, finding);
        let names: BTreeSet<&str> = words(&finding.message)
            .chain(words(&marked))
            .filter(|word| self.names.contains(word))
            .collect();
        (!names.is_empty()).then(|| names.into_iter().map(str::to_owned).collect())
    }
}

/// The text a finding marks, only its first line.
fn marked_text(source: &str, finding: &Diagnostic) -> String {
    let (start, end) = (finding.range.start, finding.range.end);
    let Some(line) = source.lines().nth(start.line as usize) else {
        return String::new();
    };
    let units: Vec<u16> = line.encode_utf16().collect();
    let last = if end.line == start.line {
        (end.character as usize).min(units.len())
    } else {
        units.len()
    };
    let first = (start.character as usize).min(last);
    String::from_utf16_lossy(&units[first..last])
}

enum Reason {
    New,
    Concerns(Vec<String>),
    Earlier,
}

struct Findings {
    limit: usize,
    total: usize,
    earlier: usize,
    problems: Vec<Problem>,
}

impl Findings {
    fn new(limit: usize) -> Self {
        Self {
            limit,
            total: 0,
            earlier: 0,
            problems: Vec::new(),
        }
    }

    fn add(
        &mut self,
        runtime: &ToolCall<'_>,
        session: &CliSession,
        document: &CliDocument,
        findings: Vec<Diagnostic>,
        reason: impl Fn(&Diagnostic) -> Reason,
    ) -> Result<(), CliError> {
        for finding in findings {
            let concerns = match reason(&finding) {
                Reason::Earlier => {
                    self.earlier += 1;
                    continue;
                }
                Reason::New => Vec::new(),
                Reason::Concerns(names) => names,
            };
            self.total += 1;
            if self.problems.len() == self.limit {
                continue;
            }
            self.problems.push(Problem {
                path: runtime.output_path(&document.path),
                line: finding.range.start.line + 1,
                column: finding.range.start.character + 1,
                severity: severity_label(diagnostic_severity_value(&finding)).to_lowercase(),
                code: kind(&finding).0,
                message: finding.message.clone(),
                concerns,
                fixes: fixes(session, document, &finding)?,
            });
        }
        Ok(())
    }
}

/// The titles of the quick fixes of `finding`.
fn fixes(
    session: &CliSession,
    document: &CliDocument,
    finding: &Diagnostic,
) -> Result<Vec<String>, CliError> {
    let mut params = text_document_params(&document.uri);
    params["range"] = json!(finding.range);
    params["context"] = json!({"diagnostics": [finding], "only": ["quickfix"]});
    let actions: Option<Vec<CodeAction>> = session.call("textDocument/codeAction", params)?;
    let mut titles = Vec::new();
    for action in actions.unwrap_or_default() {
        if action_kind(&action).starts_with("quickfix")
            && action.disabled.is_none()
            && !action.diagnostics.is_empty()
            && !titles.contains(&action.title)
        {
            titles.push(action.title);
        }
    }
    titles.truncate(FIXES_PER_PROBLEM);
    Ok(titles)
}
