//! PHP completion helpers shared across domain crates.

pub use swlsp_ide::completion::{component_util, test_support};

pub mod common {
    pub use super::php_context;
    pub use swlsp_ide::completion::common::*;
}

use swlsp_lsp::SyntaxContext;
use swlsp_php::{PhpContext, PhpIndex};

/// The request's PHP analysis: the memoized document analysis, or a fresh unnamed
/// analysis when the document has no file path. `None` outside PHP
/// documents or without a tree.
pub fn php_context(index: &PhpIndex, syntax: &SyntaxContext) -> Option<PhpContext> {
    if syntax.language != Some(swlsp_language::LanguageId::Php) {
        return None;
    }
    let document = syntax.document.as_deref()?;
    match swlsp_lsp_phpanalysis::for_document(index, document) {
        Ok(Some(state)) => Some(index.analyzed_snapshot_context(
            syntax.node.as_ref(),
            state.document.clone(),
            Some(state.snapshot.clone()),
        )),
        Ok(None) => None,
        Err(_) => {
            let root = syntax.root.as_ref()?;
            Some(index.document_context(
                "",
                i64::from(document.version),
                syntax.node.as_ref(),
                root,
                document.source(),
            ))
        }
    }
}
