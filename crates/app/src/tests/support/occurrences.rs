//! Assertions for names whose references and edits stay in the current document.
use super::TestClient;
use serde_json::{Value, json};
use swlsp_lsp::{fixture::parse, protocol_range};
use swlsp_lsp_protocol::DocumentHighlightKind;
use swlsp_syntax::LineIndex;

pub fn references(client: &TestClient, uri: &str, position: &Value, declaration: bool) -> Value {
    client.call(
        "textDocument/references",
        json!({
            "textDocument":{"uri":uri}, "position":position,
            "context":{"includeDeclaration":declaration}
        }),
    )
}

pub fn highlights(client: &TestClient, uri: &str, position: &Value) -> Value {
    client.call(
        "textDocument/documentHighlight",
        json!({"textDocument":{"uri":uri}, "position":position}),
    )
}

pub fn rename(client: &TestClient, uri: &str, position: &Value, next: &str) -> Value {
    client.call(
        "textDocument/rename",
        json!({
            "textDocument":{"uri":uri}, "position":position, "newName":next
        }),
    )
}

/// Mark each write with `{|decl:name|}` and each read with `{|ref:name|}`.
/// Check all three requests from each marked position in an unsaved edit.
pub fn check_symbol(client: &TestClient, uri: &str, version: i32, marked: &str, next: &str) {
    let (source, marks) = parse(marked);
    assert!(!marks.is_empty(), "missing symbol markers in {marked}");
    client.change(uri, version, &source);
    let lines = LineIndex::new(source);
    let ranges: Vec<_> = marks
        .iter()
        .map(|m| json!(protocol_range(&lines, m.range)))
        .collect();
    let locations: Vec<_> = ranges
        .iter()
        .map(|range| json!({"uri":uri,"range":range}))
        .collect();
    let reads: Vec<_> = locations
        .iter()
        .zip(&marks)
        .filter_map(|(location, mark)| (mark.code == "ref").then_some(location))
        .collect();
    let expected_highlights: Vec<_> = ranges
        .iter()
        .zip(&marks)
        .map(|(range, mark)| {
            let kind = match mark.code.as_str() {
                "decl" => DocumentHighlightKind::WRITE,
                "ref" => DocumentHighlightKind::READ,
                other => panic!("unexpected symbol marker {other}"),
            };
            json!({"range":range,"kind":kind})
        })
        .collect();
    let edits: Vec<_> = ranges
        .iter()
        .map(|range| json!({"range":range,"newText":next}))
        .collect();
    for range in &ranges {
        let pos = &range["start"];
        assert_eq!(
            highlights(client, uri, pos),
            json!(expected_highlights),
            "{marked}"
        );
        assert_eq!(
            references(client, uri, pos, true),
            json!(locations),
            "{marked}"
        );
        assert_eq!(
            references(client, uri, pos, false),
            if reads.is_empty() {
                Value::Null
            } else {
                json!(reads)
            },
            "{marked}"
        );
        assert_eq!(
            rename(client, uri, pos, next),
            json!({"changes":{(uri):edits}}),
            "{marked}"
        );
    }
}
