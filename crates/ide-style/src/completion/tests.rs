use std::sync::Arc;

use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_lsp::{CompletionProvider, Context};
use swlsp_lsp_protocol as protocol;
use swlsp_style::Index;

use super::test_support::request_with_cursor;
use super::{CallableCompletionProvider, VariableCompletionProvider};

const STOREFRONT: &str = "/project/src/Resources/app/storefront/src/scss";

/// Completes at `|` in the Storefront's `base.scss`.
fn complete(source: &str) -> Vec<protocol::CompletionItem> {
    let dir = tempfile::tempdir().unwrap();
    let index = Arc::new(Index::new(dir.path(), None).unwrap());
    for (path, source) in [
        (
            format!("{STOREFRONT}/_mixins.scss"),
            "@mixin badge($color, $border, $size: 1rem) {} @mixin plain {} @function divide($a, $b, $c: 1) {} @function none() {}",
        ),
        (
            format!("{STOREFRONT}/_theme.scss"),
            "@mixin themed($args...) {}",
        ),
        (format!("{STOREFRONT}/base.scss"), "@mixin stale {}"),
        (
            "/project/src/Resources/app/administration/src/a.scss".to_owned(),
            "@mixin admin-only {} @function admin-size() {}",
        ),
    ] {
        index
            .index(&ParsedFile::new(path, source.as_bytes().to_vec()))
            .unwrap();
    }
    CallableCompletionProvider::new(Some(index)).get_completions(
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
        ".a { @include badge |; }",
        ".a { @include /* ba| */; }",
        ".a { @include divide |; }",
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

#[test]
fn functions_of_the_application_are_offered_in_values() {
    for source in [
        ".a { b: | }",
        ".a { b: di|; }",
        ".a { b: 1px di|",
        ".a { b: 1px+di|; }",
        ".a { b: calc(1px + #{|}); }",
        ".a-#{di|} { b: c; }",
        "$a: |;",
        "$a: (b: di|);",
        "$a: divide(1, |);",
        "@if | { }",
        "@if not di| { }",
        "@each $a in | { }",
        "@mixin f($a: di|) { }",
        "@include badge(|);",
        "@include badge($color: di|);",
        "@media (min-width: |) { }",
    ] {
        assert_eq!(labels(source), ["divide", "none"], "{source}");
    }
    assert_eq!(
        labels("@function f($a) { @return | }"),
        ["divide", "f", "none"]
    );
    for source in [
        "di|",
        ".a { di| }",
        ".a { b: c; di| }",
        ".a:di| { b: c; }",
        ".a { b: c !di|; }",
        ".a { b: #di|; }",
        ".a { b: \"di|\"; }",
        ".a { b: c // di|\n }",
        "@function di|",
        "@function f(|) { }",
        "@use \"theme\" as di|;",
        "@use \"sass:math\"; .a { b: math.| }",
    ] {
        assert!(labels(source).is_empty(), "{source}");
    }
}

#[test]
fn functions_are_inserted_with_parentheses() {
    let items = complete(".a { b: di|; }");
    assert_eq!(inserted(&items[0]), ("divide(${1:\\$a}, ${2:\\$b})", 8, 10));
    assert_eq!(items[0].detail, "divide($a, $b, $c: …)");
    assert_eq!(inserted(&items[1]), ("none($0)", 8, 10));
    let items = complete(".a { b: di|(1, 2); }");
    assert_eq!(inserted(&items[0]), ("divide", 8, 10));
}

/// Completes a variable at `|` in the Storefront's `base.scss`.
fn complete_variable(source: &str) -> Vec<protocol::CompletionItem> {
    let dir = tempfile::tempdir().unwrap();
    let index = Arc::new(Index::new(dir.path(), None).unwrap());
    for (path, source) in [
        (
            format!("{STOREFRONT}/_variables.scss"),
            "$my_gap: 1px; $brand: red; .a { $hidden: 1; }",
        ),
        (format!("{STOREFRONT}/_theme.scss"), "$themed: 1;"),
        (format!("{STOREFRONT}/base.scss"), "$stale: 1;"),
        (
            "/project/src/Resources/app/administration/src/a.scss".to_owned(),
            "$admin-only: 1;",
        ),
        (
            "/project/src/Resources/theme.json".to_owned(),
            r#"{"config":{"fields":{"brand":{}}}}"#,
        ),
    ] {
        index
            .index(&ParsedFile::new(path, source.as_bytes().to_vec()))
            .unwrap();
    }
    VariableCompletionProvider::new(Some(index)).get_completions(
        &Context::background(),
        &request_with_cursor(&format!("file://{STOREFRONT}/base.scss"), source),
    )
}

fn variable_labels(source: &str) -> Vec<String> {
    complete_variable(source)
        .into_iter()
        .map(|item| item.label)
        .collect()
}

#[test]
fn visible_variables_are_offered_after_a_dollar_sign() {
    // `$brand` is a theme field, which the theme domain offers.
    for source in [
        "$own: 1; .a { $in: 1; b: $|",
        "$own: 1; .a { $in: 1; b: $|; }",
        "$own: 1; .a { $in: 1; b: calc(1px + $m|y); }",
        "$own: 1; @mixin m($in) { b: $|; }",
        "$own: 1; .b { $out: 1; } @each $in in a { b: $|; }",
        "$own: 1; .a { $in: 1; $n|: 1; }",
        "$own: 1; @mixin m($in, $b: $|) {}",
    ] {
        assert_eq!(
            variable_labels(source),
            ["$in", "$my_gap", "$own", "$themed"],
            "{source}"
        );
    }
    assert_eq!(variable_labels("$o|: 1;"), ["$my_gap", "$themed"]);
}

#[test]
fn variables_are_not_offered_elsewhere() {
    for source in [
        ".a { b: |; }",
        ".a { b: |$my; }",
        "/* $| */",
        "@mixin m($|) {}",
        "@mixin m($a, $na|) {}",
        "@each $| in a {}",
        "@use \"sass:math\"; .a { b: math.$|; }",
    ] {
        let labels = variable_labels(source);
        assert!(labels.is_empty(), "{source}: {labels:?}");
    }
}

#[test]
fn a_variable_is_replaced_from_its_dollar_sign_on() {
    let items = complete_variable(".a { b: $m|x; }");
    assert_eq!(inserted(&items[0]), ("$my_gap", 8, 11));
    assert_eq!(items[0].detail, "1px");
    let items = complete_variable("@mixin m($in: 2px) { b: $i|; }");
    assert_eq!(items[0].detail, "2px");
    let items = complete_variable("@use \"theme\" as t; .a { b: t.$|; }");
    assert_eq!(items.len(), 1);
    assert_eq!(inserted(&items[0]), ("$themed", 29, 30));
}
