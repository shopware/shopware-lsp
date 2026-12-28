//! SCSS mixin include inspection.

use std::sync::Arc;

use crate::diagnostics::{
    SCSS_MIXIN_INVALID_ARGUMENT_CODE, SCSS_MIXIN_MISSING_ARGUMENT_CODE, SCSS_MIXIN_UNKNOWN_CODE,
    ScssMixinAnalyzer, ScssVariableIndexReadiness,
};
use swlsp_indexer::WorkspaceSymbolCatalog;
use swlsp_language::LanguageId;
use swlsp_lsp::{
    DiagnosticId, Inspection, InspectionDefinition, InspectionScope, ProblemDefinition,
};
use swlsp_lsp_protocol::DiagnosticSeverity;

use crate::inspections::BoundInspection;

/// Includes that do not fit their mixin, checked only once the workspace
/// symbol catalog reports a complete index.
pub fn new_scss_mixin(
    styles: Option<Arc<swlsp_style::Index>>,
    readiness: Option<Arc<WorkspaceSymbolCatalog>>,
) -> Arc<dyn Inspection> {
    let readiness = readiness.map(|catalog| catalog as Arc<dyn ScssVariableIndexReadiness>);
    let problem = |code: &str| ProblemDefinition {
        id: DiagnosticId::from(code),
        source: "scss".to_owned(),
        default_severity: DiagnosticSeverity::ERROR,
        disabled_by_default: false,
    };
    Arc::new(BoundInspection {
        definition: InspectionDefinition {
            id: "scss.mixin".to_owned(),
            description: "Reports @include rules whose mixin does not exist or does not accept the passed arguments.",
            domain: "scss",
            scope: InspectionScope::Framework,
            languages: vec![LanguageId::Scss],
            problems: vec![
                problem(SCSS_MIXIN_MISSING_ARGUMENT_CODE),
                problem(SCSS_MIXIN_INVALID_ARGUMENT_CODE),
                problem(SCSS_MIXIN_UNKNOWN_CODE),
            ],
        },
        analyzers: vec![Arc::new(ScssMixinAnalyzer::new(styles, readiness))],
        fixes: Vec::new(),
        bind: None,
    })
}
