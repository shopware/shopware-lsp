use super::*;
use crate::diagnostics::IncludeAnalyzer;

const URI: &str = "file:///project/templates/page.html.twig";
const CARD: &str = "/project/templates/card.html.twig";

#[test]
fn include_argument_validation_isolates_required_inputs_and_checks_explicit_values() {
    let cache = tempdir();
    let twig = twig_index(cache.path());
    index_file(
        twig.as_ref(),
        CARD,
        "{% types {title: 'string', count?: 'int', app: 'object'} %}{{ tile }}",
    );
    let analyzer = IncludeAnalyzer { twig, php: None };
    let (_, problems) = check_problems(
        &analyzer,
        URI,
        r#"
{% include 'card.html.twig' %}
{% include 'card.html.twig' with {title: dynamic, tile: 1, extra: {title: false}} only %}
{% include {|twig.include.missing:'card.html.twig'|} only %}
{% sw_include 'card.html.twig' with { '{|twig.include.typo:titel|}': 'hi', count: {|twig.include.type:false|} } only %}
{% embed 'card.html.twig' with {title: {|twig.include.type:23|}} %}{% endembed %}
{{ include({|twig.include.missing:'card.html.twig'|}, {}, false) }}
{{ include(template: 'card.html.twig', with_context: false, variables: {title: 'ok', count: 42}) }}
{{ include('card.html.twig', with_context: dynamic) }}
{{ include('card.html.twig', with_context: flag or false) }}
{{ include('card.html.twig', {title: 'a', count: unknown}) }}
{% set title = 2 %}
{% include 'card.html.twig' with { {|twig.include.type:title|} } only %}
"#,
    );
    assert!(
        problems
            .iter()
            .any(|p| p.message.contains("expects string, got int"))
    );
    assert!(
        problems
            .iter()
            .all(|p| p.id.as_str() != "twig.include.missing" || p.fixes.is_empty())
    );
}

#[test]
fn include_argument_types_follow_php_and_allow_possible_matches() {
    let cache = tempdir();
    let twig = twig_index(cache.path());
    let php = php_index(cache.path());
    index_file(
        &php,
        "/project/src/Model.php",
        r"<?php
namespace App;
class Product { public function getTitle(): string {return 'hello';} }
class Book extends Product {}
class Customer {}
",
    );
    index_file(
        twig.as_ref(),
        CARD,
        r"{% types {product: 'App\\Product', count?: 'int|null'} %}",
    );
    let analyzer = IncludeAnalyzer {
        twig,
        php: Some(php),
    };
    let (_, problems) = check_problems(
        &analyzer,
        URI,
        r"
{# @var book \App\Book #}
{# @var buyer \App\Customer #}
{# @var item \App\Customer|\App\Product #}
{# @var uncertain mixed #}
{% include 'card.html.twig' with { product: book, count: null } only %}
{% include 'card.html.twig' with { product: item, count: uncertain } only %}
{% include 'card.html.twig' with { product: {|twig.include.type:buyer|}, count: {|twig.include.type:book.title|} } %}
{% include 'card.html.twig' with { product: {|twig.include.type:42|} } %}
",
    );
    assert!(problems.iter().any(|p| p.message.contains(r"App\Customer")));
}

#[test]
fn include_argument_typos_skip_forwarded_names_and_ambiguous_matches() {
    let cache = tempdir();
    let twig = twig_index(cache.path());
    index_file(
        twig.as_ref(),
        CARD,
        "{% types { title?: 'string', user?: 'string', used?: 'bool' } %}{% include 'part.html.twig' %}",
    );
    index_file(
        twig.as_ref(),
        "/project/templates/part.html.twig",
        "{{ tile }}",
    );
    let analyzer = IncludeAnalyzer { twig, php: None };
    check_problems(
        &analyzer,
        URI,
        r"
{% include 'card.html.twig' with {tile: 42, use: true, unrelated: false} %}
{% include 'card.html.twig' with {title: 'ok', titel: 'extra'} %}
{% include 'card.html.twig' with {TITEL: 'extra'} %}
{% include 'card.html.twig' with { {|twig.include.typo:titel|}: 'hello'} %}
",
    );
}

#[test]
fn include_checks_macro_isolation_self_recursion_and_nullable_unquote() {
    let cache = tempdir();
    let twig = twig_index(cache.path());
    index_file(
        twig.as_ref(),
        CARD,
        "{% types { title: 'string', count?: 'int|null' } %}",
    );
    let analyzer = IncludeAnalyzer { twig, php: None };
    let (_, problems) = check_problems(
        &analyzer,
        URI,
        r"
{% types { title: 'string' } %}
{% macro card(other) %}
    {% include {|twig.include.missing:'card.html.twig'|} only %}
{% endmacro %}
{{ INCLUDE('card.html.twig', { title: 'ok', count: {|twig.include.type:'42'|} }, false) }}
{% include 'page.html.twig' with { title: {|twig.include.type:123|} } only %}
",
    );
    let missing = problems
        .iter()
        .find(|p| p.id.as_str() == "twig.include.missing")
        .expect("missing problem");
    assert!(
        missing.fixes.is_empty(),
        "macro must not forward top-level types declaration: {:?}",
        missing.fixes
    );
    let unquote = problems
        .iter()
        .find(|p| p.message.contains("expects int|null") || p.message.contains("expects null|int"))
        .expect("nullable int problem");
    assert_eq!(unquote.fixes.len(), 1);
}
