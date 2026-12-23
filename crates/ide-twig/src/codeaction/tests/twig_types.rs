use super::*;
use swlsp_ide::codeaction::testing::{apply_code_action_edit, request_at};
use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_lsp::{Server, TextDocument};

const URI: &str = "file:///project/templates/card.html.twig";

fn fixture() -> (tempfile::TempDir, TwigTypesProvider) {
    let dir = tempfile::tempdir().unwrap();
    let twig = Arc::new(TwigIndexer::new(dir.path().join("twig"), None).unwrap());
    let php = PhpIndex::open(dir.path().join("php"), None).unwrap();
    let provider =
        TwigTypesProvider::new(twig, Some(php), Server::new(None, "", "test").downgrade());
    (dir, provider)
}

fn actions(provider: &TwigTypesProvider, source: &str) -> Vec<CodeAction> {
    provider.get_code_actions(&Context::background(), &request_at(URI, source, 0, 0))
}

fn generate(provider: &TwigTypesProvider, source: &str) -> String {
    let suggestions = actions(provider, source);
    assert_eq!(suggestions.len(), 1, "{source}");
    let action = &suggestions[0];
    assert_eq!(action.kind, Some(CodeActionKind::REFACTOR_REWRITE));
    let edit = action.edit.as_ref().unwrap();
    assert_eq!(edit.document_changes.len(), 1);
    let updated = apply_code_action_edit(source, action, URI);
    assert!(
        TextDocument::new(URI, &updated, 2)
            .parse_errors()
            .is_empty(),
        "{updated}"
    );
    assert!(actions(provider, &updated).is_empty(), "{updated}");
    updated
}

#[test]
fn combines_multiple_php_renders_and_twig_callers_without_exposing_locals() {
    let (_dir, provider) = fixture();
    let php = provider.php.as_ref().unwrap();
    php.index(&ParsedFile::new("/project/src/C.php", br"<?php namespace App;
        class Section {}
        class C {
            public function page(Section $section, ?string $color) {
                $this->render('card.html.twig', ['section' => $section, 'color' => $color,
                    'title' => 'Hi', 'unused' => 1, 'count' => 3, 'own' => 44, 'app' => 10]);
                $this->renderStorefront('card.html.twig', ['section' => $section, 'color' => null, 'title' => 4]);
            }
        }".to_vec())).unwrap();
    let caller = swlsp_parser_twig::parse(
        r"{# @var sections \App\Section[] #}
        {% for section in sections %}
            {% sw_include 'card.html.twig' with { section, color: 'blue', title: 'Sale' } only %}
        {% endfor %}",
    );
    provider
        .twig
        .set_open_template("/project/templates/list.html.twig", Some(&caller.tree));
    let body = "{% set own = 1 %}{{ section }} {{ title }} {{ color }} {{ count }} {{ app }} {{ own }} {{ unknown }}";
    assert_eq!(
        generate(&provider, body),
        format!(
            "{{% types {{\n    color: 'null|string',\n    section: 'App\\\\Section',\n    title: 'int|string',\n    count?: 'int'\n}} %}}\n{body}"
        )
    );
    php.close().unwrap();
}

#[test]
fn preserves_declarations_comments_and_windows_line_endings() {
    let (_dir, provider) = fixture();
    let caller = swlsp_parser_twig::parse(
        "{{ include(variables: {title: 'A', id: 1, active: true}, template: 'card.html.twig') }}",
    );
    provider
        .twig
        .set_open_template("/project/templates/page.html.twig", Some(&caller.tree));
    let body = "{% types {\r\n  ## Existing docs\r\n  id?: 'string'\r\n} %}\r\n{# @var active bool #}\r\n{{ id }} {{ title }} {{ active }}";
    assert_eq!(
        generate(&provider, body),
        body.replacen("  ##", "  title: 'string',\r\n  ##", 1)
    );
    let inline = "{% types { id: 'int' } %}{{ title }}";
    assert_eq!(
        generate(&provider, inline),
        "{% types { title: 'string', id: 'int' } %}{{ title }}"
    );
    let extends = "{% extends 'parent.html.twig' %}\r\n{% block body %}{{ title }}{% endblock %}";
    assert_eq!(
        generate(&provider, extends),
        extends.replacen(
            "\r\n",
            "\r\n{% types {\r\n    title: 'string'\r\n} %}\r\n",
            1
        )
    );
    for source in [
        "{% types { id: 'int' %}{{ title }}",
        "{% types { id: 'int' } %}{% types {} %}{{ title }}",
    ] {
        assert!(actions(&provider, source).is_empty());
    }
    provider.php.as_ref().unwrap().close().unwrap();
}

#[test]
fn follows_live_context_and_skips_unresolved_and_private_bindings() {
    let (_dir, provider) = fixture();
    let path = "/project/templates/layout.html.twig";
    let caller = swlsp_parser_twig::parse(
        "{% set title = 'Hi' %}{% embed 'card.html.twig' with {unknown: obj.something, local: 42, field: 1} %}{% endembed %}",
    );
    provider.twig.set_open_template(path, Some(&caller.tree));
    let body = "{{ title }}{{ unknown }}{% with {local: false} %}{{ local }}{% endwith %}{% macro m() %}{{ field }}{% endmacro %}";
    assert_eq!(
        generate(&provider, body),
        format!("{{% types {{\n    title: 'string'\n}} %}}\n{body}")
    );
    let admin = request_at(
        "file:///project/src/Resources/app/administration/src/card.html.twig",
        body,
        0,
        0,
    );
    assert!(
        provider
            .get_code_actions(&Context::background(), &admin)
            .is_empty()
    );
    let ctx = Context::background();
    ctx.token().cancel();
    assert!(
        provider
            .get_code_actions(&ctx, &request_at(URI, body, 0, 0))
            .is_empty()
    );
    let edited = swlsp_parser_twig::parse("{% include 'card.html.twig' with {title: 3} only %}");
    provider.twig.set_open_template(path, Some(&edited.tree));
    assert!(generate(&provider, body).contains("title: 'int'"));
    provider.twig.set_open_template(path, None);
    assert!(actions(&provider, body).is_empty());
    provider.php.as_ref().unwrap().close().unwrap();
}

#[test]
fn requires_all_reads_guarded_and_rejects_opaque_or_open_callers() {
    let (_dir, provider) = fixture();
    let caller_path = "/project/templates/caller.html.twig";
    let caller =
        swlsp_parser_twig::parse("{% include 'card.html.twig' with { title: 'Hi' } only %}");
    provider
        .twig
        .set_open_template(caller_path, Some(&caller.tree));

    // Guarded first read followed by an unguarded read must stay required.
    let mixed_reads = "{% if title is defined %}{{ title }}{% endif %}{{ title }}";
    assert!(
        generate(&provider, mixed_reads).contains("title: 'string'"),
        "expected required title when a later read is unguarded"
    );

    // Opaque dynamic Twig caller must suppress inference instead of marking optional.
    let opaque = swlsp_parser_twig::parse("{% include 'card.html.twig' with dynamicVars %}");
    provider
        .twig
        .set_open_template("/project/templates/opaque.html.twig", Some(&opaque.tree));
    assert!(actions(&provider, "{{ title }}").is_empty());
    provider
        .twig
        .set_open_template("/project/templates/opaque.html.twig", None);

    // Context-preserving caller binding `title` to an unknown value drops it.
    let unknown_local =
        swlsp_parser_twig::parse("{% set title = unknown_fn() %}{% include 'card.html.twig' %}");
    provider.twig.set_open_template(
        "/project/templates/unknown_local.html.twig",
        Some(&unknown_local.tree),
    );
    assert!(actions(&provider, "{{ title }}").is_empty());
    provider
        .twig
        .set_open_template("/project/templates/unknown_local.html.twig", None);

    // Open PHP render context (`$params`) must suppress inference.
    let php = provider.php.as_ref().unwrap();
    php.index(&ParsedFile::new(
        "/project/src/OpenController.php",
        br"<?php class OpenController { public function page(array $params) { return $this->render('card.html.twig', $params); } }"
            .to_vec(),
    ))
    .unwrap();
    assert!(actions(&provider, "{{ title }}").is_empty());
    php.close().unwrap();
}

#[test]
fn handles_shape_braces_and_extends_whitespace_in_types_insertion() {
    let (_dir, provider) = fixture();
    let caller =
        swlsp_parser_twig::parse("{% include 'card.html.twig' with { title: 'Hi' } only %}");
    provider
        .twig
        .set_open_template("/project/templates/page.html.twig", Some(&caller.tree));

    let shape = "{% types { data: 'array{a: int}' } %}{{ title }}";
    assert_eq!(
        generate(&provider, shape),
        "{% types { title: 'string', data: 'array{a: int}' } %}{{ title }}"
    );
    let unclosed_shape = "{% types { data: 'array{a: int}' %}{{ title }}";
    assert!(actions(&provider, unclosed_shape).is_empty());

    let trailing_spaces = "{% extends 'parent.html.twig' %}  \n{{ title }}";
    assert_eq!(
        generate(&provider, trailing_spaces),
        "{% extends 'parent.html.twig' %}  \n{% types {\n    title: 'string'\n} %}\n{{ title }}"
    );
    provider.php.as_ref().unwrap().close().unwrap();
}
