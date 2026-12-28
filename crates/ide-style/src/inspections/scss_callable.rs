//! SCSS mixin include and function call inspections.

use std::sync::Arc;

use crate::diagnostics::{
    SCSS_FUNCTION_INVALID_ARGUMENT_CODE, SCSS_FUNCTION_MISSING_ARGUMENT_CODE,
    SCSS_MIXIN_INVALID_ARGUMENT_CODE, SCSS_MIXIN_MISSING_ARGUMENT_CODE, SCSS_MIXIN_UNKNOWN_CODE,
    ScssCallableAnalyzer, ScssVariableIndexReadiness,
};
use swlsp_indexer::WorkspaceSymbolCatalog;
use swlsp_language::LanguageId;
use swlsp_lsp::{
    DiagnosticId, Inspection, InspectionDefinition, InspectionScope, ProblemDefinition,
};
use swlsp_lsp_protocol::DiagnosticSeverity;

use swlsp_style::CallableKind;

use crate::inspections::BoundInspection;

/// Includes that do not fit their mixin, checked only once the workspace
/// symbol catalog reports a complete index.
pub fn new_scss_mixin(
    styles: Option<Arc<swlsp_style::Index>>,
    readiness: Option<Arc<WorkspaceSymbolCatalog>>,
) -> Arc<dyn Inspection> {
    inspection(
        CallableKind::Mixin,
        "scss.mixin",
        "Reports @include rules whose mixin does not exist or does not accept the passed arguments.",
        &[
            SCSS_MIXIN_MISSING_ARGUMENT_CODE,
            SCSS_MIXIN_INVALID_ARGUMENT_CODE,
            SCSS_MIXIN_UNKNOWN_CODE,
        ],
        styles,
        readiness,
    )
}

/// Calls that do not fit their function, checked under the same condition.
pub fn new_scss_function(
    styles: Option<Arc<swlsp_style::Index>>,
    readiness: Option<Arc<WorkspaceSymbolCatalog>>,
) -> Arc<dyn Inspection> {
    inspection(
        CallableKind::Function,
        "scss.function",
        "Reports SCSS function calls whose @function does not accept the passed arguments.",
        &[
            SCSS_FUNCTION_MISSING_ARGUMENT_CODE,
            SCSS_FUNCTION_INVALID_ARGUMENT_CODE,
        ],
        styles,
        readiness,
    )
}

fn inspection(
    kind: CallableKind,
    id: &str,
    description: &'static str,
    codes: &[&str],
    styles: Option<Arc<swlsp_style::Index>>,
    readiness: Option<Arc<WorkspaceSymbolCatalog>>,
) -> Arc<dyn Inspection> {
    let readiness = readiness.map(|catalog| catalog as Arc<dyn ScssVariableIndexReadiness>);
    Arc::new(BoundInspection {
        definition: InspectionDefinition {
            id: id.to_owned(),
            description,
            domain: "scss",
            scope: InspectionScope::Framework,
            languages: vec![LanguageId::Scss],
            problems: codes
                .iter()
                .map(|code| ProblemDefinition {
                    id: DiagnosticId::from(*code),
                    source: "scss".to_owned(),
                    default_severity: DiagnosticSeverity::ERROR,
                    disabled_by_default: false,
                })
                .collect(),
        },
        analyzers: vec![Arc::new(ScssCallableAnalyzer::new(kind, styles, readiness))],
        fixes: Vec::new(),
        bind: None,
    })
}
