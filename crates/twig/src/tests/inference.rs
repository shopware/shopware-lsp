//! Types of Twig expressions: assignments, filters, lookups and operators.

use swlsp_parser_twig::query as twigquery;
use swlsp_parser_twig::syntax::{TWIG_EXPRESSION, TWIG_VAR};
use swlsp_php::PhpIndex;

use super::indexer::{index_php, php_index};
use crate::macros::direct_child;
use crate::*;

const PHP: &str = r"<?php
namespace App;

const LIMIT = 10;
class Media { public const KIND = 'image'; public string $url; }
class Manufacturer { public string $name; public ?Media $media; }
class Product {
    public string $name;
    public ?Manufacturer $manufacturer;
    /** @var list<Media> */
    public array $images;
    /** @var array<string, Manufacturer> */
    public array $makers;
    public function getCover(): ?Media { return null; }
    /** @return array{title: string, media?: Media} */
    public function getMeta(): array { return []; }
}
";

pub(super) fn app_index(cache: &std::path::Path) -> PhpIndex {
    let php = php_index(cache);
    index_php(&php, "/project/src/Model.php", PHP);
    php
}

/// The types of the `{{ … }}` expressions of `template`, in order.
pub(super) fn printed_types(php: &PhpIndex, template: &str) -> Vec<String> {
    let root = swlsp_parser_twig::parse(template).root();
    let resolver = PhpAccessResolver::new(Some(php), None).for_document(&root);
    twigquery::nodes(&root, &[TWIG_VAR])
        .iter()
        .map(|print| {
            let expression = direct_child(print, TWIG_EXPRESSION);
            resolver
                .expression_type(
                    "/project/templates/page.html.twig",
                    &root,
                    expression.as_ref(),
                )
                .to_string()
        })
        .collect()
}

#[test]
fn set_assigns_the_type_of_its_value() {
    let cache = tempfile::tempdir().unwrap();
    let php = app_index(cache.path());
    let types = printed_types(
        &php,
        r"{# @var product \App\Product #}
{{ early }}
{% set early = product.name %}
{% set maker = product.manufacturer %}
{{ maker }}
{% set first, second = product.name, product.images %}
{{ second }}
{% set captured %}text{% endset %}
{{ captured }}
{% if product.name %}{% set branch = product.cover %}{{ branch }}{% else %}{{ branch }}{% endif %}
{{ branch }}
{% block body %}{% set inner = product %}{{ inner }}{{ maker }}{% endblock %}
{{ inner }}
{% set maker = maker.media %}
{{ maker }}
{% macro show(item) %}{% set local = 1 %}{{ local }}{{ item }}{{ maker }}{{ product }}{% endmacro %}
",
    );
    assert_eq!(
        types,
        [
            "unknown",
            r"App\Manufacturer|null",
            r"list<App\Media>",
            "string",
            r"App\Media|null",
            // Another branch never sees the assignment; after the `if` the
            // variable may still be unset, so nothing is known.
            "unknown",
            "unknown",
            r"App\Product",
            r"App\Manufacturer|null",
            // A block renders with a copy of the context.
            "unknown",
            r"App\Media|null",
            // A macro sees its own assignments and parameters, and what
            // the document declares; not the assignments around it.
            "int",
            "unknown",
            "unknown",
            r"App\Product",
        ]
    );
}

#[test]
fn loop_and_filter_types_follow_inherited_php_collection_bindings() {
    let cache = tempfile::tempdir().unwrap();
    let php = php_index(cache.path());
    index_php(
        &php,
        "/project/src/Cms.php",
        r"<?php
namespace App;
/**
 * @template TElement
 * @template TKey of array-key = array-key
 * @implements \IteratorAggregate<TKey, TElement>
 */
abstract class Collection implements \IteratorAggregate {}
/**
 * @template TElement
 * @extends Collection<TElement, string>
 */
class EntityCollection extends Collection {}
/** @extends EntityCollection<CmsSectionEntity> */
class CmsSectionCollection extends EntityCollection {}
class CmsSectionEntity {
    public function getBackgroundColor(): ?string { return null; }
}
class CmsPageEntity {
    public function getSections(): ?CmsSectionCollection { return null; }
}",
    );
    let types = printed_types(
        &php,
        r"{# @var cmsPage \App\CmsPageEntity #}
{% for section in cmsPage.sections %}
    {% set sectionBgColor = section.backgroundColor %}
    {{ section }}{{ sectionBgColor }}
{% else %}{{ section }}{% endfor %}
{{ section }}
{% for id, section in cmsPage.sections %}{{ id }}{{ section }}{% endfor %}
{{ cmsPage.sections|first }}
{{ cmsPage.sections|map(section => section.backgroundColor) }}
{# @var items \App\Collection<\App\CmsSectionEntity,int> #}
{% for key, item in items %}{{ key }}{{ item }}{% endfor %}",
    );
    assert_eq!(
        types,
        [
            r"App\CmsSectionEntity",
            "null|string",
            "unknown",
            "unknown",
            "string",
            r"App\CmsSectionEntity",
            r"App\CmsSectionEntity|null",
            "array<string,null|string>",
            "int",
            r"App\CmsSectionEntity",
        ]
    );
    php.close().unwrap();
}

#[test]
fn foreach_types_are_scoped_to_the_body() {
    let cache = tempfile::tempdir().unwrap();
    let php = app_index(cache.path());
    let types = printed_types(
        &php,
        r"{# @var product \App\Product #}
{% foreach product.makers as key => maker %}
    {{ key }}{{ maker }}{{ maker.name }}
    {% foreach product.images as maker %}{{ maker.url }}{% endforeach %}
    {{ maker.name }}
{% else %}{{ maker }}{% endforeach %}
{{ key }}{{ maker }}",
    );
    assert_eq!(
        types,
        [
            "string",
            r"App\Manufacturer",
            "string",
            "string",
            "string",
            "unknown",
            "unknown",
            "unknown"
        ]
    );
    php.close().unwrap();
}

#[test]
fn inner_bindings_shadow_a_loop_variable_without_changing_its_type_afterwards() {
    let cache = tempfile::tempdir().unwrap();
    let php = app_index(cache.path());
    let types = printed_types(
        &php,
        r"{# @var product \App\Product #}
{% for item in product.images %}
    {{ item.url }}
    {{ product.makers|map(item => item.name) }}
    {% with {item: product} %}{{ item.name }}{% endwith %}
    {% with {} only %}{{ item }}{% endwith %}
    {{ item.url }}
{% endfor %}",
    );
    assert_eq!(
        types,
        [
            "string",
            "array<string,string>",
            "string",
            "unknown",
            "string"
        ]
    );
    php.close().unwrap();
}

#[test]
fn assignments_in_isolated_scopes_override_only_the_local_binding() {
    let cache = tempfile::tempdir().unwrap();
    let php = app_index(cache.path());
    let types = printed_types(
        &php,
        "{% set label = 'outer' %}
{% with {label: 2} only %}
    {{ label }}
    {% if changed %}{% set label = 'temporary' %}{% endif %}
    {{ label }}
    {% set label = true %}
    {{ label }}
{% endwith %}
{{ label }}",
    );
    assert_eq!(types, ["int", "int|string", "bool", "string"]);
    php.close().unwrap();
}

#[test]
fn only_traversable_objects_expose_explicit_element_types() {
    let cache = tempfile::tempdir().unwrap();
    let php = php_index(cache.path());
    index_php(
        &php,
        "/project/src/Items.php",
        r"<?php
namespace App;
class Items implements \IteratorAggregate {}
class Box {}",
    );
    let types = printed_types(
        &php,
        r"{# @var items \App\Items<\App\Item> #}
{# @var box \App\Box<\App\Item> #}
{% for key, item in items %}{{ key }}{{ item }}{% endfor %}
{% for item in box %}{{ item }}{% endfor %}",
    );
    assert_eq!(types, ["array-key", r"App\Item", "unknown"]);
    php.close().unwrap();
}

#[test]
fn filters_and_functions_keep_the_element_type() {
    let cache = tempfile::tempdir().unwrap();
    let php = app_index(cache.path());
    let types = printed_types(
        &php,
        r"{# @var product \App\Product #}
{{ product.images|first }}
{{ product.images|last.url }}
{{ product.makers|keys }}
{{ product.images|filter(image => image.url) }}
{{ product.makers|filter(maker => maker.name) }}
{{ product.images|map(image => image.url) }}
{{ product.makers|map((maker, key) => key) }}
{{ product.images|sort((left, right) => left.url <=> right.url)|reverse|slice(0, 2) }}
{{ product.images|merge(product.images) }}
{{ product.makers|column('name') }}
{{ product.images|batch(3) }}
{{ product.manufacturer|default(product) }}
{{ product.name|default }}
{{ product.name|split(',') }}
{{ product.images|find(image => image.url) }}
{{ product.images|length }}
{{ product.name|upper }}
{{ product.name|reverse }}
{{ random(product.images) }}
{{ cycle(product.images, 1) }}
{{ range(1, 3) }}
{{ max(1, 2) }}
{{ product.unknown|first }}
{{ constant('App\\Media::KIND') }}
{{ constant('KIND', product.cover) }}
{{ constant('App\\LIMIT') }}
",
    );
    assert_eq!(
        types,
        [
            r"App\Media|null",
            "string",
            "list<string>",
            r"list<App\Media>",
            r"array<string,App\Manufacturer>",
            "array<int,string>",
            "array<string,string>",
            r"list<App\Media>",
            r"list<App\Media>",
            "list<string>",
            r"list<array<int,App\Media>>",
            r"App\Manufacturer|App\Product",
            "string",
            "list<string>",
            r"App\Media|null",
            "int",
            "string",
            "string",
            r"App\Media",
            r"App\Media",
            "list<int>",
            "int",
            "unknown",
            r#""image""#,
            r#""image""#,
            "10",
        ]
    );
}

#[test]
fn lookups_operators_and_literals() {
    let cache = tempfile::tempdir().unwrap();
    let php = app_index(cache.path());
    let types = printed_types(
        &php,
        r"{# @var product \App\Product #}
{{ product.images[0] }}
{{ product.makers['acme'].name }}
{{ product.meta.title }}
{{ product.meta['media'] }}
{{ product.manufacturer ?? product }}
{{ product.cover ?: product.name }}
{{ product.name ? product.cover : product.manufacturer }}
{{ product.name ? product.cover }}
{{ product.name ~ '!' }}
{{ product.name == 'a' }}
{{ not product.name }}
{{ 1 + 2 }}
{{ 1.5 }}
{{ null }}
{{ [product.name, 1] }}
{{ {name: product.name, 'maker': product.manufacturer, other} }}
{{ {(product.name): 1} }}
{{ (product.manufacturer).media }}
{{ product.unknown ?? product }}
{{ product.manufacturer?.name }}
{{ product.manufacturer?.getMedia()?.url }}
{{ product?.name }}
{{ product.name ? product.cover?.url : 1 }}
",
    );
    assert_eq!(
        types,
        [
            r"App\Media",
            "string",
            "string",
            r"App\Media|null",
            r"App\Manufacturer|App\Product",
            r"App\Media|string",
            r"App\Manufacturer|App\Media|null",
            r"App\Media|null|string",
            "string",
            "bool",
            "bool",
            "int",
            "float",
            "null",
            "list<int|string>",
            r"array{maker:App\Manufacturer|null,name:string,other:mixed}",
            "array<string,mixed>",
            r"App\Media|null",
            "unknown",
            "null|string",
            "unknown",
            "string",
            "int|null|string",
        ]
    );
}

#[test]
fn a_variable_reassigned_in_many_branches_is_typed_once_per_assignment() {
    let cache = tempfile::tempdir().unwrap();
    let php = app_index(cache.path());
    let mut template =
        String::from("{# @var product \\App\\Product #}\n{% set classes = product.name %}\n");
    // Each assignment reads the previous value: without a memo the number
    // of evaluations doubles per branch.
    for _ in 0..40 {
        template.push_str("{% if product.name %}{% set classes = classes ~ ' x' %}{% endif %}\n");
    }
    template.push_str("{{ classes }}");
    assert_eq!(printed_types(&php, &template), ["string"]);
}

#[test]
fn adjacent_hash_closers_keep_nested_types_and_following_keys() {
    let cache = tempfile::tempdir().unwrap();
    let php = app_index(cache.path());
    let types = printed_types(
        &php,
        r"{# @var product \App\Product #}
{% set data = {page: {detail: {item: product}}, count: 1} %}
{{ data.page.detail.item.name }}{{ data.count }}
{{ {page: {item: product}}.page.item }}",
    );
    assert_eq!(types, ["string", "int", r"App\Product"]);
    php.close().unwrap();
}

#[test]
fn shapes_survive_complete_branches_and_key_preserving_filters() {
    let cache = tempfile::tempdir().unwrap();
    let php = app_index(cache.path());
    let types = printed_types(
        &php,
        r"
{% if condition %}{% set options = {mobile: true} %}{% else %}{% set options = {mobile: false} %}{% endif %}
{{ options.mobile }}
{% set extra = options|merge({mobile: 'x', tablet: false}) %}{{ extra.mobile }}{{ extra.tablet }}
{% set labels = options|map(v => 'label') %}{{ labels.mobile }}
{% set enabled = options|filter(v => v) %}{{ enabled.mobile }}
{% set defaults = options|default({mobile:true}) %}{{ defaults.mobile }}
{% if condition %}{% set partial = {desktop:true} %}{% endif %}{{ partial.desktop }}",
    );
    assert_eq!(
        types,
        [
            "bool",
            "string",
            "bool",
            "string",
            "bool|null",
            "bool",
            "unknown"
        ]
    );
    php.close().unwrap();
}

#[test]
fn prepared_guards_respect_assignment_order_and_document_boundaries() {
    let cache = tempfile::tempdir().unwrap();
    let php = app_index(cache.path());
    let resolver = PhpAccessResolver::for_suggestions(Some(&php), None);
    let mut prepared = resolver.clone();
    for (source, expected) in [
        (
            r"{# @var product \App\Product #}
        {% set ready = product.manufacturer is not null %}
        {% set both = ready and product.cover %}
        {% if both %}{{ product.manufacturer }}{% endif %}
        {% set both = product.name %}
        {% if both %}{{ product.manufacturer }}{% endif %}",
            [false, true],
        ),
        (
            r"{# @var product \App\Product #}
        {% set both = product.name %}
        {% if both %}{{ product.manufacturer }}{% endif %}
        {% set both = product.manufacturer is not null %}
        {% if both %}{{ product.manufacturer }}{% endif %}",
            [true, false],
        ),
    ] {
        let root = swlsp_parser_twig::parse(source).root();
        prepared = prepared.for_document(&root);
        let mut nullable = Vec::new();
        for print in twigquery::iterate_nodes(&root, &[TWIG_VAR]) {
            let expression = direct_child(&print, TWIG_EXPRESSION).unwrap();
            let infer = |access: &PhpAccessResolver<'_>| {
                access.expression_type(
                    "/project/templates/view.html.twig",
                    &root,
                    Some(&expression),
                )
            };
            let actual = infer(&prepared);
            assert_eq!(actual, infer(&resolver));
            nullable.push(crate::inference::is_nullable(&actual));
        }
        assert_eq!(nullable, expected);
    }
}

#[test]
fn guards_narrow_instanceof_across_boolean_expressions_and_branches() {
    let cache = tempfile::tempdir().unwrap();
    let php = app_index(cache.path());
    let source = r"{# @var item \App\Product|\App\Media|null #}
{% if item is instanceof('App\\Media') %}
    {{ item }}{{ item.url }}
{% elseif item is not null %}
    {{ item }}
{% endif %}
{% set isProduct = item is instanceof('\\App\\Product') %}
{% if not isProduct %}{{ item }}{% else %}{{ item.name }}{% endif %}
{% if item is instanceof('App\\Product') or item is instanceof('App\\Media') %}{{ item }}{% endif %}
{{ item }}
{% if item is instanceof(type) %}{{ item }}{% endif %}
{% if item is instanceof('App\\Missing') %}{{ item }}{% endif %}";
    assert_eq!(
        printed_types(&php, source),
        [
            r"App\Media",
            "string",
            r"App\Product",
            r"App\Media|null",
            "string",
            r"App\Media|App\Product",
            r"App\Media|App\Product|null",
            r"App\Media|App\Product|null",
            r"App\Media|App\Product|null",
        ]
    );
    php.close().unwrap();
}

#[test]
fn guards_respect_reassignments_shadowing_and_the_php_class_hierarchy() {
    let cache = tempfile::tempdir().unwrap();
    let php = app_index(cache.path());
    index_php(
        &php,
        "/project/src/Models.php",
        r"<?php namespace App;
        class Special extends Product { public int $custom; }
        class Box { public Product $item; }
    ",
    );
    let source = r"{# @var item \App\Product #}{# @var other \App\Product #}
{# @var box \App\Box #}{# @var items \App\Product[] #}
{% if box.item is instanceof('App\\Special') %}{{ box.item.custom }}{% endif %}
{% set guard = item is instanceof('App\\Special') %}
{% if guard %}
    {{ item.custom }}
    {% for item in items %}{{ item }}{% endfor %}
    {% with {item: other} %}{{ item }}{% endwith %}
    {{ item }}
    {% set item = other %}{{ item }}
{% endif %}
{% set item = other %}{% if guard %}{{ item }}{% endif %}
{% if item.manufacturer is not null %}
   {% set item = other %}{{ item.manufacturer }}
{% endif %}";
    assert_eq!(
        printed_types(&php, source),
        [
            "int",
            "int",
            r"App\Product",
            r"App\Product",
            r"App\Special",
            r"App\Product",
            r"App\Product",
            r"App\Manufacturer|null"
        ]
    );
    php.close().unwrap();
}

#[test]
fn guards_follow_short_circuit_and_ternary_evaluation_order() {
    let temp = tempfile::tempdir().unwrap();
    let php = app_index(temp.path());
    let source = r"{# @var item \App\Media|\App\Product #}
{{ item is instanceof('App\\Media') ? item.url : item.name }}
{{ item is not instanceof('App\\Product') or item.name }}
{{ item is instanceof('App\\Media') and item.url }}
{{ item is instanceof('App\\Media') or item.name }}
{{ item.name }}";
    let root = swlsp_parser_twig::parse(source).root();
    let resolver = PhpAccessResolver::new(Some(&php), None).for_document(&root);
    let actual = twigquery::iterate_nodes(&root, &[swlsp_parser_twig::syntax::TWIG_ACCESSOR])
        .map(|node| {
            resolver
                .accessor_receiver_type("/project/templates/card.html.twig", &root, &node)
                .to_string()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        actual,
        [
            r"App\Media",
            r"App\Product",
            r"App\Product",
            r"App\Media",
            r"App\Product",
            r"App\Media|App\Product"
        ]
    );
    php.close().unwrap();
}

#[test]
fn compact_subtraction_and_commented_lists_keep_types() {
    let cache = tempfile::tempdir().unwrap();
    let php = app_index(cache.path());
    let types = printed_types(
        &php,
        r"{# @var product \App\Product #}
{% set price, discount = 5, 2 %}
{% set data = { # order
    total: price-discount, # computed
    products: [product # first
    ] # last
} %}
{{ data.total }}
{{ data.products[0].name }}",
    );
    assert_eq!(types, ["int", "string"]);
    php.close().unwrap();
}

#[test]
fn foreach_same_key_and_value_name_uses_value_type() {
    let cache = tempfile::tempdir().unwrap();
    let php = app_index(cache.path());
    let types = printed_types(
        &php,
        r"{# @var product \App\Product #}
{% foreach product.makers as x => x %}
    {{ x }}
{% endforeach %}",
    );
    assert_eq!(types, [r"App\Manufacturer"]);
    php.close().unwrap();
}

#[test]
fn undefined_variables_report_loop_targets_in_else_and_after_loop() {
    use swlsp_indexer::Indexer as _;
    let cache = tempfile::tempdir().unwrap();
    let php = app_index(cache.path());
    let twig = TwigIndexer::new(cache.path(), None).unwrap();
    twig.set_dependencies(Some(php.clone()), None);
    let source = r"{# @var product \App\Product #}
{% foreach product.makers as in_else %}
    {{ in_else }}
{% else %}
    {{ in_else }}
{% endforeach %}
{% foreach product.makers as after_loop %}
    {{ after_loop }}
{% endforeach %}
{{ after_loop }}";
    let root = swlsp_parser_twig::parse(source).root();
    let php_render = r"<?php
class Ctrl {
    public function view() {
        return $this->render('card.html.twig', ['product' => null]);
    }
}";
    php.index(&swlsp_indexer::ParsedFile::from_source(
        "/project/src/Ctrl.php",
        php_render,
    ))
    .unwrap();
    let resolver = PhpAccessResolver::new(Some(&php), Some(&twig)).for_document(&root);
    let undefined: Vec<_> = resolver
        .undefined_variables("/project/templates/card.html.twig", &root)
        .into_iter()
        .map(|u| u.name)
        .collect();
    assert_eq!(undefined, ["in_else", "after_loop"]);
    twig.close().unwrap();
    php.close().unwrap();
}
