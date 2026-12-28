use std::sync::Arc;

use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_lsp::{CompletionProvider, Context};
use swlsp_lsp_protocol as protocol;
use swlsp_style::Index;

use super::test_support::request_with_cursor;
use super::{
    CallableCompletionProvider, ExtendCompletionProvider, ImportCompletionProvider,
    VariableCompletionProvider,
};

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
fn names_are_offered_in_interpolations_of_strings() {
    for source in [
        "$own: 1;\n.a { b: \"x #{|}\"; }",
        "$own: 1;\n.a { b: \"x #{di|\"; }\n.c { d: \"e\"; }",
        "$own: 1;\n.a { b: 'x #{1 + di|} y'; }",
    ] {
        assert_eq!(labels(source), ["divide", "none"], "{source}");
    }
    for source in [".a { b: \"x di|\"; }", ".a { b: \"#{1} di| #{2}\"; }"] {
        assert!(labels(source).is_empty(), "{source}");
    }
    let all = variable_labels(".a { b: $|; }");
    assert!(!all.is_empty());
    for source in [
        ".a { b: \"x #{$|}\"; }",
        ".a { b: \"x #{$|\"; }",
        ".a { b: \"#{none($|\"; }",
    ] {
        assert_eq!(variable_labels(source), all, "{source}");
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

#[test]
fn import_paths_are_completed_part_by_part() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    const PLUGIN: &str = "custom/A/src/Resources";
    let scss = format!("{PLUGIN}/app/storefront/src/scss");
    let core = "src/Storefront/Resources/app/storefront/vendor/bootstrap/scss";
    for file in [
        &format!("{scss}/base.scss"),
        &format!("{scss}/_mixins.scss"),
        &format!("{scss}/layout.scss"),
        &format!("{scss}/layout/_header.scss"),
        &format!("{scss}/layout/logo.svg"),
        &format!("{scss}/page/a/a.scss"),
        &format!("{scss}/node_modules/a.scss"),
        &format!("{PLUGIN}/app/storefront/vendor/tippy/tippy.scss"),
        &format!("{PLUGIN}/theme.json"),
        &format!("{core}/_grid.scss"),
        "src/Administration/Resources/app/administration/src/app/assets/scss/variables.scss",
    ] {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let theme =
            r#"{"style": [{"base.scss": {"resolve": {"vendor": "app/storefront/vendor"}}}]}"#;
        std::fs::write(path, theme).unwrap();
    }
    let provider = ImportCompletionProvider::new(root.to_string_lossy());
    let complete = |file: &str, source: &str| {
        let uri = swlsp_uriutil::file_uri(&root.join(file).to_string_lossy());
        provider.get_completions(&Context::background(), &request_with_cursor(&uri, source))
    };
    let labels = |file: &str, source: &str| -> Vec<String> {
        let items = complete(file, source).into_iter();
        items.map(|item| item.label).collect()
    };
    let base = format!("{scss}/base.scss");
    for (source, expected) in [
        (
            "@import '|';",
            &["layout", "layout/", "mixins", "page/", "~vendor/"][..],
        ),
        (
            "@import 'mixins', \"la|\";",
            &["layout", "layout/", "mixins", "page/", "~vendor/"],
        ),
        ("@use './|';", &["layout", "layout/", "mixins", "page/"]),
        ("@forward 'layout/|';", &["header"]),
        ("@include meta.load-css('page/a/|');", &["a"]),
        ("@import '~vendor/|';", &["tippy/"]),
        ("@import '~vendor/tippy/ti|", &["tippy"]),
        ("@import 'bootstrap/scss/|';", &["grid"]),
        (
            "@import '../scss/|';",
            &["layout", "layout/", "mixins", "page/"],
        ),
        ("@import 'none/|';", &[]),
        ("@import 'mixins'|;", &[]),
        ("@import |'mixins';", &[]),
        ("@use 'sass:|';", &[]),
        (".a { content: '|'; }", &[]),
        (
            "@import '|\n.a { b: 'c'; }",
            &["layout", "layout/", "mixins", "page/", "~vendor/"],
        ),
    ] {
        assert_eq!(labels(&base, source), expected, "{source}");
    }
    assert_eq!(
        labels(
            "custom/A/src/Resources/app/administration/src/a.scss",
            "@import '~scss/|';"
        ),
        ["variables"]
    );

    let items = complete(&base, "@import 'pa|xy/a/a';");
    assert_eq!(inserted(&items[3]), ("page", 9, 13));
    let items = complete(&base, "@import 'layout/he|ad';");
    assert_eq!(inserted(&items[0]), ("header", 16, 20));
    assert_eq!(items[0].detail, "_header.scss");
}

#[test]
fn classes_and_placeholders_are_offered_after_extend() {
    let dir = tempfile::tempdir().unwrap();
    let index = Arc::new(Index::new(dir.path(), None).unwrap());
    for (path, source) in [
        (
            format!("{STOREFRONT}/_a.scss"),
            ".btn { &-sm {} } %card {} .sm\\:up {} .x-#{$i} {}",
        ),
        (
            "/project/src/Resources/app/administration/src/a.scss".to_owned(),
            ".admin {}",
        ),
    ] {
        index
            .index(&ParsedFile::new(path, source.as_bytes().to_vec()))
            .unwrap();
    }
    let provider = ExtendCompletionProvider::new(Some(index));
    let complete = |source: &str| {
        provider.get_completions(
            &Context::background(),
            &request_with_cursor(&format!("file://{STOREFRONT}/base.scss"), source),
        )
    };
    let labels = |source: &str| -> Vec<String> {
        complete(source)
            .into_iter()
            .map(|item| item.label)
            .collect()
    };
    let classes = [".btn", ".btn-sm", ".own", ".sm\\:up"];
    assert_eq!(labels(".own { @extend .| }"), classes);
    assert_eq!(labels(".own {\n  @extend .|\n  color: red;\n}"), classes);
    assert_eq!(labels(".own { @extend .bt|n; }"), classes);
    assert_eq!(labels(".own { @extend %|; }"), ["%card"]);
    assert_eq!(labels(".own { @extend |; }").len(), 5);
    let item = &complete(".own { @extend .bt|n; }")[0];
    assert_eq!(inserted(item), (".btn", 15, 19));
    for source in [
        ".own { @extend| }",
        ".own { color: .| }",
        ".own { @include .| }",
        ".|",
        ".own { width: 10%| }",
    ] {
        assert!(labels(source).is_empty(), "{source}");
    }
}
