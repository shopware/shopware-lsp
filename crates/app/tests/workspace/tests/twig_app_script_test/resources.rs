//! The same app-local resources drive navigation, diagnostics and quick fixes.
use super::{
    TestClient, file_uri, has_label, json, live_requests,
    repository::{SCRIPT, fixture},
    suggestion, workspace_server, write_file,
};
use std::path::Path;

const SCHEMA: &str = r#"<config schema="SystemConfig/Schema/config.xsd"><card>
<input-field type="bool"><name>enabled</name><label>Show badges</label></input-field>
</card></config>"#;
const BROKEN: &str = "{{ services.config.app('enabeld') }}\n{% do services.repository.search('prodcut', {}) %}\n{% do services.repository.search('product', {sort:'-cover.url'}) %}\n{% do services.writer.delete('media', rows) %}\n{% do services.writer.sync([{entity:'media', action:'delte', payload:rows}]) %}";

fn resources(root: &Path) -> (String, String, String) {
    fixture(root);
    let manifest = file_uri(&write_file(
        root,
        "custom/apps/Demo/manifest.xml",
        "<manifest><meta><name>Demo</name></meta><permissions><read>product</read></permissions></manifest>",
    ));
    let config = file_uri(&write_file(
        root,
        "custom/apps/Demo/Resources/config/config.xml",
        SCHEMA,
    ));
    let script = file_uri(&write_file(
        root,
        &SCRIPT.replace("/sample/", "/example/"),
        BROKEN,
    ));
    (script, manifest, config)
}

#[test]
fn app_script_config_completion_hover_and_definition_use_the_open_xml() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    let (script, _, config) = resources(root);
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let mut send = live_requests(&client, &script);
    let empty = "{{ services.config.app('<caret>') }}";
    let items = send("textDocument/completion", empty);
    let field = suggestion(&items, "enabled");
    assert!(
        field["detail"].as_str().unwrap().contains("bool"),
        "{field}"
    );
    let marked = "🔎 {{ services.config.app(key: 'ena<caret>bled') }}";
    let items = send("textDocument/completion", marked);
    let edit = &suggestion(&items, "enabled")["textEdit"];
    let start = marked.split_once("ena").unwrap().0.encode_utf16().count();
    assert_eq!(edit["range"]["start"]["character"], start);
    assert_eq!(edit["range"]["end"]["character"], start + 7);
    let hover = send("textDocument/hover", marked);
    assert!(hover.to_string().contains("Show badges"), "{hover}");
    let jump = send("textDocument/definition", marked);
    assert_eq!(jump[0]["uri"], config, "{jump}");
    assert_eq!(jump[0]["range"]["start"]["line"], 1);
    for other in [
        "{{ services.config.get('<caret>') }}",
        "{{ services.config.app('enabled','<caret>') }}",
        "{% set services = other %}{{ services.config.app('<caret>') }}",
    ] {
        assert!(!has_label(
            &send("textDocument/completion", other),
            "enabled"
        ));
    }
    client.open(&config, 1, &SCHEMA.replace("enabled", "visible"));
    let items = send("textDocument/completion", empty);
    assert!(
        has_label(&items, "visible") && !has_label(&items, "enabled"),
        "{items}"
    );
    client.close_document(&config);
    assert!(has_label(
        &send("textDocument/completion", empty),
        "enabled"
    ));
    drop(send);
    client.shutdown().unwrap();
}

#[test]
fn app_script_resources_respect_rules_domains_and_manifest_edits() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    let (script, manifest, _) = resources(root);
    let codes = [
        "app_script.unknown-config-key",
        "app_script.unknown-entity",
        "app_script.permission-missing",
        "app_script.write-permission-missing",
        "app_script.invalid-sync-operation",
    ];
    let mut rules = json!({});
    for code in codes {
        rules[code] = json!("off");
    }
    for (configuration, expected) in [
        (json!({}), [true; 5]),
        (json!({"diagnostics":{"rules":rules}}), [false; 5]),
        (
            json!({"domains":{"shopware.systemConfig":false}}),
            [false, true, true, true, true],
        ),
        (json!({"domains":{"shopware.appScripts":false}}), [false; 5]),
    ] {
        let server = workspace_server(root, cache.path());
        let client = TestClient::start(&server);
        client.initialize(root, json!({"configuration":configuration}));
        client.wait_notification("shopware/indexingCompleted");
        client.open(&script, 1, BROKEN);
        let report = client.call(
            "textDocument/diagnostic",
            json!({"textDocument":{"uri":script}}),
        );
        for (code, enabled) in codes.into_iter().zip(expected) {
            let found: Vec<_> = report["items"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|p| p["code"] == code)
                .collect();
            assert_eq!(found.len(), usize::from(enabled), "{code} {report}");
            if enabled && code == codes[2] {
                let problem = found[0];
                let actions = client.call(
                    "textDocument/codeAction",
                    json!({
                        "textDocument":{"uri":script}, "range":problem["range"],
                        "context":{"diagnostics":[problem],"only":["quickfix"]}
                    }),
                );
                let action = actions
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|a| a["title"] == "Add read permission for 'media'")
                    .unwrap_or_else(|| panic!("{actions}"));
                let resolved = if action["edit"].is_null() {
                    client.call("codeAction/resolve", action.clone())
                } else {
                    action.clone()
                };
                let edit = &resolved["edit"];
                assert!(edit.to_string().contains(&manifest), "{edit}");
                assert!(edit.to_string().contains("<read>media</read>"), "{edit}");
            }
        }
        client.shutdown().unwrap();
    }
}

#[test]
fn app_script_writer_choices_and_live_grants() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    let (script, manifest, _) = resources(root);
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.call("initialize",json!({
        "rootUri":file_uri(root),
        "capabilities":{
            "workspace":{"workspaceEdit":{"documentChanges":true}},
            "textDocument":{"codeAction":{"dataSupport":true,"disabledSupport":true,"resolveSupport":{"properties":["edit"]}}}
        }
    }));
    client.notify("initialized", json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let source = "{{ services.config.get(dynamicKey) }}\n{% do services.writer.upsert('product', [{id:id}]) %}\n{% do services.writer.sync([{entity:'media',action:'delete',payload:rows}]) %}";
    client.open(&script, 1, source);
    let diagnostics = || {
        let result = client.call(
            "textDocument/diagnostic",
            json!({"textDocument":{"uri":script}}),
        );
        result["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|problem| {
                matches!(
                    problem["code"].as_str(),
                    Some("app_script.permission-missing" | "app_script.write-permission-missing")
                )
            })
            .cloned()
            .collect::<Vec<_>>()
    };
    let problems = diagnostics();
    assert_eq!(problems.len(), 3, "{problems:?}");
    let mut previous = None;
    for (line, entity, operations) in [
        (0, "system_config", &["read"][..]),
        (1, "product", &["create", "update"]),
        (2, "media", &["delete"]),
    ] {
        let problem = problems
            .iter()
            .find(|problem| problem["range"]["start"]["line"] == line)
            .unwrap();
        let actions = client.call(
            "textDocument/codeAction",
            json!({
                "textDocument":{"uri":script},"range":problem["range"],
                "context":{"diagnostics":[problem],"only":["quickfix"]}
            }),
        );
        let grants = actions
            .as_array()
            .unwrap()
            .iter()
            .filter(|a| {
                a["title"]
                    .as_str()
                    .is_some_and(|title| title.contains("permission for"))
            })
            .collect::<Vec<_>>();
        assert_eq!(grants.len(), operations.len(), "{actions}");
        for operation in operations {
            let action = grants
                .iter()
                .find(|a| a["title"] == format!("Add {operation} permission for '{entity}'"))
                .unwrap_or_else(|| panic!("{actions}"));
            if *operation == "create" {
                previous = Some((*action).clone());
            }
            let resolved = client.call("codeAction/resolve", (*action).clone());
            let edit = &resolved["edit"];
            assert!(edit.to_string().contains(&manifest), "{resolved}");
            assert!(
                edit.to_string()
                    .contains(&format!("<{operation}>{entity}</{operation}>")),
                "{resolved}"
            );
        }
    }
    client.open(&manifest,2,"<manifest><meta><name>Demo</name></meta><permissions><read>system_config</read><update>product</update><permission>media:delete</permission></permissions></manifest>");
    assert!(diagnostics().is_empty());
    let stale = client.request("codeAction/resolve", previous.unwrap());
    assert!(stale["result"]["edit"].is_null(), "{stale}");
    client.close_document(&manifest);
    assert_eq!(diagnostics().len(), 3);
    client.shutdown().unwrap();
}
