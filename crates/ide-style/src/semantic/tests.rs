use std::sync::Arc;

use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_lsp::{Context, SemanticTokensProvider, SemanticTokensRequest, TextDocument};
use swlsp_lsp_protocol::{SEMANTIC_TOKEN_MODIFIERS, SEMANTIC_TOKEN_TYPES};
use swlsp_style::Index;

use super::ScssSymbolProvider;

const STOREFRONT: &str = "/project/src/Resources/app/storefront/src/scss";

/// Each token of the theme's `file` as `text type.modifier`.
fn tokens(file: &str, source: &str) -> Vec<String> {
    tokens_at(&format!("{STOREFRONT}/{file}"), source)
}

fn tokens_at(path: &str, source: &str) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    let index = Arc::new(Index::new(dir.path(), None).unwrap());
    for (path, source) in [
        (
            format!("{STOREFRONT}/_own.scss"),
            "$own: 1; $primary: red; @mixin card($size) {} @function gap($a) {} @function scale($a) {}",
        ),
        (
            "/project/vendor/shopware/storefront/Resources/app/storefront/vendor/bootstrap/scss/a.scss"
                .to_owned(),
            "$primary: blue !default; $spacer: 1rem; @mixin media-breakpoint-up($name) {} @function add($a) {}",
        ),
        (
            "/project/src/Resources/theme.json".to_owned(),
            r#"{"config":{"fields":{"sw-color":{"type":"color"}}}}"#,
        ),
    ] {
        index
            .index(&ParsedFile::new(path, source.as_bytes().to_vec()))
            .unwrap();
    }
    let document = Arc::new(TextDocument::new(format!("file://{path}"), source, 1));
    ScssSymbolProvider::new("/project", Some(index))
        .get_semantic_tokens(
            &Context::background(),
            &SemanticTokensRequest {
                params: Default::default(),
                document,
            },
        )
        .unwrap()
        .iter()
        .map(|token| {
            let mut name = SEMANTIC_TOKEN_TYPES[token.token_type as usize].to_owned();
            for (bit, modifier) in SEMANTIC_TOKEN_MODIFIERS.iter().enumerate() {
                if token.modifiers & (1 << bit) != 0 {
                    name = format!("{name}.{modifier}");
                }
            }
            format!("{} {name}", &source[token.range])
        })
        .collect()
}

#[test]
fn variables_show_their_scope_and_origin() {
    assert_eq!(
        tokens(
            "base.scss",
            "$new: $own $unknown;
@mixin m($a, $b: $a) { $c: $a; @each $d in $c { e: $d; } $sw-color: 1; f: $sw-color; }
.x { a: \"#{$sw_color}\"; b: $primary; c: $spacer; }
$primary: green;"
        ),
        [
            "m function.declaration",
            "$a parameter.declaration",
            "$b parameter.declaration",
            "$a parameter",
            "$c variable.declaration.local",
            "$a parameter",
            "$d variable.declaration.local",
            "$c variable.local",
            "$d variable.local",
            "$sw-color variable.declaration.local",
            "$sw-color variable.local",
            "$sw_color variable.themeConfig",
            "$primary variable.defaultLibrary",
            "$spacer variable.defaultLibrary",
            "$primary variable.declaration.defaultLibrary",
        ]
    );
}

#[test]
fn defined_mixins_and_functions_differ_from_those_of_css() {
    assert_eq!(
        tokens(
            "base.scss",
            ".x { @include card($size: gap(1)); @include media-breakpoint-up(md) { a: add(1) calc(1px) darken(red, 1%) unknown(1); transform: scale(2); } @include missing; }"
        ),
        [
            "card function",
            "$size parameter",
            "gap function",
            "media-breakpoint-up function.defaultLibrary",
            "add function.defaultLibrary",
        ]
    );
}

#[test]
fn a_function_named_like_one_of_css_counts_where_it_is_defined() {
    assert_eq!(
        tokens(
            "base.scss",
            "@function scale($a) { @return 1; }\n.x { a: scale(2); }"
        ),
        [
            "scale function.declaration",
            "$a parameter.declaration",
            "scale function",
        ]
    );
}

#[test]
fn modules_and_vue_styles() {
    assert_eq!(
        tokens(
            "base.scss",
            "@use \"own\"; @use \"sass:math\";\n.x { a: own.$primary math.$pi own.gap(1) math.div(1, 2); }"
        ),
        ["gap function"]
    );
    assert_eq!(
        tokens(
            "a.vue",
            "<template><p>$spacer</p></template>\n<style lang=\"scss\">.x { a: $spacer gap(1); }</style>"
        ),
        ["$spacer variable.defaultLibrary", "gap function"]
    );
    assert!(tokens("a.css", ".x { a: gap(1); }").is_empty());
}

#[test]
fn definitions_in_a_package_are_marked_too() {
    assert_eq!(
        tokens_at(
            "/project/vendor/shopware/storefront/Resources/app/storefront/src/scss/b.scss",
            "@mixin new { a: gap(1); }"
        ),
        ["new function.declaration.defaultLibrary", "gap function",]
    );
}
