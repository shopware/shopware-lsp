use super::*;
use swlsp_language::LanguageId;

fn range(start: u32, end: u32) -> TextRange {
    TextRange::new(start.into(), end.into())
}

#[test]
fn builder_coalesces_insertions_in_declaration_order() {
    let mut builder = Builder::new("abc");
    builder.insert(1, "first").unwrap();
    builder.insert(1, "-second").unwrap();
    let edits = builder.finish().unwrap();
    assert_eq!(edits.len(), 1);
    assert_eq!(apply("abc", &edits).unwrap(), "afirst-secondbc");
}

#[test]
fn builder_rejects_overlapping_structural_edits() {
    let mut builder = Builder::new("abcdef");
    builder.replace_range(range(1, 4), "x").unwrap();
    builder.replace_range(range(3, 5), "y").unwrap();
    assert!(builder.finish().unwrap_err().is_overlap());

    let mut builder = Builder::new("abcdef");
    builder.replace_range(range(1, 4), "x").unwrap();
    builder.insert(2, "y").unwrap();
    assert!(builder.finish().unwrap_err().is_overlap());
}

#[test]
fn builder_rejects_ranges_outside_the_source() {
    let mut builder = Builder::new("abc");
    assert!(
        builder
            .replace_range(range(1, 4), "x")
            .unwrap_err()
            .is_invalid_range()
    );
}

#[test]
fn workspace_plan_rejects_duplicate_and_empty_documents() {
    let plan = WorkspacePlan {
        creates: vec![CreateFilePlan {
            uri: "file:///a".into(),
            content: String::new(),
        }],
        deletes: vec![DeleteFilePlan {
            uri: "file:///a".into(),
            ..DeleteFilePlan::default()
        }],
        ..WorkspacePlan::default()
    };
    assert_eq!(
        plan.compile().unwrap_err(),
        RewriteError::DuplicateDocument("file:///a".into())
    );
    let plan = WorkspacePlan {
        creates: vec![CreateFilePlan::default()],
        ..WorkspacePlan::default()
    };
    assert!(matches!(
        plan.compile().unwrap_err(),
        RewriteError::EmptyUri { .. }
    ));
}

fn json_document(source: &str) -> swlsp_syntax::Tree {
    std::hint::black_box(swlsp_parser_json::parse as fn(&str) -> _);
    LanguageId::Json
        .parse(source)
        .expect("json parser is wired")
        .tree
}

#[test]
fn element_handle_rejects_changed_document_version() {
    let source = r#"{"value": "bad"}"#;
    let tree = json_document(source);
    let element = tree.root().covering_element(range(10, 15));
    let handle = ElementHandle::new("file:///project/test.json", 3, LanguageId::Json, element);
    let error = handle
        .resolve("file:///project/test.json", 4, LanguageId::Json, &tree)
        .unwrap_err();
    assert!(error.is_stale());
    assert!(
        handle
            .resolve("file:///project/test.json", 3, LanguageId::Json, &tree)
            .is_ok()
    );
}

#[test]
fn element_handle_rejects_changed_text() {
    let tree = json_document(r#"{"value": "bad"}"#);
    let handle = ElementHandle::new(
        "file:///t.json",
        1,
        LanguageId::Json,
        tree.root().covering_element(range(10, 15)),
    );
    let changed = json_document(r#"{"value": "bud"}"#);
    assert!(
        handle
            .resolve("file:///t.json", 1, LanguageId::Json, &changed)
            .unwrap_err()
            .is_stale()
    );
}

#[test]
fn element_handle_survives_untyped_json_round_trip() {
    let source = r#"{"value": "transport-hash"}"#;
    let tree = json_document(source);
    let element = tree.root().covering_element(range(10, 26));
    let handle = ElementHandle::new("file:///project/test.json", 3, LanguageId::Json, element);

    let encoded = serde_json::to_string(&handle).unwrap();
    let untyped: serde_json::Value = serde_json::from_str(&encoded).unwrap();
    assert!(untyped["textHash"].is_string());
    let encoded = serde_json::to_string(&untyped).unwrap();
    let decoded: ElementHandle = serde_json::from_str(&encoded).unwrap();
    assert_eq!(handle, decoded);
    decoded
        .resolve("file:///project/test.json", 3, LanguageId::Json, &tree)
        .unwrap();
}

#[test]
fn element_handle_range_round_trips_with_capitalized_keys() {
    let source = r#"{"value": "transport-hash"}"#;
    let tree = json_document(source);
    let element = tree.root().covering_element(range(10, 26));
    let handle = ElementHandle::new("file:///project/test.json", 3, LanguageId::Json, element);

    let mut untyped = serde_json::to_value(&handle).unwrap();
    // Clients see the anchor range as "Start"/"End" and echo it back.
    assert_eq!(
        untyped["range"],
        serde_json::json!({"Start": 10, "End": 26})
    );
    let decoded: ElementHandle = serde_json::from_value(untyped.clone()).unwrap();
    assert_eq!(handle, decoded);
    // Only the spelling the server produces is accepted.
    untyped["range"] = serde_json::json!({"start": 10, "end": 26});
    assert!(serde_json::from_value::<ElementHandle>(untyped).is_err());
}

#[test]
fn apply_rejects_ranges_inside_a_character() {
    let source = "a😀b";
    let edits = vec![Edit::new(range(2, 3), "x")];
    assert!(apply(source, &edits).unwrap_err().is_invalid_range());
}

#[test]
fn apply_preserves_unedited_source_and_orders_edits() {
    let source = "one two three";
    let edits = vec![
        Edit::new(range(8, 13), "3"),
        Edit::new(range(0, 3), "1"),
        Edit::new(range(4, 4), "<"),
    ];
    assert_eq!(apply(source, &edits).unwrap(), "1 <two 3");
    assert_eq!(apply(source, &[]).unwrap(), source);
}

#[test]
fn removal_preserves_inline_neighbors_and_validates_boundaries() {
    assert_eq!(removal_range("a b c", range(2, 3)).unwrap(), range(1, 3));
    assert_eq!(removal_range("a\n  b", range(4, 5)).unwrap(), range(2, 5));
    assert_eq!(removal_range("a\n\n", range(1, 1)).unwrap(), range(1, 1));
    for invalid in [range(0, 1), range(1, 2), range(0, 3)] {
        assert!(removal_range("é", invalid).unwrap_err().is_invalid_range());
    }
}
