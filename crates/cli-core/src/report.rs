//! The text report of `check`: findings in one of its layouts and a
//! summary.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::time::Duration;

use serde::Serialize;
use sha2::{Digest as _, Sha256};
use swlsp_uriutil::filepath;

use crate::session::{DiagnosticOutput, diagnostic_severity_value};
use crate::terminal::{BLUE, BOLD, DIM, GREEN, HEADER, RED, Style, YELLOW, short_duration};
use crate::workspace_commands::{code_text, severity_label};
use crate::{CiJob, CliError};
use swlsp_textutil::number::grouped;

/// `check --format`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Findings grouped below their file, in aligned columns.
    Pretty,
    /// One `path:line:column: severity: message [code]` line per finding,
    /// which editors and terminals link to the position.
    Concise,
    /// One GitHub Actions workflow command per finding, which GitHub shows
    /// as an annotation on the file.
    Github,
    /// A GitLab Code Quality report: one JSON array for all findings, with
    /// the concise lines beside it for the job log.
    Gitlab,
}

impl Format {
    /// The named format; without a name, pretty on a terminal, annotations
    /// in a GitHub Actions job and concise elsewhere.
    pub fn parse(
        value: Option<&str>,
        terminal: bool,
        github_actions: bool,
    ) -> Result<Self, CliError> {
        match value.map(str::trim) {
            None | Some("") if terminal => Ok(Self::Pretty),
            None | Some("") if github_actions => Ok(Self::Github),
            None | Some("") => Ok(Self::Concise),
            Some("pretty") => Ok(Self::Pretty),
            Some("concise") => Ok(Self::Concise),
            Some("github") => Ok(Self::Github),
            Some("gitlab") => Ok(Self::Gitlab),
            Some(other) => Err(CliError::usage(format!(
                "unknown check format {other:?}: expected pretty, concise, github or gitlab"
            ))),
        }
    }
}

/// Paths as the report shows them: relative to the current directory when
/// below it (so a terminal can open them), otherwise relative to the
/// workspace root, otherwise as they are.
#[derive(Debug, Clone, Default)]
pub struct DisplayPaths {
    bases: Vec<String>,
    job: Option<CiJob>,
}

impl DisplayPaths {
    pub fn new(root: &str) -> Self {
        let current = std::env::current_dir()
            .ok()
            .map(|path| path.to_string_lossy().into_owned());
        Self::below(current.as_deref(), root)
    }

    pub fn below(current: Option<&str>, root: &str) -> Self {
        Self {
            bases: current
                .into_iter()
                .chain([root])
                .filter(|base| !base.is_empty())
                .map(str::to_owned)
                .collect(),
            job: None,
        }
    }

    /// Paths GitHub and GitLab find in the pull or merge request: relative
    /// to the checkout of the job's repository. That is the workspace, or
    /// another directory when the job puts an extension into a Shopware
    /// project.
    pub fn for_ci(job: Option<&CiJob>, root: &str) -> Self {
        Self {
            job: job.cloned(),
            ..Self::below(job.map(|job| job.workspace.as_str()), root)
        }
    }

    pub fn display(&self, uri: &str) -> String {
        let path = swlsp_uriutil::path(uri).unwrap_or_else(|_| uri.to_owned());
        self.checkout(&path)
            .iter()
            .chain(&self.bases)
            .find_map(|base| filepath::rel_within(base, &path).filter(|relative| relative != "."))
            .map_or_else(
                || filepath::to_slash(&path),
                |relative| filepath::to_slash(&relative),
            )
    }
}

impl DisplayPaths {
    /// The checkout `path` is in, when that is one of the job's repository.
    fn checkout(&self, path: &str) -> Option<String> {
        let repository = &self.job.as_ref()?.repository;
        if repository.is_empty() {
            return None;
        }
        let checkout = std::path::Path::new(path)
            .ancestors()
            .skip(1)
            .find(|directory| directory.join(".git").exists())?;
        let config = std::fs::read_to_string(checkout.join(".git/config")).ok()?;
        has_remote(&config, repository).then(|| checkout.to_string_lossy().into_owned())
    }
}

/// Whether a Git configuration has a remote for `repository` (such as `owner/name`),
/// over HTTPS or SSH.
fn has_remote(config: &str, repository: &str) -> bool {
    config
        .lines()
        .filter_map(|line| line.split_once('='))
        .filter(|(key, _)| key.trim().eq_ignore_ascii_case("url"))
        .any(|(_, url)| {
            let url = url.trim().trim_end_matches('/');
            let url = url.strip_suffix(".git").unwrap_or(url).to_lowercase();
            url.strip_suffix(&repository.to_lowercase())
                .is_some_and(|host| host.ends_with(['/', ':']))
        })
}

const SEVERITIES: [(&str, &str, &str); 4] = [
    ("error", "errors", RED),
    ("warning", "warnings", YELLOW),
    ("info", "info", BLUE),
    ("hint", "hints", DIM),
];

/// The report of one `check` run, rendered file by file.
pub struct Report {
    format: Format,
    style: Style,
    paths: DisplayPaths,
    counts: [usize; 4],
    files: usize,
    fixable: usize,
    violations: Vec<Violation>,
}

/// One entry of a [GitLab Code Quality report][format].
///
/// [format]: https://docs.gitlab.com/ci/testing/code_quality/#code-quality-report-format
#[derive(Debug, Serialize)]
struct Violation {
    description: String,
    check_name: String,
    fingerprint: String,
    severity: &'static str,
    location: ViolationLocation,
}

#[derive(Debug, Serialize)]
struct ViolationLocation {
    path: String,
    lines: ViolationLines,
}

#[derive(Debug, Serialize)]
struct ViolationLines {
    begin: u32,
}

impl Report {
    pub fn new(format: Format, style: Style, paths: DisplayPaths) -> Self {
        Self {
            format,
            style,
            paths,
            counts: [0; 4],
            files: 0,
            fixable: 0,
            violations: Vec::new(),
        }
    }

    /// The text for the findings of one file (empty without findings). In the
    /// GitLab format that is the text for the job log; the report itself is
    /// [`Report::gitlab`].
    pub fn file(&mut self, findings: &[DiagnosticOutput]) -> String {
        let Some(first) = findings.first() else {
            return String::new();
        };
        self.files += 1;
        let mut findings: Vec<&DiagnosticOutput> = findings.iter().collect();
        findings.sort_by_key(|finding| {
            let start = finding.diagnostic.range.start;
            (start.line, start.character)
        });
        for finding in &findings {
            self.counts[severity_index(finding)] += 1;
            self.fixable += usize::from(fixable(finding));
        }
        let path = self.paths.display(&first.uri);
        match self.format {
            Format::Pretty => self.pretty(&path, &findings),
            Format::Concise => self.concise(&path, &findings),
            Format::Github => self.github(&path, &findings),
            Format::Gitlab => {
                self.add_violations(&path, &findings);
                self.concise(&path, &findings)
            }
        }
    }

    /// Records the findings of one file for the GitLab report. A fingerprint
    /// leaves the line out, so that a finding stays the same one when code
    /// above it changes; equal findings of a file are numbered, because
    /// GitLab shows one entry per fingerprint.
    fn add_violations(&mut self, path: &str, findings: &[&DiagnosticOutput]) {
        let mut seen: HashMap<(String, &str), usize> = HashMap::new();
        for finding in findings {
            let check_name = code(finding).unwrap_or_else(|| "shopware-lsp".to_owned());
            let description = finding.diagnostic.message.trim_end();
            let number = seen.entry((check_name.clone(), description)).or_default();
            let identity = format!("{path}\0{check_name}\0{description}\0{number}");
            *number += 1;
            let fingerprint =
                Sha256::digest(identity.as_bytes())
                    .iter()
                    .fold(String::new(), |mut text, byte| {
                        let _ = write!(text, "{byte:02x}");
                        text
                    });
            self.violations.push(Violation {
                description: description.to_owned(),
                check_name,
                fingerprint,
                severity: match severity_index(finding) {
                    0 => "major",
                    1 => "minor",
                    _ => "info",
                },
                location: ViolationLocation {
                    path: path.to_owned(),
                    lines: ViolationLines {
                        begin: finding.diagnostic.range.start.line + 1,
                    },
                },
            });
        }
    }

    /// The Code Quality report of all files (`[]` without findings).
    pub fn gitlab(&self) -> Result<String, CliError> {
        serde_json::to_string_pretty(&self.violations)
            .map(|text| text + "\n")
            .map_err(|error| CliError::fail(format!("encode the GitLab report: {error}")))
    }

    /// `::error file=…,line=…,title=…::message` per finding. GitHub knows
    /// errors, warnings and notices; columns are only valid within one line.
    fn github(&self, path: &str, findings: &[&DiagnosticOutput]) -> String {
        let mut text = String::new();
        for finding in findings {
            let diagnostic = &finding.diagnostic;
            let level = match severity_index(finding) {
                0 => "error",
                1 => "warning",
                _ => "notice",
            };
            let (start, end) = (diagnostic.range.start, diagnostic.range.end);
            // A range ending at the start of a line ends with the line
            // before it.
            let end_line = if end.line > start.line && end.character == 0 {
                end.line - 1
            } else {
                end.line
            };
            let _ = write!(
                text,
                "::{level} file={},line={},endLine={}",
                github_property(path),
                start.line + 1,
                end_line + 1
            );
            if start.line == end_line {
                let _ = write!(text, ",col={}", start.character + 1);
                if end.line == start.line {
                    let _ = write!(
                        text,
                        ",endColumn={}",
                        end.character.max(start.character) + 1
                    );
                }
            }
            if let Some(code) = code(finding) {
                let _ = write!(text, ",title={}", github_property(&code));
            }
            let mut message = diagnostic.message.trim_end().to_owned();
            if fixable(finding) {
                message.push_str(" [fixable]");
            }
            for related in finding.related.iter().flatten() {
                let _ = write!(
                    message,
                    "\n{}:{}:{}: {}",
                    self.paths.display(&related.location.uri),
                    related.location.range.start.line + 1,
                    related.location.range.start.character + 1,
                    related.message
                );
            }
            let _ = writeln!(text, "::{}", github_data(&message));
        }
        text
    }

    fn concise(&self, path: &str, findings: &[&DiagnosticOutput]) -> String {
        let mut text = String::new();
        for finding in findings {
            let diagnostic = &finding.diagnostic;
            let (_, _, color) = SEVERITIES[severity_index(finding)];
            let label = severity_label(diagnostic_severity_value(diagnostic)).to_lowercase();
            let _ = writeln!(
                text,
                "{}:{}:{}: {}: {}{}{}",
                path,
                diagnostic.range.start.line + 1,
                diagnostic.range.start.character + 1,
                self.style.paint(color, &label),
                diagnostic.message,
                self.style.paint(
                    DIM,
                    &code(finding)
                        .map(|code| format!(" [{code}]"))
                        .unwrap_or_default()
                ),
                self.fixable_mark(finding, " "),
            );
            for related in finding.related.iter().flatten() {
                let _ = writeln!(
                    text,
                    "  {}:{}:{}: {}",
                    self.paths.display(&related.location.uri),
                    related.location.range.start.line + 1,
                    related.location.range.start.character + 1,
                    related.message
                );
            }
        }
        text
    }

    fn pretty(&self, path: &str, findings: &[&DiagnosticOutput]) -> String {
        /// Longer messages do not push the code column of the others out.
        const MESSAGE_COLUMN: usize = 72;
        let position = |finding: &DiagnosticOutput| {
            let start = finding.diagnostic.range.start;
            format!("{}:{}", start.line + 1, start.character + 1)
        };
        let first_line = |finding: &DiagnosticOutput| -> usize {
            let message = finding.diagnostic.message.trim_end();
            message.lines().next().unwrap_or("").chars().count()
        };
        let position_width = findings
            .iter()
            .map(|finding| position(finding).len())
            .max()
            .unwrap_or(0);
        let message_width = findings
            .iter()
            .filter(|finding| code(finding).is_some() || fixable(finding))
            .map(|finding| first_line(finding))
            .filter(|width| *width <= MESSAGE_COLUMN)
            .max()
            .unwrap_or(0);
        let label_width = 7;
        let continuation = " ".repeat(2 + position_width + 2 + label_width + 2);
        let mut text = format!("\n{}\n", self.style.paint(HEADER, path));
        for finding in findings {
            let (label, _, color) = SEVERITIES[severity_index(finding)];
            let message = finding.diagnostic.message.trim_end();
            let mut lines = message.lines();
            let head = lines.next().unwrap_or("");
            let _ = write!(
                text,
                "  {}  {}  {head}",
                self.style
                    .paint(DIM, &format!("{:>position_width$}", position(finding))),
                self.style.paint(color, &format!("{label:<label_width$}")),
            );
            let code = code(finding);
            if code.is_some() || fixable(finding) {
                let padding = message_width.saturating_sub(first_line(finding));
                let _ = write!(
                    text,
                    "{}  {}{}",
                    " ".repeat(padding),
                    self.style.paint(DIM, code.as_deref().unwrap_or_default()),
                    self.fixable_mark(finding, if code.is_some() { "  " } else { "" }),
                );
            }
            text.push('\n');
            for line in lines {
                let _ = writeln!(text, "{continuation}{line}");
            }
            for related in finding.related.iter().flatten() {
                let line = format!(
                    "↳ {}:{}:{}: {}",
                    self.paths.display(&related.location.uri),
                    related.location.range.start.line + 1,
                    related.location.range.start.character + 1,
                    related.message
                );
                let _ = writeln!(text, "{continuation}{}", self.style.paint(DIM, &line));
            }
        }
        text
    }

    /// The mark of a finding `check --fix` fixes, after `separator`.
    fn fixable_mark(&self, finding: &DiagnosticOutput, separator: &str) -> String {
        if !fixable(finding) {
            return String::new();
        }
        format!("{separator}{}", self.style.paint(GREEN, "[fixable]"))
    }

    /// What `--fix` did or would do, for below the summary; `None` when
    /// that is nothing. `fixed` is the number of fixes applied and the
    /// number of files they were applied to.
    pub fn fixes(&self, style: Style, fixed: (usize, usize)) -> Option<String> {
        let problems = |count: usize| {
            let noun = if count == 1 { "problem" } else { "problems" };
            format!("{} {noun}", grouped(count))
        };
        let (count, files) = fixed;
        if count > 0 {
            let noun = if files == 1 { "file" } else { "files" };
            return Some(format!(
                "{} {} in {} {noun}\n",
                style.paint(GREEN, "Fixed"),
                problems(count),
                grouped(files)
            ));
        }
        (self.fixable > 0).then(|| {
            format!(
                "{} fixable with {}\n",
                problems(self.fixable),
                style.paint(BOLD, "--fix")
            )
        })
    }

    /// Whether anything was reported.
    pub fn has_findings(&self) -> bool {
        self.files > 0
    }

    /// The closing line: counts per severity, the files they are in, the
    /// files checked and the time it took. `style` is that of the stream
    /// the summary goes to.
    pub fn summary(&self, style: Style, checked: usize, elapsed: Duration) -> String {
        let files = |count: usize| {
            let noun = if count == 1 { "file" } else { "files" };
            format!("{} {noun}", grouped(count))
        };
        let took = style.paint(DIM, &format!("({})", short_duration(elapsed)));
        let pretty = self.format == Format::Pretty;
        if !self.has_findings() {
            let text = format!("No problems in {}", files(checked));
            return if pretty {
                format!(
                    "{} {} {took}\n",
                    style.paint(GREEN, "✓"),
                    style.paint(BOLD, &text)
                )
            } else {
                format!("{text} {took}\n")
            };
        }
        let mut worst = None;
        let counts: Vec<String> = SEVERITIES
            .iter()
            .zip(self.counts)
            .filter(|(_, count)| *count > 0)
            .map(|((singular, plural, color), count)| {
                worst.get_or_insert(*color);
                let noun = if count == 1 { singular } else { plural };
                style.paint(color, &format!("{} {noun}", grouped(count)))
            })
            .collect();
        let text = format!(
            "{} in {} of {} {took}\n",
            counts.join(", "),
            grouped(self.files),
            files(checked)
        );
        if pretty {
            format!("\n{} {text}", style.paint(worst.unwrap_or(RED), "✖"))
        } else {
            format!("Found {text}")
        }
    }
}

/// The index into [`SEVERITIES`]; a missing severity reads as a warning.
/// Escapes the message of a workflow command.
fn github_data(value: &str) -> String {
    value
        .replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

/// Escapes a property value of a workflow command.
fn github_property(value: &str) -> String {
    github_data(value).replace(':', "%3A").replace(',', "%2C")
}

fn severity_index(finding: &DiagnosticOutput) -> usize {
    (diagnostic_severity_value(&finding.diagnostic).clamp(1, 4) - 1) as usize
}

fn fixable(finding: &DiagnosticOutput) -> bool {
    finding.fixable == Some(true)
}

fn code(finding: &DiagnosticOutput) -> Option<String> {
    match finding.diagnostic.code.as_ref() {
        None | Some(serde_json::Value::Null) => None,
        Some(code) => Some(code_text(code)),
    }
}
