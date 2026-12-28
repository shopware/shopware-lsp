//! Small helpers private to the Shopware analyzer group.

use serde_json::json;
use swlsp_lsp::{DiagnosticId, Problem, TextDocument};
use swlsp_lsp_protocol as protocol;
use swlsp_shopware_dal::Definition;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange};

pub(crate) fn trim_php_name(name: &str) -> &str {
    let name = name.trim();
    name.strip_prefix('\\').unwrap_or(name)
}

pub(crate) fn warning(code: &str, range: TextRange, message: String) -> Problem {
    Problem {
        id: DiagnosticId::from(code),
        range,
        message,
        severity: Some(protocol::DiagnosticSeverity::WARNING),
        source: "shopware-lsp".to_owned(),
        ..Problem::default()
    }
}

pub(crate) fn has_errors(document: &TextDocument, range: TextRange) -> bool {
    document
        .parse_errors()
        .iter()
        .any(|error| range.contains(error.range.start()))
}

/// A row that creates an entity without its required fields.
pub(crate) fn missing_fields(
    code: &str,
    row: &SyntaxNode,
    definition: &Definition,
    missing: &[&str],
) -> Option<Problem> {
    let (last, first) = missing.split_last()?;
    let names = quoted_names(first, last);
    let mut problem = warning(
        code,
        row.range_trimmed_trivia(),
        format!(
            "Missing required {} {names} when creating '{}'.",
            if first.is_empty() { "field" } else { "fields" },
            definition.name
        ),
    );
    problem.element = Some(row.clone().into());
    problem.payload = Some(json!({"entity":definition.name, "missing":missing}));
    Some(problem)
}

pub(crate) fn quoted_names(first: &[&str], last: &str) -> String {
    if first.is_empty() {
        format!("'{last}'")
    } else {
        format!("'{}' and '{last}'", first.join("', '"))
    }
}
