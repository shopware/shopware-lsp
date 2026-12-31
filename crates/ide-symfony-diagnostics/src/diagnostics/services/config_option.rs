//! Deprecated bundle options in YAML configuration files.

use std::sync::Arc;

use serde_json::json;
use swlsp_ide::inspections::{EditPlan, ProblemEditExt as _, rewrite_node_fix};
use swlsp_language::LanguageId;
use swlsp_lsp::{
    BoxError, Context, InspectionScope, InspectionSpec, Problem, RuleSpec, TextDocument,
};
use swlsp_lsp_protocol::DiagnosticSeverity;
use swlsp_parser_yaml::query as yaml;
use swlsp_parser_yaml::syntax::{TK_COMMENT, TK_INDENT, TK_LINE_BREAK, TK_WHITESPACE};
use swlsp_shopware::SupportedVersions;
use swlsp_symfonyconfig::{ANY_KEY, DeprecatedOption, Index, root_reference_at};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange, TextSize};

use super::{deprecated_tags, lower_ext, problem};
use crate::diagnostics::{DeclaredAnalyzer, ProblemAnalyzer};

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
        description: "Options in YAML configuration files that the installed bundles deprecate, such as those of Shopware.",
        domain: "symfony",
        scope: InspectionScope::Framework,
        languages: &[LanguageId::Yaml],
        source: "symfony",
        codes: &[],
    };
    const RULES: &'static [RuleSpec] = &[RuleSpec::warning(
        DEPRECATED,
        "Follow the message of the bundle: use the option it names, or remove the option. A quick fix renames the option when the replacement stands beside it with the same type, and removes it when the message says that it has no effect.",
    )
    .exceptions(
        "Reads the setDeprecated() calls of getConfigTreeBuilder() in the installed bundles. Only YAML files in a config directory are checked. Shown as a hint without a fix in an extension that supports Shopware versions older than the installed one.",
    )];
}

fn is_config_file(uri: &str) -> bool {
    uri.contains("/config/") && matches!(lower_ext(uri).as_str(), ".yaml" | ".yml")
}

impl ProblemAnalyzer for ConfigOptionAnalyzer {
    fn input_revision(&self, document: &TextDocument) -> Option<u64> {
        Some(if is_config_file(&document.uri) {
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
        if !is_config_file(&document.uri) {
            return Ok(Vec::new());
        }
        let Some(root) = document.root().and_then(|root| yaml::root_value(&root)) else {
            return Ok(Vec::new());
        };
        let mut used = Vec::new();
        for pair in yaml::pairs(&root) {
            ctx.check()?;
            let below = yaml::pair_key(&pair)
                .is_some_and(|key| yaml::scalar_value(&key).starts_with("when@"));
            match yaml::pair_value(&pair) {
                Some(value) if below => {
                    for pair in yaml::pairs(&value) {
                        self.check_root(&pair, &mut used)?;
                    }
                }
                _ => self.check_root(&pair, &mut used)?,
            }
        }
        let older = !used.is_empty() && self.supports_older(&document.uri);
        Ok(used
            .into_iter()
            .map(|option| option.problem(document.source(), older))
            .collect())
    }
}

impl ConfigOptionAnalyzer {
    fn check_root(&self, pair: &SyntaxNode, used: &mut Vec<UsedOption>) -> Result<(), BoxError> {
        let Some(root) = yaml::pair_key(pair).and_then(|key| root_reference_at(&key)) else {
            return Ok(());
        };
        let options = self.index.deprecated_options(&root.name)?;
        if !options.is_empty() {
            visit_pair(
                pair,
                &options.iter().map(|o| (o, &*o.path)).collect::<Vec<_>>(),
                used,
            );
        }
        Ok(())
    }
}

/// A deprecated option with the keys that are still to be found.
type Candidate<'a> = (&'a DeprecatedOption, &'a [String]);

struct UsedOption {
    option: DeprecatedOption,
    pair: SyntaxNode,
    key: SyntaxNode,
}

/// Symfony accepts `my-option` for `my_option`.
fn normalized(key: &str) -> String {
    key.replace('-', "_")
}

/// Keeps the candidates whose next key is `key`.
fn enter<'a>(candidates: &[Candidate<'a>], key: Option<&str>) -> Vec<Candidate<'a>> {
    candidates
        .iter()
        .filter_map(|(option, path)| {
            let (next, rest) = path.split_first()?;
            (next == ANY_KEY || key.is_some_and(|key| normalized(key) == normalized(next)))
                .then_some((*option, rest))
        })
        .collect()
}

fn visit_pair(pair: &SyntaxNode, candidates: &[Candidate<'_>], used: &mut Vec<UsedOption>) {
    let Some(key) = yaml::pair_key(pair) else {
        return;
    };
    let candidates = enter(candidates, Some(&yaml::scalar_value(&key)));
    if let Some((option, _)) = candidates.iter().find(|(_, rest)| rest.is_empty()) {
        // What is below goes away with it.
        used.push(UsedOption {
            option: (*option).clone(),
            pair: pair.clone(),
            key,
        });
    } else if let Some(value) = yaml::pair_value(pair) {
        visit_value(&value, &candidates, used);
    }
}

fn visit_value(value: &SyntaxNode, candidates: &[Candidate<'_>], used: &mut Vec<UsedOption>) {
    if candidates.is_empty() {
        return;
    }
    if yaml::is_mapping(value) {
        for pair in yaml::pairs(value) {
            visit_pair(&pair, candidates, used);
        }
    } else if yaml::is_sequence(value) {
        let candidates = enter(candidates, None);
        for item in yaml::items(value).filter_map(|item| yaml::item_value(&item)) {
            visit_value(&item, &candidates, used);
        }
    }
}

impl UsedOption {
    fn problem(self, source: &str, older: bool) -> Problem {
        let Self { option, pair, key } = self;
        // Shopware names the version that removes the option, other bundles
        // the one that deprecated it.
        let shopware = option.package.starts_with("shopware/");
        let message = if shopware || option.package.is_empty() {
            option.message.clone()
        } else {
            format!(
                "Since {} {}: {}",
                option.package, option.version, option.message
            )
        };
        let range = content_range(source, &key);
        let severity = if older {
            DiagnosticSeverity::HINT
        } else {
            DiagnosticSeverity::WARNING
        };
        let mut result = problem(DEPRECATED, range, message, severity);
        result.tags = deprecated_tags();
        result.payload = Some(json!({
            "option": option.path.join("."),
            "package": option.package,
            "version": option.version,
        }));
        if older {
            return result;
        }
        if let Some(name) = &option.replacement {
            let siblings = pair.parent().is_some_and(|mapping| {
                yaml::pairs(&mapping)
                    .filter_map(|pair| yaml::pair_key(&pair))
                    .any(|key| normalized(&yaml::scalar_value(&key)) == *name)
            });
            if !siblings {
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
        if option.message.contains("no effect")
            && let Some(lines) = own_lines(source, &pair)
        {
            let title = format!("Remove '{}'", &source[range]);
            return result.with_edit_plan(EditPlan::new(title).delete(lines, &source[lines]));
        }
        result
    }
}

/// The key without its quotes.
fn content_range(source: &str, key: &SyntaxNode) -> TextRange {
    let range = key.range_trimmed_trivia();
    if source[range].len() > 2 && source[range].starts_with(['"', '\'']) {
        let quote = TextSize::from(1);
        return TextRange::new(range.start() + quote, range.end() - quote);
    }
    range
}

/// The lines of the option, when it has them to itself and nothing refers to
/// it. A comment on its last line goes with it, the ones after it stay.
fn own_lines(source: &str, pair: &SyntaxNode) -> Option<TextRange> {
    let start = usize::from(pair.range_trimmed_trivia().start());
    let end = pair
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
    let end = usize::from(end);
    let first = source[..start].rfind('\n').map_or(0, |i| i + 1);
    let last = source[end..]
        .find('\n')
        .map_or(source.len(), |i| end + i + 1);
    let rest = source[end..last].trim();
    (source[first..start].trim().is_empty()
        && (rest.is_empty() || rest.starts_with('#'))
        && !source[start..end].contains('&'))
    .then(|| TextRange::new(TextSize::from(first as u32), TextSize::from(last as u32)))
}
