//! `@extend` of a class or placeholder no stylesheet declares, for which Sass
//! stops the build.

use std::sync::Arc;

use serde_json::json;
use swlsp_lsp::{BoxError, Context, DiagnosticId, Problem, TextDocument};
use swlsp_style::{Index, extend_targets};
use swlsp_syntax::TextRange;
use swlsp_textutil::eq_ignore_case;
use swlsp_uriutil::filepath;

use super::scss_callable::core_mixins_indexed;
use crate::classes::ExtendedClass;
use crate::diagnostics::{LookupError, ProblemAnalyzer, ScssVariableIndexReadiness};

pub const SCSS_EXTEND_MISSING_CODE: &str = "scss.extend.missing";

pub struct ScssExtendAnalyzer {
    styles: Option<Arc<Index>>,
    readiness: Option<Arc<dyn ScssVariableIndexReadiness>>,
}

impl ScssExtendAnalyzer {
    pub fn new(
        styles: Option<Arc<Index>>,
        readiness: Option<Arc<dyn ScssVariableIndexReadiness>>,
    ) -> Self {
        Self { styles, readiness }
    }
}

impl ProblemAnalyzer for ScssExtendAnalyzer {
    fn input_revision(&self, _document: &TextDocument) -> Option<u64> {
        // Readiness can flip back; doubling keeps (styles, ready) pairs
        // distinct.
        let styles = self.styles.as_ref().map_or(0, |styles| {
            swlsp_indexer::Revisioned::revision(styles.as_ref())
        });
        let ready = match &self.readiness {
            Some(readiness) => readiness.ready_now()?,
            None => true,
        };
        Some(styles * 2 + u64::from(ready))
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> Result<Vec<Problem>, BoxError> {
        let (Some(styles), Some(root)) = (&self.styles, document.root()) else {
            return Ok(Vec::new());
        };
        if !eq_ignore_case(filepath::ext(&document.uri), ".scss") {
            return Ok(Vec::new());
        }
        let path = swlsp_uriutil::path(&document.uri)
            .map_err(|error| LookupError::new("resolve SCSS document path", error))?;
        let mut targets = extend_targets(&path, &root);
        targets.retain(|target| !target.optional);
        if targets.is_empty() {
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
        if !core_mixins_indexed(styles, &path)? {
            return Ok(Vec::new());
        }
        let mut problems = Vec::new();
        for target in targets {
            ctx.check()?;
            let name = &target.occurrence.name;
            let class = ExtendedClass::find(styles, &path, &root, name)
                .map_err(|error| LookupError::new(format!("resolve SCSS class {name}"), error))?;
            if !class.is_missing() {
                continue;
            }
            let selector = if name.starts_with('%') {
                name.clone()
            } else {
                format!(".{name}")
            };
            problems.push(Problem {
                id: DiagnosticId::from(SCSS_EXTEND_MISSING_CODE),
                range: TextRange::from(target.occurrence.range),
                message: format!("No stylesheet declares '{selector}' to extend"),
                payload: Some(json!({ "selector": selector })),
                ..Problem::default()
            });
        }
        Ok(problems)
    }
}
