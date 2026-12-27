//! LSP value suggestions use the live DAL owner and PHP backing values.
use super::*;

#[test]
fn writer_values_follow_the_field_and_association_cardinality() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    custom_fixture(root);
    let php = "src/ProductDefinition.php";
    let source = std::fs::read_to_string(root.join(php)).unwrap().replace(
        "new StringField",
        "new BoolField('active', 'active'), (new BoolField('computed', 'computed'))->addFlags(new Computed()), new StringField",
    );
    write_file(root, php, &source);
    let uri = file_uri(&root.join(SCRIPT));
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let mut send = live_requests(&client, &uri);
    for source in [
        "{% do services.writer.upsert('ce_badge', [{enabled: <caret>}]) %}",
        "{% do services.writer.upsert('product', [{active: <caret>",
        "{% do services.writer.upsert('ce_badge', [{items: [{active: <caret>}]}]) %}",
        "{% set row = {active: <caret>} %}{% do services.writer.sync([{action:'upsert', entity:'product', payload:[row]}]) %}",
    ] {
        let items = send("textDocument/completion", source);
        for value in ["true", "false"] {
            let suggestion = suggestion(&items, value);
            assert_eq!(
                suggestion["textEdit"]["newText"], value,
                "{source} {suggestion}"
            );
        }
    }
    let items = send(
        "textDocument/completion",
        "{% do services.writer.upsert('product', [{active: tr<caret>}]) %}",
    );
    let edit = &suggestion(&items, "true")["textEdit"];
    assert_eq!(edit["newText"], "true");
    assert_eq!(
        edit["range"]["end"]["character"].as_u64().unwrap()
            - edit["range"]["start"]["character"].as_u64().unwrap(),
        2
    );
    for (field, label, snippet) in [
        ("badgeProduct: <caret>", "{}", "{$0}"),
        ("items: <caret>", "[{}]", "[{$0}]"),
        ("items: [<caret>]", "{}", "{$0}"),
        ("items: [{id: x}, <caret>]", "{}", "{$0}"),
    ] {
        let source = format!("{{% do services.writer.upsert('ce_badge', [{{{field}}}]) %}}");
        let items = send("textDocument/completion", &source);
        let item = suggestion(&items, label);
        assert_eq!(item["textEdit"]["newText"], snippet);
        assert_eq!(item["insertTextFormat"], 2);
        let nested = send(
            "textDocument/completion",
            &source.replace("<caret>", &snippet.replace("$0", "<caret>")),
        );
        assert!(has_label(&nested, "productNumber"), "{source} {nested}");
    }
    for source in [
        "{% do services.writer.upsert('product', [{active: '<caret>'}]) %}",
        "{% do services.writer.upsert('product', [{computed: <caret>}]) %}",
        "{% do services.writer.upsert('product', [{active: hook.<caret>}]) %}",
        "{% do services.writer.delete('product', [{active: <caret>}]) %}",
        "{% do services.writer.upsert(entity, [{active: <caret>}]) %}",
        "{% set row = {active: <caret>} %}{% do services.writer.upsert('product', [row]) %}{% do services.writer.upsert('media', [row]) %}",
        "{% set row = {active: <caret>} %}",
        "{% macro update(services) %}{% do services.writer.upsert('product', [{active: <caret>}]) %}{% endmacro %}",
    ] {
        let items = send("textDocument/completion", source);
        assert!(!has_label(&items, "false"), "{source} {items}");
    }
    let schema = file_uri(&root.join(ENTITIES));
    client.open(&schema, 1, &SCHEMA.replace("<bool ", "<string "));
    let items = send(
        "textDocument/completion",
        "{% do services.writer.upsert('ce_badge', [{enabled: <caret>}]) %}",
    );
    assert!(!has_label(&items, "false"), "{items}");
    drop(send);
    client.shutdown().unwrap();
}

#[test]
fn writer_enum_values_respect_quoting_and_live_php_edits() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    fixture(root);
    let enums = "src/State.php";
    let cases = r#"<?php namespace Domain;
enum State: string { case Ready = 'ready'; case Draft = 'draft'; case Other = "a'b"; }
enum Priority: int { case Urgent = 3; case Low = -1; }
class Values { const SPECIAL = 'special'; }"#;
    write_file(root, enums, cases);
    let php = "src/ProductDefinition.php";
    let source = std::fs::read_to_string(root.join(php)).unwrap()
        .replace("namespace App;",r"namespace App; use Domain\State as Status;")
        .replace("protected function", "const ORDINARY = 'ordinary'; protected function")
        .replace("new StringField",r"new EnumField('state', 'state', Status::Ready),
        new EnumField('priority','priority', \Domain\Priority::Urgent),
        (new StringField('type','type'))->addFlags(new Choice([self::ORDINARY, 'custom', \Domain\Values::SPECIAL, 'custom'])),
        new StringField");
    write_file(root, php, &source);
    let uri = file_uri(&root.join(SCRIPT));
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let mut send = live_requests(&client, &uri);
    let mut complete = |field: &str| {
        send(
            "textDocument/completion",
            &format!("🔎 {{% do services.writer.upsert('product', [{{{field}}}]) %}}"),
        )
    };
    let items = complete("state: <caret>");
    assert_eq!(
        suggestion(&items, "ready")["textEdit"]["newText"],
        "'ready'"
    );
    assert_eq!(suggestion(&items, "a'b")["textEdit"]["newText"], r"'a\'b'");
    assert!(!has_label(&items, "Ready"));
    let items = complete(r#"'state': "dr<caret>ft""#);
    let edit = &suggestion(&items, "draft")["textEdit"];
    let start = "🔎 {% do services.writer.upsert('product', [{'state': \""
        .encode_utf16()
        .count();
    assert_eq!(edit["newText"], "draft");
    assert_eq!(edit["range"]["start"]["character"], start);
    assert_eq!(edit["range"]["end"]["character"], start + 4);
    assert_eq!(suggestion(&items, "a'b")["textEdit"]["newText"], "a'b");
    let unfinished = complete("state: 'dr<caret>");
    assert_eq!(
        suggestion(&unfinished, "draft")["textEdit"]["newText"],
        "draft'"
    );
    let items = complete("priority: <caret>");
    for value in ["3", "-1"] {
        assert_eq!(suggestion(&items, value)["textEdit"]["newText"], value);
    }
    assert!(!has_label(&complete("priority: '<caret>'"), "3"));
    let items = complete("type: <caret>");
    for value in ["ordinary", "special", "custom"] {
        assert_eq!(
            suggestion(&items, value)["textEdit"]["newText"],
            format!("'{value}'")
        );
    }
    let enum_uri = file_uri(&root.join(enums));
    client.open(
        &enum_uri,
        1,
        &cases
            .replace("'draft'", "'changed'")
            .replace("'special'", "'new'"),
    );
    let items = complete("state: '<caret>'");
    assert_eq!(
        suggestion(&items, "changed")["textEdit"]["newText"],
        "changed"
    );
    assert!(!has_label(&items, "draft"));
    assert!(has_label(&complete("type: <caret>"), "new"));
    client.change(&enum_uri, 2, "<?php namespace Domain;");
    assert!(!has_label(&complete("state: <caret>"), "ready"));
    client.close_document(&enum_uri);
    assert!(has_label(&complete("state: <caret>"), "ready"));
    client.open(
        &file_uri(&root.join(php)),
        1,
        &source.replace("Status::Ready", r"\Domain\Priority::Urgent"),
    );
    assert!(has_label(&complete("state: <caret>"), "3"));
    drop(send);
    client.shutdown().unwrap();
}
