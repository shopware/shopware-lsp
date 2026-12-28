//! `@import "~scss/…​.scss"` in the Administration: the shared SCSS
//! resources are imported without their file extension (Shopware's
//! `admin-stylelint-rules/wrong-scss-import`). And imports that lead to no
//! file, for which Sass stops the build.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use serde_json::{Map, Value};
use swlsp_lsp::{BoxError, Context, Problem, TextDocument};
use swlsp_lsp_protocol::DiagnosticSeverity;
use swlsp_parser_scss::query as scssquery;
use swlsp_parser_scss::syntax::{SCSS_AT_RULE, SCSS_STRING, TK_AT_KEYWORD};
use swlsp_syntax::{SyntaxElement, SyntaxToken};

use crate::diagnostics::{LookupError, ProblemAnalyzer};
use crate::imports::{is_missing, loaded_urls, resolve_import};

pub const SCSS_IMPORT_EXTENSION_CODE: &str = "scss.import.extension";

pub const SCSS_IMPORT_MISSING_CODE: &str = "scss.import.missing";

pub struct ScssImportMissingAnalyzer {
    project_root: String,
}

impl ScssImportMissingAnalyzer {
    pub fn new(project_root: impl Into<String>) -> Self {
        Self {
            project_root: project_root.into(),
        }
    }

    /// The imports of `document` that lead to no file.
    fn missing(&self, document: &TextDocument) -> Result<Vec<(SyntaxToken, String)>, BoxError> {
        let Some(root) = document.root() else {
            return Ok(Vec::new());
        };
        let path = swlsp_uriutil::path(&document.uri)
            .map_err(|error| LookupError::new("resolve SCSS document path", error))?;
        let mut urls = loaded_urls(&root);
        urls.retain(|(_, url)| {
            resolve_import(&self.project_root, &path, url).is_none()
                && is_missing(&self.project_root, &path, url)
        });
        Ok(urls)
    }
}

impl ProblemAnalyzer for ScssImportMissingAnalyzer {
    /// The file system has no revision, so the outcome stands for it.
    fn input_revision(&self, document: &TextDocument) -> Option<u64> {
        let mut revision = DefaultHasher::new();
        for (_, url) in self.missing(document).ok()? {
            url.hash(&mut revision);
        }
        Some(revision.finish())
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> Result<Vec<Problem>, BoxError> {
        ctx.check()?;
        let missing = self.missing(document)?.into_iter();
        Ok(missing
            .map(|(token, url)| Problem {
                id: SCSS_IMPORT_MISSING_CODE.into(),
                range: token.text_range(),
                message: format!("Stylesheet '{url}' does not exist"),
                ..Problem::default()
            })
            .collect())
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ScssImportExtensionAnalyzer;

impl ProblemAnalyzer for ScssImportExtensionAnalyzer {
    fn input_revision(&self, _document: &TextDocument) -> Option<u64> {
        Some(0)
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> Result<Vec<Problem>, BoxError> {
        let Some(root) = document.root() else {
            return Ok(Vec::new());
        };
        if !document.uri.contains("Resources/app/administration") {
            return Ok(Vec::new());
        }
        let mut result = Vec::new();
        for rule in scssquery::nodes(&root, &[SCSS_AT_RULE]) {
            ctx.check()?;
            let is_import = rule
                .children_with_tokens()
                .filter_map(|element| element.into_token())
                .find(|token| token.kind() == TK_AT_KEYWORD)
                .is_some_and(|keyword| keyword.text() == "@import");
            if !is_import {
                continue;
            }
            for string in rule.children().filter(|child| child.kind() == SCSS_STRING) {
                let (Some(token), Some(path)) = (
                    scssquery::string_token(&string),
                    scssquery::string_value(&string),
                ) else {
                    continue;
                };
                let Some(stem) = path.strip_suffix(".scss") else {
                    continue;
                };
                if !path.starts_with("~scss") {
                    continue;
                }
                let quoted = token.text();
                // The closing quote stays where it is.
                let replacement = quoted.replacen(&path, stem, 1);
                let mut payload = Map::new();
                payload.insert(
                    "title".into(),
                    Value::String("Remove the .scss extension".into()),
                );
                payload.insert("expected".into(), Value::String(quoted.to_owned()));
                payload.insert("replacement".into(), Value::String(replacement));
                payload.insert("equivalent".into(), Value::Bool(true));
                result.push(Problem {
                    id: SCSS_IMPORT_EXTENSION_CODE.into(),
                    range: token.text_range(),
                    element: Some(SyntaxElement::Token(token)),
                    message: format!(
                        "Import the shared SCSS resource without its extension: \"{stem}\""
                    ),
                    severity: Some(DiagnosticSeverity::WARNING),
                    source: "scss".into(),
                    payload: Some(Value::Object(payload)),
                    ..Problem::default()
                });
            }
        }
        Ok(result)
    }
}
