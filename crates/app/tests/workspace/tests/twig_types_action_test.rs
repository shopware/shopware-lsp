use serde_json::{Value, json};

use super::support::{TestClient, file_uri, workspace_server, write_file};

#[test]
fn twig_types_action_tracks_open_php_callers_and_rejects_stale_edits() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    let uri = file_uri(&write_file(root, "templates/card.html.twig", "{{ saved }}"));
    let saved = "<?php class C { function page() { return $this->render('card.html.twig', ['title' => 'old']); } }";
    let controller = file_uri(&write_file(root, "src/C.php", saved));
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.call(
        "initialize",
        json!({
            "rootUri": file_uri(root),
            "capabilities": {
                "workspace": {"workspaceEdit":{"documentChanges":true}},
                "textDocument":{"codeAction":{"dataSupport":true,"disabledSupport":true}}
            }
        }),
    );
    client.notify("initialized", json!({}));
    client.wait_notification("shopware/indexingCompleted");
    client.open(&uri, 1, "{{ title }}");
    let action = || {
        let result = client.call(
            "textDocument/codeAction",
            json!({
                "textDocument":{"uri":uri},
                "range":{"start":{"line":0,"character":0},"end":{"line":0,"character":0}},
                "context":{"only":["refactor.rewrite"],"diagnostics":[]}
            }),
        );
        result
            .as_array()?
            .iter()
            .find(|a| a["title"] == "Generate Twig types from callers")
            .cloned()
    };
    let insertion = |action: &Value| {
        let change = &action["edit"]["documentChanges"][0];
        assert_eq!(change["textDocument"]["uri"], uri, "{action}");
        assert_eq!(change["textDocument"]["version"], 1);
        change["edits"][0]["newText"].as_str().unwrap().to_owned()
    };
    let initial = action().unwrap();
    assert!(insertion(&initial).contains("title: 'string'"));
    client.open(&controller, 1, &saved.replace("'old'", "22"));
    assert!(insertion(&action().unwrap()).contains("title: 'int'"));
    client.change(&controller, 2, "<?php class C {}");
    assert!(action().is_none());
    client.close_document(&controller);
    assert_eq!(insertion(&action().unwrap()), insertion(&initial));
    client.change(&uri, 2, &(insertion(&initial) + "{{ title }}"));
    assert!(action().is_none());
    let stale = client.call("codeAction/resolve", initial);
    assert!(
        stale["disabled"].is_object() && stale["edit"].is_null(),
        "{stale}"
    );
    client.shutdown().unwrap();
}

#[test]
fn twig_global_hover_origin_rebinds_open_php_extension_edits() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    let ext_source = r"<?php
namespace App;
use Twig\Extension\AbstractExtension;
use Twig\Extension\GlobalsInterface;
class AppExtension extends AbstractExtension implements GlobalsInterface {
    public function getGlobals(): array {
        return ['brandName' => 'Shopware'];
    }
}";
    let ext_uri = file_uri(&write_file(root, "src/AppExtension.php", ext_source));
    let twig_uri = file_uri(&write_file(
        root,
        "templates/header.html.twig",
        "{{ brandName }}",
    ));
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    client.open(&twig_uri, 1, "{{ brandName }}");
    let hover = || {
        client.call(
            "textDocument/hover",
            json!({
                "textDocument": {"uri": twig_uri},
                "position": {"line": 0, "character": 4}
            }),
        )["contents"]["value"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    let initial = hover();
    assert!(
        initial.contains("AppExtension.php#L7,"),
        "expected line 7 on disk, got: {initial}"
    );
    let shifted = ext_source.replacen("<?php\n", "<?php\n\n\n", 1);
    client.open(&ext_uri, 1, &shifted);
    let live = hover();
    assert!(
        live.contains("AppExtension.php#L9,"),
        "expected re-bound line 9 for edited PHP extension, got: {live}"
    );
    assert!(
        !live.contains("AppExtension.php#L7,"),
        "stale disk line must not remain: {live}"
    );
    client.shutdown().unwrap();
}
