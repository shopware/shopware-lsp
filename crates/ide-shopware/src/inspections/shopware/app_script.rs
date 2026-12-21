//! App script inspection.

use std::sync::Arc;

use swlsp_appscript::Index as AppScriptIndex;
use swlsp_extension::ExtensionIndexer;
use swlsp_language::LanguageId;
use swlsp_lsp::{
    DiagnosticId, Inspection, InspectionDefinition, InspectionScope, ProblemDefinition,
};
use swlsp_lsp_protocol as protocol;

use super::app_permission::{AppReadPermissionFix, permission_binding};
use crate::diagnostics::AppScriptAnalyzer;
use crate::inspections::BoundInspection;

pub fn new_app_script(
    index: Option<Arc<AppScriptIndex>>,
    extensions: Option<Arc<ExtensionIndexer>>,
) -> Arc<dyn Inspection> {
    let problem = |id: &str| ProblemDefinition {
        id: DiagnosticId::from(id),
        source: "shopware-lsp".to_owned(),
        default_severity: protocol::DiagnosticSeverity::ERROR,
        disabled_by_default: false,
    };
    Arc::new(BoundInspection {
        definition: InspectionDefinition {
            id: "shopware.app_script".to_owned(),
            description: "App scripts using a service the hook does not provide, or one the app lacks the permission for.",
            domain: "shopware.appScripts",
            scope: InspectionScope::Framework,
            languages: vec![LanguageId::Twig],
            problems: vec![
                problem("app_script.permission-missing"),
                problem("app_script.service-unavailable"),
            ],
        },
        analyzers: vec![Arc::new(AppScriptAnalyzer::new(index, extensions))],
        fixes: vec![Arc::new(AppReadPermissionFix)],
        bind: Some(permission_binding("app_script.permission-missing")),
    })
}
