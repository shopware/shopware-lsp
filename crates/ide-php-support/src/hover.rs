//! PHP hover helpers shared across domain crates.

use swlsp_language::LanguageId;
use swlsp_lsp::SyntaxContext;
use swlsp_php::{PhpContext, PhpIndex};

/// The request's PHP semantic context for PHP documents.
pub fn php_context(php: Option<&PhpIndex>, syntax: &SyntaxContext) -> Option<PhpContext> {
    if syntax.language != Some(LanguageId::Php) {
        return None;
    }
    let php = php?;
    let document = syntax.document.as_ref()?;
    let state = swlsp_lsp_phpanalysis::for_document(php, document)
        .ok()
        .flatten()?;
    Some(php.analyzed_snapshot_context(
        syntax.node.as_ref(),
        state.document.clone(),
        Some(state.snapshot.clone()),
    ))
}
