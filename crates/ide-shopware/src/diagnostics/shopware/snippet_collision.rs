//! Match a plugin's leaf keys to the same locale and application in core.
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use swlsp_language::LanguageId;
use swlsp_lsp::{BoxError, Context, InspectionSpec, Problem, RuleSpec, TextDocument};
use swlsp_lsp_protocol as protocol;
use swlsp_parser_json::syntax::{JSON_OBJECT, JSON_STRING};
use swlsp_snippet::{Snippet, SnippetIndexer, is_admin_snippet_file};
use swlsp_uriutil::filepath;

use super::json_keys::{pair_key, pair_value, pairs, root_object};
use super::snippet_files::{is_snippet_file, split_snippet_locale};
use crate::diagnostics::{ProjectAnalysis, SummaryHandle};

const RULE: RuleSpec = RuleSpec::hint(
    "shopware.snippet.core-collision",
    "Prefix translation keys with the plugin name to keep the core text unchanged. Follow the related location to compare the original.",
)
.exceptions("Requires an indexed core definition of the same key in the same application and locale. Other plugins and different locales are excluded.")
.opt_out("Disable the hint for the files that deliberately override core text.");
pub(crate) struct CoreSnippets(pub Arc<SnippetIndexer>);

fn core(path: &str) -> bool {
    [
        "/vendor/shopware/administration/Resources/",
        "/vendor/shopware/storefront/Resources/",
        "/vendor/shopware/core/Resources/",
        "/src/Administration/Resources/",
        "/src/Storefront/Resources/",
        "/src/Core/Resources/",
    ]
    .iter()
    .any(|part| path.contains(part))
}

fn catalog(path: &str) -> Option<(bool, String)> {
    let name = filepath::base(path);
    let (_, locale) = split_snippet_locale(&name)?;
    Some((is_admin_snippet_file(path), locale.to_owned()))
}

impl ProjectAnalysis for CoreSnippets {
    // Keep just the paths. Query each actual key through the existing index
    // only if the plugin's locale has an installed core counterpart.
    type Summary = HashMap<(bool, String), HashSet<String>>;
    const INSPECTION: InspectionSpec = InspectionSpec::new(
        "shopware.snippet_collisions",
        "Plugin snippet keys overriding a core translation in the same locale and application.",
        "shopware.snippets",
        &[LanguageId::Json],
        "shopware-lsp",
    );
    const RULES: &'static [RuleSpec] = &[RULE];

    fn revision(&self) -> u64 {
        self.0.revision()
    }

    fn summarize(&self, ctx: &Context) -> Result<Self::Summary, BoxError> {
        let mut files = Self::Summary::new();
        self.0.visit_files(|path| {
            let normalized = filepath::to_slash_cow(path);
            if core(&normalized)
                && let Some(key) = catalog(&normalized)
            {
                files.entry(key).or_default().insert(path.to_owned());
            }
        })?;
        ctx.check()?;
        Ok(files)
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
        summary: &SummaryHandle<'_, Self>,
    ) -> Result<Vec<Problem>, BoxError> {
        if document.language != Some(LanguageId::Json)
            || !is_snippet_file(&document.uri)
            || core(&document.uri)
        {
            return Ok(Vec::new());
        }
        let Some(key) = catalog(&document.uri) else {
            return Ok(Vec::new());
        };
        let files = summary.get()?;
        let Some(paths) = files.get(&key) else {
            return Ok(Vec::new());
        };
        let Some(object) = document.root().as_ref().and_then(root_object) else {
            return Ok(Vec::new());
        };
        let mut problems = Vec::new();
        let mut todo = vec![(object, String::new())];
        while let Some((object, prefix)) = todo.pop() {
            for pair in pairs(&object) {
                ctx.check()?;
                let (Some((name, range)), Some(value)) = (pair_key(&pair), pair_value(&pair))
                else {
                    continue;
                };
                let full = format!("{prefix}{name}");
                if value.kind() == JSON_OBJECT {
                    todo.push((value, format!("{full}.")));
                    continue;
                }
                if value.kind() != JSON_STRING {
                    continue;
                }
                let entries = if key.0 {
                    self.0.admin_snippet(&full)?
                } else {
                    self.0.frontend_snippet(&full)?
                };
                if let Some(source) = entries
                    .iter()
                    .filter(|s| paths.contains(&s.file))
                    .min_by_key(|s| (&s.file, s.line))
                {
                    problems.push(
                        Problem::from_rule(
                            &RULE,
                            range,
                            format!(
                                "Snippet {full} overrides a core translation for {}. Use a plugin prefix if this is unintentional",
                                key.1
                            ),
                        )
                        .with_related(location(source)),
                    );
                }
            }
        }
        problems.sort_by_key(|p| p.range.start());
        Ok(problems)
    }
}

fn location(source: &Snippet) -> protocol::DiagnosticRelatedInformation {
    let position = protocol::Position {
        line: source.line.saturating_sub(1),
        character: 0,
    };
    protocol::DiagnosticRelatedInformation {
        location: protocol::Location {
            uri: swlsp_uriutil::file_uri(&source.file),
            range: protocol::Range {
                start: position,
                end: position,
            },
        },
        message: "Core translation defined here".into(),
    }
}
