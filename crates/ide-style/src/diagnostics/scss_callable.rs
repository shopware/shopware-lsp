//! `@include` rules and function calls Sass refuses to compile: arguments that
//! do not fit the definition, and mixins that do not exist. A function that
//! does not exist is no error: Sass writes the call to the CSS.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::json;
use swlsp_lsp::{BoxError, Context, DiagnosticId, Problem, TextDocument};
use swlsp_lsp_protocol::DiagnosticRelatedInformation;
use swlsp_style::{
    ArgumentMismatch, Call, Callable, CallableKind, Index, StyleArea, argument_mismatches,
    is_native_function,
};
use swlsp_syntax::{LineIndex, TextRange};
use swlsp_textutil::eq_ignore_case;
use swlsp_uriutil::filepath;

use crate::callables::DocumentCallables;
use crate::diagnostics::{LookupError, ProblemAnalyzer, ScssVariableIndexReadiness};
use crate::modules::{ModuleSource, is_same_file, location};

pub const SCSS_MIXIN_MISSING_ARGUMENT_CODE: &str = "scss.mixin.missing-argument";
pub const SCSS_MIXIN_INVALID_ARGUMENT_CODE: &str = "scss.mixin.invalid-argument";
pub const SCSS_MIXIN_UNKNOWN_CODE: &str = "scss.mixin.unknown";

pub const SCSS_FUNCTION_MISSING_ARGUMENT_CODE: &str = "scss.function.missing-argument";
pub const SCSS_FUNCTION_INVALID_ARGUMENT_CODE: &str = "scss.function.invalid-argument";

/// Checks the includes of mixins or the calls of functions.
pub struct ScssCallableAnalyzer {
    kind: CallableKind,
    styles: Option<Arc<Index>>,
    readiness: Option<Arc<dyn ScssVariableIndexReadiness>>,
}

impl ScssCallableAnalyzer {
    pub fn new(
        kind: CallableKind,
        styles: Option<Arc<Index>>,
        readiness: Option<Arc<dyn ScssVariableIndexReadiness>>,
    ) -> Self {
        Self {
            kind,
            styles,
            readiness,
        }
    }
}

impl ProblemAnalyzer for ScssCallableAnalyzer {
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
        let callables = DocumentCallables::new(styles, &path, &root);
        let calls = callables.analysis.calls.iter();
        let mut looked_up: HashMap<&str, Vec<Callable>> = HashMap::new();
        let mut knows_core_mixins = None;
        let mut problems = Vec::new();
        for call in calls.filter(|call| call.usage.kind == self.kind) {
            ctx.check()?;
            let name = call.usage.name.as_str();
            if !looked_up.contains_key(name) {
                let definitions = callables.definitions(self.kind, name).map_err(|error| {
                    LookupError::new(format!("resolve SCSS {} {name}", noun(self.kind)), error)
                })?;
                looked_up.insert(name, definitions);
            }
            let definitions = &looked_up[name];
            if definitions.is_empty() {
                if self.kind == CallableKind::Function
                    || callables.source(call) != ModuleSource::Global
                    || callables.uses_global_module()
                {
                    continue;
                }
                let known = match knows_core_mixins {
                    Some(known) => known,
                    None => *knows_core_mixins.insert(core_mixins_indexed(styles, &path)?),
                };
                if known {
                    problems.push(unknown_mixin(call));
                }
                continue;
            }
            // Another stylesheet's `scale` need not be imported here, and
            // without it the call is the CSS function.
            if self.kind == CallableKind::Function
                && call.namespace.is_none()
                && is_native_function(name)
                && !definitions
                    .iter()
                    .any(|definition| is_same_file(&definition.file, &path))
            {
                continue;
            }
            let candidates = callables.candidates(call, definitions);
            problems.extend(argument_problems(
                call,
                &candidates,
                &path,
                document.line_index(),
            ));
        }
        Ok(problems)
    }
}

fn noun(kind: CallableKind) -> &'static str {
    match kind {
        CallableKind::Mixin => "mixin",
        CallableKind::Function => "function",
    }
}

/// Whether the mixins every stylesheet of the application can use are
/// indexed: Bootstrap's in the Storefront, the shared ones in the
/// Administration. A plugin opened without Shopware lacks them.
pub(super) fn core_mixins_indexed(styles: &Index, path: &str) -> Result<bool, BoxError> {
    let (area, marker) = match StyleArea::of(path) {
        Some(area @ StyleArea::Storefront) => (area, "media-breakpoint-up"),
        Some(area @ StyleArea::Administration) => (area, "flex-centering"),
        None => return Ok(false),
    };
    Ok(styles
        .callable_definitions(CallableKind::Mixin, marker)?
        .iter()
        .any(|definition| StyleArea::of(&definition.file) == Some(area)))
}

fn unknown_mixin(call: &Call) -> Problem {
    let name = &call.usage.name;
    Problem {
        id: DiagnosticId::from(SCSS_MIXIN_UNKNOWN_CODE),
        range: TextRange::from(call.usage.range),
        message: format!("SCSS mixin '{name}' is not defined"),
        payload: Some(json!({ "mixin": name })),
        ..Problem::default()
    }
}

/// The problems of a call, none when one of `candidates` accepts it:
/// which of several definitions wins depends on the import order.
fn argument_problems(
    call: &Call,
    candidates: &[Callable],
    path: &str,
    lines: &LineIndex,
) -> Vec<Problem> {
    let Some((definition, mismatches)) = candidates
        .iter()
        .map(|definition| (definition, argument_mismatches(call, definition)))
        .min_by_key(|(_, mismatches)| mismatches.len())
    else {
        return Vec::new();
    };
    let name = &call.usage.name;
    let noun = noun(call.usage.kind);
    let (missing_code, invalid_code) = match call.usage.kind {
        CallableKind::Mixin => (
            SCSS_MIXIN_MISSING_ARGUMENT_CODE,
            SCSS_MIXIN_INVALID_ARGUMENT_CODE,
        ),
        CallableKind::Function => (
            SCSS_FUNCTION_MISSING_ARGUMENT_CODE,
            SCSS_FUNCTION_INVALID_ARGUMENT_CODE,
        ),
    };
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
            id: DiagnosticId::from(missing_code),
            range: TextRange::from(call.usage.range),
            message: format!(
                "SCSS {noun} '{name}' requires {} {}",
                if missing.len() == 1 {
                    "the argument"
                } else {
                    "the arguments"
                },
                listed.join(", ")
            ),
            payload: Some(json!({ noun: name, "parameters": missing })),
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
                format!("SCSS {noun} '{name}' has no parameter ${argument}"),
            ),
            ArgumentMismatch::Surplus { range } => (
                *range,
                match allowed {
                    0 => format!("SCSS {noun} '{name}' takes no arguments"),
                    1 => format!("SCSS {noun} '{name}' takes only 1 argument"),
                    _ => format!("SCSS {noun} '{name}' takes only {allowed} arguments"),
                },
            ),
            ArgumentMismatch::Duplicate {
                name: argument,
                range,
            } => (
                *range,
                format!("${argument} is already passed to SCSS {noun} '{name}' by position"),
            ),
        };
        problems.push(Problem {
            id: DiagnosticId::from(invalid_code),
            range: TextRange::from(range),
            message,
            payload: Some(json!({ noun: name })),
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
        message: match call.usage.kind {
            CallableKind::Mixin => format!("Mixin '{}' is defined here", definition.name),
            CallableKind::Function => format!("Function '{}' is defined here", definition.name),
        },
    };
    for problem in &mut problems {
        problem.related_information = vec![related.clone()];
    }
    problems
}

#[cfg(test)]
#[path = "scss_callable_tests.rs"]
mod tests;
