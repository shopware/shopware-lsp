//! The key and expression providers contribute to the same LSP list.
use serde_json::{Value, json};
use swlsp_lsp::Server;

use super::support::{TestClient, file_uri, write_file};
use crate::workspace_factory_in;

#[test]
fn twig_include_completion_uses_one_provider_per_slot_and_live_target() {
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
        "src/Section.php",
        r"<?php namespace App; class Section { public function getBackgroundColor(): string { return 'blue'; } }",
    );
    let target = file_uri(&write_file(
        root,
        "templates/card.html.twig",
        "{% types { title: 'string', count?: 'int' } %}",
    ));
    let source = "😀{% set title = 'A' %}{% set caption = 'B' %}{% set number = 2 %}{{ include('card.html.twig', {title: captin}) }}";
    let page = file_uri(&write_file(root, "templates/page.html.twig", source));
    let server = Server::new(None, "", "test");
    server.configure_project_detection(true, false);
    server.set_workspace_factory(workspace_factory_in(cache.path().to_path_buf()));
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    client.open(&page, 1, source);
    let at = |needle: &str| {
        source[..source.find(needle).unwrap()]
            .encode_utf16()
            .count()
    };
    let items = |character: usize| {
        let result = client.call(
            "textDocument/completion",
            json!({
                "textDocument": {"uri":page}, "position": {"line": 0, "character":character}
            }),
        );
        result["items"].as_array().unwrap().clone()
    };
    let labels = |items: &[Value]| {
        items
            .iter()
            .map(|item| item["label"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let keys = items(at("title:") + 2);
    assert_eq!(labels(&keys), ["title", "count"]);
    assert_eq!(keys[0]["detail"], "Required · string");
    assert_eq!(keys[1]["detail"], "Optional · int");
    let start = at("captin");
    let values = items(start + 2);
    assert_eq!(labels(&values), ["title", "caption"]);
    assert_eq!(
        values[1]["textEdit"],
        json!({
            "range":{"start":{"line":0,"character":start},"end":{"line":0,"character":start+6}},
            "newText":"caption"
        })
    );
    client.open(
        &target,
        1,
        "{% types { title?: 'int', newKey: 'string' } %}",
    );
    assert_eq!(labels(&items(start)), ["number"]);
    assert_eq!(labels(&items(at("title:"))), ["newKey", "title"]);
    client.change(&target, 2, "{% types { title: 'bool' } %}");
    assert!(items(start + 1).is_empty());
    client.close_document(&target);
    assert_eq!(labels(&items(start + 6)), ["title", "caption"]);

    let partial = "😀{% set title = 'A' %}{% sw_include 'card.html.twig' with { ";
    client.change(&page, 2, partial);
    assert_eq!(
        labels(&items(partial.encode_utf16().count())),
        ["title", "count"]
    );
    let partial = format!("{partial}title: ");
    client.change(&page, 3, &partial);
    let cursor = partial.encode_utf16().count();
    let values = items(cursor);
    assert_eq!(labels(&values), ["title"]);
    assert_eq!(
        values[0]["textEdit"]["range"],
        json!({"start":{"line":0,"character":cursor},"end":{"line":0,"character":cursor}})
    );
    for (version, property) in [(4, ""), (5, "ba")] {
        let prefix = format!(
            "{{# @var section \\App\\Section #}}{{% include 'card.html.twig' with {{title: section.{property}"
        );
        let cursor = prefix.encode_utf16().count();
        client.change(&page, version, &(prefix + "} %}"));
        let members = labels(&items(cursor));
        assert!(
            members.iter().any(|m| m == "backgroundColor"),
            "{members:?}"
        );
        assert!(!members.iter().any(|m| m == "title"));
    }
    client.shutdown().unwrap();
}
