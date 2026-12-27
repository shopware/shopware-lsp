//! PHP find-references helpers shared across domain crates.

use std::sync::Arc;

use swlsp_language::LanguageId;
use swlsp_lsp::{ReferenceRequest, SyntaxContext};
use swlsp_php::{PhpContext, PhpIndex};
use swlsp_php_semantic::{Document, Snapshot};
use swlsp_syntax::TextRange;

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

/// The semantic document and snapshot for a PHP request: the request
/// context, else the indexed document, else a fresh analysis.
pub fn php_semantic_state(
    php: &PhpIndex,
    request: &ReferenceRequest,
    path: &str,
) -> Option<(Arc<Document>, Arc<Snapshot>)> {
    if let Some(context) = php_context(Some(php), request) {
        return Some((context.document, context.snapshot));
    }
    if let Some(document) = php.semantic_document(path) {
        return Some((Arc::new(document), php.semantic_snapshot()));
    }
    let document = request.document.as_ref()?;
    let root = request.root.as_ref()?;
    let analyzed =
        Arc::new(php.analyze_document(path, i64::from(document.version), root, document.source()));
    let snapshot = php.semantic_snapshot().with_document(&analyzed);
    Some((analyzed, snapshot))
}

/// A semantic symbol's selection range, else its full range.
pub fn symbol_range(symbol: &swlsp_php_semantic::Symbol) -> TextRange {
    if symbol.selection_range.is_empty() {
        symbol.range
    } else {
        symbol.selection_range
    }
}
