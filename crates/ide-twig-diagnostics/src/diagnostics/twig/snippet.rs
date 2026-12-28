//! Administration snippets. Storefront keys go through the translation analyzer.

use std::sync::Arc;

use serde_json::json;
use swlsp_lsp::{BoxError, Context, Problem, TextDocument};
use swlsp_lsp_protocol as protocol;
use swlsp_snippet::SnippetIndexer;
use swlsp_syntax::{SyntaxNodeExt, TextRange};

use super::lower_ext;
use crate::diagnostics::{LookupError, ProblemAnalyzer};

pub(crate) const ADMIN_SNIPPET_MISSING: &str = "admin.snippet.missing";

pub struct AdminSnippetAnalyzer(pub Arc<SnippetIndexer>);

impl ProblemAnalyzer for AdminSnippetAnalyzer {
    fn input_revision(&self, _document: &TextDocument) -> Option<u64> {
        Some(crate::diagnostics::inputs(&self.0))
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> Result<Vec<Problem>, BoxError> {
        let Some(root) = document.root() else {
            return Ok(Vec::new());
        };
        if is_test_fixture(&document.uri) {
            return Ok(Vec::new());
        }
        let mut diagnostics = Vec::new();
        let mut check = |key: String, range: TextRange| -> Result<(), BoxError> {
            if key.is_empty() {
                return Ok(());
            }
            let snippets = self
                .0
                .admin_snippet(&key)
                .map_err(|error| LookupError::new(format!("query admin snippet {key:?}"), error))?;
            if snippets.is_empty() {
                diagnostics.push(Problem {
                    id: ADMIN_SNIPPET_MISSING.into(),
                    range,
                    message: format!("Admin snippet '{key}' not found"),
                    source: "shopware-lsp".into(),
                    severity: Some(protocol::DiagnosticSeverity::ERROR),
                    payload: Some(json!({"snippetText": key})),
                    ..Problem::default()
                });
            }
            Ok(())
        };
        match lower_ext(&document.uri).as_str() {
            ".twig" if document.uri.contains("/Resources/app/administration/") => {
                for reference in swlsp_snippet::admin_twig_references(&root) {
                    if ctx.is_cancelled() {
                        return Ok(Vec::new());
                    }
                    check(reference.key, reference.range)?;
                }
            }
            ".js" | ".ts" => {
                for node in swlsp_snippet::admin_javascript_string_references(&root) {
                    if ctx.is_cancelled() {
                        return Ok(Vec::new());
                    }
                    check(
                        swlsp_parser_js::query::string_value(&node),
                        node.range_trimmed_trivia(),
                    )?;
                }
            }
            _ => {}
        }
        Ok(diagnostics)
    }
}

/// Test input under a `__fixtures__` or `__mocks__` directory is not shipped code.
pub(super) fn is_test_fixture(uri: &str) -> bool {
    uri.contains("/__fixtures__/") || uri.contains("/__mocks__/")
}
