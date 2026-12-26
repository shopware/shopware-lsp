//! Hover ranges are UTF-16 positions for documents with non-ASCII text.

use std::sync::Arc;

use super::common::*;
use crate::hover::TwigHoverProvider;
use swlsp_extension::ExtensionIndexer;
use swlsp_lsp::TextDocument;
use swlsp_lsp_protocol as protocol;

fn range_text(document_source: &str, range: protocol::Range) -> String {
    let index = swlsp_syntax::LineIndex::new(document_source);
    let start = index.offset_utf16(range.start.line, range.start.character) as usize;
    let end = index.offset_utf16(range.end.line, range.end.character) as usize;
    document_source[start..end].to_owned()
}

fn assert_utf16_range(
    hover: &protocol::Hover,
    source: &str,
    name: &str,
    start: u32,
    end: u32,
    case: &str,
) {
    let range = hover.range.unwrap_or_else(|| panic!("{case}: no range"));
    assert_eq!(
        range,
        protocol::Range {
            start: protocol::Position {
                line: 0,
                character: start
            },
            end: protocol::Position {
                line: 0,
                character: end
            },
        },
        "{case}"
    );
    assert_eq!(range_text(source, range), name, "{case}");
}

#[test]
fn twig_icon_hover_range_uses_utf16_on_non_ascii_lines() {
    let root = tempfile::tempdir().unwrap();
    write(
        &root.path().join(
            "src/Storefront/Resources/app/storefront/dist/assets/icon/default/arrow-down.svg",
        ),
        "<svg/>",
    );
    let extensions = Arc::new(ExtensionIndexer::new(root.path().join("cache"), None).unwrap());
    let provider = TwigHoverProvider::new(p(root.path()), Some(extensions), None, None);
    let source = "{# ä😀 #} {% sw_icon 'arrow-down' %}";
    let document = TextDocument::new(
        uri(&root.path().join("src/Resources/views/page.html.twig")),
        source,
        1,
    );
    let request = request_at_position(document, source.find("arrow-down").unwrap() + 3);
    let result = hover(&provider, &request).unwrap_or_else(|| panic!("no hover for {source}"));
    assert!(value(&result).contains("**Icon**: `arrow-down`"));
    assert_utf16_range(&result, source, "arrow-down", 22, 32, "sw_icon");
}
