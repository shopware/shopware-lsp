//! Small helpers private to the Shopware analyzer group.

use swlsp_lsp::{DiagnosticId, Problem};
use swlsp_lsp_protocol as protocol;
use swlsp_syntax::TextRange;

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
