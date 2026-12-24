//! App script inspection.

use std::sync::Arc;

use swlsp_extension::AppPrivilege;
use swlsp_language::LanguageId;
use swlsp_lsp::{
    DiagnosticId, Inspection, InspectionDefinition, InspectionScope, ProblemDefinition,
};
use swlsp_lsp_protocol as protocol;

use super::app_permission::{AppPermissionFix, permission_binding};
use crate::diagnostics::AppScriptAnalyzer;
use crate::inspections::{BoundInspection, RewriteNodeFix};

pub fn new_app_script(analyzer: AppScriptAnalyzer) -> Arc<dyn Inspection> {
    let problem = |id: &str| ProblemDefinition {
        id: DiagnosticId::from(id),
        source: "shopware-lsp".to_owned(),
        default_severity: protocol::DiagnosticSeverity::ERROR,
        disabled_by_default: false,
    };
    Arc::new(BoundInspection {
        definition: InspectionDefinition {
            id: "shopware.app_script".to_owned(),
            description: "Checks app script services, config keys, DAL entities, sync operations, permissions and discarded responses.",
            domain: "shopware.appScripts",
            scope: InspectionScope::Framework,
            languages: vec![LanguageId::Twig],
            problems: vec![
                problem("app_script.permission-missing"),
                problem("app_script.write-permission-missing"),
                problem("app_script.invalid-sync-operation"),
                problem("app_script.service-unavailable"),
                ProblemDefinition {
                    default_severity: protocol::DiagnosticSeverity::WARNING,
                    ..problem("app_script.unknown-entity")
                },
                ProblemDefinition {
                    default_severity: protocol::DiagnosticSeverity::WARNING,
                    ..problem("app_script.unknown-config-key")
                },
                ProblemDefinition {
                    default_severity: protocol::DiagnosticSeverity::WARNING,
                    ..problem("app_script.response-unused")
                },
            ],
        },
        analyzers: vec![Arc::new(analyzer)],
        fixes: vec![
            Arc::new(AppPermissionFix(AppPrivilege::Read)),
            Arc::new(AppPermissionFix(AppPrivilege::Create)),
            Arc::new(AppPermissionFix(AppPrivilege::Update)),
            Arc::new(AppPermissionFix(AppPrivilege::Delete)),
            Arc::new(RewriteNodeFix),
        ],
        bind: Some(permission_binding(
            "app_script.permission-missing",
            Some("app_script.write-permission-missing"),
        )),
    })
}
