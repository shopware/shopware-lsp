use std::sync::Arc;

use swlsp_lsp_protocol as protocol;
use swlsp_php::PhpIndex;
use swlsp_store::Indexer;
use swlsp_twig::TwigIndexer;

use super::*;
use crate::diagnostics::twig::{
    TwigMemberCallAnalyzer, TwigMemberDeprecationAnalyzer, TwigMemberMissingAnalyzer,
};

fn member_indexes() -> (tempfile::TempDir, PhpIndex, Arc<TwigIndexer>) {
    let cache = tempdir();
    let php = php_index(cache.path());
    let twig = twig_index(cache.path());
    twig.set_dependencies(Some(php.clone()), None);
    let path = "/project/src/Twig/StringExtension.php";
    let source = r#"<?php
namespace Foo {
    class Bar {
        /** @deprecated */
        public string $deprecatedProperty;

        #[\Deprecated]
        public string $deprecatedAttributeProperty;

        public function getNext(): Bar { return new Bar(); }

        /** @deprecated */
        public function getDeprecated(): static { return $this; }
    }
}
namespace Twig\Extra\String {
    class StringExtension extends \Twig_Extension {
        public function getFilters(): array {
            return [new \Twig_SimpleFilter('u', [$this, 'createBar'])];
        }
        public function getFunctions(): array {
            return [new \Twig_SimpleFunction('ustring', [$this, 'createBar'])];
        }
        public function createBar(?string $text = null): \Foo\Bar {
            return new \Foo\Bar();
        }
    }
}"#;
    index_file(&php, path, source);
    index_file(twig.as_ref(), path, source);
    (cache, php, twig)
}

#[test]
fn twig_member_deprecation_diagnostics() {
    let (_cache, php, twig) = member_indexes();
    let (_, result) = check_problems(
        &TwigMemberDeprecationAnalyzer::new(Some(twig), Some(php)),
        "file:///project/templates/page.html.twig",
        "{# @var bar \\Foo\\Bar #}
{{ bar.next.{|twig.member.deprecated:deprecated|} }}
{{ bar.{|twig.member.deprecated:deprecatedProperty|} }}
{{ bar.{|twig.member.deprecated:deprecatedAttributeProperty|} }}
{{ ustring('value').{|twig.member.deprecated:deprecated|} }}
{{ 'value'|u.{|twig.member.deprecated:deprecated|} }}
",
    );
    let mut messages = Vec::new();
    for problem in &result {
        assert_eq!(problem.severity, Some(protocol::DiagnosticSeverity::HINT));
        assert_eq!(problem.tags, vec![protocol::DiagnosticTag::DEPRECATED]);
        messages.push(problem.message.clone());
    }
    assert!(messages.contains(&"Method 'Bar::getDeprecated' is deprecated".to_owned()));
    assert!(messages.contains(&"Field 'Bar::$deprecatedProperty' is deprecated".to_owned()));
    assert!(
        messages.contains(&"Field 'Bar::$deprecatedAttributeProperty' is deprecated".to_owned())
    );
}

fn summary(problems: &[Problem]) -> Vec<(String, TextRange, String)> {
    problems
        .iter()
        .map(|problem| (problem.id.0.clone(), problem.range, problem.message.clone()))
        .collect()
}

#[test]
fn twig_member_missing_diagnostics_reports_only_definite_objects() {
    let cache = tempdir();
    let source_dir = tempdir();
    let php = php_index(cache.path());
    index_file(
        &php,
        &source_dir.path().join("src/Model.php").to_string_lossy(),
        r#"<?php
namespace App;
class Category {
    public string $title;
}
class Product {
    public const FOO = 'foo';
    public string $name;
    private string $secret;
    public function getCategory(): Category {}
    public function isActive(): bool {}
}
class MagicModel {
    public function __get(string $name): mixed {}
}
class ProductCollection implements \IteratorAggregate {
    public function getIterator(): \Traversable {}
}
"#,
    );
    let fixture = r#"{# @var product \App\Product #}
{# @var nullable \App\Product|null #}
{# @var magic \App\MagicModel #}
{# @var collection \App\ProductCollection #}
{# @var list list<\App\Product> #}
{# @var unknown \App\NotIndexed #}
{# @var broad object #}
{# @var scalar string #}
{{ product.name }}
{{ product.FOO }}
{{ product.category.title }}
{{ product.active }}
{{ product.{|twig.member.missing:missing|} }}
{{ product.category.{|twig.member.missing:missingNested|} }}
{{ product.{|twig.member.missing:missing|}.deep }}
{{ product.{|twig.member.missing:secret|} }}
{{ nullable.{|twig.member.missing:missingNullable|} }}
{{ magic.anything }}
{{ collection.anything }}
{{ list.anything }}
{{ unknown.anything }}
{{ broad.anything }}
{{ scalar.anything }}
"#;
    let uri = "file:///project/templates/product.html.twig";
    let (_, result) = check_problems(
        &TwigMemberMissingAnalyzer::new(None, Some(php.clone())),
        uri,
        fixture,
    );
    for problem in &result {
        assert_eq!(problem.source, "twig");
        assert_eq!(
            problem.severity,
            Some(protocol::DiagnosticSeverity::WARNING)
        );
    }
    // The same accesses in an Administration template are Vue expressions.
    check_problems(
        &TwigMemberMissingAnalyzer::new(None, Some(php.clone())),
        "file:///project/src/Resources/app/administration/src/module/demo/demo.html.twig",
        "{# @var product \\App\\Product #}\n{{ product.missing }}\n",
    );
    Indexer::close(&php).unwrap();
    drop(php);

    let reopened = php_index(cache.path());
    let (_, restored) = check_problems(
        &TwigMemberMissingAnalyzer::new(None, Some(reopened)),
        uri,
        fixture,
    );
    assert_eq!(summary(&result), summary(&restored));
}

#[test]
fn magic_subclass_allows_any_attribute_only_while_indexed() {
    let cache = tempdir();
    let php = php_index(cache.path());
    let path = "/project/src/Model.php";
    let uri = "file:///project/templates/page.html.twig";
    let analyzer = TwigMemberMissingAnalyzer::new(None, Some(php.clone()));
    index_file(
        &php,
        path,
        r"<?php
namespace App;
class Model {}
class Dynamic extends Model { public function __get(string $key): mixed {} }",
    );
    check_problems(
        &analyzer,
        uri,
        r"{# @var model \App\Model #}{{ model.title }}{{ model.price }}",
    );

    index_file(&php, path, r"<?php namespace App; class Model {}");
    check_problems(
        &analyzer,
        uri,
        r"{# @var model \App\Model #}{{ model.{|twig.member.missing:title|} }}{{ model.{|twig.member.missing:price|} }}",
    );
}

#[test]
fn twig_member_missing_diagnostics_supports_known_union_members() {
    let dir = tempdir();
    let php = php_index(dir.path());
    index_file(
        &php,
        "/project/src/Union.php",
        r#"<?php
namespace App;
class First { public string $shared; }
class Second { public function getShared(): string {} }
class DynamicSecond { public function __call(string $name, array $args): mixed {} }
"#,
    );
    let (_, result) = check_problems(
        &TwigMemberMissingAnalyzer::new(None, Some(php)),
        "file:///project/templates/union.html.twig",
        r#"{# @var known \App\First|\App\Second #}
{# @var dynamic \App\First|\App\DynamicSecond #}
{{ known.shared }}
{{ known.{|twig.member.missing:missing|} }}
{{ dynamic.missing }}
"#,
    );
    assert!(result[0].message.contains("App\\First|App\\Second"));
}

#[test]
fn twig_member_missing_diagnostics_uses_twig_callable_return_types() {
    let (_cache, php, twig) = member_indexes();
    check_problems(
        &TwigMemberMissingAnalyzer::new(Some(twig), Some(php)),
        "file:///project/templates/callable.html.twig",
        "{{ ustring('value').deprecated }}
{{ ustring(text: 'value').{|twig.member.missing:unknownFunctionMember|} }}
{{ 'value'|u.deprecated }}
{{ 'value'|u.{|twig.member.missing:unknownFilterMember|} }}
",
    );
}

#[test]
fn twig_member_call_diagnostics_check_the_method_twig_calls() {
    let cache = tempdir();
    let source_dir = tempdir();
    let php = php_index(cache.path());
    index_file(
        &php,
        &source_dir.path().join("src/Model.php").to_string_lossy(),
        r#"<?php
namespace App;
class Context {}
class Price {}
class Product {
    public string $name;
    public function getPrice(Context $context): Price {}
    public function getLabel(string $locale = 'en'): string {}
    public function label(): string {}
    public function isActive(): bool {}
    public function getTags(string ...$groups): array {}
    public function withOptions(array $options, ?Context $context): self {}
    public function translate(int|string $key, bool $strict = false): string {}
}
class MagicModel {
    public function __call(string $name, array $arguments): mixed {}
    public function known(Context $context): string {}
}
/** @implements \IteratorAggregate<int, Product> */
class ProductCollection implements \IteratorAggregate {
    public function getIterator(): \Traversable {}
    public function first(Context $context): ?Product {}
}
"#,
    );
    let fixture = r#"{# @var product \App\Product #}
{# @var context \App\Context #}
{# @var price \App\Price #}
{# @var nullable \App\Product|null #}
{# @var magic \App\MagicModel #}
{# @var collection \App\ProductCollection #}
{# @var unknown \App\NotIndexed #}
{{ product.getPrice(context) }}
{{ product.price(context) }}
{{ product.{|twig.member.arguments:getPrice|}() }}
{{ product.{|twig.member.arguments:price|} }}
{{ product.{|twig.member.arguments:price|}(price) }}
{{ product.{|twig.member.arguments:price|}('EUR') }}
{{ product.{|twig.member.arguments:price|}(null) }}
{{ product.price(someValue) }}
{{ product.price(context, 'extra') }}
{{ product.price(...arguments) }}
{{ product.price(context: context) }}
{{ product.label }}
{{ product.label('de') }}
{{ product.getLabel(5) }}
{{ product.{|twig.member.arguments:getLabel|}([1, 2]) }}
{{ product.active }}
{{ product.tags }}
{{ product.tags('a', 'b', 3) }}
{{ product.{|twig.member.arguments:tags|}('a', {key: 1}) }}
{{ product.withOptions({key: 1}, null) }}
{{ product.withOptions([], context) }}
{{ product.{|twig.member.arguments:withOptions|}('x', context) }}
{{ product.translate(5) }}
{{ product.translate('key', 1) }}
{{ product.name }}
{{ product.{|twig.member.not-callable:name|}() }}
{{ nullable.{|twig.member.arguments:price|} }}
{{ magic.known }}
{{ magic.known() }}
{{ collection.first }}
{{ collection.{|twig.member.arguments:first|}() }}
{{ collection.first(context).{|twig.member.arguments:price|} }}
{{ unknown.price() }}
"#;
    let uri = "file:///project/templates/product.html.twig";
    let (_, problems) = check_problems(
        &TwigMemberCallAnalyzer::new(None, Some(php.clone())),
        uri,
        fixture,
    );
    let messages: Vec<&str> = problems
        .iter()
        .map(|problem| problem.message.as_str())
        .collect();
    assert_eq!(
        &messages[..5],
        [
            "No matching signature for App\\Product::getPrice(): missing argument for parameter #1 ($context)",
            "No matching signature for App\\Product::getPrice(): missing argument for parameter #1 ($context)",
            "No matching signature for App\\Product::getPrice(): parameter #1 ($context) expects App\\Context, App\\Price given",
            "No matching signature for App\\Product::getPrice(): parameter #1 ($context) expects App\\Context, a scalar value given",
            "No matching signature for App\\Product::getPrice(): parameter #1 ($context) expects App\\Context, null given",
        ]
    );
    assert!(
        messages.contains(
            &"'name' is a property of App\\Product, not a method: with parentheses Twig only calls a method"
        ),
        "{messages:?}"
    );
    // The same calls in an Administration template are Vue expressions.
    check_problems(
        &TwigMemberCallAnalyzer::new(None, Some(php.clone())),
        "file:///project/src/Resources/app/administration/src/module/demo/demo.html.twig",
        "{# @var product \\App\\Product #}\n{{ product.getPrice() }}\n",
    );
    Indexer::close(&php).unwrap();
    drop(php);
}

#[test]
fn twig_member_call_resolves_special_and_template_parameter_types() {
    let cache = tempdir();
    let source_dir = tempdir();
    let php = php_index(cache.path());
    index_file(
        &php,
        &source_dir.path().join("src/Generics.php").to_string_lossy(),
        r#"<?php
namespace App;
class Context {}
class NoteCollection {
    public function without(self $notes): self {}
    /** @param static $notes */
    public function mergeStatic($notes): static {}
}
class ChildNoteCollection extends NoteCollection {
    public function mergeParent(parent $notes): self {}
}
class InputBag {
    /**
     * @template TDefault of string|int|float|bool|null
     * @param TDefault $default
     * @return TDefault
     */
    public function get(string $key, mixed $default = null): string|int|float|bool|null {}

    /**
     * @template T
     * @param T $value
     */
    public function any(mixed $value): void {}

    /**
     * @template T of Context
     * @param T $context
     */
    public function requireContext(mixed $context): void {}
}
"#,
    );
    let fixture = r#"{# @var notes \App\NoteCollection #}
{# @var child \App\ChildNoteCollection #}
{# @var context \App\Context #}
{# @var bag \App\InputBag #}
{{ notes.without(notes) }}
{{ notes.without(child) }}
{{ notes.{|twig.member.arguments:without|}(context) }}
{{ child.without(notes) }}
{{ child.mergeStatic(child) }}
{{ child.{|twig.member.arguments:mergeStatic|}(notes) }}
{{ child.mergeParent(notes) }}
{{ child.{|twig.member.arguments:mergeParent|}(context) }}
{{ bag.get('p', 1) }}
{{ bag.get('redirectTo', '') }}
{{ bag.any('scalar') }}
{{ bag.{|twig.member.arguments:requireContext|}('scalar') }}
{{ bag.requireContext(context) }}
"#;
    check_problems(
        &TwigMemberCallAnalyzer::new(None, Some(php.clone())),
        "file:///project/templates/generics.html.twig",
        fixture,
    );
    Indexer::close(&php).unwrap();
}
