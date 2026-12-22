//! Capabilities advertised per client profile.

use serde_json::{Map, Value, json};
use swlsp_lsp::Server;

use super::support::{TestClient, file_uri};
use crate::workspace_factory_in;

fn initialize_client_profile(profile: &str) -> Map<String, Value> {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let server = Server::new(None, "", "test");
    server.set_workspace_factory(workspace_factory_in(cache.path().to_path_buf()));
    let client = TestClient::start(&server);
    let result = client.call(
        "initialize",
        json!({
            "rootUri": file_uri(root.path()),
            "capabilities": {"textDocument": {"diagnostic": {}}},
            "initializationOptions": {
                "shopwareClient": {
                    "protocolVersion": swlsp_lsp::CLIENT_PROTOCOL_VERSION,
                    "presentationProfile": profile,
                    "supportedCommands": [],
                },
            },
        }),
    );
    client.call("shutdown", json!({}));
    client.notify("exit", json!({}));
    client.shutdown().unwrap();
    result["capabilities"].as_object().unwrap().clone()
}

#[test]
fn framework_client_profile_advertises_only_framework_presentation() {
    let full = initialize_client_profile("full");
    let framework = initialize_client_profile("framework");

    for (capabilities, php) in [(&full, true), (&framework, false)] {
        let filters = capabilities["workspace"]["fileOperations"]["willRename"]["filters"]
            .as_array()
            .unwrap();
        assert_eq!(
            filters
                .iter()
                .any(|filter| filter["pattern"]["glob"] == "**/*.php"),
            php
        );
        assert!(
            filters
                .iter()
                .any(|filter| filter["pattern"]["glob"] == "**/*.twig")
        );
    }
    for capability in [
        "typeDefinitionProvider",
        "declarationProvider",
        "implementationProvider",
        "typeHierarchyProvider",
        "colorProvider",
    ] {
        assert!(full.contains_key(capability), "full lacks {capability}");
        assert!(
            !framework.contains_key(capability),
            "framework has {capability}"
        );
    }
    for capability in [
        "completionProvider",
        "definitionProvider",
        "referencesProvider",
        "hoverProvider",
        "signatureHelpProvider",
        "diagnosticProvider",
        "codeActionProvider",
        "workspaceSymbolProvider",
        "semanticTokensProvider",
    ] {
        assert!(
            framework.contains_key(capability),
            "framework lacks {capability}"
        );
    }
    let commands = framework["executeCommandProvider"]["commands"]
        .as_array()
        .unwrap();
    assert!(commands.contains(&json!("shopware/integration/catalog")));
}

#[test]
fn php_navigation_uses_unsaved_utf16_positions_and_feature_settings() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let config = root.path().join(".config");
    std::fs::create_dir(&config).unwrap();
    std::fs::write(
        config.join("shopware-lsp.yaml"),
        "version: 1\nfeatures:\n  declaration: false\n  callHierarchy: false\n  semanticTokens: false\n",
    )
    .unwrap();
    let server = Server::new(None, "", "test");
    server.set_workspace_factory(workspace_factory_in(cache.path().to_path_buf()));
    let client = TestClient::start(&server);
    let init = client.initialize(root.path(), json!({}));
    assert_eq!(init["capabilities"]["typeDefinitionProvider"], true);
    assert!(init["capabilities"]["declarationProvider"].is_null());
    assert!(init["capabilities"]["callHierarchyProvider"].is_null());
    assert!(init["capabilities"]["semanticTokensProvider"].is_null());
    client.wait_notification("shopware/indexingCompleted");
    let uri = file_uri(&root.path().join("Test.php"));
    client.open(&uri, 1, "<?php class Old {}");
    let prefix = "/* 🦀🦀🦀🦀🦀 */ echo ";
    client.change(
        &uri,
        2,
        &format!("<?php\nclass Fresh {{}}\n$value = new Fresh();\n{prefix}$value;"),
    );
    let params = json!({"textDocument":{"uri":uri},"position":{"line":3,"character":prefix.encode_utf16().count()+1}});
    let locations = client.call("textDocument/typeDefinition", params.clone());
    assert_eq!(
        locations[0]["range"]["start"],
        json!({"line":1,"character":6}),
        "{locations}"
    );
    assert_eq!(client.call("textDocument/declaration", params), json!([]));
    client.call("shutdown", json!({}));
    client.notify("exit", json!({}));
    client.shutdown().unwrap();
}

#[test]
fn framework_client_profile_suppresses_php_call_hierarchy_and_tokens() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let server = Server::new(None, "", "test");
    server.set_workspace_factory(workspace_factory_in(cache.path().to_path_buf()));
    let client = TestClient::start(&server);
    client.call(
        "initialize",
        json!({
            "rootUri": file_uri(root.path()),
            "capabilities": {"textDocument": {"diagnostic": {}}},
            "initializationOptions": {
                "shopwareClient": {
                    "protocolVersion": swlsp_lsp::CLIENT_PROTOCOL_VERSION,
                    "presentationProfile": "framework",
                    "supportedCommands": [],
                },
            },
        }),
    );
    client.notify("initialized", json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let uri = file_uri(&root.path().join("Calls.php"));
    client.open(
        &uri,
        1,
        "<?php function callee() {} function caller() { callee(); }",
    );
    let items = client.call(
        "textDocument/prepareCallHierarchy",
        json!({"textDocument":{"uri":uri},"position":{"line":0,"character":16}}),
    );
    assert!(items.is_null(), "{items}");
    assert_eq!(
        client.call(
            "textDocument/semanticTokens/full",
            json!({"textDocument":{"uri":uri}})
        )["data"],
        json!([])
    );
    // Framework profile leaves generic Twig semantic tokens to the host IDE
    // while keeping Twig UX Toolkit comment annotations active.
    let twig_uri = file_uri(&root.path().join("templates/page.html.twig"));
    client.open(
        &twig_uri,
        1,
        "{# @var item \\App\\Item #}\n{% block main %}{{ item.title }}{% endblock %}",
    );
    let twig_tokens = client.call(
        "textDocument/semanticTokens/full",
        json!({"textDocument":{"uri":twig_uri}}),
    )["data"]
        .as_array()
        .unwrap()
        .clone();
    // Only the three `@var` comment annotation tokens on line 0 (`@var`, `item`, `\App\Item`).
    assert_eq!(twig_tokens.len(), 15, "{twig_tokens:?}");
    client.change(&uri, 2, "<?php function f(&$x) {} f($other);");
    let hints = client.call(
        "textDocument/inlayHint",
        json!({"textDocument":{"uri":uri},"range":{
            "start":{"line":0,"character":0},"end":{"line":0,"character":35}
        }}),
    );
    assert!(hints.is_null(), "{hints}");
    client.call("shutdown", json!({}));
    client.notify("exit", json!({}));
    client.shutdown().unwrap();
}

#[test]
fn twig_semantic_tokens_follow_unsaved_edits_and_encode_utf16() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let config = root.path().join(".config");
    std::fs::create_dir(&config).unwrap();
    std::fs::write(config.join("shopware-lsp.yaml"), "version: 1\n").unwrap();
    let server = Server::new(None, "", "test");
    server.set_workspace_factory(workspace_factory_in(cache.path().to_path_buf()));
    let client = TestClient::start(&server);
    client.initialize(root.path(), json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let uri = file_uri(&root.path().join("templates/page.html.twig"));
    let params = json!({"textDocument":{"uri":uri}});
    client.open(&uri, 1, "{{ old }}");
    // `old` at line 0, col 3, len 3, type=variable (3), modifiers=0
    assert_eq!(
        client.call("textDocument/semanticTokens/full", params.clone())["data"],
        json!([0, 3, 3, 3, 0])
    );
    let prefix = "<span>🦀</span> {{ ";
    client.change(
        &uri,
        2,
        &format!("{{# @var item \\App\\Item #}}\n{prefix}item|upper }}}}"),
    );
    // Line 0: `@var` (keyword 0), `item` (variable 3), `\App\Item` (type 2)
    // Line 1: `item` (variable 3), `upper` (function 7, defaultLibrary 64)
    assert_eq!(
        client.call("textDocument/semanticTokens/full", params)["data"],
        json!([
            0,
            3,
            4,
            0,
            0,
            0,
            5,
            4,
            3,
            0,
            0,
            5,
            9,
            2,
            0,
            1,
            prefix.encode_utf16().count(),
            4,
            3,
            0,
            0,
            5,
            5,
            7,
            64,
        ])
    );
    client.call("shutdown", json!({}));
    client.notify("exit", json!({}));
    client.shutdown().unwrap();
}

#[test]
fn php_semantic_tokens_follow_unsaved_edits_and_encode_utf16() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let config = root.path().join(".config");
    std::fs::create_dir(&config).unwrap();
    std::fs::write(config.join("shopware-lsp.yaml"), "version: 1\n").unwrap();
    let server = Server::new(None, "", "test");
    server.set_workspace_factory(workspace_factory_in(cache.path().to_path_buf()));
    let client = TestClient::start(&server);
    let init = client.initialize(root.path(), json!({}));
    let legend = &init["capabilities"]["semanticTokensProvider"]["legend"];
    assert_eq!(legend["tokenTypes"][9], "namespace");
    assert_eq!(legend["tokenModifiers"][0], "declaration");
    client.wait_notification("shopware/indexingCompleted");
    let uri = file_uri(&root.path().join("Test.php"));
    let params = json!({"textDocument":{"uri":uri}});
    client.open(&uri, 1, "<?php class Old {}");
    assert_eq!(
        client.call("textDocument/semanticTokens/full", params.clone())["data"],
        json!([0, 12, 3, 6, 1])
    );
    let prefix = "/* 🦀 */ interface ";
    client.change(
        &uri,
        2,
        &format!("<?php\n{prefix}Fresh {{}}\nclass C implements Fresh {{}}"),
    );
    assert_eq!(
        client.call("textDocument/semanticTokens/full", params)["data"],
        json!([
            1,
            prefix.encode_utf16().count(),
            5,
            10,
            1,
            1,
            6,
            1,
            6,
            1,
            0,
            13,
            5,
            10,
            0
        ])
    );
    client.call("shutdown", json!({}));
    client.notify("exit", json!({}));
    client.shutdown().unwrap();
}

#[test]
fn php_argument_hints_follow_workspace_and_live_editor_features() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let config = root.path().join(".config");
    std::fs::create_dir(&config).unwrap();
    std::fs::write(
        config.join("shopware-lsp.yaml"),
        "version: 1\nfeatures:\n  phpParameterHints: false\n",
    )
    .unwrap();
    let server = Server::new(None, "", "test");
    server.set_workspace_factory(workspace_factory_in(cache.path().to_path_buf()));
    let client = TestClient::start(&server);
    client.initialize(root.path(), json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let uri = file_uri(&root.path().join("Test.php"));
    client.open(
        &uri,
        1,
        "<?php function set(&$target,$value) {}\nset($x, 1);",
    );
    let hints = || {
        let result = client.call(
            "textDocument/inlayHint",
            json!({"textDocument":{"uri":uri},"range":{
                "start":{"line":1,"character":0},"end":{"line":1,"character":11}
            }}),
        );
        result
            .as_array()
            .unwrap()
            .iter()
            .map(|hint| hint["label"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(hints(), ["&"]);
    let configure = |features: Value| {
        client.notify(
            "workspace/didChangeConfiguration",
            json!({"settings":{"features":features}}),
        )
    };
    configure(json!({"phpParameterHints":true,"phpReferenceHints":false}));
    assert_eq!(hints(), ["target:", "value:"]);
    configure(json!({"phpParameterHints":true}));
    assert_eq!(hints(), ["&target:", "value:"]);
    client.change(&uri, 2, "<?php array_map(fn(\n/* 🦀 */ $n) => $n, [1,2]);");
    configure(json!({"phpParameterHints":false,"phpReferenceHints":false}));
    assert_eq!(hints(), ["int"]);
    configure(json!({"phpClosureParameterHints":false}));
    let range = json!({"textDocument":{"uri":uri},"range":{
        "start":{"line":0,"character":0},"end":{"line":1,"character":28}
    }});
    assert!(
        client
            .call("textDocument/inlayHint", range.clone())
            .is_null()
    );
    configure(json!({"phpClosureParameterHints":false,"phpParameterHints":true}));
    let names = client.call("textDocument/inlayHint", range);
    assert_eq!(names[0]["label"], "callback:");
    assert_eq!(names[1]["label"], "array:");
    assert_eq!(names.as_array().unwrap().len(), 2);
    configure(json!({"inlayHints":false,"phpParameterHints":true}));
    assert!(hints().is_empty());
    client.call("shutdown", json!({}));
    client.notify("exit", json!({}));
    client.shutdown().unwrap();
}
