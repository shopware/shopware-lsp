//! Deprecated and unknown bundle options in YAML and PHP configuration.

use std::sync::Arc;

use serde_json::json;
use swlsp_ide::inspections::{EditPlan, ProblemEditExt as _, rewrite_node_fix};
use swlsp_language::LanguageId;
use swlsp_lsp::{
    BoxError, Context, InspectionScope, InspectionSpec, Problem, RuleSpec, TextDocument,
};
use swlsp_lsp_protocol::DiagnosticSeverity;
use swlsp_parser_php::syntax::PHP_ARRAY_ITEM;
use swlsp_parser_yaml::syntax::{TK_COMMENT, TK_INDENT, TK_LINE_BREAK, TK_WHITESPACE};
use swlsp_shopware::SupportedVersions;
use swlsp_symfonyconfig::{
    ANY_KEY, ConfigOption, Deprecation, Entry, Index, KeyPath, Options, Section, entries,
    may_set_options, option_key_at, same_key, sections,
};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange, TextSize};

use super::{deprecated_tags, problem};
use crate::diagnostics::{DeclaredAnalyzer, ProblemAnalyzer};

const UNKNOWN: &str = "symfony.config.unknown";
const DEPRECATED: &str = "symfony.config.deprecated";

pub struct ConfigOptionAnalyzer {
    index: Arc<Index>,
    versions: SupportedVersions,
}

impl ConfigOptionAnalyzer {
    pub fn new(index: Arc<Index>, versions: SupportedVersions) -> Self {
        Self { index, versions }
    }

    /// Whether the file also has to work with an older Shopware than the
    /// installed one. The bundles there may still need the option, or lack
    /// the replacement.
    fn supports_older(&self, uri: &str) -> bool {
        let (installed, minimum) = (
            self.versions.installed(),
            self.versions.minimum_for_uri(uri),
        );
        installed.known && minimum.known && minimum.version < installed.version
    }
}

impl DeclaredAnalyzer for ConfigOptionAnalyzer {
    const INSPECTION: InspectionSpec = InspectionSpec {
        id: "symfony.config",
        description: "Options in YAML and PHP configuration that the installed bundles, such as those of Shopware, deprecate or do not know.",
        domain: "symfony",
        scope: InspectionScope::Framework,
        languages: &[LanguageId::Yaml, LanguageId::Php],
        source: "symfony",
        codes: &[],
    };
    const RULES: &'static [RuleSpec] = &[RuleSpec::warning(
        DEPRECATED,
        "Follow the message of the bundle: use the option it names, or remove the option. A quick fix renames the option when the replacement stands beside it with the same type, and removes it when the message says that it has no effect.",
    )
    .exceptions(
        "Reads the setDeprecated() calls of getConfigTreeBuilder() and AbstractBundle::configure() in the installed bundles. Checked are YAML and PHP files in a config directory, and in all PHP files the arrays passed to App::config(), ContainerConfigurator::extension(), prependExtensionConfig() and loadFromExtension(). Shown as a hint without a fix in an extension that supports Shopware versions older than the installed one.",
    ),
    RuleSpec::warning(
        UNKNOWN,
        "Correct the name of the option. Symfony cannot build the container with an option that the bundle does not declare. A quick fix offers the declared option with a similar name.",
    )
    .exceptions(
        "Reads getConfigTreeBuilder() and AbstractBundle::configure() in the installed bundles. Checks the same files and calls as symfony.config.deprecated, without the files for routes. Keys that PHP code computes are left out. Nothing is reported below an option that accepts any key, whose keys the bundle rewrites with code, or whose options are partly declared elsewhere.",
    )];
}

impl ProblemAnalyzer for ConfigOptionAnalyzer {
    fn input_revision(&self, document: &TextDocument) -> Option<u64> {
        Some(if may_set_options(&document.uri, document.source()) {
            crate::diagnostics::inputs(&self.index)
        } else {
            0
        })
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> Result<Vec<Problem>, BoxError> {
        if !may_set_options(&document.uri, document.source()) {
            return Ok(Vec::new());
        }
        let Some(root) = document.root() else {
            return Ok(Vec::new());
        };
        let mut used = Vec::new();
        let mut unknown = Vec::new();
        for section in sections(&document.uri, &root) {
            ctx.check()?;
            self.check_section(&document.uri, section, &mut used, &mut unknown)?;
        }
        // The root keys are names of routes there.
        if document.uri.contains("/config/rout") {
            unknown.clear();
        }
        let older = !used.is_empty() && self.supports_older(&document.uri);
        Ok(used
            .into_iter()
            .map(|option| option.problem(&document.uri, document.source(), older))
            .chain(unknown)
            .collect())
    }
}

impl ConfigOptionAnalyzer {
    fn check_section(
        &self,
        uri: &str,
        section: Section,
        used: &mut Vec<UsedOption>,
        unknown: &mut Vec<Problem>,
    ) -> Result<(), BoxError> {
        let Section { name, value, .. } = section;
        let options = self.index.options(&name)?;
        let Some(value) = value else {
            return Ok(());
        };
        let deprecated: Vec<Candidate<'_>> = options
            .deprecated()
            .into_iter()
            .map(|option| (option, &option.path[1..]))
            .collect();
        visit_value(&value, &deprecated, used);
        let mut path = vec![Some(name)];
        find_unknown(uri, &options, &mut path, &value, unknown);
        Ok(())
    }
}

/// Reports the keys below `value` that lead to no option. `path` leads to the
/// value.
fn find_unknown(
    uri: &str,
    options: &Options,
    path: &mut KeyPath,
    value: &SyntaxNode,
    problems: &mut Vec<Problem>,
) {
    let all = entries(value);
    for entry in &all {
        let name = entry.key.as_ref().map(|(name, _)| name.clone());
        if let Some((name, key)) = &entry.key
            && let Some(mut choices) = options.choices_instead_of(path, name)
        {
            // An option that is set already cannot be the one that was meant.
            choices.retain(|choice| !is_set(&all, choice));
            let parent: Vec<&str> = path
                .iter()
                .map(|key| key.as_deref().unwrap_or(ANY_KEY))
                .collect();
            problems.push(
                problem(
                    UNKNOWN,
                    content_range(uri, key),
                    format!("Unknown option \"{name}\" under \"{}\"", parent.join(".")),
                    DiagnosticSeverity::WARNING,
                )
                .with_suggestions(swlsp_suggestion::similar(name, &choices)),
            );
        } else if let Some(value) = &entry.value {
            path.push(name);
            find_unknown(uri, options, path, value, problems);
            path.pop();
        }
    }
}

fn is_set(entries: &[Entry], option: &str) -> bool {
    entries
        .iter()
        .filter_map(|entry| entry.key.as_ref())
        .any(|(name, _)| same_key(name, option))
}

/// A deprecated option with the keys that are still to be found.
type Candidate<'a> = (&'a ConfigOption, &'a [String]);

struct UsedOption {
    path: Vec<String>,
    deprecation: Deprecation,
    entry: SyntaxNode,
    key: SyntaxNode,
}

/// Keeps the candidates whose next key is `key`.
fn enter<'a>(candidates: &[Candidate<'a>], key: Option<&str>) -> Vec<Candidate<'a>> {
    candidates
        .iter()
        .filter_map(|(option, path)| {
            let (next, rest) = path.split_first()?;
            (next == ANY_KEY || key.is_some_and(|key| same_key(key, next)))
                .then_some((*option, rest))
        })
        .collect()
}

fn visit_value(value: &SyntaxNode, candidates: &[Candidate<'_>], used: &mut Vec<UsedOption>) {
    if candidates.is_empty() {
        return;
    }
    for entry in entries(value) {
        let name = entry.key.as_ref().map(|(name, _)| name.as_str());
        let candidates = enter(candidates, name);
        let deprecated = candidates
            .iter()
            .filter(|(_, rest)| rest.is_empty())
            .find_map(|(option, _)| Some((&option.path, option.deprecation.as_ref()?)));
        match (entry.key, deprecated) {
            (Some((_, key)), Some((path, deprecation))) => {
                // What is below goes away with it.
                used.push(UsedOption {
                    path: path.clone(),
                    deprecation: deprecation.clone(),
                    entry: entry.node,
                    key,
                });
            }
            _ => {
                if let Some(value) = entry.value {
                    visit_value(&value, &candidates, used);
                }
            }
        }
    }
}

impl UsedOption {
    fn problem(self, uri: &str, source: &str, older: bool) -> Problem {
        let Self {
            path,
            deprecation,
            entry,
            key,
        } = self;
        let shopware = deprecation.package.starts_with("shopware/");
        let range = content_range(uri, &key);
        let severity = if older {
            DiagnosticSeverity::HINT
        } else {
            DiagnosticSeverity::WARNING
        };
        let mut result = problem(DEPRECATED, range, deprecation.text(), severity);
        result.tags = deprecated_tags();
        result.payload = Some(json!({
            "option": path.join("."),
            "package": deprecation.package,
            "version": deprecation.version,
        }));
        if older {
            return result;
        }
        if let Some(name) = &deprecation.replacement {
            let replaced = entry
                .parent()
                .is_some_and(|parent| is_set(&entries(&parent), name));
            if !replaced {
                result.fixes.push(rewrite_node_fix(
                    format!("Replace with '{name}'"),
                    &source[range],
                    name,
                    // Another bundle may give the new option another meaning.
                    shopware,
                ));
            }
            return result;
        }
        if deprecation.message.contains("no effect")
            && let Some(lines) = own_lines(source, &entry)
        {
            let title = format!("Remove '{}'", &source[range]);
            return result.with_edit_plan(EditPlan::new(title).delete(lines, &source[lines]));
        }
        result
    }
}

/// The key without its quotes.
fn content_range(uri: &str, key: &SyntaxNode) -> TextRange {
    option_key_at(uri, key).map_or_else(|| key.range_trimmed_trivia(), |(_, range)| range)
}

/// The lines of the option, when it has them to itself and nothing refers to
/// it. A comment on its last line goes with it, the ones after it stay.
fn own_lines(source: &str, entry: &SyntaxNode) -> Option<TextRange> {
    let start = usize::from(entry.range_trimmed_trivia().start());
    let end = entry
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| {
            !matches!(
                token.kind(),
                TK_WHITESPACE | TK_COMMENT | TK_INDENT | TK_LINE_BREAK
            )
        })
        .last()?
        .text_range()
        .end();
    let mut end = usize::from(end);
    let php = entry.kind() == PHP_ARRAY_ITEM;
    if php {
        let rest = &source[end..];
        let comma = rest.len() - rest.trim_start().len();
        if rest[comma..].starts_with(',') {
            end += comma + 1;
        }
    }
    let first = source[..start].rfind('\n').map_or(0, |i| i + 1);
    let last = source[end..]
        .find('\n')
        .map_or(source.len(), |i| end + i + 1);
    let rest = source[end..last].trim();
    let comment = rest.starts_with('#') || (php && rest.starts_with("//"));
    (source[first..start].trim().is_empty()
        && (rest.is_empty() || comment)
        // An anchor of YAML.
        && (php || !source[start..end].contains('&')))
    .then(|| TextRange::new(TextSize::from(first as u32), TextSize::from(last as u32)))
}
