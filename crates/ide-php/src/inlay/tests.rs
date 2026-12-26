use super::*;
use std::path::Path;
use std::sync::Arc;
use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_lsp::{Context, InlayHintProvider, InlayHintRequest, TextDocument};
use swlsp_lsp_protocol::{self as protocol, InlayHintKind};
use swlsp_php::PhpIndex;

fn request(document: TextDocument) -> InlayHintRequest {
    let mut params = protocol::InlayHintParams::default();
    params.text_document.uri = document.uri.clone();
    let (line, character) = document
        .line_index()
        .position_utf16(document.source().len() as u32);
    params.range.end = protocol::Position { line, character };
    InlayHintRequest {
        params,
        document: Arc::new(document),
    }
}

fn hints(provider: &dyn InlayHintProvider, request: &InlayHintRequest) -> Vec<protocol::InlayHint> {
    provider
        .get_inlay_hints(&Context::background(), request)
        .unwrap()
}

fn parts(hint: &protocol::InlayHint) -> Vec<protocol::InlayHintLabelPart> {
    match &hint.label {
        protocol::InlayHintLabel::Parts(parts) => parts.clone(),
        protocol::InlayHintLabel::String(_) => panic!("label parts expected"),
    }
}

fn labels(hints: &[protocol::InlayHint]) -> Vec<String> {
    hints
        .iter()
        .map(|hint| match &hint.label {
            protocol::InlayHintLabel::String(label) => label.clone(),
            protocol::InlayHintLabel::Parts(parts) => {
                parts.iter().map(|part| part.value.as_str()).collect()
            }
        })
        .collect()
}

fn php_index(dir: &Path, files: &[(&str, &str)]) -> PhpIndex {
    let php = PhpIndex::open(dir, None).unwrap();
    for (path, source) in files {
        php.index(&ParsedFile::new(*path, source.as_bytes().to_vec()))
            .unwrap();
    }
    php
}

// -- PHPUnit ------------------------------------------------------------------

#[test]
fn phpunit_provider_inlay_hints_support_docblocks_and_attributes() {
    let dir = tempfile::tempdir().unwrap();
    let php = php_index(
        dir.path(),
        &[(
            "/project/vendor/phpunit/TestCase.php",
            r"<?php namespace PHPUnit\Framework; abstract class TestCase {}",
        )],
    );
    let source = r"<?php
namespace App\Tests;

use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\TestCase;

final class ProductTest extends TestCase
{
    /** @dataProvider productCases */
    public function testProduct(string $name, int $stock): void {}

    #[DataProvider('priceCases')]
    public function testPrice(int $gross, int $net): void {}

    public static function productCases(): iterable
    {
        yield ['Hat', 4];
        yield 'empty' => ['Shoe', 0];
    }

    public static function priceCases(): iterable
    {
        yield [119, 100];
    }
}
";
    let result = hints(
        &PhpUnitProviderProvider::new(Some(php.clone())),
        &request(TextDocument::new(
            "file:///project/tests/ProductTest.php",
            source,
            1,
        )),
    );
    assert_eq!(result.len(), 6);
    for hint in &result {
        let parts = parts(hint);
        assert_eq!(parts.len(), 1);
        assert!(parts[0].location.is_some());
        assert_eq!(hint.kind, Some(InlayHintKind::PARAMETER));
    }
    assert_eq!(
        labels(&result),
        vec!["$name:", "$stock:", "$name:", "$stock:", "$gross:", "$net:"]
    );

    // Non-file URIs (such as unsaved untitled buffers) degrade to empty hints instead of failing.
    let untitled = hints(
        &PhpUnitProviderProvider::new(Some(php)),
        &request(TextDocument::new("untitled:Untitled-1.php", source, 1)),
    );
    assert!(untitled.is_empty());
}

#[test]
fn positional_argument_hints_use_bound_calls_and_inherited_constructors() {
    let dir = tempfile::tempdir().unwrap();
    let php = php_index(
        dir.path(),
        &[(
            "/project/Api.php",
            r#"<?php
namespace Lib;
function replace(string &$text, string $needle, string $replacement) {}
class Base {
    public function __construct(bool $enabled) {}
    public static function build(int $limit): void {}
    public function add(int $count, string ...$names): void {}
}
class Child extends Base {}
"#,
        )],
    );
    let server = swlsp_lsp::Server::new(None, "", "test");
    let provider = ArgumentHints {
        php: php.clone(),
        server: server.downgrade(),
    };
    let source = r#"<?php
use Lib\Child as C;
use function Lib\replace as edit;
$item = new C(true);
$item->add(1, "a", "b");
C::build(42);
edit($s, $needle, 'new');
edit($text, needle: 'y', replacement: 'z');
edit(...$args);
edit(...);
$callable(1);
unknown(2);
"#;
    let actual = hints(
        &provider,
        &request(TextDocument::new("file:///project/Test.php", source, 1)),
    );
    assert_eq!(
        labels(&actual),
        [
            "enabled:",
            "count:",
            "names:",
            "limit:",
            "&text:",
            "replacement:",
            "&"
        ]
    );
    assert!(
        actual
            .iter()
            .all(|hint| hint.kind == Some(InlayHintKind::PARAMETER))
    );
    assert!(!actual.last().unwrap().padding_right);
    php.close().unwrap();
}

#[test]
fn argument_hints_preserve_indexes_across_viewport_and_edits() {
    let dir = tempfile::tempdir().unwrap();
    let php = php_index(dir.path(), &[]);
    let server = swlsp_lsp::Server::new(None, "", "test");
    let provider = ArgumentHints {
        php: php.clone(),
        server: server.downgrade(),
    };
    let source = "<?php function f($one, &$two, $three) {}\nf(1,\n/* 🦀 */ $x, 3);";
    let mut req = request(TextDocument::new("file:///project/Test.php", source, 1));
    req.params.range = protocol::Range {
        start: protocol::Position {
            line: 2,
            character: 0,
        },
        end: protocol::Position {
            line: 2,
            character: 13,
        },
    };
    let actual = hints(&provider, &req);
    assert_eq!(labels(&actual), ["&two:"]);
    assert_eq!(actual[0].position.character, 9);
    let changed = source.replace("&$two", "$new");
    req.document = Arc::new(TextDocument::new("file:///project/Test.php", &changed, 2));
    assert_eq!(labels(&hints(&provider, &req)), ["new:"]);
    php.close().unwrap();
}

#[test]
fn argument_hints_skip_ambiguous_and_dynamic_targets() {
    let dir = tempfile::tempdir().unwrap();
    let php = php_index(dir.path(), &[]);
    let server = swlsp_lsp::Server::new(None, "", "test");
    let provider = ArgumentHints {
        php: php.clone(),
        server: server.downgrade(),
    };
    let source = r#"<?php
class A { public function f(&$left) {} }
class B { public function f($right) {} }
function run(A|B $item, ?A $a) {
    $item->f($x);
    $a->$dynamic(123);
    $a?->f($x);
}
"#;
    let actual = hints(
        &provider,
        &request(TextDocument::new("file:///project/Test.php", source, 1)),
    );
    assert_eq!(labels(&actual), ["&left:"]);
    assert_eq!(actual[0].position.line, 6);
    php.close().unwrap();
}

#[test]
fn closure_types_follow_context_and_skip_explicit_or_unknown_parameters() {
    let dir = tempfile::tempdir().unwrap();
    let php = php_index(dir.path(), &[]);
    let server = swlsp_lsp::Server::new(None, "", "test");
    let provider = ArgumentHints {
        php: php.clone(),
        server: server.downgrade(),
    };
    let source = r#"<?php
/** @param callable(string, int, mixed):void $visit */
function each(callable $visit) {}
each(function ($value, &$key, $unknown) {});
each(visit: static fn(string $value, $key, $anything) => $key);
/** @param list<int> $numbers */
function run(array $numbers) {
    array_map(fn($n) => $n, $numbers);
    array_map(fn(int $n) => $n, $numbers);
    array_filter($numbers, function ($value) {return true;});
}
$untyped = fn($x) => $x;
"#;
    let actual = hints(
        &provider,
        &request(TextDocument::new("file:///project/Test.php", source, 1)),
    );
    let types: Vec<_> = actual
        .into_iter()
        .filter(|h| h.kind == Some(InlayHintKind::TYPE))
        .collect();
    assert_eq!(labels(&types), ["string", "int", "int", "int", "int"]);
    for (hint, needle) in types
        .iter()
        .zip(["$value", "&$key", "$key", "$n", "$value"])
    {
        let line = source.lines().nth(hint.position.line as usize).unwrap();
        assert!(
            line[hint.position.character as usize..].starts_with(needle),
            "{hint:?}"
        );
    }
    php.close().unwrap();
}

#[test]
fn callback_type_hints_specialize_generic_signatures_and_literal_lists() {
    let dir = tempfile::tempdir().unwrap();
    let php = php_index(dir.path(), &[]);
    let server = swlsp_lsp::Server::new(None, "", "test");
    let provider = ArgumentHints {
        php: php.clone(),
        server: server.downgrade(),
    };
    let source = r#"<?php
/**
 * @template T
 * @param T $item
 * @param callable(T):void $callback
 */
function visit($item, callable $callback) {}
class Product {}
visit(new Product(), function ($product) {});
array_map(fn($value) => $value, [1, 2, 3]);
"#;
    let actual = hints(
        &provider,
        &request(TextDocument::new("file:///project/Test.php", source, 1)),
    );
    let types: Vec<_> = actual
        .into_iter()
        .filter(|h| h.kind == Some(InlayHintKind::TYPE))
        .collect();
    assert_eq!(labels(&types), ["Product", "int"]);
    php.close().unwrap();
}

#[test]
fn closure_types_support_nullable_and_union_callables() {
    let dir = tempfile::tempdir().unwrap();
    let php = php_index(dir.path(), &[]);
    let server = swlsp_lsp::Server::new(None, "", "test");
    let provider = ArgumentHints {
        php: php.clone(),
        server: server.downgrade(),
    };
    let source = r#"<?php
class Product {}
/**
 * @template T
 * @param T $item
 * @param ?callable(T): bool $filter
 */
function filterItem($item, ?callable $filter) {}
/** @param (\Closure(string): void)|null $onDone */
function notify(?\Closure $onDone) {}
/** @param (callable(int): void)|(callable(string): void) $either */
function dispatch(callable $either) {}
/** @param (callable(int): void)|callable $untyped */
function ambiguous(callable $untyped) {}

filterItem(new Product(), fn($p) => true);
notify(fn($msg) => $msg);
dispatch(fn($v) => $v);
ambiguous(fn($x) => $x);
"#;
    let actual = hints(
        &provider,
        &request(TextDocument::new("file:///project/Test.php", source, 1)),
    );
    let types: Vec<_> = actual
        .into_iter()
        .filter(|h| h.kind == Some(InlayHintKind::TYPE))
        .collect();
    assert_eq!(labels(&types), ["Product", "string", "int|string"]);
    php.close().unwrap();
}

#[test]
fn closure_types_shorten_namespaces_with_tooltip_and_widen_nested_literals() {
    let dir = tempfile::tempdir().unwrap();
    let php = php_index(dir.path(), &[]);
    let server = swlsp_lsp::Server::new(None, "", "test");
    let provider = ArgumentHints {
        php: php.clone(),
        server: server.downgrade(),
    };
    let source = r#"<?php
namespace Shopware\Core\Product;

class ProductEntity {}

/** @param callable(ProductEntity): void $visit */
function visitOne(callable $visit) {}
/** @param callable(list<ProductEntity>): void $visit */
function visitMany(callable $visit) {}
/** @param list<list<1|2>> $matrix */
function walk(array $matrix) {
    visitOne(fn($product) => $product);
    visitMany(fn($products) => $products);
    array_map(fn($row) => $row, $matrix);
}
"#;
    let actual = hints(
        &provider,
        &request(TextDocument::new("file:///project/Test.php", source, 1)),
    );
    let types: Vec<_> = actual
        .into_iter()
        .filter(|h| h.kind == Some(InlayHintKind::TYPE))
        .collect();
    assert_eq!(
        labels(&types),
        ["ProductEntity", "list<ProductEntity>", "list<int>"]
    );
    assert_eq!(types[0].tooltip, "Shopware\\Core\\Product\\ProductEntity");
    assert_eq!(
        types[1].tooltip,
        "list<Shopware\\Core\\Product\\ProductEntity>"
    );
    assert_eq!(types[2].tooltip, "");
    php.close().unwrap();
}

#[test]
fn closure_types_handle_incomplete_generic_calls_and_generic_constructors() {
    let dir = tempfile::tempdir().unwrap();
    let php = php_index(dir.path(), &[]);
    let server = swlsp_lsp::Server::new(None, "", "test");
    let provider = ArgumentHints {
        php: php.clone(),
        server: server.downgrade(),
    };
    let source = r#"<?php
class Product {}
/**
 * @template T
 * @param T $item
 * @param callable(T): bool $check
 * @param int $flags
 */
function check($item, callable $check, int $flags) {}

/** @template T = object */
class Box {
    /**
     * @param T $item
     * @param callable(T): void $onReady
     * @param int $priority
     */
    public function __construct($item, callable $onReady, int $priority) {}
}

check(new Product(), fn($p) => $p);
new Box(new Product(), fn($complete) => $complete, 1);
new Box(new Product(), fn($incomplete) => $incomplete);
"#;
    let actual = hints(
        &provider,
        &request(TextDocument::new("file:///project/Test.php", source, 1)),
    );
    let types: Vec<_> = actual
        .into_iter()
        .filter(|h| h.kind == Some(InlayHintKind::TYPE))
        .collect();
    assert_eq!(labels(&types), ["Product", "Product", "Product"]);
    php.close().unwrap();
}

#[test]
fn argument_and_closure_hints_handle_unpacking_and_variadic_callbacks() {
    let dir = tempfile::tempdir().unwrap();
    let php = php_index(dir.path(), &[]);
    let server = swlsp_lsp::Server::new(None, "", "test");
    let provider = ArgumentHints {
        php: php.clone(),
        server: server.downgrade(),
    };
    let source = r#"<?php
/** @param callable(string ...$items): void $cb */
function apply(int $a, callable $cb) {}
/** @param callable(int, string): void $cb */
function pair(callable $cb) {}

apply(...$args, cb: fn($first, $second) => $first);
pair(fn(...$both) => $both);
array_map(fn(...$values) => $values, [1], ['a']);
array_map(fn($n, $extra) => $n, [1]);
"#;
    let actual = hints(
        &provider,
        &request(TextDocument::new("file:///project/Test.php", source, 1)),
    );
    let types: Vec<_> = actual
        .into_iter()
        .filter(|h| h.kind == Some(InlayHintKind::TYPE))
        .collect();
    assert_eq!(
        labels(&types),
        ["string", "string", "int|string", "int|string", "int"]
    );
    php.close().unwrap();
}

#[test]
fn argument_hints_return_empty_when_viewport_has_no_calls() {
    let dir = tempfile::tempdir().unwrap();
    let php = php_index(dir.path(), &[]);
    let server = swlsp_lsp::Server::new(None, "", "test");
    let provider = ArgumentHints {
        php: php.clone(),
        server: server.downgrade(),
    };
    let source = r#"<?php
class Product {
    public string $name = '';
    public int $stock = 0;
}
"#;
    let actual = hints(
        &provider,
        &request(TextDocument::new("file:///project/Test.php", source, 1)),
    );
    assert!(actual.is_empty());
    php.close().unwrap();
}

#[test]
fn phpunit_provider_inlay_hint_is_empty_without_php_index() {
    let php_request = request(TextDocument::new(
        "file:///project/tests/ProductTest.php",
        "<?php\nfinal class ProductTest extends \\PHPUnit\\Framework\\TestCase {}\n",
        1,
    ));
    assert!(hints(&PhpUnitProviderProvider::new(None), &php_request).is_empty());
}
