//! Storefront endpoint scripts use the route catalog and the hook registered by the app.
use super::{
    TestClient, file_uri, has_label, json, live_requests, suggestion, workspace_server, write_file,
};

const REDIRECT: &str = "tests/fixtures/Apps/Demo/Resources/scripts/storefront-demo/script.twig";
const CALL: &str = "{% set response = services.response.redirect('frontend.detail.page', { 'productId': productId }) %}";

#[test]
fn script_redirect_uses_routes_and_parameters_across_providers() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"},"autoload-dev":{"psr-4":{"Demo\\Tests\\":"tests/"}}}"#,
    );
    let controller = file_uri(&write_file(
        root,
        "src/Controller.php",
        r"<?php
namespace Demo;
use Symfony\Component\Routing\Attribute\Route;
class ProductController {
    public const DETAIL = 'frontend.detail.page';
    #[Route(path: '/detail/{productId}', name: self::DETAIL)]
    public function detail(string $productId) {}
}",
    ));
    let script = file_uri(&write_file(root, REDIRECT, CALL));
    let view = file_uri(&write_file(root, "templates/demo.html.twig", CALL));
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let mut send = live_requests(&client, &script);
    for marked in [
        "{% set response = services.response.redirect('frontend.de<caret>', {}) %}",
        "{% set response = services.response.redirect('<caret>', {}) %}",
        "{% do services.response.redirect(parameters: {}, route: 'fr<caret>') %}",
    ] {
        let items = send("textDocument/completion", marked);
        let route = suggestion(&items, "frontend.detail.page");
        assert!(route["detail"].as_str().unwrap().contains("productId"));
        let start = marked.find('\'').unwrap() + 1;
        assert_eq!(
            route["textEdit"]["range"]["start"]["character"], start,
            "{route}"
        );
        assert_eq!(
            route["textEdit"]["range"]["end"]["character"],
            marked.find("<caret>").unwrap(),
            "{route}"
        );
    }
    let name = CALL.replace("detail", "det<caret>ail");
    let hover = send("textDocument/hover", &name);
    assert!(hover.to_string().contains("/detail/{productId}"), "{hover}");
    for marked in [&name, &CALL.replace("'productId'", "'produ<caret>ctId'")] {
        let result = send("textDocument/definition", marked);
        assert_eq!(result[0]["uri"], controller, "{result}");
    }
    for marked in [
        CALL.replace("'productId'", "'prod<caret>'"),
        CALL.replace("'productId'", "prod<caret>"),
        "{% do services.response.redirect(parameters: {prod<caret>: id}, route: 'frontend.detail.page') %}".to_owned(),
    ] {
        let items = send("textDocument/completion", &marked);
        assert!(has_label(&items, "productId"), "{marked}: {items}");
    }
    client.change(&script, 29, CALL);
    let references = client.call(
        "textDocument/references",
        json!({
            "textDocument":{"uri":script}, "position":{"line":0,"character":CALL.find("detail").unwrap()},
            "context":{"includeDeclaration":false}
        }),
    );
    assert!(
        references
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["uri"] == script),
        "{references}"
    );
    assert!(
        !references
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["uri"] == view),
        "{references}"
    );
    let typo = CALL.replace("frontend.detail.page", "frontend.detail.pagx");
    client.change(&script, 30, &typo);
    let report = client.call(
        "textDocument/diagnostic",
        json!({"textDocument":{"uri":script}}),
    );
    let problem = report["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["code"] == "symfony.route.missing")
        .unwrap_or_else(|| panic!("{report}"));
    let start = typo.find("frontend").unwrap();
    assert_eq!(problem["range"]["start"]["character"], start);
    assert_eq!(
        problem["range"]["end"]["character"],
        start + "frontend.detail.pagx".len()
    );
    for (n, text) in [
        CALL,
        "{% do services.response.redirect('missing.' ~ name, {}) %}",
        "{% do services.response.redirect(route, {'productId':'missing'}) %}",
        "{% do services.response.redirect(route, 'missing') %}",
        "{% set services = other %}{% do services.response.redirect('missing', {}) %}",
        "{% do other.response.redirect('missing', {}) %}",
        "{% do path.response.redirect('missing', {}) %}",
        "{% do services.response.redirect(\"missing.#{page}\", {}) %}",
        "{% do services.other.redirect('missing', {}) %}",
    ]
    .into_iter()
    .enumerate()
    {
        client.change(&script, 31 + n as i32, text);
        let report = client.call(
            "textDocument/diagnostic",
            json!({"textDocument":{"uri":script}}),
        );
        assert!(
            !report.to_string().contains("symfony.route.missing"),
            "{text}: {report}"
        );
    }
    drop(send);
    client.shutdown().unwrap();
}

#[test]
fn script_registration_supplies_a_different_pagelet_hook() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"},"autoload-dev":{"psr-4":{"Demo\\Tests\\":"tests/"}}}"#,
    );
    write_file(
        root,
        "tests/ControllerTest.php",
        r"<?php
    $repository->create([[
        'path' => __DIR__ . '/fixtures/Apps/Demo',
        'scripts' => [['name' => 'country-loaded/loaded.script.twig', 'hook' => 'country-state-data-pagelet-loaded']],
    ]]);",
    );
    let debug = file_uri(&write_file(
        root,
        "src/Debug.php",
        r"<?php
    namespace Shopware\Core\Framework\Script\Debugging;
    class Debug { public function dump(mixed $value): void {} }",
    ));
    let hook = file_uri(&write_file(
        root,
        "src/CountryHook.php",
        r"<?php
    class CountryHook extends PageLoadedHook {
        public const HOOK_NAME = 'country-state-data-pagelet-loaded';
        public function getPage(): CountryPagelet {}
    }
    class CountryPagelet { public function getStates(): CountryStateCollection {} }
    class CountryStateCollection { public function count(): int {} }",
    ));
    let script = file_uri(&write_file(
        root,
        "tests/fixtures/Apps/Demo/Resources/scripts/country-loaded/loaded.script.twig",
        "",
    ));
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let mut send = live_requests(&client, &script);
    for (chain, label) in [
        ("hook", "page"),
        ("hook", "getPage"),
        ("hook.getPage", "getStates"),
        ("hook.getPage", "states"),
        ("hook.getPage.getStates", "count"),
    ] {
        let items = send(
            "textDocument/completion",
            &format!("{{% do debug.dump({chain}.<caret>) %}}"),
        );
        assert!(has_label(&items, label), "{chain}: {items}");
    }
    let methods = send("textDocument/completion", "{% do debug.<caret> %}");
    assert!(has_label(&methods, "dump"), "{methods}");
    let names = send("textDocument/completion", "{% do deb<caret> %}");
    assert!(has_label(&names, "debug"), "{names}");
    for member in ["debug", "dump", "hook", "getPage", "getStates", "count"] {
        let marked = "{% do debug.dump(hook.getPage.getStates.count) %}"
            .replace(member, &format!("{}<caret>{}", &member[..1], &member[1..]));
        let locations = send("textDocument/definition", &marked);
        let target = if matches!(member, "debug" | "dump") {
            &debug
        } else {
            &hook
        };
        assert_eq!(locations[0]["uri"], *target, "{member}: {locations}");
        let result = send("textDocument/hover", &marked);
        assert!(
            result["contents"]["value"].is_string(),
            "{member}: {result}"
        );
    }
    drop(send);
    client.shutdown().unwrap();
}

#[test]
fn response_redirect_is_specific_to_enabled_app_scripts() {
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
        "config/routes.yaml",
        "frontend.detail.page:\n  path: /detail/{productId}\n",
    );
    let script = file_uri(&write_file(
        root,
        "custom/apps/Demo/Resources/scripts/sample/main.twig",
        CALL,
    ));
    let view = file_uri(&write_file(root, "templates/test.html.twig", CALL));
    for (uri, config) in [
        (&view, json!({})),
        (
            &script,
            json!({"configuration":{"domains":{"shopware.appScripts":false}}}),
        ),
        (
            &script,
            json!({"configuration":{"domains":{"symfony.routes":false}}}),
        ),
    ] {
        let server = workspace_server(root, cache.path());
        let client = TestClient::start(&server);
        client.initialize(root, config.clone());
        client.wait_notification("shopware/indexingCompleted");
        let mut send = live_requests(&client, uri);
        let items = send(
            "textDocument/completion",
            &CALL.replace("detail", "det<caret>ail"),
        );
        assert!(!has_label(&items, "frontend.detail.page"), "{uri} {config}");
        drop(send);
        client.change(uri, 3, &CALL.replace("detail", "typo"));
        let report = client.call(
            "textDocument/diagnostic",
            json!({"textDocument":{"uri":uri}}),
        );
        assert!(
            !report.to_string().contains("symfony.route.missing"),
            "{uri} {config}: {report}"
        );
        client.shutdown().unwrap();
    }
}

#[test]
fn endpoint_diagnostics_follow_live_calls_and_rule_overrides() {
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
        "src/EndpointHook.php",
        r"<?php
class EndpointHook {
    public const HOOK_NAME = 'storefront-{hook}';
    public static function getServiceIds() { return [ResponseFacadeHookFactory::class]; }
}
class ResponseFacadeHookFactory extends HookServiceFactory {
    public function getName(): string {return 'response';}
}
#[Route(defaults: [PlatformRequest::ATTRIBUTE_ROUTE_SCOPE => ['storefront']])]
class Controller {
    public const DETAIL = 'frontend.detail.page';
    #[Route('/detail/{productId}', name: self::DETAIL)]
    public function detail(): void {}
}",
    );
    let script = file_uri(&write_file(
        root,
        "custom/apps/Demo/Resources/scripts/storefront-demo/main.twig",
        CALL,
    ));
    let codes = [
        "symfony.route.parameter-missing",
        "symfony.route.parameter-typo",
        "app_script.response-unused",
    ];
    for level in ["warning", "off"] {
        let server = workspace_server(root, cache.path());
        let client = TestClient::start(&server);
        let mut rules = json!({});
        for code in codes {
            rules[code] = json!(level);
        }
        client.initialize(
            root,
            json!({"configuration":{"diagnostics":{"rules":rules}}}),
        );
        client.wait_notification("shopware/indexingCompleted");
        client.open(&script, 1, "");
        let broken = "{% set response = services.response.redirect('frontend.detail.page', {}) %}\n{% do hook.setResponse(services.response.redirect('frontend.detail.page', {prodcutId: id})) %}";
        client.change(&script, 2, broken);
        let diagnostics = || {
            client.call(
                "textDocument/diagnostic",
                json!({"textDocument":{"uri":script}}),
            )
        };
        let report = diagnostics();
        for code in codes {
            let found: Vec<_> = report["items"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|item| item["code"] == code)
                .collect();
            if level == "off" {
                assert!(found.is_empty(), "{report}");
            } else {
                assert_eq!(found.len(), 1, "{code} {report}");
                assert_eq!(found[0]["severity"], 2);
                let actions=client.call("textDocument/codeAction",json!({"textDocument":{"uri":script},"range":found[0]["range"],"context":{"diagnostics":found}}));
                assert!(
                    actions
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|action| action["edit"].is_object()),
                    "{actions}"
                );
            }
        }
        client.change(
            &script,
            3,
            &format!("{CALL}\n{{% do hook.setResponse(response) %}}"),
        );
        let clean = diagnostics();
        assert!(
            codes.iter().all(|code| !clean.to_string().contains(code)),
            "{clean}"
        );
        client.shutdown().unwrap();
    }
}
