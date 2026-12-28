use super::*;
use std::path::Path;
use std::sync::Arc;
use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_lsp::{Context, ReferenceRequest, ReferencesProvider, SyntaxContext, TextDocument};
use swlsp_lsp_protocol as protocol;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextSize};
use swlsp_uriutil::file_uri;

pub(crate) fn p(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub(crate) fn index(indexer: &dyn Indexer, path: &Path, source: &str) {
    indexer
        .index(&ParsedFile::new(p(path), source.as_bytes().to_vec()))
        .unwrap();
}

pub(crate) fn document(path: &Path, source: &str, version: i32) -> Arc<TextDocument> {
    Arc::new(TextDocument::new(file_uri(&p(path)), source, version))
}

pub(crate) fn node_at(document: &TextDocument, offset: usize) -> Option<SyntaxNode> {
    document.root()?.node_at(TextSize::from(offset as u32))
}

/// A request at byte `offset` with the deepest node at that offset.
pub(crate) fn request(
    document: &Arc<TextDocument>,
    offset: usize,
    include_declaration: bool,
) -> ReferenceRequest {
    request_with_node(
        document,
        offset,
        node_at(document, offset),
        include_declaration,
    )
}

pub(crate) fn request_with_node(
    document: &Arc<TextDocument>,
    offset: usize,
    node: Option<SyntaxNode>,
    include_declaration: bool,
) -> ReferenceRequest {
    let (line, character) = document.line_index().position_utf16(offset as u32);
    let mut params = protocol::ReferenceParams::default();
    params.text_document.uri = document.uri.clone();
    params.position = protocol::Position { line, character };
    params.context.include_declaration = include_declaration;
    ReferenceRequest {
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

pub(crate) fn references(
    provider: &dyn ReferencesProvider,
    request: &ReferenceRequest,
) -> Vec<protocol::Location> {
    provider
        .get_references(&Context::background(), request)
        .unwrap()
}

pub(crate) fn uris(locations: &[protocol::Location]) -> Vec<String> {
    locations
        .iter()
        .map(|location| location.uri.clone())
        .collect()
}

/// Asserts that the location URIs equal `expected`, ignoring order.
pub(crate) fn assert_uris_match(locations: &[protocol::Location], expected: &[String]) {
    let mut actual = uris(locations);
    let mut expected = expected.to_vec();
    actual.sort();
    expected.sort();
    assert_eq!(actual, expected);
}

#[test]
fn style_class_references_connect_scss_and_twig() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let style_path = root.path().join("component.scss");
    let first = root.path().join("first.html.twig");
    let second = root.path().join("second.html.twig");
    let first_source = r#"<div class="sw-card"></div>"#;
    let index = Arc::new(swlsp_style::Index::new(cache.path(), None).unwrap());
    for (path, source) in [
        (&style_path, ".sw-card { color: red; }"),
        (&first, first_source),
        (&second, r#"<section class="layout sw-card"></section>"#),
    ] {
        self::index(index.as_ref(), path, source);
    }
    let document = document(&first, first_source, 1);
    let offset = first_source.find("sw-card").unwrap() + 2;
    let provider = StyleClassReferenceProvider::new(Some(index));
    let locations = references(&provider, &request(&document, offset, true));
    assert_uris_match(
        &locations,
        &[&style_path, &first, &second].map(|path| file_uri(&p(path))),
    );
    let locations = references(&provider, &request(&document, offset, false));
    assert_eq!(locations.len(), 2);
    assert_ne!(locations[0].uri, file_uri(&p(&style_path)));
}

#[test]
fn mixin_references_connect_definition_and_includes() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let storefront = root.path().join("src/Resources/app/storefront/src/scss");
    let mixins = storefront.join("_mixins.scss");
    let base = storefront.join("base.scss");
    let other = storefront.join("other.scss");
    let administration = root
        .path()
        .join("src/Resources/app/administration/src/a.scss");
    let index = Arc::new(swlsp_style::Index::new(cache.path(), None).unwrap());
    let mixins_source = "@mixin sw-badge($color) {}";
    let base_source = ".a { @include sw-badge(red); }\n.b { @include sw_badge(blue); }";
    for (path, source) in [
        (&mixins, mixins_source),
        (&base, "@include sw-badge(stale);"),
        (&other, ".c { @include sw-badge(green); }"),
        (&administration, ".d { @include sw-badge; }"),
    ] {
        self::index(index.as_ref(), path, source);
    }
    let provider = CallableReferenceProvider::new(Some(index));

    let definition = document(&mixins, mixins_source, 1);
    let offset = mixins_source.find("sw-badge").unwrap();
    let locations = references(&provider, &request(&definition, offset, false));
    assert_uris_match(&locations, &[&base, &other].map(|path| file_uri(&p(path))));

    let include = document(&base, base_source, 2);
    let offset = base_source.find("sw_badge").unwrap() + 2;
    let locations = references(&provider, &request(&include, offset, true));
    assert_uris_match(
        &locations,
        &[&base, &base, &other, &mixins].map(|path| file_uri(&p(path))),
    );
    let locations = references(&provider, &request(&include, offset, false));
    assert_eq!(locations.len(), 3);
}

#[test]
fn function_references_connect_definition_and_calls() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let storefront = root.path().join("src/Resources/app/storefront/src/scss");
    let functions = storefront.join("_functions.scss");
    let base = storefront.join("base.scss");
    let functions_source = "@function sw-gap($a) { @return $a; } @mixin sw-gap() {}";
    let base_source = "$a: sw_gap(1);\n.b { c: sw-gap(\"#{sw-gap(2)}\"); @include sw-gap; }";
    let index = Arc::new(swlsp_style::Index::new(cache.path(), None).unwrap());
    self::index(index.as_ref(), &functions, functions_source);
    self::index(index.as_ref(), &base, base_source);
    let provider = CallableReferenceProvider::new(Some(index));

    let definition = document(&functions, functions_source, 1);
    let offset = functions_source.find("sw-gap").unwrap();
    let locations = references(&provider, &request(&definition, offset, false));
    assert_uris_match(&locations, &[&base; 3].map(|path| file_uri(&p(path))));

    let call = document(&base, base_source, 2);
    let offset = base_source.find("sw-gap(2)").unwrap();
    let locations = references(&provider, &request(&call, offset, true));
    assert_uris_match(
        &locations,
        &[&base, &base, &base, &functions].map(|path| file_uri(&p(path))),
    );
}

#[test]
fn variable_references_connect_declarations_usages_and_theme_fields() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let storefront = root.path().join("src/Resources/app/storefront/src/scss");
    let variables = storefront.join("_variables.scss");
    let base = storefront.join("base.scss");
    let other = storefront.join("other.scss");
    let theme = root.path().join("src/Resources/theme.json");
    let administration = root
        .path()
        .join("src/Resources/app/administration/src/a.scss");
    let index = Arc::new(swlsp_style::Index::new(cache.path(), None).unwrap());
    let variables_source = "$gap: 1px !default;";
    let base_source = "@mixin m($gap) { a: $gap; }\n.a { b: $gap; c: \"#{$gap}\"; }";
    let theme_source = r#"{"config":{"fields":{"gap":{"type":"text"}}}}"#;
    for (path, source) in [
        (&variables, variables_source),
        (&base, ".stale { b: $gap $gap $gap; }"),
        (&other, ".c { b: $gap; }"),
        (&theme, theme_source),
        (&administration, ".d { b: $gap; }"),
    ] {
        self::index(index.as_ref(), path, source);
    }
    let provider = VariableReferenceProvider::new(Some(index));
    let uris = |paths: &[&std::path::PathBuf]| -> Vec<String> {
        paths.iter().map(|path| file_uri(&p(path))).collect()
    };

    let declaration = document(&variables, variables_source, 1);
    let locations = references(&provider, &request(&declaration, 2, false));
    assert_uris_match(&locations, &uris(&[&base, &base, &base, &other]));

    let usage = document(&base, base_source, 2);
    let offset = base_source.find("b: $gap").unwrap() + 4;
    let locations = references(&provider, &request(&usage, offset, false));
    assert_uris_match(&locations, &uris(&[&base, &base, &other]));
    let locations = references(&provider, &request(&usage, offset, true));
    assert_uris_match(
        &locations,
        &uris(&[&base, &base, &other, &variables, &theme]),
    );

    // A parameter has nothing to do with the global variable.
    let parameter = base_source.find("$gap").unwrap() + 1;
    let locations = references(&provider, &request(&usage, parameter, true));
    assert_uris_match(&locations, &uris(&[&base, &base]));
    let locations = references(&provider, &request(&usage, parameter, false));
    assert_eq!(locations.len(), 1);
    assert_eq!(locations[0].range.start.character, 20);

    let field = document(&theme, theme_source, 1);
    let offset = theme_source.find("gap").unwrap();
    let locations = references(&provider, &request(&field, offset, false));
    assert_uris_match(&locations, &uris(&[&base, &base, &base, &other]));
    let locations = references(&provider, &request(&field, 3, true));
    assert!(locations.is_empty());
}

#[test]
fn class_references_include_extends() {
    let root = tempfile::tempdir().unwrap();
    let index_ = Arc::new(swlsp_style::Index::new(root.path().join("cache"), None).unwrap());
    let other = root.path().join("b.scss");
    index(&*index_, &other, ".b { @extend .card; @extend %card; }");
    let source = "%card { }\n.card { }\n.a { @extend .card; }";
    let document = document(&root.path().join("a.scss"), source, 1);
    let provider = StyleClassReferenceProvider::new(Some(index_));
    let lines = |offset: usize| -> Vec<(bool, u32, u32)> {
        references(&provider, &request(&document, offset, false))
            .iter()
            .map(|found| {
                (
                    found.uri == file_uri(&p(&other)),
                    found.range.start.line,
                    found.range.start.character,
                )
            })
            .collect()
    };
    assert_eq!(lines(2), [(true, 0, 28)]);
    let card = [(false, 2, 14), (true, 0, 14)];
    assert_eq!(lines(source.find(".card").unwrap() + 2), card);
    assert_eq!(lines(source.rfind("card").unwrap() + 1), card);
}
