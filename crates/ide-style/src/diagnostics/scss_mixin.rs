//! `@include` rules Sass refuses to compile: arguments that do not fit the
//! mixin, and mixins that do not exist.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::json;
use swlsp_lsp::{BoxError, Context, DiagnosticId, Problem, TextDocument};
use swlsp_lsp_protocol::DiagnosticRelatedInformation;
use swlsp_style::{
    ArgumentMismatch, Index, MixinDefinition, MixinInclude, StyleArea, argument_mismatches,
};
use swlsp_syntax::{LineIndex, TextRange};
use swlsp_textutil::eq_ignore_case;
use swlsp_uriutil::filepath;

use crate::diagnostics::{LookupError, ProblemAnalyzer, ScssVariableIndexReadiness};
use crate::mixins::DocumentMixins;
use crate::modules::{ModuleSource, location};

pub const SCSS_MIXIN_MISSING_ARGUMENT_CODE: &str = "scss.mixin.missing-argument";
pub const SCSS_MIXIN_INVALID_ARGUMENT_CODE: &str = "scss.mixin.invalid-argument";
pub const SCSS_MIXIN_UNKNOWN_CODE: &str = "scss.mixin.unknown";

pub struct ScssMixinAnalyzer {
    styles: Option<Arc<Index>>,
    readiness: Option<Arc<dyn ScssVariableIndexReadiness>>,
}

impl ScssMixinAnalyzer {
    pub fn new(
        styles: Option<Arc<Index>>,
        readiness: Option<Arc<dyn ScssVariableIndexReadiness>>,
    ) -> Self {
        Self { styles, readiness }
    }
}

impl ProblemAnalyzer for ScssMixinAnalyzer {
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
        let mixins = DocumentMixins::new(styles, &path, &root);
        let mut looked_up: HashMap<&str, Vec<MixinDefinition>> = HashMap::new();
        let mut knows_core_mixins = None;
        let mut problems = Vec::new();
        for include in &mixins.analysis.includes {
            ctx.check()?;
            let name = include.usage.name.as_str();
            if !looked_up.contains_key(name) {
                let definitions = mixins.definitions(name).map_err(|error| {
                    LookupError::new(format!("resolve SCSS mixin {name}"), error)
                })?;
                looked_up.insert(name, definitions);
            }
            let definitions = &looked_up[name];
            if definitions.is_empty() {
                if mixins.source(include) != ModuleSource::Global || mixins.uses_global_module() {
                    continue;
                }
                let known = match knows_core_mixins {
                    Some(known) => known,
                    None => *knows_core_mixins.insert(core_mixins_indexed(styles, &path)?),
                };
                if known {
                    problems.push(unknown_mixin(include));
                }
                continue;
            }
            let candidates = mixins.candidates(include, definitions);
            problems.extend(argument_problems(
                include,
                &candidates,
                &path,
                document.line_index(),
            ));
        }
        Ok(problems)
    }
}

/// Whether the mixins every stylesheet of the application can use are
/// indexed: Bootstrap's in the Storefront, the shared ones in the
/// Administration. A plugin opened without Shopware lacks them.
fn core_mixins_indexed(styles: &Index, path: &str) -> Result<bool, BoxError> {
    let (area, marker) = match StyleArea::of(path) {
        Some(area @ StyleArea::Storefront) => (area, "media-breakpoint-up"),
        Some(area @ StyleArea::Administration) => (area, "flex-centering"),
        None => return Ok(false),
    };
    Ok(styles
        .mixin_definitions(marker)?
        .iter()
        .any(|definition| StyleArea::of(&definition.file) == Some(area)))
}

fn unknown_mixin(include: &MixinInclude) -> Problem {
    let name = &include.usage.name;
    Problem {
        id: DiagnosticId::from(SCSS_MIXIN_UNKNOWN_CODE),
        range: TextRange::from(include.usage.range),
        message: format!("SCSS mixin '{name}' is not defined"),
        payload: Some(json!({ "mixin": name })),
        ..Problem::default()
    }
}

/// The problems of an include, none when one of `candidates` accepts it:
/// which of several definitions wins depends on the import order.
fn argument_problems(
    include: &MixinInclude,
    candidates: &[MixinDefinition],
    path: &str,
    lines: &LineIndex,
) -> Vec<Problem> {
    let Some((definition, mismatches)) = candidates
        .iter()
        .map(|definition| (definition, argument_mismatches(include, definition)))
        .min_by_key(|(_, mismatches)| mismatches.len())
    else {
        return Vec::new();
    };
    let name = &include.usage.name;
    let missing: Vec<&str> = mismatches
        .iter()
        .filter_map(|mismatch| match mismatch {
            ArgumentMismatch::Missing { parameter } => Some(parameter.as_str()),
            _ => None,
        })
        .collect();
    let mut problems = Vec::new();
    if !missing.is_empty() {
        let listed: Vec<String> = missing.iter().map(|name| format!("${name}")).collect();
        problems.push(Problem {
            id: DiagnosticId::from(SCSS_MIXIN_MISSING_ARGUMENT_CODE),
            range: TextRange::from(include.usage.range),
            message: format!(
                "SCSS mixin '{name}' requires {} {}",
                if missing.len() == 1 {
                    "the argument"
                } else {
                    "the arguments"
                },
                listed.join(", ")
            ),
            payload: Some(json!({ "mixin": name, "parameters": missing })),
            ..Problem::default()
        });
    }
    let allowed = definition.parameters.len();
    for mismatch in &mismatches {
        let (range, message) = match mismatch {
            ArgumentMismatch::Missing { .. } => continue,
            ArgumentMismatch::Unknown {
                name: argument,
                range,
            } => (
                *range,
                format!("SCSS mixin '{name}' has no parameter ${argument}"),
            ),
            ArgumentMismatch::Surplus { range } => (
                *range,
                match allowed {
                    0 => format!("SCSS mixin '{name}' takes no arguments"),
                    1 => format!("SCSS mixin '{name}' takes only 1 argument"),
                    _ => format!("SCSS mixin '{name}' takes only {allowed} arguments"),
                },
            ),
            ArgumentMismatch::Duplicate {
                name: argument,
                range,
            } => (
                *range,
                format!("${argument} is already passed to SCSS mixin '{name}' by position"),
            ),
        };
        problems.push(Problem {
            id: DiagnosticId::from(SCSS_MIXIN_INVALID_ARGUMENT_CODE),
            range: TextRange::from(range),
            message,
            payload: Some(json!({ "mixin": name })),
            ..Problem::default()
        });
    }
    let related = DiagnosticRelatedInformation {
        location: location(
            &definition.file,
            definition.range,
            (definition.start, definition.end),
            path,
            lines,
        ),
        message: format!("Mixin '{}' is defined here", definition.name),
    };
    for problem in &mut problems {
        problem.related_information = vec![related.clone()];
    }
    problems
}

#[cfg(test)]
#[path = "scss_mixin_tests.rs"]
mod tests;
