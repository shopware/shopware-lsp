use super::*;
use std::sync::Arc;
use swlsp_lsp::{
    CancellationToken, Cancelled, Context, SemanticToken, SemanticTokensProvider,
    SemanticTokensRequest, TextDocument,
};
use swlsp_lsp_protocol as protocol;
use swlsp_lsp_protocol::{
    SEMANTIC_MODIFIER_ABSTRACT as ABSTRACT, SEMANTIC_MODIFIER_DECLARATION as DECL,
    SEMANTIC_MODIFIER_DEFAULT_LIBRARY as DEFAULT_LIB, SEMANTIC_MODIFIER_DEPRECATED as DEPRECATED,
    SEMANTIC_MODIFIER_MODIFICATION as MOD, SEMANTIC_MODIFIER_PHP_MEMBER as PHP,
    SEMANTIC_MODIFIER_READONLY as READONLY, SEMANTIC_MODIFIER_STATIC as STATIC,
    SEMANTIC_TOKEN_CLASS as CLASS, SEMANTIC_TOKEN_ENUM as ENUM,
    SEMANTIC_TOKEN_ENUM_MEMBER as ENUM_MEMBER, SEMANTIC_TOKEN_FUNCTION as FUNCTION,
    SEMANTIC_TOKEN_INTERFACE as INTERFACE, SEMANTIC_TOKEN_KEYWORD as KEYWORD,
    SEMANTIC_TOKEN_METHOD as METHOD, SEMANTIC_TOKEN_NAMESPACE as NAMESPACE,
    SEMANTIC_TOKEN_PARAMETER as PARAMETER, SEMANTIC_TOKEN_PROPERTY as PROPERTY,
    SEMANTIC_TOKEN_TYPE as TYPE, SEMANTIC_TOKEN_VARIABLE as VARIABLE,
};
use swlsp_php::PhpIndex;
use swlsp_store::{Indexer, ParsedFile, Store};
use swlsp_twig::TwigIndexer;
use swlsp_twigcomponent as twigcomponent;

fn request(uri: &str, source: &str, version: i32) -> SemanticTokensRequest {
    SemanticTokensRequest {
        params: protocol::SemanticTokensParams {
            text_document: protocol::TextDocumentIdentifier {
                uri: uri.to_owned(),
            },
            ..Default::default()
        },
        document: Arc::new(TextDocument::new(uri, source, version)),
    }
}

fn tokens(
    provider: &dyn SemanticTokensProvider,
    uri: &str,
    source: &str,
    version: i32,
) -> Vec<SemanticToken> {
    provider
        .get_semantic_tokens(&Context::background(), &request(uri, source, version))
        .expect("semantic tokens")
}

fn text<'a>(source: &'a str, token: &SemanticToken) -> &'a str {
    &source[token.range]
}

fn assert_tokens(source: &str, actual: &[SemanticToken], expected: &[(&str, u32)]) {
    let actual: Vec<(&str, u32)> = actual
        .iter()
        .map(|token| (text(source, token), token.token_type))
        .collect();
    assert_eq!(actual, expected);
}

fn assert_tokens_with_modifiers(
    source: &str,
    actual: &[SemanticToken],
    expected: &[(&str, u32, u32)],
) {
    let actual: Vec<(&str, u32, u32)> = actual
        .iter()
        .map(|token| (text(source, token), token.token_type, token.modifiers))
        .collect();
    assert_eq!(actual, expected);
}

fn index_file(indexer: &dyn Indexer, path: &str, source: &str) {
    let parsed = ParsedFile::from_source(path, source.to_owned());
    indexer.index(&parsed).expect("index file");
}

// --- Twig UX Toolkit --------------------------------------------------------

#[test]
fn twig_ux_toolkit_semantic_tokens() {
    let source = r#"{# Regular comment #}
{# @var other \App\Entity\Other #}
{#
 @prop items App\Entity\Item[] List of items
 @prop value string|int|null The value
 @block content The item content
#}
{{ '@prop ignored string Not a comment' }}
{# @prop incomplete string #}
"#;
    let actual = tokens(
        &TwigUxToolkitProvider::new(),
        "file:///templates/components/Card.html.twig",
        source,
        1,
    );
    assert_tokens(
        source,
        &actual,
        &[
            ("@var", KEYWORD),
            ("other", VARIABLE),
            (r"\App\Entity\Other", TYPE),
            ("@prop", KEYWORD),
            ("items", PROPERTY),
            (r"App\Entity\Item[]", TYPE),
            ("@prop", KEYWORD),
            ("value", PROPERTY),
            ("string|int|null", TYPE),
            ("@block", KEYWORD),
            ("content", PROPERTY),
        ],
    );
}

#[test]
fn twig_var_semantic_tokens_support_both_orders_and_multiple_declarations() {
    let source = r#"{#
 @var items \App\Entity\User[]|\App\Entity\Admin[]
 @var \App\Entity\Category $category
 @var ShortName ambiguous
#}
{{ '@var ignored \App\Ignored' }}"#;
    let actual = tokens(
        &TwigUxToolkitProvider::new(),
        "file:///templates/catalog.html.twig",
        source,
        1,
    );
    assert_tokens(
        source,
        &actual,
        &[
            ("@var", KEYWORD),
            ("items", VARIABLE),
            (r"\App\Entity\User[]|\App\Entity\Admin[]", TYPE),
            ("@var", KEYWORD),
            (r"\App\Entity\Category", TYPE),
            ("$category", VARIABLE),
            ("@var", KEYWORD),
            ("ShortName", VARIABLE),
            ("ambiguous", TYPE),
        ],
    );
}

#[test]
fn twig_ux_toolkit_semantic_tokens_ignore_other_documents() {
    let actual = tokens(
        &TwigUxToolkitProvider::new(),
        "file:///templates/component.php",
        "<?php // @prop value string Description",
        1,
    );
    assert!(actual.is_empty());
}

// --- Twig Symbols -----------------------------------------------------------

#[test]
fn twig_symbols_classify_blocks_variables_loops_and_scopes() {
    let source = r#"{% use 'blocks.html.twig' with sidebar as base_sidebar, header %}
{% block content %}
    {% set title = title|default('Shop') %}
    {% set title = 'Updated' %}
    {% for key, item in items %}
        {{ loop.first ? key : item }}
        {{ loop.custom }}
    {% else %}
        {{ loop }}
    {% endfor %}
    {% with { scoped: title } only %}
        {{ scoped }}
        {{ app }}
    {% endwith %}
{% endblock content %}
{% block short_title page.title %}
"#;
    let provider = TwigSymbolProvider::new(None, None, None);
    let actual = tokens(&provider, "file:///templates/page.html.twig", source, 1);
    assert_tokens_with_modifiers(
        source,
        &actual,
        &[
            ("sidebar", METHOD, 0),
            ("base_sidebar", METHOD, DECL),
            ("header", METHOD, 0),
            ("content", METHOD, DECL),
            ("title", VARIABLE, DECL),
            ("title", VARIABLE, 0),
            ("default", FUNCTION, DEFAULT_LIB),
            ("title", VARIABLE, MOD),
            ("key", VARIABLE, DECL),
            ("item", VARIABLE, DECL),
            ("items", VARIABLE, 0),
            ("loop", VARIABLE, READONLY | DEFAULT_LIB),
            ("first", PROPERTY, READONLY | DEFAULT_LIB),
            ("key", VARIABLE, 0),
            ("item", VARIABLE, 0),
            ("loop", VARIABLE, READONLY | DEFAULT_LIB),
            ("custom", PROPERTY, 0),
            ("loop", VARIABLE, 0),
            ("scoped", PROPERTY, 0),
            ("title", VARIABLE, 0),
            ("scoped", VARIABLE, 0),
            ("app", VARIABLE, READONLY | DEFAULT_LIB),
            ("content", METHOD, 0),
            ("short_title", METHOD, DECL),
            ("page", VARIABLE, 0),
            ("title", PROPERTY, 0),
        ],
    );
}

#[test]
fn twig_symbols_classify_foreach_targets_and_return_reads() {
    let source = "{% foreach rows as key => item %}{% return item[key] %}{% endforeach %}";
    let provider = TwigSymbolProvider::new(None, None, None);
    let actual = tokens(
        &provider,
        "file:///Demo/Resources/scripts/cart/main.twig",
        source,
        1,
    );
    assert_tokens_with_modifiers(
        source,
        &actual,
        &[
            ("rows", VARIABLE, 0),
            ("key", VARIABLE, DECL),
            ("item", VARIABLE, DECL),
            ("item", VARIABLE, 0),
            ("key", VARIABLE, 0),
        ],
    );
}

#[test]
fn twig_symbols_classify_macros_imports_arrows_and_named_arguments() {
    let source = r#"{% import 'forms.html.twig' as forms %}
{% from 'macros.html.twig' import button, badge as pill %}
{% macro input(name, value = default_value) %}
    {% set value = value|trim %}
    {{ name ~ value ~ varargs|length }}
{% endmacro input %}
{{ forms.input(name: 'email', value: '') }}
{{ _self.input('x') }}
{{ button('ok') }}
{{ pill('new') }}
{{ items|filter((entry, idx) => entry.active and idx > 0)|map(v => v.id) }}
"#;
    let provider = TwigSymbolProvider::new(None, None, None);
    let actual = tokens(&provider, "file:///templates/forms.html.twig", source, 1);
    assert_tokens_with_modifiers(
        source,
        &actual,
        &[
            ("forms", NAMESPACE, DECL),
            ("button", FUNCTION, DECL),
            ("badge", FUNCTION, 0),
            ("pill", FUNCTION, DECL),
            ("input", FUNCTION, DECL),
            ("name", PARAMETER, DECL),
            ("value", PARAMETER, DECL),
            ("default_value", VARIABLE, 0),
            ("value", PARAMETER, MOD),
            ("value", PARAMETER, 0),
            ("trim", FUNCTION, DEFAULT_LIB),
            ("name", PARAMETER, 0),
            ("value", PARAMETER, 0),
            ("varargs", PARAMETER, READONLY | DEFAULT_LIB),
            ("length", FUNCTION, DEFAULT_LIB),
            ("input", FUNCTION, 0),
            ("forms", NAMESPACE, 0),
            ("input", FUNCTION, 0),
            ("name", PARAMETER, 0),
            ("value", PARAMETER, 0),
            ("_self", VARIABLE, READONLY | DEFAULT_LIB),
            ("input", FUNCTION, 0),
            ("button", FUNCTION, 0),
            ("pill", FUNCTION, 0),
            ("items", VARIABLE, 0),
            ("filter", FUNCTION, DEFAULT_LIB),
            ("entry", PARAMETER, DECL),
            ("idx", PARAMETER, DECL),
            ("entry", PARAMETER, 0),
            ("active", PROPERTY, 0),
            ("idx", PARAMETER, 0),
            ("map", FUNCTION, DEFAULT_LIB),
            ("v", PARAMETER, DECL),
            ("v", PARAMETER, 0),
            ("id", PROPERTY, 0),
        ],
    );
}

#[test]
fn twig_symbols_classify_functions_filters_apply_tests_hashes_and_interpolation() {
    let source = r#"{% apply escape('html')|upper %}
    {{ range(1, 5)|join(', ') }}
    {{ custom_fn(flag: true) }}
    {% if value is defined and value is not same as(null) and value is divisible by(2) and value is null %}
        {% set obj = { key: "Hello #{name}", 'quoted': 1, (dyn): value, shorthand } %}
    {% endif %}
{% endapply %}
{% verbatim %}{{ ignored_var }}{% endverbatim %}
{# @var comment_only \App\Entity\Item #}
"#;
    let provider = TwigSymbolProvider::new(None, None, None);
    let actual = tokens(&provider, "file:///templates/expr.html.twig", source, 1);
    assert_tokens_with_modifiers(
        source,
        &actual,
        &[
            ("escape", FUNCTION, DEFAULT_LIB),
            ("upper", FUNCTION, DEFAULT_LIB),
            ("range", FUNCTION, DEFAULT_LIB),
            ("join", FUNCTION, DEFAULT_LIB),
            ("custom_fn", FUNCTION, 0),
            ("flag", PARAMETER, 0),
            ("value", VARIABLE, 0),
            ("defined", FUNCTION, DEFAULT_LIB),
            ("value", VARIABLE, 0),
            ("same as", FUNCTION, DEFAULT_LIB),
            ("value", VARIABLE, 0),
            ("divisible by", FUNCTION, DEFAULT_LIB),
            ("value", VARIABLE, 0),
            ("obj", VARIABLE, DECL),
            ("key", PROPERTY, 0),
            ("name", VARIABLE, 0),
            ("dyn", VARIABLE, 0),
            ("value", VARIABLE, 0),
            ("shorthand", VARIABLE, 0),
        ],
    );
}

#[test]
fn twig_symbols_resolve_php_members_types_tag_and_extension_deprecations() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("indexes.db")).unwrap();
    let php = PhpIndex::open(dir.path(), Some(&store)).unwrap();
    let twig = Arc::new(TwigIndexer::new(dir.path(), Some(&store)).unwrap());
    twig.set_dependencies(Some(php.clone()), None);

    let php_source = r#"<?php
namespace App\Domain {
    enum Status: string {
        case Active = 'active';
    }
    interface Priced {}
    abstract class AbstractProduct {}
    class Product {
        public readonly string $sku;
        /** @deprecated */
        public string $legacyCode;
        public const TAX_RATE = 19;
        public function getName(): string { return ''; }
        /** @deprecated */
        public function getOldTitle(): string { return ''; }
        public function first(): Product { return $this; }
        public function calculate(int $qty): int { return $qty; }
    }
}
namespace App\Twig {
    use Twig\Extension\AbstractExtension;
    use Twig\TwigFilter;
    use Twig\TwigFunction;
    use Twig\TwigTest;

    class AppExtension extends AbstractExtension {
        public function getFunctions(): array {
            return [
                new TwigFunction('legacy_fn', [$this, 'fn'], ['deprecated' => '1.0']),
                new TwigFunction('active_fn', [$this, 'fn']),
            ];
        }
        public function getFilters(): array {
            return [
                new TwigFilter('legacy_filter', [$this, 'fn'], ['deprecated' => '1.0']),
            ];
        }
        public function getTests(): array {
            return [
                new TwigTest('legacy_test', [$this, 'fn'], ['deprecated' => '1.0']),
            ];
        }
        public function fn(): string { return ''; }
    }
}"#;
    index_file(&php, "/project/src/Domain.php", php_source);
    index_file(twig.as_ref(), "/project/src/Domain.php", php_source);

    let source = r#"{% types {
    product: 'App\\Domain\\Product',
    status: 'App\\Domain\\Status',
    priced: 'App\\Domain\\Priced',
    base: 'App\\Domain\\AbstractProduct'
} %}
{{ product.sku }}
{{ product.legacyCode }}
{{ product.TAX_RATE }}
{{ product.name }}
{{ product.oldTitle }}
{{ product.first }}
{{ product.calculate(2) }}
{{ status.Active }}
{{ legacy_fn()|legacy_filter }}
{{ active_fn() }}
{% if product is legacy_test %}{% endif %}
"#;
    let provider = TwigSymbolProvider::new(Some(twig), Some(php), None);
    let actual = tokens(
        &provider,
        "file:///project/templates/product.html.twig",
        source,
        1,
    );
    assert_tokens_with_modifiers(
        source,
        &actual,
        &[
            ("product", VARIABLE, DECL),
            ("App", NAMESPACE, 0),
            ("Domain", NAMESPACE, 0),
            ("Product", CLASS, 0),
            ("status", VARIABLE, DECL),
            ("App", NAMESPACE, 0),
            ("Domain", NAMESPACE, 0),
            ("Status", ENUM, 0),
            ("priced", VARIABLE, DECL),
            ("App", NAMESPACE, 0),
            ("Domain", NAMESPACE, 0),
            ("Priced", INTERFACE, 0),
            ("base", VARIABLE, DECL),
            ("App", NAMESPACE, 0),
            ("Domain", NAMESPACE, 0),
            ("AbstractProduct", CLASS, ABSTRACT),
            ("product", VARIABLE, 0),
            ("sku", PROPERTY, PHP | READONLY),
            ("product", VARIABLE, 0),
            ("legacyCode", PROPERTY, PHP | DEPRECATED),
            ("product", VARIABLE, 0),
            ("TAX_RATE", PROPERTY, PHP | READONLY | STATIC),
            ("product", VARIABLE, 0),
            ("name", PROPERTY, PHP),
            ("product", VARIABLE, 0),
            ("oldTitle", PROPERTY, PHP | DEPRECATED),
            ("product", VARIABLE, 0),
            ("first", METHOD, PHP),
            ("product", VARIABLE, 0),
            ("calculate", METHOD, PHP),
            ("status", VARIABLE, 0),
            ("Active", ENUM_MEMBER, PHP | READONLY | STATIC),
            ("legacy_fn", FUNCTION, DEPRECATED),
            ("legacy_filter", FUNCTION, DEPRECATED),
            ("active_fn", FUNCTION, 0),
            ("product", VARIABLE, 0),
            ("legacy_test", FUNCTION, DEPRECATED),
        ],
    );
    store.close().unwrap();
}

#[test]
fn twig_symbols_classify_twig_components_props_and_deprecations() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("indexes.db")).unwrap();
    let php = PhpIndex::open(dir.path(), Some(&store)).unwrap();
    let twig = Arc::new(TwigIndexer::new(dir.path(), Some(&store)).unwrap());
    let components = Arc::new(twigcomponent::Index::new(dir.path(), Some(&store)).unwrap());
    twig.set_dependencies(Some(php.clone()), None);
    crate::set_component_test_deps(&components, Some(php.clone()), None, Some(twig.clone()));

    let alert_php = r#"<?php
namespace App\Twig\Components;
use Symfony\UX\TwigComponent\Attribute\AsTwigComponent;
/** @deprecated */
#[AsTwigComponent('Ui:Alert')]
class Alert {
    public string $variant = 'info';
}
"#;
    index_file(&php, "/project/src/Twig/Components/Alert.php", alert_php);
    index_file(
        components.as_ref(),
        "/project/src/Twig/Components/Alert.php",
        alert_php,
    );

    let source = r#"{% props heading, level = 2 %}
<twig:Ui:Alert variant="warning" :closable="flag" class="box">
    <twig:block name="content">{{ heading }}</twig:block>
</twig:Ui:Alert>
{% component Alert with { variant: 'info' } %}{% endcomponent %}
"#;
    let provider = TwigSymbolProvider::new(Some(twig), Some(php), Some(components));
    let actual = tokens(
        &provider,
        "file:///project/templates/components/Card.html.twig",
        source,
        1,
    );
    assert_tokens_with_modifiers(
        source,
        &actual,
        &[
            ("heading", PROPERTY, DECL),
            ("level", PROPERTY, DECL),
            ("Ui", NAMESPACE, 0),
            ("Alert", CLASS, DEPRECATED),
            ("variant", PROPERTY, 0),
            ("closable", PROPERTY, 0),
            ("block", KEYWORD, 0),
            ("heading", VARIABLE, 0),
            ("block", KEYWORD, 0),
            ("Ui", NAMESPACE, 0),
            ("Alert", CLASS, DEPRECATED),
            ("Alert", CLASS, 0),
            ("variant", PROPERTY, 0),
        ],
    );
    store.close().unwrap();
}

#[test]
fn twig_symbols_skip_administration_templates_and_other_languages() {
    let provider = TwigSymbolProvider::new(None, None, None);
    assert!(
        tokens(
            &provider,
            "file:///project/src/Administration/Resources/app/administration/src/module/sw-product/page/sw-product-detail/sw-product-detail.html.twig",
            "{% block sw_product_detail %}{{ productTitle }}{% endblock %}",
            1,
        )
        .is_empty()
    );
    assert!(
        tokens(
            &provider,
            "file:///project/src/Controller.php",
            "<?php echo 1;",
            1,
        )
        .is_empty()
    );
}

#[test]
fn twig_symbols_handle_shopware_tags_captures_and_embed_scopes() {
    let source = r#"{% sw_extends '@Storefront/storefront/base.html.twig' %}
{% set a, b = x, y %}
{% set captured %}
    {{ outer }}
{% endset %}
{{ captured }}
{% sw_include '@Storefront/partial.html.twig' with { title: a, count: b } %}
{% sw_icon iconName style { size: 'sm' } %}
{% sw_thumbnails 'thumb' with { media: cover } %}
{% embed 'card.html.twig' with { heading: title } only %}
    {% block header %}{{ heading }}{% endblock %}
{% endembed %}
{% if val is same as expected %}{% endif %}
"#;
    let provider = TwigSymbolProvider::new(None, None, None);
    let actual = tokens(&provider, "file:///templates/shopware.html.twig", source, 1);
    assert_tokens_with_modifiers(
        source,
        &actual,
        &[
            ("a", VARIABLE, DECL),
            ("b", VARIABLE, DECL),
            ("x", VARIABLE, 0),
            ("y", VARIABLE, 0),
            ("captured", VARIABLE, DECL),
            ("outer", VARIABLE, 0),
            ("captured", VARIABLE, 0),
            ("title", PARAMETER, 0),
            ("a", VARIABLE, 0),
            ("count", PARAMETER, 0),
            ("b", VARIABLE, 0),
            ("iconName", VARIABLE, 0),
            ("size", PROPERTY, 0),
            ("media", PROPERTY, 0),
            ("cover", VARIABLE, 0),
            ("heading", PARAMETER, 0),
            ("title", VARIABLE, 0),
            ("header", METHOD, DECL),
            ("heading", VARIABLE, 0),
            ("val", VARIABLE, 0),
            ("same as", FUNCTION, DEFAULT_LIB),
            ("expected", VARIABLE, 0),
        ],
    );
}

#[test]
fn twig_symbols_tolerate_incomplete_input_and_honor_cancellation() {
    let provider = TwigSymbolProvider::new(None, None, None);
    let incomplete = "{% block %}{% set x = product. %}{{ foo| }}{{ a is }}<twig:<twig:Ui:Alert";
    let actual = tokens(
        &provider,
        "file:///templates/incomplete.html.twig",
        incomplete,
        1,
    );
    assert_tokens_with_modifiers(
        incomplete,
        &actual,
        &[
            ("x", VARIABLE, DECL),
            ("product", VARIABLE, 0),
            ("foo", VARIABLE, 0),
            ("a", VARIABLE, 0),
            ("Ui", NAMESPACE, 0),
            ("Alert", CLASS, 0),
        ],
    );

    let cancel = CancellationToken::new();
    cancel.cancel();
    let error = provider
        .get_semantic_tokens(
            &Context::with_token(cancel),
            &request("file:///templates/page.html.twig", "{{ title }}", 1),
        )
        .unwrap_err();
    assert!(error.is::<Cancelled>(), "{error}");
}

#[test]
fn twig_parameters_and_php_members_follow_partial_callers_and_scopes() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("indexes.db")).unwrap();
    let php = PhpIndex::open(dir.path(), Some(&store)).unwrap();
    let twig = Arc::new(TwigIndexer::new(dir.path(), Some(&store)).unwrap());
    twig.set_dependencies(Some(php.clone()), None);
    index_file(
        &php,
        "/project/src/Model.php",
        r"<?php
        namespace Demo;
        class Product {
            /** @deprecated */
            public function getTitle(): string {}
            public readonly string $sku;
        }",
    );
    let templates = dir.path().join("templates");
    std::fs::create_dir_all(&templates).unwrap();
    let source = r#"{{ item.title }} {{ item.sku }} {{ item.SKU }}
{% with {} only %}{{ item.title }}{% endwith %}
{% set item = {title: 'local'} %}{{ item.title }}"#;
    for (name, text) in [
        (
            "known.html.twig",
            r"{# @var product \Demo\Product #}{% include 'card.html.twig' with { item: product } only %}",
        ),
        (
            "unknown.html.twig",
            "{% include 'card.html.twig' with { item: dynamic } only %}",
        ),
        ("card.html.twig", source),
    ] {
        let file = templates.join(name);
        std::fs::write(&file, text).unwrap();
        index_file(twig.as_ref(), file.to_str().unwrap(), text);
    }
    let provider = TwigSymbolProvider::new(Some(twig.clone()), Some(php), None);
    let uri = swlsp_uriutil::file_uri(templates.join("card.html.twig").to_str().unwrap());
    let actual = tokens(&provider, &uri, source, 1);
    assert_tokens_with_modifiers(
        source,
        &actual,
        &[
            ("item", PARAMETER, 0),
            ("title", PROPERTY, PHP | DEPRECATED),
            ("item", PARAMETER, 0),
            ("sku", PROPERTY, PHP | READONLY),
            ("item", PARAMETER, 0),
            ("SKU", PROPERTY, 0),
            ("item", VARIABLE, 0),
            ("title", PROPERTY, 0),
            ("item", VARIABLE, DECL),
            ("title", PROPERTY, 0),
            ("item", VARIABLE, 0),
            ("title", PROPERTY, 0),
        ],
    );
    let caller = templates.join("known.html.twig");
    twig.set_open_template(
        caller.to_str().unwrap(),
        Some(&swlsp_parser_twig::parse("").tree),
    );
    let changed = tokens(&provider, &uri, source, 1);
    assert!(changed.iter().all(|token| token.modifiers & PHP == 0));
    assert_eq!(changed[0].token_type, VARIABLE);
    twig.set_open_template(caller.to_str().unwrap(), None);
    assert_eq!(tokens(&provider, &uri, source, 1), actual);
    store.close().unwrap();
}

#[test]
fn twig_dynamic_include_arguments_still_highlight_as_parameters() {
    let source =
        "{% sw_include 'element-' ~ kind ~ '.html.twig' with {options: {title: caption}} %}";
    let provider = TwigSymbolProvider::new(None, None, None);
    let actual = tokens(&provider, "file:///templates/base.html.twig", source, 1);
    assert_tokens(
        source,
        &actual,
        &[
            ("kind", VARIABLE),
            ("options", PARAMETER),
            ("title", PROPERTY),
            ("caption", VARIABLE),
        ],
    );
}

#[test]
fn twig_include_arguments_keep_nested_hashes_as_properties() {
    let source = "{{ include('card.html.twig', {details: {name: title}, other}) }}";
    let provider = TwigSymbolProvider::new(None, None, None);
    let actual = tokens(&provider, "file:///templates/base.html.twig", source, 1);
    assert_tokens(
        source,
        &actual,
        &[
            ("include", FUNCTION),
            ("details", PARAMETER),
            ("name", PROPERTY),
            ("title", VARIABLE),
            ("other", VARIABLE),
        ],
    );
}
