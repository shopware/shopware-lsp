//! The `shopware.admin.dataset` inspection.

use std::sync::Arc;

use swlsp_lsp::Inspection;
use swlsp_lsp_protocol as protocol;

use super::app_permission::{AppPermissionFix, permission_binding};
use crate::diagnostics::{
    AdminDataset, DATASET_MISSING, DATASET_UNFILTERED, Project, ProjectAnalysis,
};
use crate::inspections::BoundInspection;

pub(crate) fn new_admin_dataset(analyzer: AdminDataset) -> Arc<dyn Inspection> {
    let mut definition = AdminDataset::INSPECTION.definition();
    for problem in &mut definition.problems {
        if problem.id.as_str() == DATASET_UNFILTERED {
            problem.default_severity = protocol::DiagnosticSeverity::HINT;
        }
    }
    Arc::new(BoundInspection {
        definition,
        analyzers: vec![Arc::new(Project::new(analyzer))],
        fixes: vec![Arc::new(AppPermissionFix(
            swlsp_extension::AppPrivilege::Read,
        ))],
        bind: Some(permission_binding(DATASET_MISSING, None)),
    })
}
