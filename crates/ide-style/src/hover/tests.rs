use std::sync::Arc;

use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_lsp::{Context, HoverProvider, HoverRequest, SyntaxContext, TextDocument};
use swlsp_lsp_protocol as protocol;
use swlsp_style::Index;

use super::VariableHoverProvider;

const STOREFRONT: &str = "/project/src/Resources/app/storefront/src/scss";

/// The hover at `|` in the Storefront's `base.scss`.
fn hover(source: &str) -> Option<String> {
    let dir = tempfile::tempdir().unwrap();
    let index = Arc::new(Index::new(dir.path(), None).unwrap());
    for (path, source) in [
        (
            format!("{STOREFRONT}/_variables.scss"),
            "\n$gap: 1rem !default;\n$alias: $gap;\n$brand: red;\n$link: $brand;",
        ),
        (
            "/project/src/Resources/theme.json".to_owned(),
            r##"{"config":{"fields":{"brand":{"value":"#fff"}}}}"##,
        ),
        (
            "/project/src/Resources/app/administration/src/a.scss".to_owned(),
            "$gap: 9px;",
        ),
    ] {
        index
            .index(&ParsedFile::new(path, source.as_bytes().to_vec()))
            .unwrap();
    }
    let offset = source.find('|').unwrap() as u32;
    let document = Arc::new(TextDocument::new(
        format!("file://{STOREFRONT}/base.scss"),
        &source.replacen('|', "", 1),
        1,
    ));
    let (line, character) = document.line_index().position_utf16(offset);
    let mut params = protocol::HoverParams::default();
    params.text_document.uri = document.uri.clone();
    params.position = protocol::Position { line, character };
    let request = HoverRequest {
        params,
        syntax: SyntaxContext::new(document, line, character),
    };
    VariableHoverProvider::new("/project", Some(index))
        .get_hover(&Context::background(), &request)
        .unwrap()
        .map(|hover| hover.contents.value)
}

const VARIABLES: &str = "src/Resources/app/storefront/src/scss/_variables.scss";

#[test]
fn a_global_variable_shows_its_value_and_file() {
    assert_eq!(
        hover(".a { b: $g|ap; }").unwrap(),
        format!("```scss\n$gap: 1rem\n```\n<small>{VARIABLES}:2</small>")
    );
}

#[test]
fn a_value_is_followed_while_it_is_unambiguous() {
    assert_eq!(
        hover(".a { b: $al|ias; }").unwrap(),
        format!("```scss\n$alias: $gap\n```\n= `1rem`\n\n<small>{VARIABLES}:3</small>")
    );
    let link = hover(".a { b: $li|nk; }").unwrap();
    assert!(!link.contains("= `"), "{link}");
}

#[test]
fn every_declaration_is_listed() {
    let brand = hover(".a { b: $br|and; }").unwrap();
    assert!(brand.contains("$brand: red"), "{brand}");
    assert!(brand.contains("$brand: #fff"), "{brand}");
    assert!(brand.contains("theme.json:1"), "{brand}");
}

#[test]
fn local_variables_show_their_own_value() {
    let text = "@mixin m($gap: 2px, $plain) {\n  a: $gap; b: $plain;\n}";
    let gap = hover(&text.replace("a: $gap", "a: $g|ap")).unwrap();
    assert!(gap.starts_with("```scss\n$gap: 2px\n```"), "{gap}");
    assert!(gap.ends_with("base.scss:1</small>"), "{gap}");
    let plain = hover(&text.replace("b: $plain", "b: $p|lain")).unwrap();
    assert!(plain.starts_with("```scss\n$plain\n```"), "{plain}");
}

#[test]
fn nothing_is_shown_for_unknown_and_built_in_variables() {
    assert_eq!(hover(".a { b: $mis|sing; }"), None);
    assert_eq!(hover("@use \"sass:math\"; .a { b: math.$g|ap; }"), None);
    assert_eq!(hover(".a { b|: 1; }"), None);
}
