use std::sync::Arc;

use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_lsp::{CompletionProvider, Context};
use swlsp_lsp_protocol as protocol;
use swlsp_style::Index;

use super::MixinCompletionProvider;
use super::test_support::request_with_cursor;

const STOREFRONT: &str = "/project/src/Resources/app/storefront/src/scss";

/// Completes at `|` in the Storefront's `base.scss`.
fn complete(source: &str) -> Vec<protocol::CompletionItem> {
    let dir = tempfile::tempdir().unwrap();
    let index = Arc::new(Index::new(dir.path(), None).unwrap());
    for (path, source) in [
        (
            format!("{STOREFRONT}/_mixins.scss"),
            "@mixin badge($color, $border, $size: 1rem) {} @mixin plain {}",
        ),
        (
            format!("{STOREFRONT}/_theme.scss"),
            "@mixin themed($args...) {}",
        ),
        (format!("{STOREFRONT}/base.scss"), "@mixin stale {}"),
        (
            "/project/src/Resources/app/administration/src/a.scss".to_owned(),
            "@mixin admin-only {}",
        ),
    ] {
        index
            .index(&ParsedFile::new(path, source.as_bytes().to_vec()))
            .unwrap();
    }
    MixinCompletionProvider::new(Some(index)).get_completions(
        &Context::background(),
        &request_with_cursor(&format!("file://{STOREFRONT}/base.scss"), source),
    )
}

fn labels(source: &str) -> Vec<String> {
    complete(source)
        .into_iter()
        .map(|item| item.label)
        .collect()
}

fn inserted(item: &protocol::CompletionItem) -> (&str, u32, u32) {
    let edit = item.text_edit.as_ref().unwrap();
    (
        edit.new_text.as_str(),
        edit.range.start.character,
        edit.range.end.character,
    )
}

#[test]
fn mixins_of_the_application_are_offered_after_include() {
    let all = ["badge", "own", "plain", "themed"];
    for source in [
        "@mixin own {}\n.a { @include |",
        "@mixin own {}\n.a { @include |; }",
        "@mixin own {}\n.a { @include ba|; }",
        "@mixin own {}\n.a {\n  @include |\n  color: red;\n}",
    ] {
        assert_eq!(labels(source), all, "{source}");
    }
}

#[test]
fn other_positions_offer_nothing() {
    for source in [
        ".a { @include| }",
        ".a { @include badge(|); }",
        ".a { @include badge |; }",
        ".a { @include /* ba| */; }",
        ".a { color: ba|; }",
        "@mixin ba|",
        "@use \"sass:meta\"; .a { @include meta.| }",
        ".a { @include undeclared.| }",
    ] {
        assert!(labels(source).is_empty(), "{source}");
    }
}

#[test]
fn a_namespace_limits_the_offer_to_its_module() {
    assert_eq!(
        labels("@use \"theme\" as t;\n.a { @include t.|; }"),
        ["themed"]
    );
    assert_eq!(
        labels("@use \"theme\" as t;\n.a { @include t.th|; }"),
        ["themed"]
    );
}

#[test]
fn required_arguments_are_inserted_unless_present() {
    let items = complete(".a { @include ba|; }");
    let badge = &items[0];
    assert_eq!(
        inserted(badge),
        ("badge(${1:\\$color}, ${2:\\$border})", 14, 16)
    );
    assert_eq!(
        badge.insert_text_format,
        Some(protocol::InsertTextFormat::SNIPPET)
    );
    assert_eq!(badge.detail, "badge($color, $border, $size: …)");
    assert_eq!(inserted(&items[1]), ("plain", 14, 16));
    assert_eq!(items[1].insert_text_format, None);

    let items = complete(".a { @include ba|x(red, blue); }");
    assert_eq!(inserted(&items[0]), ("badge", 14, 17));
}
