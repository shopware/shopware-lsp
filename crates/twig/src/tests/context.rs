//! Types that reach a template from the templates around it.

use std::path::Path;

use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_parser_twig::query as twigquery;
use swlsp_parser_twig::syntax::{TWIG_EXPRESSION, TWIG_VAR};
use swlsp_php::PhpIndex;

use super::inference::app_index;
use crate::macros::direct_child;
use crate::*;

/// Writes and indexes the templates of a project; returns its indexes.
fn project(root: &Path, templates: &[(&str, &str)]) -> (PhpIndex, TwigIndexer) {
    let php = app_index(&root.join("cache"));
    let twig = TwigIndexer::new(root.join("cache"), None).unwrap();
    twig.set_dependencies(Some(php.clone()), None);
    for (name, source) in templates {
        let path = root.join("templates").join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, source).unwrap();
        twig.index(&ParsedFile::new(
            path.to_str().unwrap(),
            source.as_bytes().to_vec(),
        ))
        .unwrap();
    }
    (php, twig)
}

/// The types of the `{{ … }}` expressions of the project's template `name`.
fn printed(root: &Path, php: &PhpIndex, twig: &TwigIndexer, name: &str) -> Vec<String> {
    let path = root.join("templates").join(name);
    let source = std::fs::read_to_string(&path).unwrap();
    let tree = swlsp_parser_twig::parse(&source).root();
    let resolver = PhpAccessResolver::new(Some(php), Some(twig)).for_document(&tree);
    twigquery::nodes(&tree, &[TWIG_VAR])
        .iter()
        .map(|print| {
            let expression = direct_child(print, TWIG_EXPRESSION);
            resolver
                .expression_type(path.to_str().unwrap(), &tree, expression.as_ref())
                .to_string()
        })
        .collect()
}

#[test]
fn include_passes_types_to_the_included_template() {
    let directory = tempfile::tempdir().unwrap();
    let (php, twig) = project(
        directory.path(),
        &[
            (
                "page.html.twig",
                r"{# @var product \App\Product #}
{% set maker = product.manufacturer %}
{% include 'card.html.twig' with {item: product, label: product.name} %}
{% include 'strict.html.twig' with {item: product} only %}
{{ include('call.html.twig', {item: product.cover}) }}
{% for image in product.images %}{% include 'image.html.twig' %}{% endfor %}
",
            ),
            (
                "other.html.twig",
                r"{# @var product \App\Product #}
{% include 'card.html.twig' with {item: product.manufacturer, label: 'x'} %}
",
            ),
            (
                "card.html.twig",
                "{{ item }}{{ label }}{{ maker }}{{ product }}",
            ),
            ("strict.html.twig", "{{ item }}{{ maker }}"),
            ("call.html.twig", "{{ item }}{{ maker }}"),
            ("image.html.twig", "{{ image }}{{ maker }}"),
        ],
    );
    let printed = |name: &str| printed(directory.path(), &php, &twig, name);
    // Two templates include the card: the union of what they pass. Only one
    // assigns `maker`, so nothing is known about it.
    assert_eq!(
        printed("card.html.twig"),
        [
            r"App\Manufacturer|App\Product|null",
            "string",
            "unknown",
            r"App\Product"
        ]
    );
    // `only` cuts the including context.
    assert_eq!(printed("strict.html.twig"), [r"App\Product", "unknown"]);
    assert_eq!(
        printed("call.html.twig"),
        [r"App\Media|null", r"App\Manufacturer|null"]
    );
    assert_eq!(
        printed("image.html.twig"),
        [r"App\Media", r"App\Manufacturer|null"]
    );
}

#[test]
fn extends_shares_context_and_assignments() {
    let directory = tempfile::tempdir().unwrap();
    let (php, twig) = project(
        directory.path(),
        &[
            (
                "base.html.twig",
                r"{% set shared = 1 %}
{% block body %}{{ product }}{{ title }}{% endblock %}
",
            ),
            (
                "page.html.twig",
                r"{% extends 'base.html.twig' %}
{# @var product \App\Product #}
{% set title = product.name %}
{% block body %}{{ shared }}{{ title }}{% endblock %}
",
            ),
        ],
    );
    let printed = |name: &str| printed(directory.path(), &php, &twig, name);
    assert_eq!(printed("page.html.twig"), ["int", "string"]);
    assert_eq!(printed("base.html.twig"), [r"App\Product", "string"]);
}

#[test]
fn embed_and_with_bind_their_hash() {
    let directory = tempfile::tempdir().unwrap();
    let (php, twig) = project(
        directory.path(),
        &[(
            "page.html.twig",
            r"{# @var product \App\Product #}
{% embed 'card.html.twig' with {item: product.cover} %}{% block a %}{{ item }}{{ product }}{% endblock %}{% endembed %}
{% embed 'card.html.twig' with {item: product.cover} only %}{% block a %}{{ item }}{{ product }}{% endblock %}{% endembed %}
{% with {maker: product.manufacturer} %}{{ maker }}{{ product }}{% endwith %}
{% with {maker: product.manufacturer} only %}{{ maker }}{{ product }}{% endwith %}
",
        )],
    );
    assert_eq!(
        printed(directory.path(), &php, &twig, "page.html.twig"),
        [
            r"App\Media|null",
            r"App\Product",
            r"App\Media|null",
            "unknown",
            r"App\Manufacturer|null",
            r"App\Product",
            r"App\Manufacturer|null",
            "unknown",
        ]
    );
}

#[test]
fn macro_parameters_take_the_types_of_their_arguments() {
    let directory = tempfile::tempdir().unwrap();
    let (php, twig) = project(
        directory.path(),
        &[
            (
                "forms.html.twig",
                r"{# @var product \App\Product #}
{% macro field(item, label = 'x', extra) %}{{ item }}{{ label }}{{ extra }}{% endmacro %}
{% macro unused(item) %}{{ item }}{% endmacro %}
{{ _self.field(product) }}
",
            ),
            (
                "page.html.twig",
                r"{# @var product \App\Product #}
{% import 'forms.html.twig' as forms %}
{% from 'forms.html.twig' import field as input %}
{{ forms.field(product.manufacturer, 1) }}
{{ input(product, label=product.cover, extra=product.name) }}
",
            ),
        ],
    );
    let types = printed(directory.path(), &php, &twig, "forms.html.twig");
    assert_eq!(
        types[..4],
        [
            r"App\Manufacturer|App\Product|null",
            r"App\Media|int|null|string",
            "null|string",
            "unknown",
        ]
    );
}

#[test]
fn computed_includes_pass_types_through_nested_templates_and_live_edits() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let caller = r"{# @var product \App\Product #}
{% for item in product.images %}{% sw_include 'card-' ~ layout ~ '.html.twig' %}{% endfor %}";
    let (php, twig) = project(
        root,
        &[
            ("index.html.twig", caller),
            (
                "card-photo.html.twig",
                "{{ item.url }}{% include 'inner.html.twig' with {photo:item} only %}",
            ),
            ("card-photo.txt.twig", "{{ item }}"),
            ("inner.html.twig", "{{ photo.url }}{{ item }}"),
        ],
    );
    let types = |name| printed(root, &php, &twig, name);
    assert_eq!(types("card-photo.html.twig"), ["string"]);
    assert_eq!(types("card-photo.txt.twig"), ["unknown"]);
    assert_eq!(types("inner.html.twig"), ["string", "unknown"]);
    let path = root.join("templates").join("index.html.twig");
    let path = path.to_str().unwrap();
    let edited = swlsp_parser_twig::parse("{% include 'another.html.twig' %}");
    twig.set_open_template(path, Some(&edited.tree));
    assert_eq!(types("card-photo.html.twig"), ["unknown"]);
    twig.set_open_template(path, None);
    assert_eq!(types("card-photo.html.twig"), ["string"]);
    twig.index(&ParsedFile::new(path, b"no include".to_vec()))
        .unwrap();
    assert_eq!(types("card-photo.html.twig"), ["unknown"]);
    twig.close().unwrap();
    php.close().unwrap();
}

#[test]
fn computed_targets_respect_suffix_and_constant_operands() {
    let root=swlsp_parser_twig::parse("{% set layout = 'default' %}{% include 'section-' ~ layout ~ '.twig' %}{% include 'x-' ~ section.type ~ '.html.twig' %}").root();
    let refs = computed_includes("from.twig", &root);
    assert_eq!(
        refs.iter().map(|r| r.template.as_str()).collect::<Vec<_>>(),
        ["section-default.twig", "x-*.html.twig"]
    );
    assert!(include_matches("x-*.html.twig", "x-sidebar.html.twig"));
    assert!(!include_matches("x-*.html.twig", "x-sidebar.txt.twig"));
    assert!(!include_matches("x-*.html.twig", "x-sub/card.html.twig"));
    assert!(twig_template_references("from.twig", &root).is_empty());
}

#[test]
fn partial_callers_supply_suggestions_only_and_follow_unsaved_edits() {
    let dir = tempfile::tempdir().unwrap();
    let known = r"{# @var product \App\Product #}
        {% sw_include 'box.html.twig' with {item: product} %}";
    let card = "{{ item.name }}";
    let (php, twig) = project(
        dir.path(),
        &[
            ("known.html.twig", known),
            (
                "other.html.twig",
                "{% include 'box.html.twig' with {item: dynamic} only %}",
            ),
            ("box.html.twig", "{% include 'card.html.twig' %}"),
            ("card.html.twig", card),
        ],
    );
    let path = dir.path().join("templates").join("card.html.twig");
    let path = path.to_str().unwrap();
    let root = swlsp_parser_twig::parse(card).root();
    let accessor = twigquery::nodes(&root, &[swlsp_parser_twig::syntax::TWIG_ACCESSOR])
        .pop()
        .unwrap();
    let receiver = |resolver: PhpAccessResolver<'_>| {
        resolver
            .for_document(&root)
            .accessor_receiver_type(path, &root, &accessor)
            .to_string()
    };
    let suggested = || receiver(PhpAccessResolver::for_suggestions(Some(&php), Some(&twig)));
    let strict = || receiver(PhpAccessResolver::new(Some(&php), Some(&twig)));
    assert_eq!(suggested(), r"App\Product");
    assert_eq!(strict(), "unknown");
    let caller = dir.path().join("templates").join("known.html.twig");
    let caller = caller.to_str().unwrap();
    twig.set_open_template(
        caller,
        Some(&swlsp_parser_twig::parse(&known.replace("Product", "Media")).tree),
    );
    assert_eq!(suggested(), r"App\Media");
    assert_eq!(strict(), "unknown");
    twig.set_open_template(
        caller,
        Some(&swlsp_parser_twig::parse("{% include 'box.html.twig' only %}").tree),
    );
    assert_eq!(suggested(), "unknown");
    twig.set_open_template(caller, None);
    assert_eq!(suggested(), r"App\Product");
    twig.close().unwrap();
    php.close().unwrap();
}

#[test]
fn origins_follow_the_nearest_binding_and_stop_at_alternatives() {
    let source = r"{# @var product \App\Product #}
        {% set item = product %}
        {% for item in collection %}
            {% for item in item.images %}
                {{ item }}
            {% endfor %}
        {% endfor %}
        {% if active %}{% set item = first %}{% else %}{% set item = second %}{% endif %}
        {{ item }}
        {% with {item: product} only %}{{ item }}{{ other }}{% endwith %}
        {% macro foo(item) %}{{ item }}{% endmacro %}";
    let root = swlsp_parser_twig::parse(source).root();
    let resolver = PhpAccessResolver::new(None, None).for_document(&root);
    let expressions: Vec<Vec<_>> = twigquery::nodes(&root, &[TWIG_VAR])
        .iter()
        .map(|node| {
            let expression = direct_child(node, TWIG_EXPRESSION).unwrap();
            resolver
                .variable_origins("local.html.twig", &root, &expression, &|| false)
                .steps
                .into_iter()
                .map(|s| s.expression)
                .collect()
        })
        .collect();
    assert_eq!(
        expressions,
        [
            vec!["item in item.images", "item in collection"],
            vec!["item = first", "item = second"],
            vec!["item: product", "product"],
            vec![],
            vec![],
        ]
    );
}

#[test]
fn origins_handle_inheritance_cycles_cancellation_and_limits() {
    let dir = tempfile::tempdir().unwrap();
    let page = "{% extends 'base.html.twig' %}{{ title }}";
    let base = "{% set title = 'Hello' %}";
    let (php, twig) = project(
        dir.path(),
        &[("page.html.twig", page), ("base.html.twig", base)],
    );
    let root = swlsp_parser_twig::parse(page).root();
    let resolver = PhpAccessResolver::for_suggestions(Some(&php), Some(&twig)).for_document(&root);
    let path = dir.path().join("templates/page.html.twig");
    let path = path.to_str().unwrap();
    let value = twigquery::nodes(&root, &[TWIG_VAR]).pop().unwrap();
    let value = direct_child(&value, TWIG_EXPRESSION).unwrap();
    let trace = resolver.variable_origins(path, &root, &value, &|| false);
    assert_eq!(trace.steps.len(), 1);
    assert_eq!(trace.steps[0].expression, "title = 'Hello'");
    assert!(trace.steps[0].path.ends_with("base.html.twig"));
    assert!(
        resolver
            .variable_origins(path, &root, &value, &|| true)
            .steps
            .is_empty()
    );

    let cycle =
        "{# @var title string #}{{ title }}{% include 'page.html.twig' with {title: title} %}";
    let root = swlsp_parser_twig::parse(cycle).root();
    twig.set_open_template(path, Some(&swlsp_parser_twig::parse(cycle).tree));
    let resolver = PhpAccessResolver::for_suggestions(Some(&php), Some(&twig)).for_document(&root);
    let value = twigquery::nodes(&root, &[TWIG_VAR]).pop().unwrap();
    let trace = resolver.variable_origins(
        path,
        &root,
        &direct_child(&value, TWIG_EXPRESSION).unwrap(),
        &|| false,
    );
    assert_eq!(trace.steps.len(), 1);
    assert!(matches!(trace.steps[0].kind, OriginKind::Annotation));

    let source = format!("{}{{{{ title }}}}", "{% set title = title %}".repeat(40));
    let root = swlsp_parser_twig::parse(&source).root();
    let value = twigquery::nodes(&root, &[TWIG_VAR]).pop().unwrap();
    let trace = resolver.variable_origins(
        path,
        &root,
        &direct_child(&value, TWIG_EXPRESSION).unwrap(),
        &|| false,
    );
    assert!(trace.truncated);
    assert_eq!(trace.steps.len(), 16);
}

#[test]
fn generated_inputs_keep_read_collection_types_and_caller_optionality() {
    let directory = tempfile::tempdir().unwrap();
    let (php, twig) = project(
        directory.path(),
        &[
            (
                "a.html.twig",
                r"{# @var product \App\Product #}
{% include 'card.html.twig' with {media: product.images, caption: 'first', flag: true, label: null} only %}",
            ),
            (
                "b.html.twig",
                r"{# @var other \App\Product #}
{{ include('card.html.twig', {media: other.images, caption: 2, label: 'B'}, with_context: false) }}",
            ),
        ],
    );
    let path = directory.path().join("templates/card.html.twig");
    let source =
        "{% for image in media %}{{ image.url }}{% endfor %}{{ caption }}{{ flag }}{{ label }}";
    let root = swlsp_parser_twig::parse(source).root();
    let resolver = PhpAccessResolver::new(Some(&php), Some(&twig)).for_document(&root);
    let inputs = resolver.infer_template_inputs(path.to_str().unwrap(), &root, &[], || false);
    let facts = inputs
        .iter()
        .map(|input| (input.name.as_str(), input.ty.to_string(), input.optional))
        .collect::<Vec<_>>();
    assert_eq!(
        facts,
        [
            ("caption", "int|string".to_owned(), false),
            ("label", "null|string".to_owned(), false),
            ("media", r"list<App\Media>".to_owned(), false),
            ("flag", "bool".to_owned(), true),
        ]
    );
    assert!(
        resolver
            .infer_template_inputs(path.to_str().unwrap(), &root, &[], || true)
            .is_empty()
    );
    let (_, tag) = types_tag_insertion(&root, source, &inputs).unwrap();
    let edited = swlsp_parser_twig::parse(&(tag + source)).root();
    let declared = twig_type_declarations(&edited);
    for input in inputs {
        assert_eq!(declared[&input.name].ty, input.ty);
        assert_eq!(declared[&input.name].optional, input.optional);
    }
    twig.close().unwrap();
    php.close().unwrap();
}

#[test]
fn generated_inputs_ignore_dynamic_maps_local_hints_and_unusable_evidence() {
    let directory = tempfile::tempdir().unwrap();
    let (php, twig) = project(
        directory.path(),
        &[
            (
                "child.html.twig",
                "{% extends 'base.html.twig' %}{% set caption = 'Hello' %}",
            ),
            (
                "page.html.twig",
                "{% include 'card.html.twig' with arguments %}",
            ),
            (
                "other.html.twig",
                "{% include 'card.html.twig' with {unknown: data, empty: null, hint: 3, own: 'Hi'} only %}",
            ),
        ],
    );
    let infer = |name: &str, text: &str| {
        let path = directory.path().join("templates").join(name);
        let root = swlsp_parser_twig::parse(text).root();
        PhpAccessResolver::new(Some(&php), Some(&twig))
            .for_document(&root)
            .infer_template_inputs(path.to_str().unwrap(), &root, &[], || false)
    };
    let base = infer("base.html.twig", "{{ caption }}");
    assert_eq!(base.len(), 1);
    assert_eq!(base[0].ty.to_string(), "string");
    assert!(infer("card.html.twig", "{# @var hint string #}{{ hint }}{{ unknown }}{{ empty }}{% with {} only %}{{ own }}{% endwith %}").is_empty());
    twig.close().unwrap();
    php.close().unwrap();
}

#[test]
fn script_macro_returns_follow_each_call_and_live_include() {
    const MAIN: &str = "Demo/Resources/scripts/cart/main.twig";
    const HELPER: &str = "Demo/Resources/scripts/include/helpers.twig";
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let (php, twig) = project(
        root,
        &[
            (
                MAIN,
                r"{# @var product \App\Product #}
{% import 'include/helpers.twig' as helpers %}
{% from 'include/helpers.twig' import pick as selected %}
{% macro identity(value = 'default') %}{% set local = value %}{% return local %}{% endmacro %}
{{ _self.identity(product) }}{{ _self.identity(value = 1) }}{{ _self.identity() }}
{{ helpers.pick(product).name }}{{ selected(product) }}{{ helpers.pick(product).getCover() }}",
            ),
            (
                HELPER,
                "{% sw_macro_function pick(item) %}{% return item %}{% end_sw_macro_function %}",
            ),
            (
                "Other/Resources/scripts/include/helpers.twig",
                "{% macro pick(item) %}{% return 1 %}{% endmacro %}",
            ),
        ],
    );
    let types = || printed(root, &php, &twig, MAIN);
    assert_eq!(types(), ["unknown"; 6]);
    twig.set_app_scripts(std::sync::Arc::new(
        swlsp_appscript::Index::new(root.join("cache"), None).unwrap(),
    ));
    let expected = [
        r"App\Product",
        "int",
        "string",
        "string",
        r"App\Product",
        r"App\Media|null",
    ];
    assert_eq!(types(), expected);
    let helper_path = root.join("templates").join(HELPER);
    let path = helper_path.to_str().unwrap();
    let edited = swlsp_parser_twig::parse(
        "{% macro pick(item) %}{% return item.manufacturer %}{% endmacro %}",
    );
    twig.set_open_template(path, Some(&edited.tree));
    assert_eq!(types()[4], r"App\Manufacturer|null");
    twig.set_open_template(path, None);
    assert_eq!(types(), expected);
    let text = std::fs::read_to_string(root.join("templates").join(MAIN)).unwrap();
    let tree = swlsp_parser_twig::parse(&text).root();
    assert!(
        !macro_references_in_document(MAIN, &tree)
            .iter()
            .any(|reference| reference.name == "getCover")
    );
}

#[test]
fn script_macro_returns_require_known_values_on_every_path() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let main = "Demo/Resources/scripts/cart/main.twig";
    let (php, twig) = project(
        root,
        &[(
            main,
            r"
{% macro choose(x) %}{% if x %}{% return 1 %}{% else %}{% return 'a' %}{% endif %}{% endmacro %}
{% macro find(xs) %}{% foreach xs as x %}{% return x %}{% endforeach %}{% return null %}{% endmacro %}
{% macro partial(x) %}{% if x %}{% return 1 %}{% endif %}{% endmacro %}
{% macro empty(x) %}{% if x %}{% return %}{% endif %}{% return 1 %}{% endmacro %}
{% macro recurse() %}{% return _self.recurse() %}{% endmacro %}
{% macro nested(x) %}{% return _self.choose(x) %}{% return false %}{% endmacro %}
{{ _self.choose(true) }}{{ _self.find([1, 2]) }}{{ _self.partial(true) }}
{{ _self.empty(false) }}{{ _self.recurse() }}{{ _self.nested(1) }}",
        )],
    );
    twig.set_app_scripts(std::sync::Arc::new(
        swlsp_appscript::Index::new(root.join("cache"), None).unwrap(),
    ));
    assert_eq!(
        printed(root, &php, &twig, main),
        [
            "int|string",
            "int|null",
            "unknown",
            "unknown",
            "unknown",
            "int|string"
        ]
    );
}
