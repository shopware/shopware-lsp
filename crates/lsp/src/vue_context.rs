//! Maps a cursor in a mixed host-language tree (such as Vue SFCs) back to its
//! embedded language.

use swlsp_language::LanguageId;
use swlsp_syntax::SyntaxNode;

/// The embedded language at `node` inside a host document (such as Vue SFC
/// `<template>`, `<script>`, and `<style>` sections); other documents keep
/// their registered language.
pub fn effective_syntax_language(
    document_language: Option<LanguageId>,
    node: Option<&SyntaxNode>,
) -> Option<LanguageId> {
    let host = document_language?;
    for current in node.into_iter().flat_map(SyntaxNode::ancestors) {
        if let Some(embedded) = host.embedded_language(current.kind()) {
            return Some(embedded);
        }
    }
    Some(host)
}
