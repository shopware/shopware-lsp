use super::*;
use std::path::Path;
use std::sync::Arc;
use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_lsp::{Context, ReferenceRequest, ReferencesProvider, SyntaxContext, TextDocument};
use swlsp_lsp_protocol as protocol;
use swlsp_php::PhpIndex;
use swlsp_php_semantic::SymbolKind;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextSize};
use swlsp_uriutil::file_uri;

fn php_index(dir: &Path) -> PhpIndex {
    PhpIndex::open(dir, None).unwrap()
}

fn route_indexes(
    cache: &Path,
) -> (
    Arc<swlsp_symfony::RouteIndexer>,
    Arc<swlsp_symfony::RouteUsageIndexer>,
) {
    (
        Arc::new(swlsp_symfony::RouteIndexer::new(cache, None).unwrap()),
        Arc::new(swlsp_symfony::RouteUsageIndexer::new(cache, None).unwrap()),
    )
}

pub(crate) fn p(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub(crate) fn write(path: &Path, source: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, source).unwrap();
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
fn controller_references_link_php_method_and_equivalent_twig_usages() {
    let root = tempfile::tempdir().unwrap();
    let cache = root.path().join(".cache");
    let class_path = root.path().join("src/NavController.php");
    let twig_path = root.path().join("templates/navigation.html.twig");
    let class_source = r"<?php
namespace App\Controller;
class NavController {
    public function menu(): void {}
}";
    let twig_source = r"{{ controller('App\\Controller\\NavController::menu') }}
{{ controller('app.navigation:menu') }}";
    write(&class_path, class_source);
    write(&twig_path, twig_source);
    let php = php_index(&cache);
    self::index(&php, &class_path, class_source);
    let services =
        Arc::new(swlsp_symfony::ServiceIndex::new(&p(root.path()), &cache, None).unwrap());
    self::index(
        services.as_ref(),
        &root.path().join("services.yaml"),
        "services:\n  app.navigation:\n    class: App\\Controller\\NavController\n",
    );
    let usages = Arc::new(swlsp_symfony::RouteUsageIndexer::new(&cache, None).unwrap());
    self::index(usages.as_ref(), &twig_path, twig_source);
    let provider =
        ControllerReferenceProvider::new(Some(usages), Some(services), Some(php.clone()));

    let twig_document = document(&twig_path, twig_source, 1);
    let literals = swlsp_parser_twig::query::nodes(
        &twig_document.root().unwrap(),
        &[swlsp_parser_twig::syntax::TWIG_LITERAL_STRING],
    );
    assert_eq!(literals.len(), 2);
    let twig_locations = references(
        &provider,
        &request_with_node(&twig_document, 0, Some(literals[0].clone()), true),
    );
    assert_eq!(
        uris(&twig_locations),
        [
            file_uri(&p(&class_path)),
            file_uri(&p(&twig_path)),
            file_uri(&p(&twig_path)),
        ]
    );

    let php_document = document(&class_path, class_source, 1);
    let method = php
        .semantic_snapshot()
        .symbols_in(&p(&class_path))
        .into_iter()
        .find(|symbol| symbol.kind == SymbolKind::Method)
        .unwrap();
    let php_locations = references(
        &provider,
        &request_with_node(
            &php_document,
            u32::from(method.selection_range.start()) as usize,
            php_document.root(),
            false,
        ),
    );
    assert_eq!(php_locations.len(), 2);
}

#[test]
fn route_references_connect_names_and_concrete_twig_html_urls() {
    let cache = tempfile::tempdir().unwrap();
    let (routes, usages) = route_indexes(cache.path());
    let project = Path::new("/project");
    let route_path = project.join("config/routes.yaml");
    let first = project.join("templates/first.twig");
    let second = project.join("templates/second.twig");
    let third = project.join("templates/third.twig");
    let fourth = project.join("templates/fourth.twig");
    let second_source = r#"<a href="/products/42">Product</a>"#;
    self::index(
        routes.as_ref(),
        &route_path,
        "product.show:\n    path: /products/{id}\n",
    );
    for (path, source) in [
        (&first, "{{ path('product.show', {'id': product.id}) }}"),
        (&second, second_source),
        (
            &third,
            r#"<a href="https://shop.example/products/foo.bar?preview=1#details">Product</a>"#,
        ),
        (
            &fourth,
            "{% if app.request.attributes.get('_route') == 'product.show' %}{% endif %}",
        ),
    ] {
        self::index(usages.as_ref(), path, source);
    }
    let document = document(&second, second_source, 1);
    let offset = second_source.find("/products/42").unwrap() + 2;
    let locations = references(
        &RouteReferenceProvider::new(routes, usages, None),
        &request(&document, offset, true),
    );
    assert_uris_match(
        &locations,
        &[&route_path, &first, &second, &third, &fourth].map(|path| file_uri(&p(path))),
    );
}

#[test]
fn route_references_preserve_repeated_same_file_occurrences() {
    let cache = tempfile::tempdir().unwrap();
    let (routes, usages) = route_indexes(cache.path());
    let route_path = Path::new("/project/config/routes.yaml");
    let template = Path::new("/project/templates/repeated.twig");
    self::index(
        routes.as_ref(),
        route_path,
        "product.show:\n    path: /products/{id}\n",
    );
    self::index(
        usages.as_ref(),
        template,
        "{{ path('product.show') }}\n{{ path('product.show') }}",
    );
    let indexed = routes.get_route("product.show").unwrap();
    let locations = RouteReferenceProvider::new(routes, usages, None)
        .references_for_routes(&indexed, false)
        .unwrap();
    assert_eq!(locations.len(), 2);
    assert_eq!(locations[0].uri, file_uri(&p(template)));
    assert_eq!(locations[1].uri, file_uri(&p(template)));
    assert_eq!(locations[0].range.start.line, 0);
    assert_eq!(locations[1].range.start.line, 1);
}

#[test]
fn route_references_and_hover_follow_constant_names() {
    use swlsp_lsp::{HoverProvider, HoverRequest};
    let cache = tempfile::tempdir().unwrap();
    let (routes, usages) = route_indexes(cache.path());
    let php = php_index(cache.path());
    let controller = Path::new("/project/src/Controller.php");
    let view = Path::new("/project/templates/product.html.twig");
    let source = "{{ path('product.show') }}";
    index(
        &php,
        Path::new("/project/src/Seo.php"),
        "<?php class Seo { const ROUTE = 'product.show'; }",
    );
    index(
        routes.as_ref(),
        controller,
        "<?php class Controller { #[Route(path: '/products', name: Seo::ROUTE)] public function show() {} }",
    );
    index(usages.as_ref(), view, source);
    let doc = document(view, source, 1);
    let req = request(&doc, source.find("product.show").unwrap() + 2, true);
    let locations = references(
        &RouteReferenceProvider::new(routes.clone(), usages, Some(php.clone())),
        &req,
    );
    assert_uris_match(&locations, &[file_uri(&p(controller)), file_uri(&p(view))]);
    let hover = crate::hover::RouteHoverProvider::new(Some(routes), Some(php.clone()));
    let mut hover_req = HoverRequest {
        params: Default::default(),
        syntax: req.syntax,
    };
    hover_req.params.text_document.uri = doc.uri.clone();
    hover_req.params.position = req.params.position;
    let result = hover
        .get_hover(&Context::background(), &hover_req)
        .unwrap()
        .unwrap();
    assert!(result.contents.value.contains("/products"));
    php.close().unwrap();
}
