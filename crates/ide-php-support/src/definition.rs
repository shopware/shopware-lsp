//! PHP go-to-definition helpers shared across domain crates.

use swlsp_ide::definition::common::file_range_location_or_uri;
use swlsp_language::LanguageId;
use swlsp_lsp::SyntaxContext;
use swlsp_lsp_protocol as protocol;
use swlsp_php::{PhpContext, PhpIndex};
use swlsp_php_semantic::Symbol;

pub mod common {
    pub use super::php_symbol_location;
    pub use swlsp_ide::definition::common::*;
}

pub mod php_common {
    pub use super::php_context;
    pub use swlsp_ide::definition::php_common::{location_key, unclamped_line_location};

    pub mod test_support {
        pub use super::super::test_support::php_index;
        pub use swlsp_ide::definition::php_common::test_support::*;
    }
}

/// The request's PHP semantic context, computed per request because
/// `PhpContext` is not `Send` and cannot travel in [`swlsp_lsp::Context`]: the memoized document analysis, falling back
/// to a fresh analysis of the open document. `None` outside PHP documents.
pub fn php_context(php: Option<&PhpIndex>, request: &SyntaxContext) -> Option<PhpContext> {
    if request.language != Some(LanguageId::Php) {
        return None;
    }
    let php = php?;
    let document = request.document.as_ref()?;
    if let Ok(Some(state)) = swlsp_lsp_phpanalysis::for_document(php, document) {
        return Some(php.analyzed_snapshot_context(
            request.node.as_ref(),
            state.document.clone(),
            Some(state.snapshot.clone()),
        ));
    }
    let root = request.root.as_ref()?;
    let path = swlsp_uriutil::path(&document.uri).unwrap_or_default();
    Some(php.document_context(
        &path,
        i64::from(document.version),
        request.node.as_ref(),
        root,
        document.source(),
    ))
}

/// The location of the symbol's selection range.
pub fn php_symbol_location(symbol: &Symbol) -> protocol::Location {
    file_range_location_or_uri(&symbol.path, symbol.selection_range)
}

pub mod test_support {
    use std::path::Path;

    use swlsp_php::PhpIndex;

    pub fn php_index(dir: &Path) -> PhpIndex {
        PhpIndex::open(dir, None).unwrap()
    }
}
