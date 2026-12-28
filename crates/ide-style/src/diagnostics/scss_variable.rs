//! Unknown SCSS variables.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::json;
use swlsp_lsp::{BoxError, Context, DiagnosticId, Problem, TextDocument};
use swlsp_style::{analyze_variables, normalize_variable_name};
use swlsp_syntax::TextRange;
use swlsp_textutil::eq_ignore_case;
use swlsp_uriutil::filepath;

use crate::diagnostics::LookupError;
use crate::diagnostics::ProblemAnalyzer;

pub const SCSS_VARIABLE_UNKNOWN_CODE: &str = "scss.variable.unknown";

pub trait ScssVariableDeclarationProvider: Send + Sync {
    fn has_variable_declaration(&self, name: &str, excluded_path: &str) -> Result<bool, BoxError>;
    /// Advances whenever an answer may change; `None` when unknown.
    fn revision(&self) -> Option<u64> {
        None
    }
}

pub trait ScssVariableIndexReadiness: Send + Sync {
    fn ready(&self, ctx: &Context) -> Result<bool, BoxError>;
    /// Whether the index is ready, without a context; `None` when unknown.
    fn ready_now(&self) -> Option<bool> {
        None
    }
}

impl ScssVariableDeclarationProvider for swlsp_style::Index {
    fn revision(&self) -> Option<u64> {
        Some(swlsp_indexer::Revisioned::revision(self))
    }

    fn has_variable_declaration(&self, name: &str, excluded_path: &str) -> Result<bool, BoxError> {
        Ok(swlsp_style::Index::has_variable_declaration(
            self,
            name,
            excluded_path,
        )?)
    }
}

impl ScssVariableIndexReadiness for swlsp_indexer::WorkspaceSymbolCatalog {
    fn ready(&self, _ctx: &Context) -> Result<bool, BoxError> {
        Ok(swlsp_indexer::WorkspaceSymbolCatalog::ready(self)?)
    }

    fn ready_now(&self) -> Option<bool> {
        swlsp_indexer::WorkspaceSymbolCatalog::ready(self).ok()
    }
}

pub struct ScssVariableAnalyzer {
    variables: Option<Arc<dyn ScssVariableDeclarationProvider>>,
    readiness: Option<Arc<dyn ScssVariableIndexReadiness>>,
}

impl ScssVariableAnalyzer {
    pub fn new(
        variables: Option<Arc<dyn ScssVariableDeclarationProvider>>,
        readiness: Option<Arc<dyn ScssVariableIndexReadiness>>,
    ) -> Self {
        Self {
            variables,
            readiness,
        }
    }
}

impl ProblemAnalyzer for ScssVariableAnalyzer {
    fn input_revision(&self, _document: &swlsp_lsp::TextDocument) -> Option<u64> {
        // Readiness can flip back; doubling keeps (declarations, ready)
        // pairs distinct.
        let declarations = match &self.variables {
            Some(variables) => variables.revision()?,
            None => 0,
        };
        let ready = match &self.readiness {
            Some(readiness) => readiness.ready_now()?,
            None => true,
        };
        Some(declarations * 2 + u64::from(ready))
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> Result<Vec<Problem>, BoxError> {
        let (Some(variables), Some(root)) = (&self.variables, document.root()) else {
            return Ok(Vec::new());
        };
        if !eq_ignore_case(filepath::ext(&document.uri), ".scss") {
            return Ok(Vec::new());
        }
        if let Some(readiness) = &self.readiness {
            let ready = readiness
                .ready(ctx)
                .map_err(|error| LookupError::new("query SCSS index readiness", error))?;
            if !ready {
                return Ok(Vec::new());
            }
        }
        let path = swlsp_uriutil::path(&document.uri)
            .map_err(|error| LookupError::new("resolve SCSS document path", error))?;
        let analysis = analyze_variables(&path, &root);
        let known: HashSet<String> = analysis
            .bindings
            .iter()
            .map(|binding| normalize_variable_name(&binding.name))
            .collect();
        let mut indexed: HashMap<String, bool> = HashMap::new();
        let mut problems = Vec::new();
        for reference in &analysis.references {
            ctx.check()?;
            let name = normalize_variable_name(&reference.name);
            if known.contains(&name) || is_added_by_theme_compiler(&name) {
                continue;
            }
            let exists = match indexed.get(&name) {
                Some(exists) => *exists,
                None => {
                    let exists =
                        variables
                            .has_variable_declaration(&name, &path)
                            .map_err(|error| {
                                LookupError::new(
                                    format!("resolve SCSS variable ${}", reference.name),
                                    error,
                                )
                            })?;
                    indexed.insert(name, exists);
                    exists
                }
            };
            if exists {
                continue;
            }
            problems.push(Problem {
                id: DiagnosticId::from(SCSS_VARIABLE_UNKNOWN_CODE),
                range: TextRange::from(reference.range),
                message: format!("SCSS variable '${}' is not defined", reference.name),
                payload: Some(json!({ "variable": reference.name })),
                ..Problem::default()
            });
        }
        Ok(problems)
    }
}

/// Whether Shopware's `ThemeCompiler` puts the variable in front of a theme's
/// styles: the ID of the theme and the URL of each asset package
/// (`$sw-asset-public-url`).
fn is_added_by_theme_compiler(name: &str) -> bool {
    name == "theme-id" || (name.starts_with("sw-asset-") && name.ends_with("-url"))
}

#[cfg(test)]
#[path = "scss_variable_tests.rs"]
mod tests;
