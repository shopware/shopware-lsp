mod values;

use super::{
    TestClient, file_uri, has_label, json, live_requests,
    repository::{SCRIPT, fixture},
    suggestion, workspace_server, write_file,
};

#[test]
fn writer_fields_follow_rows_aliases_and_sync_targets() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    fixture(root);
    let php = "src/ProductDefinition.php";
    let source = std::fs::read_to_string(root.join(php)).unwrap().replace(
        "new StringField",
        "new IdField('id', 'id'), new StringField",
    );
    write_file(root, php, &source);
    let script = file_uri(&root.join(SCRIPT));
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let mut send = live_requests(&client, &script);
    for source in [
        "{% do services.writer.upsert('product', [{id: x, <caret>}]) %}",
        "{% do services.writer.upsert('product', [{id: x, pr<caret>}]) %}",
        "{% do services.writer.upsert('product', [{id: x, <caret>",
        "{% set row = {id: x, <caret>} %}{% set rows = [row] %}{% do services.writer.upsert('product', rows) %}",
        "{% do services.writer.sync([{entity: 'product', action: 'upsert', payload: [{id: x, <caret>}]}]) %}",
    ] {
        let items = send("textDocument/completion", source);
        assert!(has_label(&items, "productNumber"), "{source} {items}");
        assert!(!has_label(&items, "id"), "{source} {items}");
        assert_eq!(
            suggestion(&items, "productNumber")["textEdit"]["newText"],
            "'productNumber': "
        );
    }
    for source in [
        "{% do services.writer.delete('product', [{<caret>}]) %}",
        "{% do services.writer.sync({remove: {entity: 'product', action: 'delete', payload: [{<caret>}]}}) %}",
    ] {
        let items = send("textDocument/completion", source);
        assert!(has_label(&items, "id"), "{source} {items}");
        assert!(!has_label(&items, "productNumber"), "{source} {items}");
    }
    let marked = "🔎 {% do services.writer.upsert('product', [{cover: {'ur<caret>l': x}}]) %}";
    let items = send("textDocument/completion", marked);
    let edit = &suggestion(&items, "url")["textEdit"];
    let start = marked
        .split_once("ur<caret>")
        .unwrap()
        .0
        .encode_utf16()
        .count();
    assert_eq!(edit["range"]["start"]["character"], start);
    assert_eq!(edit["range"]["end"]["character"], start + 3);
    assert_eq!(edit["newText"], "url");
    assert!(!has_label(&items, "productNumber"));
    let hover = send("textDocument/hover", marked);
    assert!(hover.to_string().contains("media.url"), "{hover}");
    let jump = send("textDocument/definition", marked);
    assert_eq!(
        jump[0]["uri"],
        file_uri(&root.join("src/MediaDefinition.php")),
        "{jump}"
    );
    for source in [
        "{% do services.writer.upsert('product', [{customFields: {<caret>}}]) %}",
        "{% do services.writer.upsert('product', [{id: '<caret>'}]) %}",
        "{% set services = other %}{% do services.writer.upsert('product', [{<caret>}]) %}",
        "{% set items = [{<caret>}] %}{% do services.writer.upsert('product', items) %}{% do services.writer.upsert('media', items) %}",
    ] {
        let items = send("textDocument/completion", source);
        assert!(!has_label(&items, "productNumber"), "{source} {items}");
    }
    drop(send);
    client.shutdown().unwrap();
}

pub(in crate::tests) const ENTITIES: &str = "custom/apps/Demo/Resources/entities.xml";
pub(in crate::tests) const SCHEMA: &str = r#"<entities>
    <entity name="ce_badge"><fields>
        <string name="badge_label"/>
        <many-to-one name="badge-product" reference="product"/>
        <json name="preferences"/>
        <bool name="enabled"/>
        <one-to-many name="items" reference="product"/>
    </fields></entity>
</entities>"#;

pub(in crate::tests) fn custom_fixture(root: &std::path::Path) {
    fixture(root);
    for name in ["Demo", "Other"] {
        write_file(
            root,
            &format!("custom/apps/{name}/manifest.xml"),
            &format!("<manifest><meta><name>{name}</name></meta></manifest>"),
        );
    }
    write_file(root, ENTITIES, SCHEMA);
    write_file(
        root,
        &ENTITIES.replace("/Demo/", "/Other/"),
        &SCHEMA.replace("badge_label", "other"),
    );
}

#[test]
fn custom_writer_fields_use_the_owning_apps_live_schema() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    custom_fixture(root);
    let script = file_uri(&root.join(SCRIPT));
    let schema = file_uri(&root.join(ENTITIES));
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let mut send = live_requests(&client, &script);
    let row = "{% do services.writer.upsert('ce_badge', [{<caret>}]) %}";
    let items = send("textDocument/completion", row);
    for name in [
        "id",
        "badgeLabel",
        "badgeProduct",
        "badgeProductId",
        "preferences",
    ] {
        assert!(has_label(&items, name), "{name} {items}");
    }
    assert!(!has_label(&items, "other"));
    let nested = row.replace("<caret>", "badgeProduct: {<caret>}");
    assert!(has_label(
        &send("textDocument/completion", &nested),
        "productNumber"
    ));
    let keyed = row.replace("<caret>", "items: {featured: {<caret>}}");
    assert!(has_label(
        &send("textDocument/completion", &keyed),
        "productNumber"
    ));
    let container = row.replace("<caret>", "items: {<caret>}");
    assert!(!has_label(
        &send("textDocument/completion", &container),
        "productNumber"
    ));
    let key = row.replace("<caret>", "badgeLa<caret>bel: value");
    let jump = send("textDocument/definition", &key);
    assert_eq!(jump[0]["uri"], schema, "{jump}");
    assert_eq!(jump[0]["range"]["start"]["line"], 2);
    assert_eq!(jump[0]["range"]["start"]["character"], 22);
    assert_eq!(jump[0]["range"]["end"]["character"], 33);
    client.open(
        &schema,
        1,
        &format!("\n{}", SCHEMA.replace("badge_label", "new_name")),
    );
    let items = send("textDocument/completion", row);
    assert!(
        has_label(&items, "newName") && !has_label(&items, "badgeLabel"),
        "{items}"
    );
    let jump = send(
        "textDocument/definition",
        &key.replace("badgeLa<caret>bel", "new<caret>Name"),
    );
    assert_eq!(jump[0]["range"]["start"]["line"], 3, "{jump}");
    client.close_document(&schema);
    assert!(has_label(
        &send("textDocument/completion", row),
        "badgeLabel"
    ));
    drop(send);
    client.shutdown().unwrap();
}

#[test]
fn writer_fields_respect_diagnostic_and_domain_overrides() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    custom_fixture(root);
    let uri = file_uri(&root.join(SCRIPT));
    let schema = SCHEMA
        .replace("<string name=", r#"<string required="true" name="#)
        .replace("<many-to-one ", r#"<many-to-one required="1" "#)
        .replace(
            "</fields>",
            r#"<int name="sort" required="true" default="0"/>
            <string name="title" required="true" translatable="true"/></fields>"#,
        );
    write_file(root, ENTITIES, &schema);
    let php = "src/ProductDefinition.php";
    let definition = std::fs::read_to_string(root.join(php)).unwrap().replace(
        "new StringField",
        "(new StringField('type','type'))->addFlags(new Choice(['digital'],true)),new StringField",
    );
    write_file(root, php, &definition);
    let codes = [
        "app_script.unknown-writer-field",
        "app_script.invalid-delete-field",
        "app_script.missing-delete-key",
        "app_script.invalid-writer-payload",
        "app_script.invalid-writer-value",
        "app_script.missing-required-field",
        "app_script.invalid-writer-choice",
    ];
    for (config, expected, enabled) in [
        (json!({}), [true; 7], true),
        (
            json!({"diagnostics":{"rules":{"app_script.unknown-writer-field":"off","app_script.missing-delete-key":"off","app_script.missing-required-field":"off"}}}),
            [false, true, false, true, true, false, true],
            true,
        ),
        (
            json!({"diagnostics":{"rules":{"app_script.invalid-delete-field":"off","app_script.invalid-writer-payload":"off","app_script.invalid-writer-value":"off","app_script.invalid-writer-choice":"off"}}}),
            [true, false, true, false, false, true, false],
            true,
        ),
        (
            json!({"domains":{"shopware.appScripts":false}}),
            [false; 7],
            false,
        ),
        (json!({"domains":{"shopware.dal":false}}), [false; 7], false),
    ] {
        let server = workspace_server(root, cache.path());
        let client = TestClient::start(&server);
        client.initialize(root, json!({"configuration":config}));
        client.wait_notification("shopware/indexingCompleted");
        let mut send = live_requests(&client, &uri);
        let items = send(
            "textDocument/completion",
            "🔎 {% do services.writer.delete('ce_badge', [{badgeLabel: a, badgeLabl: x, <caret>}]) %}\n{% do services.writer.upsert('ce_badge', {badgeLabel: a}) %}\n{% do services.writer.upsert('ce_badge', [{enabled: 'true'}, {badgeLabel: x, badgeProduct: {productNumber: x}, translations: t}, {id: existing}]) %}\n{% do services.writer.upsert('product', [{type: 'digtial'}]) %}",
        );
        assert_eq!(has_label(&items, "id"), enabled, "{config} {items}");
        let report = client.call(
            "textDocument/diagnostic",
            json!({"textDocument":{"uri":uri}}),
        );
        for (code, present) in codes.into_iter().zip(expected) {
            let problems: Vec<_> = report["items"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|item| item["code"] == code)
                .collect();
            assert_eq!(
                problems.len(),
                usize::from(present),
                "{config} {code} {report}"
            );
            if present && code == "app_script.missing-required-field" {
                assert_eq!(
                    problems[0]["message"],
                    "Missing required fields 'badgeLabel', 'badgeProductId' and 'title' when creating 'ce_badge'."
                );
            }
            if present && code == "app_script.missing-delete-key" {
                assert!(problems[0]["message"].as_str().unwrap().contains("'id'"));
            }
        }
        let values = send(
            "textDocument/completion",
            "{% do services.writer.upsert('ce_badge', [{enabled: <caret>}]) %}",
        );
        assert_eq!(has_label(&values, "false"), enabled, "{config} {values}");
        drop(send);
        client.shutdown().unwrap();
    }
}

#[test]
fn writer_completion_prioritizes_missing_inputs_for_definite_creates() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    custom_fixture(root);
    let schema = SCHEMA
        .replace("<string name=", r#"<string required="true" name="#)
        .replace("<many-to-one ", r#"<many-to-one required="true" "#);
    write_file(root, ENTITIES, &schema);
    let uri = file_uri(&root.join(SCRIPT));
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let mut send = live_requests(&client, &uri);
    for source in [
        "{% do services.writer.upsert('ce_badge', [{<caret>}]) %}",
        "{% do services.writer.upsert('ce_badge', [{enabled: true, <caret>",
        "{% set row = {enabled: true, ba<caret>} %}{% do services.writer.upsert('ce_badge', [row]) %}",
        "{% set key = null %}{% do services.writer.sync([{action:'upsert', entity:'ce_badge', payload:[{id:key, <caret>}]}]) %}",
    ] {
        let items = send("textDocument/completion", source);
        let results = items.get("items").unwrap_or(&items).as_array().unwrap();
        let position = |key| {
            results
                .iter()
                .position(|item| item["label"] == key)
                .unwrap()
        };
        for key in ["badgeLabel", "badgeProductId"] {
            let entry = suggestion(&items, key);
            assert!(
                entry["detail"].as_str().unwrap().starts_with("Required · "),
                "{source} {entry}"
            );
            assert!(
                entry["sortText"].as_str().unwrap()
                    < suggestion(&items, "preferences")["sortText"]
                        .as_str()
                        .unwrap()
            );
            assert!(position(key) < position("preferences"));
            assert_eq!(entry["textEdit"]["newText"], format!("'{key}': "));
        }
    }
    let active = "{% do services.writer.upsert('ce_badge', [{badgeProduct: {productNumber: x}, <caret>}]) %}";
    let items = send("textDocument/completion", active);
    assert!(!has_label(&items, "badgeProduct"));
    assert!(
        !suggestion(&items, "badgeProductId")["detail"]
            .as_str()
            .unwrap()
            .contains("Required")
    );
    assert!(
        suggestion(&items, "badgeLabel")["detail"]
            .as_str()
            .unwrap()
            .contains("Required")
    );
    for source in [
        "{% do services.writer.upsert('ce_badge', [{id: existing, <caret>}]) %}",
        "{% do services.writer.upsert('ce_badge', [{i<caret>d: existing}]) %}",
        "{% do services.writer.upsert('ce_badge', [{(key): data, <caret>}]) %}",
        "{% do services.writer.upsert('ce_badge', [{id, <caret>}]) %}",
    ] {
        let items = send("textDocument/completion", source);
        assert!(
            !suggestion(&items, "badgeLabel")["detail"]
                .as_str()
                .unwrap()
                .contains("Required"),
            "{source}"
        );
    }
    let xml = file_uri(&root.join(ENTITIES));
    client.open(&xml, 1, SCHEMA);
    let items = send("textDocument/completion", active);
    assert!(
        !suggestion(&items, "badgeLabel")["detail"]
            .as_str()
            .unwrap()
            .contains("Required")
    );
    drop(send);
    client.shutdown().unwrap();
}

#[test]
fn writer_field_snippet_follows_the_client_contract_and_live_schema() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    custom_fixture(root);
    let schema = SCHEMA.replace("<string name=", r#"<string required="true" name="#);
    write_file(root, ENTITIES, &schema);
    let uri = file_uri(&root.join(SCRIPT));
    let command = "shopware.editor.insertSnippetAtPosition";
    for supported in [true, false] {
        let server = workspace_server(root, cache.path());
        let client = TestClient::start(&server);
        let commands = if supported { vec![command] } else { vec![] };
        client.initialize(
            root,
            json!({"shopwareClient":{
                "protocolVersion": swlsp_lsp::CLIENT_PROTOCOL_VERSION,
                "supportedCommands": commands
            }}),
        );
        client.wait_notification("shopware/indexingCompleted");
        let prefix = "🔎 {% do services.writer.upsert('ce_badge', [{'enabled': true";
        client.open(&uri, 7, &format!("{prefix}}}]) %}}"));
        let report = client.call(
            "textDocument/diagnostic",
            json!({"textDocument":{"uri":uri}}),
        );
        let issue = report["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["code"] == "app_script.missing-required-field")
            .unwrap();
        let action = || {
            let actions = client.call(
                "textDocument/codeAction",
                json!({
                    "textDocument":{"uri":uri}, "range":issue["range"],
                    "context":{"diagnostics":[issue],"only":["quickfix"]}
                }),
            );
            actions
                .as_array()?
                .iter()
                .find(|item| item["command"]["command"] == command)
                .cloned()
        };
        let result = action();
        assert_eq!(result.is_some(), supported, "{result:?}");
        if let Some(item) = result {
            assert!(item["edit"].is_null());
            assert_eq!(
                item["command"]["arguments"],
                json!([
                    uri,
                    0,
                    prefix.encode_utf16().count(),
                    ", 'badgeLabel': ${1:badgeLabel}$0",
                    7
                ])
            );
            client.open(&file_uri(&root.join(ENTITIES)), 1, SCHEMA);
            assert!(action().is_none());
        }
        client.shutdown().unwrap();
    }
}
