//! Symfony service-argument, routing/controller, event and console inspections.

mod controller;
mod request_get;
mod service_argument;
mod service_argument_rewrite;

#[cfg(test)]
mod tests;

use std::sync::Arc;

pub use controller::{CONTROLLER_METHOD_FIX_ID, new_controller};
pub use request_get::new_request_get;
pub use service_argument::{SERVICE_ARGUMENTS_FIX_ID, SERVICE_METHOD_FIX_ID, new_service_argument};
pub use swlsp_ide_php_support::inspections::{
    PHP_EDIT_FIX_ID as INVOKABLE_RETURN_TYPE_FIX_ID, PhpMethodFix, PhpMethodParameter,
    PhpMethodPayload,
};

use serde_json::{Map, Value};
use swlsp_lsp::{Inspection, ProblemDefinition};
use swlsp_lsp_protocol::DiagnosticSeverity;
use swlsp_php::PhpIndex;

pub fn new_invokable_command(php_index: Option<PhpIndex>) -> Arc<dyn Inspection> {
    swlsp_ide_php_support::inspections::php_analyzer_inspection(
        crate::diagnostics::InvokableCommandAnalyzer::new(php_index),
    )
}

pub(crate) fn map_string(values: &Map<String, Value>, key: &str) -> String {
    values
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// The non-empty strings of a JSON array.
pub(crate) fn map_strings(values: &Map<String, Value>, key: &str) -> Vec<String> {
    let Some(Value::Array(items)) = values.get(key) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect()
}

pub(crate) fn definition(id: &str, severity: DiagnosticSeverity) -> ProblemDefinition {
    ProblemDefinition::new(id, "symfony", severity)
}
