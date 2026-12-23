use super::*;
use crate::completion::twig::TwigIncludeParameterCompletionProvider;

fn include_items(
    provider: &TwigIncludeParameterCompletionProvider,
    source: &str,
) -> Vec<protocol::CompletionItem> {
    complete(
        provider,
        &twig_completion_at(
            "file:///project/templates/page.html.twig",
            source,
            source.len(),
        ),
    )
}

#[test]
fn twig_include_parameter_completion_across_supported_forms() {
    let dir = tmp();
    let twig = twig_index(&dir);
    index(
        twig.as_ref(),
        "/project/templates/card.html.twig",
        "{% props title, subtitle = 'Fallback' %}\n{{ product.name }}",
    );
    let provider = TwigIncludeParameterCompletionProvider::new(Some(twig), None);
    for source in [
        "{{ include('card.html.twig', {ti",
        "{% include 'card.html.twig' with {ti",
        "{% embed 'card.html.twig' with {ti",
    ] {
        let items = include_items(&provider, source);
        require_completion(&items, "title");
        require_completion(&items, "subtitle");
        require_completion(&items, "product");
    }
}

#[test]
fn twig_include_parameter_completion_excludes_already_provided_keys() {
    let dir = tmp();
    let twig = twig_index(&dir);
    index(
        twig.as_ref(),
        "/project/templates/card.html.twig",
        "{{ title }} {{ subtitle }}",
    );
    let provider = TwigIncludeParameterCompletionProvider::new(Some(twig), None);
    let items = include_items(
        &provider,
        "{{ include('card.html.twig', {'title': value, su",
    );
    require_completion(&items, "subtitle");
    assert!(!labels(&items).contains(&"title".to_string()));
}

#[test]
fn twig_include_parameter_completion_uses_inherited_contract() {
    let dir = tmp();
    let twig = twig_index(&dir);
    index(
        twig.as_ref(),
        "/project/templates/base.html.twig",
        "{{ baseValue }}",
    );
    index(
        twig.as_ref(),
        "/project/templates/card.html.twig",
        "{% extends 'base.html.twig' %}\n{{ ownValue }}",
    );
    let provider = TwigIncludeParameterCompletionProvider::new(Some(twig), None);
    let items = include_items(&provider, "{% include 'card.html.twig' with {ba");
    require_completion(&items, "baseValue");
    require_completion(&items, "ownValue");
}

#[test]
fn twig_include_parameter_completion_carries_php_type() {
    let (twig_dir, php_dir) = (tmp(), tmp());
    let twig = twig_index(&twig_dir);
    index(
        twig.as_ref(),
        "/project/templates/card.html.twig",
        "{{ product.name }}",
    );
    let php = php_index(&php_dir);
    index(
        &php,
        "/project/src/Controller.php",
        r"<?php
namespace App;
class Product {}
class Controller {
    public function card(Product $product) {
        return $this->render('card.html.twig', ['product' => $product]);
    }
}",
    );
    let provider = TwigIncludeParameterCompletionProvider::new(Some(twig), Some(php));
    let items = include_items(&provider, "{{ include('card.html.twig', {pro");
    assert_eq!(require_completion(&items, "product").detail, "App\\Product");
}

#[test]
fn twig_include_parameter_completion_uses_unsaved_target_overlay() {
    let root = tmp();
    let twig = Arc::new(TwigIndexer::new(root.path().join(".cache"), None).unwrap());
    let path = p(&root.path().join("templates/recursive.html.twig"));
    index(twig.as_ref(), &path, "{{ stale }}");
    let source = "{{ fresh }}\n{{ include('recursive.html.twig', {fr";
    let document = Arc::new(TextDocument::new(format!("file://{path}"), source, 1));
    let offset = source.len() as u32;
    let items = complete(
        &TwigIncludeParameterCompletionProvider::new(Some(twig), None),
        &request_with_node(document, offset, offset - 1),
    );
    require_completion(&items, "fresh");
    assert!(!labels(&items).contains(&"stale".to_string()));
}

#[test]
fn template_inputs_do_not_mask_completion_in_expressions() {
    let dir = tmp();
    let twig = twig_index(&dir);
    index(
        twig.as_ref(),
        "/project/templates/card.html.twig",
        "{{ product.name }}",
    );
    let provider = TwigIncludeParameterCompletionProvider::new(Some(twig), None);
    for source in [
        "{% sw_include 'card.html.twig' with { layout: element.translated.config.",
        "{% embed 'card.html.twig' with { layout: product.",
        "{{ include('card.html.twig', { layout: product.",
        "{{ include('card.html.twig', { layout: { ne",
    ] {
        assert!(include_items(&provider, source).is_empty(), "{source}");
    }
}

const PAGE: &str = "file:///project/templates/page.html.twig";
const CARD: &str = "/project/templates/card.html.twig";

#[test]
fn include_keys_rank_required_optional_then_inferred_and_preserve_quotes() {
    let dir = tmp();
    let twig = twig_index(&dir);
    index(
        twig.as_ref(),
        CARD,
        r"{% types {
        alpha?: 'int',
        ## Section to render.
        section: 'App\\Section',
        title: 'string'
    } %}{{ extra }}",
    );
    let provider = TwigIncludeParameterCompletionProvider::new(Some(twig), None);
    for src in [
        "{% sw_include 'card.html.twig' with {title: 'hello',  <caret>",
        "{% embed 'card.html.twig' with {title: 'a', <caret>} %}{% endembed %}",
        "{{ include(template: 'card.html.twig', with_context: false, variables: {title: value, <caret>}) }}",
        "{{ include('card.html.twig', {title: a, '<caret>'}) }}",
    ] {
        let items = caret_items(&provider, PAGE, src);
        assert_eq!(labels(&items), ["section", "alpha", "extra"], "{src}");
        assert_eq!(items[0].detail, r"Required · App\Section");
        assert_eq!(items[1].detail, "Optional · int");
        assert_eq!(items[2].detail, "Twig template input");
        assert!(documentation(&items[0]).contains("Section to render."));
        assert!(items.windows(2).all(|w| w[0].sort_text < w[1].sort_text));
    }
    let source = "😀{% include 'card.html.twig' with {'sectoin': old, title: 'Hi'} %}";
    let request = twig_completion_at(PAGE, source, source.find("sectoin").unwrap() + 3);
    let items = complete(&provider, &request);
    assert_eq!(
        edit_range_text(request.document.as_ref().unwrap(), &items[0]),
        "sectoin"
    );
    assert_eq!(edit_new_text(&items[0]), "section");
}

#[test]
fn include_values_use_scoped_locals_render_arguments_and_php_inheritance() {
    use crate::completion::twig::TwigCompletionProvider;
    let dir = tmp();
    let twig = twig_index(&dir);
    let php = php_index(&dir);
    index(
        &php,
        "/project/src/Page.php",
        r"<?php
namespace App;
class Section { public function getBackgroundColor(): ?string { return null; } }
class Featured extends Section {}
class PageController {
    public function page(Section $fromController) {
        return $this->render('page.html.twig', ['fromController' => $fromController]);
    }
}",
    );
    index(
        twig.as_ref(),
        CARD,
        r"{% types { section: 'App\\Section', color: 'string' } %}",
    );
    let provider = TwigCompletionProvider::new("/project", Some(twig), None, Some(php));
    let source = r"{# @var sections \App\Section[] #}
{# @var featured \App\Featured #}
{# @var uncertain \App\Section|null #}
{% for section in sections %}
    {% set sectionBgColor = section.backgroundColor %}
    {% set alias = section %}
    {% set wrong = 42 %}
    {% sw_include 'card.html.twig' with {section: se<caret>ct, color: sectionBgColor} only %}
    {% set later = section %}
{% endfor %}";
    let items = caret_items(&provider, PAGE, source);
    assert_eq!(
        labels(&items),
        ["section", "alias", "fromController", "featured"]
    );
    assert_eq!(items[0].detail, r"App\Section");
    assert_eq!(items[3].detail, r"App\Featured");
    assert!(documentation(&items[0]).contains(r"App\Section"));
    let plain = source.replace("<caret>", "");
    let doc = TextDocument::new(PAGE, &plain, 1);
    assert_eq!(edit_range_text(&doc, &items[0]), "sect");
    let after = format!("{plain}\n{{% include 'card.html.twig' with {{section: <caret>");
    assert_eq!(
        labels(&caret_items(&provider, PAGE, &after)),
        ["fromController", "featured"]
    );
    let guarded = source.replace(
        "section: se<caret>ct, color: sectionBgColor",
        "color: <caret>",
    );
    assert!(caret_items(&provider, PAGE, &guarded).is_empty());
    let guarded = guarded
        .replace("{% sw_include", "{% if sectionBgColor %}{% sw_include")
        .replace("only %}", "only %}{% endif %}");
    assert_eq!(
        labels(&caret_items(&provider, PAGE, &guarded)),
        ["sectionBgColor"]
    );
}

#[test]
fn include_values_follow_live_types_and_isolation() {
    use crate::completion::twig::TwigCompletionProvider;
    let dir = tmp();
    let twig = twig_index(&dir);
    index(twig.as_ref(), CARD, "{% types { title: 'string' } %}");
    let provider = TwigCompletionProvider::new("/project", Some(twig.clone()), None, None);
    let source = "{% set title = 'X' %}{% set a = 'Y' %}{% set count = 3 %}{{ include('card.html.twig', {'title': <caret>}) }}";
    assert_eq!(
        labels(&caret_items(&provider, PAGE, source)),
        ["title", "a"]
    );
    let edited = swlsp_parser_twig::parse("{% types { title?: 'int' } %}");
    twig.set_open_template(CARD, Some(&edited.tree));
    assert_eq!(labels(&caret_items(&provider, PAGE, source)), ["count"]);
    twig.set_open_template(CARD, None);
    assert_eq!(
        labels(&caret_items(&provider, PAGE, source)),
        ["title", "a"]
    );
    for src in [
        "{% set outer = 'outer' %}{% with {inside: 'x'} only %}{% include 'card.html.twig' with {title: <caret>} %}{% endwith %}",
        "{% set outer = 'outer' %}{% with {outer: 5} only %}{% set inside = 'x' %}{% include 'card.html.twig' with {title: <caret>} %}{% endwith %}",
        "{% set outer = 'outer' %}{% macro f() %}{% set inside = 'x' %}{% include 'card.html.twig' with {title: <caret>} %}{% endmacro %}",
        "{% macro f() %}{# @var hidden string #}{% endmacro %}{% set inside = 'x' %}{% include 'card.html.twig' with {title: <caret>} %}",
        "{% set outer = 1 %}{% set inside = 'x' %}{% embed 'card.html.twig' with {title: <caret>} %}{% endembed %}",
        "{% types {maybe?: 'string'} %}{% set inside = 'x' %}{{ include(variables: {title: <caret>}, template: 'card.html.twig') }}",
        "{% types {inside?: 'string'} %}{% if inside is defined %}{{ include('card.html.twig', {title: <caret>}) }}{% endif %}",
        "{% types {inside?: 'string'} %}{% for inside in ['x'] %}{{ include('card.html.twig', {title: <caret>}) }}{% endfor %}",
        "{% types {inside?: 'string'} %}{% set inside = 'x' %}{{ include('card.html.twig', {title: <caret>}) }}",
    ] {
        assert_eq!(
            labels(&caret_items(&provider, PAGE, src)),
            ["inside"],
            "{src}"
        );
    }

    // `visible_variable_names` itself must not leak outer `set` across `with ... only`.
    let parsed = swlsp_parser_twig::parse(
        "{% set secret = 'x' %}{% with {inside: 'y'} only %}{% include 'card.html.twig' with {title: inside} %}{% endwith %}",
    );
    let root = parsed.root();
    let hash = swlsp_parser_twig::query::iterate_nodes(
        &root,
        &[swlsp_parser_twig::syntax::TWIG_LITERAL_HASH],
    )
    .last()
    .unwrap();
    let resolver =
        swlsp_twig::PhpAccessResolver::new(None, Some(twig.as_ref())).for_document(&root);
    let visible =
        resolver.visible_variable_names("/project/templates/page.html.twig", &root, &hash);
    assert!(visible.contains("inside"));
    assert!(!visible.contains("secret"));
}

#[test]
fn include_member_completion_works_before_comma_and_keys_resolve_php_aliases() {
    use crate::completion::twig::TwigCompletionProvider;
    let dir = tmp();
    let twig = twig_index(&dir);
    let php = php_index(&dir);
    index(
        &php,
        "/project/src/Controller.php",
        r"<?php
namespace App;
class Section { public function getBackgroundColor(): string { return 'red'; } }
class Controller {
    public function page(Section $section) {
        return $this->render('@Storefront/storefront/card.html.twig', ['section' => $section]);
    }
}",
    );
    index(
        twig.as_ref(),
        "/project/src/Storefront/Resources/views/storefront/card.html.twig",
        "{{ section.backgroundColor }}",
    );
    let key_provider =
        TwigIncludeParameterCompletionProvider::new(Some(twig.clone()), Some(php.clone()));
    let key_items = include_items(
        &key_provider,
        "{% include 'storefront/card.html.twig' with {sec",
    );
    assert_eq!(
        require_completion(&key_items, "section").detail,
        r"App\Section"
    );

    let member_provider = TwigCompletionProvider::new("/project", Some(twig), None, Some(php));
    let items = caret_items(
        &member_provider,
        PAGE,
        r"{# @var section \App\Section #}{% include 'storefront/card.html.twig' with {title: section.<caret>, count: 1} %}",
    );
    assert!(labels(&items).iter().any(|l| l == "backgroundColor"));
}
