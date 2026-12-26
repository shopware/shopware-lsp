//! Hover ranges are UTF-16 positions for documents with non-ASCII text.

use std::sync::Arc;

use super::common::*;
use crate::hover::AdminHoverProvider;
use swlsp_admin::AdminComponentIndexer;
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
fn admin_component_hover_range_uses_utf16_on_non_ascii_lines() {
    let root = tempfile::tempdir().unwrap();
    let index = Arc::new(AdminComponentIndexer::new(&p(&root.path().join("cache")), None).unwrap());
    let admin_root = root
        .path()
        .join("src/Administration/Resources/app/administration/src");
    index_file(
        index.as_ref(),
        &p(&admin_root.join("main.ts")),
        "Shopware.Component.register('sw-card', { props: { title: String } });",
    );
    let provider = AdminHoverProvider::new(p(root.path()), index);
    for (case, file, source, start, end) in [
        (
            "twig tag",
            "consumer.html.twig",
            "{# ä😀 #} <sw-card></sw-card>",
            11,
            18,
        ),
        (
            "javascript registry",
            "consumer.ts",
            "/* ä😀 */ Shopware.Component.getComponentRegistry().get('sw-card')",
            57,
            64,
        ),
    ] {
        let document = TextDocument::new(uri(&admin_root.join(file)), source, 1);
        let request = request_at_position(document, source.find("sw-card").unwrap() + 3);
        let result = hover(&provider, &request).unwrap_or_else(|| panic!("no hover for {source}"));
        assert!(value(&result).contains("`sw-card`"), "{case}");
        assert_utf16_range(&result, source, "sw-card", start, end, case);
    }
}
