//! Helpers shared by definition providers (unclamped line locations, keys,
//! and test fixtures).

use swlsp_lsp_protocol as protocol;

/// A zero-width location at the start of a one-based line without clamping
/// (route declarations and tagged XML services). Line 0 saturates at the
/// first line because protocol lines are unsigned.
pub fn unclamped_line_location(path: &str, line: u32) -> protocol::Location {
    let position = protocol::Position {
        line: line.saturating_sub(1),
        character: 0,
    };
    protocol::Location {
        uri: swlsp_uriutil::file_uri(path),
        range: protocol::Range {
            start: position,
            end: position,
        },
    }
}

/// A key identifying a location by URI and range, for deduplication.
pub fn location_key(location: &protocol::Location) -> (String, u32, u32, u32, u32) {
    (
        location.uri.clone(),
        location.range.start.line,
        location.range.start.character,
        location.range.end.line,
        location.range.end.character,
    )
}

pub mod test_support {
    use std::path::Path;
    use std::sync::Arc;

    use swlsp_indexer::{Indexer, ParsedFile};
    use swlsp_lsp::{
        Context, DefinitionRequest, GotoDefinitionProvider, SyntaxContext, TextDocument,
    };
    use swlsp_lsp_protocol as protocol;
    use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextSize};

    pub fn p(path: &Path) -> String {
        swlsp_uriutil::filepath::from_slash(&path.to_string_lossy())
    }

    pub fn write(path: &Path, source: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, source).unwrap();
    }

    pub fn index(indexer: &dyn Indexer, path: &str, source: &str) {
        indexer
            .index(&ParsedFile::new(path, source.as_bytes().to_vec()))
            .unwrap();
    }

    pub fn document(uri: &str, source: &str) -> Arc<TextDocument> {
        Arc::new(TextDocument::new(uri, source, 1))
    }

    /// The deepest node at `offset`.
    pub fn node_at(document: &TextDocument, offset: usize) -> SyntaxNode {
        document
            .root()
            .unwrap()
            .node_at(TextSize::from(offset as u32))
            .unwrap()
    }

    /// A request with the cursor at `offset` and an explicit node.
    pub fn request_with_node(
        document: &Arc<TextDocument>,
        node: Option<SyntaxNode>,
        offset: usize,
    ) -> DefinitionRequest {
        let (line, character) = document.line_index().position_utf16(offset as u32);
        let mut params = protocol::DefinitionParams::default();
        params.text_document.uri = document.uri.clone();
        params.position = protocol::Position { line, character };
        DefinitionRequest {
            params,
            syntax: SyntaxContext {
                document: Some(document.clone()),
                language: document.language,
                root: document.root(),
                token: None,
                node,
            },
        }
    }

    /// The request at `offset` with the node from [`node_at`].
    pub fn request_at(document: &Arc<TextDocument>, offset: usize) -> DefinitionRequest {
        request_with_node(document, Some(node_at(document, offset)), offset)
    }

    pub fn definitions(
        provider: &dyn GotoDefinitionProvider,
        request: &DefinitionRequest,
    ) -> Vec<protocol::Location> {
        provider.get_definition(&Context::background(), request)
    }

    /// The source text a location covers.
    pub fn location_text<'a>(source: &'a str, location: &protocol::Location) -> &'a str {
        let lines = swlsp_syntax::LineIndex::new(source.to_owned());
        let start = lines.offset_utf16(location.range.start.line, location.range.start.character);
        let end = lines.offset_utf16(location.range.end.line, location.range.end.character);
        &source[start as usize..end as usize]
    }

    pub fn index_of(source: &str, needle: &str) -> usize {
        source
            .find(needle)
            .unwrap_or_else(|| panic!("{needle} not found"))
    }

    pub fn last_index_of(source: &str, needle: &str) -> usize {
        source
            .rfind(needle)
            .unwrap_or_else(|| panic!("{needle} not found"))
    }
}
