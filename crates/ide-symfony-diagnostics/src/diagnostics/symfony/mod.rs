//! Symfony analyzers: Messenger, Console, Serializer, Validation, Doctrine,
//! assets, embedded languages and SCSS variables.

mod console;
mod embedded;

#[cfg(test)]
mod tests;

pub use console::{
    ConsoleAnalyzer, MISSING_CONSOLE_ARGUMENT_CODE, MISSING_CONSOLE_COMMAND_CODE,
    MISSING_CONSOLE_OPTION_CODE,
};
pub use embedded::{
    EmbeddedCssAnalyzer, EmbeddedJsonAnalyzer, EmbeddedLanguageAnalyzer, EmbeddedXPathAnalyzer,
    INVALID_EMBEDDED_CSS_CODE, INVALID_EMBEDDED_JSON_CODE, INVALID_EMBEDDED_XPATH_CODE,
};

use serde_json::{Value, json};
use swlsp_lsp::{DiagnosticId, Problem};
use swlsp_lsp_protocol::DiagnosticSeverity;
use swlsp_syntax::TextRange;
use swlsp_textutil::lowercase;
use swlsp_uriutil::filepath;

/// The lowercased extension of the last path element.
pub(crate) fn lower_ext(path: &str) -> String {
    lowercase(filepath::ext(path))
}

/// The `{"suggestions": [...]}` payload.
pub(crate) fn suggestions_payload(suggestions: Vec<String>) -> Value {
    json!({ "suggestions": suggestions })
}

/// A Symfony warning with a suggestion payload.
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
