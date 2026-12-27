//! Diagnostic analyzers of the Symfony components domain.

mod asset;
mod dbal_schema;
mod doctrine;
mod event;
mod event_constant;
mod messenger;
mod serializer;
mod validation;

#[cfg(test)]
mod tests;

pub use asset::{
    AssetAnalyzer, MISSING_ASSET_CODE, MISSING_ASSET_PACKAGE_CODE, MISSING_ENCORE_ENTRY_CODE,
    MISSING_IMPORTMAP_CODE, MISSING_VITE_ENTRY_CODE,
};
pub use doctrine::{
    DoctrineAnalyzer, INVALID_DOCTRINE_TYPE_CLASS_CODE, MISSING_DOCTRINE_COLUMN_CODE,
    MISSING_DOCTRINE_TABLE_CODE, MISSING_DOCTRINE_TYPE_CLASS_CODE,
};
pub use event::EventAnalyzer;
pub use event_constant::{EVENT_NAME_LITERAL_CODE, EventConstantAnalyzer};
pub use messenger::{
    MISSING_MESSENGER_HANDLER_METHOD_CODE, MISSING_MESSENGER_MESSAGE_CODE, MessengerAnalyzer,
};
pub use serializer::{MISSING_SERIALIZER_CLASS_CODE, SerializerAnalyzer};
pub use validation::{MISSING_CONSTRAINT_OPTION_CODE, ValidationAnalyzer};

#[allow(unused_imports)]
pub(crate) use swlsp_ide_php_support::diagnostics::*;

use serde_json::{Value, json};
use swlsp_lsp::{DiagnosticId, Problem};
use swlsp_lsp_protocol::DiagnosticSeverity;
use swlsp_syntax::TextRange;
use swlsp_textutil::lowercase;
use swlsp_uriutil::filepath;

pub(crate) fn lower_ext(path: &str) -> String {
    lowercase(filepath::ext(path))
}

pub(crate) fn similar_value<S: AsRef<str>>(input: &str, candidates: &[S]) -> Value {
    Value::from(swlsp_suggestion::similar(input, candidates))
}

pub(crate) fn problem(
    id: &str,
    range: TextRange,
    message: String,
    severity: DiagnosticSeverity,
) -> Problem {
    Problem {
        id: DiagnosticId::from(id),
        range,
        message,
        severity: Some(severity),
        source: "symfony".to_owned(),
        ..Problem::default()
    }
}

pub(crate) fn suggestions_payload(suggestions: Vec<String>) -> Value {
    json!({ "suggestions": suggestions })
}

pub(crate) fn symfony_warning(
    id: &str,
    range: TextRange,
    message: String,
    suggestions: Vec<String>,
) -> Problem {
    Problem {
        id: DiagnosticId::from(id),
        range,
        message,
        severity: Some(DiagnosticSeverity::WARNING),
        source: "symfony".to_owned(),
        payload: Some(suggestions_payload(suggestions)),
        ..Problem::default()
    }
}
