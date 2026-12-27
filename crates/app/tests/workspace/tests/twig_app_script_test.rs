//! Script context is shared by Twig features in the production workspace.
use super::support::{TestClient, file_uri, workspace_server, write_file};
use serde_json::{Value, json};

#[test]
fn twig_app_script_types_follow_the_hook_and_live_twig_scope() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    let hook = file_uri(&write_file(
        root,
        "src/ProductHook.php",
        r"<?php namespace App;
        use Services\RepositoryFacadeHookFactory;
        abstract class PageHook {
            public static function getServiceIds(): array { return [RepositoryFacadeHookFactory::class]; }
        }
        class ProductHook extends PageHook {
            const HOOK_NAME = 'product-page-loaded';
            public function getPage(): ProductPage {}
            public function setResponse(string $response): void {}
            public function getItem(string $id): Product {}
        }
        class ProductPage {
            public function getProduct(): Product {}
            /** @return array<string,Product> */
            public function getProducts(): array {}
        }
        class Product { public function getName(): string {} }",
    ));
    write_file(
        root,
        "src/Factory.php",
        r"<?php namespace Services;
        use App\Repository;
        class RepositoryFacadeHookFactory extends HookServiceFactory {
            public function getName(): string {return 'repository';}
            public function factory(): Repository {}
        }
        class CartFacadeHookFactory extends HookServiceFactory {
            public function getName(): string {return 'cart';}
        }",
    );
    let repository = file_uri(&write_file(
        root,
        "src/Repository.php",
        r"<?php namespace App;
        class Repository { public function search(string $entity): Product {} }",
    ));
    let script = file_uri(&write_file(
        root,
        "custom/apps/Demo/Resources/scripts/product-page-loaded/main.twig",
        "",
    ));
    write_file(
        root,
        "custom/apps/Demo/Resources/scripts/include/helpers.twig",
        "{% sw_macro_function lookup() %}{% return services.repository.search('product') %}{% end_sw_macro_function %}",
    );
    let view = file_uri(&write_file(
        root,
        "custom/apps/Demo/Resources/views/product-page-loaded/main.twig",
        "",
    ));
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    client.open(&script, 1, "");
    client.open(&view, 1, "");
    let mut version = 1;
    let mut send = |uri: &str, method: &str, marked: &str| {
        let (left, right) = marked.split_once("<caret>").unwrap();
        version += 1;
        client.change(uri, version, &format!("{left}{right}"));
        client.call(method, json!({"textDocument":{"uri":uri},"position":{"line":0,"character":left.encode_utf16().count()}}))
    };
    let labels = |items: Value| -> Vec<String> {
        items
            .get("items")
            .unwrap_or(&items)
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|i| i["label"].as_str().map(str::to_owned))
            .collect()
    };
    for (text, label) in [
        ("{% fore<caret> %}", "foreach"),
        ("{% ret<caret> %}", "return"),
        (
            "{% foreach hook.page.products as key => item %}{% return it<caret> %}{% endforeach %}",
            "item",
        ),
        (
            "{% foreach hook.page.products as key => item %}{% return <caret> %}{% endforeach %}",
            "key",
        ),
        (
            "{% foreach items as item %}{% endfo<caret> %}",
            "endforeach",
        ),
        (
            "{% foreach items as item %}{% cont<caret> %}{% endforeach %}",
            "continue",
        ),
        (
            "{% foreach hook.page.products as key => item %}{% return item.<caret> %}{% endforeach %}",
            "name",
        ),
        (
            "{% macro get(page) %}{% return page.product %}{% endmacro %}{{ _self.get(hook.page).<caret> }}",
            "name",
        ),
        (
            "{% sw_macro_function get_wrapped(page) %}{% with {} %}{% return page.product %}{% endwith %}{% end_sw_macro_function %}{{ _self.get_wrapped(hook.page).<caret> }}",
            "name",
        ),
        (
            "{% sw_macro_function default_repo(item = services.repository.search('product')) %}{% return item %}{% end_sw_macro_function %}{{ _self.default_repo().<caret> }}",
            "name",
        ),
        (
            "{% sw_macro_function reassign(item) %}{% if cond %}{% set item = services.repository.search('product') %}{% endif %}{% return item %}{% end_sw_macro_function %}{{ _self.reassign(hook.page.product).<caret> }}",
            "name",
        ),
        (
            "{% from 'include/helpers.twig' import lookup as load %}{% set found = load() %}{{ found.<caret> }}",
            "name",
        ),
        ("{{ ho<caret> }}", "hook"),
        ("{% do ser<caret> %}", "services"),
        ("{% set page = hook.<caret> %}", "page"),
        ("{% do hook.<caret> %}", "setResponse"),
        ("{{ hook.<caret> }}", "getItem"),
        ("{{ hook.page.<caret> }}", "product"),
        (
            "{% set item = hook.page.product %}{{ item.<caret> }}",
            "name",
        ),
        ("{% do services.repository.<caret> %}", "search"),
        (
            "{% with {} only %}{{ services.<caret> }}{% endwith %}",
            "repository",
        ),
        (
            "{% set repo = services.repository %}{{ repo.search('product').<caret> }}",
            "name",
        ),
    ] {
        let result = labels(send(&script, "textDocument/completion", text));
        assert!(result.iter().any(|s| s == label), "{text}: {result:?}");
    }
    for text in [
        "{{ services.<caret> }}",
        r"{# @var services \Shopware\Core\Framework\Script\ServiceStubs #}{% do services.<caret> %}",
    ] {
        let result = labels(send(&script, "textDocument/completion", text));
        assert!(
            result.iter().any(|s| s == "repository"),
            "{text}: {result:?}"
        );
        assert!(!result.iter().any(|s| s == "cart"));
    }
    for (text, file, expected) in [
        (
            "{% foreach hook.page.products as item %}{% return item.na<caret>me %}{% endforeach %}",
            &hook,
            "getName",
        ),
        (
            "{% import 'include/helpers.twig' as lib %}{% do lib.lookup().getNa<caret>me() %}",
            &hook,
            "getName",
        ),
        ("😀{% set page = ho<caret>ok.page %}", &hook, "ProductHook"),
        ("{{ hook.pa<caret>ge }}", &hook, "getPage"),
        (
            "{% do services.repos<caret>itory.search('product') %}",
            &repository,
            "Repository",
        ),
        (
            "{% do services.repository.se<caret>arch('product') %}",
            &repository,
            "search",
        ),
    ] {
        let location = send(&script, "textDocument/definition", text);
        assert_eq!(location[0]["uri"], *file, "{text}: {location}");
        let hover = send(&script, "textDocument/hover", text);
        assert!(
            hover["contents"]["value"]
                .as_str()
                .is_some_and(|s| s.contains(expected)),
            "{text}: {hover}"
        );
    }
    let location = send(
        &script,
        "textDocument/definition",
        "😀{% foreach hook.page.products as item %}{% return it<caret>em %}{% endforeach %}",
    );
    assert_eq!(location[0]["uri"], script, "{location}");
    assert_eq!(
        location[0]["range"]["start"]["character"],
        "😀{% foreach hook.page.products as ".encode_utf16().count()
    );
    let hover = send(
        &script,
        "textDocument/hover",
        "{% import 'include/helpers.twig' as lib %}{% return lib.loo<caret>kup() %}",
    );
    assert!(
        hover["contents"]["value"]
            .as_str()
            .is_some_and(|s| s.contains(r"Returns `App\Product`")),
        "{hover}"
    );
    let normal = labels(send(&view, "textDocument/completion", "{% fore<caret> %}"));
    assert!(!normal.iter().any(|s| s == "foreach"));
    let bare_return = labels(send(
        &script,
        "textDocument/completion",
        "{% sw_macro_function maybe_get(page) %}{% with {} %}{% return %}{% endwith %}{% return page.product %}{% end_sw_macro_function %}{{ _self.maybe_get(hook.page).<caret> }}",
    ));
    assert!(!bare_return.iter().any(|s| s == "name"), "{bare_return:?}");
    let outside = labels(send(
        &script,
        "textDocument/completion",
        "{% foreach hook.page.products as key => item %}{% else %}{% return it<caret> %}{% endforeach %}",
    ));
    assert!(!outside.iter().any(|s| s == "item" || s == "key"));
    for (uri, text) in [
        (&script, "{% set hook = {test: 1} %}{{ hook.<caret> }}"),
        (&script, "{% with {} only %}{{ hook.<caret> }}{% endwith %}"),
        (
            &script,
            "{% macro demo(hook) %}{{ hook.<caret> }}{% endmacro %}",
        ),
        (
            &script,
            "{% for hook in items %}{{ hook.<caret> }}{% endfor %}",
        ),
        (&script, r"{# @var hook \App\Product #}{{ hook.<caret> }}"),
        (&view, "{{ hook.<caret> }}"),
    ] {
        let result = labels(send(uri, "textDocument/completion", text));
        assert!(!result.iter().any(|s| s == "page"), "{text}: {result:?}");
    }
    use swlsp_lsp_protocol::{
        SEMANTIC_MODIFIER_DEFAULT_LIBRARY as LIBRARY, SEMANTIC_MODIFIER_READONLY as READONLY,
        SEMANTIC_TOKEN_PARAMETER as PARAMETER, SEMANTIC_TOKEN_VARIABLE as VARIABLE,
    };
    client.change(&script, version + 1, "{{ hook }}{{ services }}");
    let tokens = client.call(
        "textDocument/semanticTokens/full",
        json!({"textDocument":{"uri":script}}),
    );
    assert_eq!(
        tokens["data"],
        json!([
            0,
            3,
            4,
            PARAMETER,
            0,
            0,
            10,
            8,
            VARIABLE,
            READONLY | LIBRARY
        ])
    );
    client.shutdown().unwrap();
}

#[test]
fn twig_app_script_includes_and_macros_are_private_to_the_app() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    let helpers = file_uri(&write_file(
        root,
        "custom/apps/Demo/Resources/scripts/include/lib/helpers.twig",
        "{% sw_macro_function title(item) %}{{ item.title }}{% end_sw_macro_function %}",
    ));
    write_file(
        root,
        "custom/apps/Other/Resources/scripts/include/lib/helpers.twig",
        "{% macro title(item) %}{{ item.name }}{% endmacro %}{% macro foreign() %}{% endmacro %}",
    );
    write_file(
        root,
        "custom/apps/Other/Resources/scripts/include/foreign.twig",
        "",
    );
    write_file(
        root,
        "templates/include/lib/helpers.twig",
        "{% macro template() %}{% endmacro %}",
    );
    let text =
        "{% import 'include/lib/helpers.twig' as helpers %}\n{% do helpers.title(hook.page) %}";
    let script = file_uri(&write_file(
        root,
        "custom/apps/Demo/Resources/scripts/product-page-loaded/main.twig",
        text,
    ));
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    client.open(&script, 1, text);
    let query = |method: &str, line: u32, character: u32| {
        client.call(
            method,
            json!({"textDocument":{"uri":script},"position":{"line":line,"character":character}}),
        )
    };
    for (line, character) in [(0, 23), (1, 16)] {
        let result = query("textDocument/definition", line, character);
        assert_eq!(result.as_array().unwrap().len(), 1, "{result}");
        assert_eq!(result[0]["uri"], helpers, "{result}");
    }
    let labels = |line, character| {
        let result = query("textDocument/completion", line, character);
        result["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["label"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let files = labels(0, 23);
    assert_eq!(files, ["include/lib/helpers.twig"]);
    let macros = labels(1, 15);
    assert!(macros.iter().any(|m| m == "title"), "{macros:?}");
    assert!(!macros.iter().any(|m| m == "foreign" || m == "template"));
    let diagnostics = || {
        let result = client.call(
            "textDocument/diagnostic",
            json!({"textDocument":{"uri":script}}),
        );
        result["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|d| d["code"].as_str())
            .filter(|c| matches!(*c, "twig.template.missing" | "twig.macro.missing"))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert!(diagnostics().is_empty());
    client.change(
        &script,
        2,
        &text.replace("helpers.title", "helpers.foreign"),
    );
    assert_eq!(diagnostics(), ["twig.macro.missing"]);
    client.change(&script, 3, "{% import 'include/foreign.twig' as other %}");
    assert_eq!(diagnostics(), ["twig.template.missing"]);
    client.shutdown().unwrap();
}

#[test]
fn twig_app_script_context_respects_the_domain_toggle() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    write_file(
        root,
        "src/CartHook.php",
        "<?php class CartHook { const HOOK_NAME = 'cart'; }",
    );
    let script = file_uri(&write_file(
        root,
        "custom/apps/Demo/Resources/scripts/cart/main.twig",
        "",
    ));
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(
        root,
        json!({"configuration":{"domains":{"shopware.appScripts":false}}}),
    );
    client.wait_notification("shopware/indexingCompleted");
    client.open(&script, 1, "{{ hook }}");
    let result = client.call(
        "textDocument/definition",
        json!({"textDocument":{"uri":script},"position":{"line":0,"character":4}}),
    );
    assert!(
        result.is_null() || result.as_array().is_some_and(Vec::is_empty),
        "{result}"
    );
    client.shutdown().unwrap();
}

mod endpoints;
mod extensions;
mod render;
mod render_parameters;
pub(super) mod repository;
mod resources;
pub(super) mod writer;

fn completion_item<'a>(result: &'a Value, name: &str) -> Option<&'a Value> {
    result
        .get("items")
        .unwrap_or(result)
        .as_array()?
        .iter()
        .find(|item| item["label"] == name)
}

fn has_label(result: &Value, name: &str) -> bool {
    completion_item(result, name).is_some()
}

fn suggestion<'a>(result: &'a Value, name: &str) -> &'a Value {
    completion_item(result, name).unwrap_or_else(|| panic!("missing {name} in {result}"))
}

fn live_requests<'a>(
    client: &'a TestClient,
    script: &'a str,
) -> impl FnMut(&str, &str) -> Value + 'a {
    client.open(script, 1, "");
    let mut version = 1;
    move |method, marked| {
        let (left, right) = marked.split_once("<caret>").unwrap();
        version += 1;
        client.change(script, version, &format!("{left}{right}"));
        let last = left.rsplit('\n').next().unwrap();
        client.call(method, json!({
            "textDocument":{"uri":script},
            "position":{"line":left.matches('\n').count(),"character":last.encode_utf16().count()}
        }))
    }
}
