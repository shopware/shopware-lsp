//! Inspections of the Symfony components domain.

mod event;
mod help;
#[cfg(test)]
mod tests;

use std::sync::Arc;

pub use event::{EVENT_METHOD_FIX_ID, new_event};

use serde_json::{Map, Value};
use swlsp_ide::inspections::analyzer_inspection as analyzer;
use swlsp_ide::{Registrar, Services};
use swlsp_ide_php_support::ServicesPhpExt as _;
use swlsp_lsp::{Inspection, ProblemDefinition};
use swlsp_lsp_protocol::DiagnosticSeverity;
use swlsp_php::PhpIndex;

#[allow(unused_imports)]
pub(crate) use swlsp_ide::inspections::*;
pub(crate) use swlsp_ide_php_support::inspections::*;

use crate::diagnostics;

pub fn new_event_constant(php_index: Option<PhpIndex>) -> Arc<dyn Inspection> {
    php_analyzer_inspection(diagnostics::EventConstantAnalyzer::new(php_index))
}

pub(crate) fn map_string(values: &Map<String, Value>, key: &str) -> String {
    values
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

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

pub(crate) fn register(server: &Registrar<'_>, s: &Services) {
    let php = || s.php();
    let services = s.require::<swlsp_symfony::ServiceIndex>();
    server.rule_help("symfony.components", help::COMPONENTS);
    let add = |inspection| server.inspection(inspection);

    add(new_event_constant(php()));
    add(analyzer(diagnostics::DoctrineAnalyzer::new(
        Some(s.require::<swlsp_doctrine::Index>()),
        php(),
        Some(s.require::<swlsp_shopware_dal::Index>()),
    )));
    add(analyzer(diagnostics::AssetAnalyzer::new(
        Some(s.require::<swlsp_asset::Index>()),
        php(),
    )));
    add(new_event(
        Some(s.require::<swlsp_event::Index>()),
        php(),
        Some(services),
    ));
    add(analyzer(diagnostics::MessengerAnalyzer::new(php())));
    add(analyzer(diagnostics::SerializerAnalyzer::new(
        Some(s.require::<swlsp_serializer::Index>()),
        php(),
    )));
    add(analyzer(diagnostics::ValidationAnalyzer::new(php())));
}
