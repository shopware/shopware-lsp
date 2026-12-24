//! Document overlays across open, change and close.

use std::sync::Arc;

use serde_json::json;
use swlsp_admin::AdminComponentIndexer;
use swlsp_indexer::Indexer;
use swlsp_lsp::Server;

use super::support::{TestClient, file_uri};
use swlsp_ide::{Precedence, Registrar};
use swlsp_ide_admin::register_administration_document_observer;

#[test]
fn administration_document_close_removes_overlay_and_refreshes_dependents() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let cache = root.join("cache");
    let admin_index = Arc::new(AdminComponentIndexer::new(&cache.to_string_lossy(), None).unwrap());
    let server = Server::new(None, &root.to_string_lossy(), "test");
    let registrar = Registrar::new(&server);
    register_administration_document_observer(&registrar, Some(admin_index.clone()), None);
    registrar.finish(Precedence(&[]));
    let client = TestClient::start(&server);
    let admin_root = root.join("src/Administration/Resources/app/administration/src");
    let definition_uri = file_uri(&admin_root.join("component/live.js"));
    let consumer_uri = file_uri(&admin_root.join("component/consumer.html.twig"));

    client.open(&consumer_uri, 1, "{{ component.visible }}\n");
    client.wait_diagnostics(&[&consumer_uri]);

    let definition = "Shopware.Component.register('sw-live-only', {
    props: { title: { type: String, required: true } },
    data() { return { visible: true }; },
});";
    client.open(&definition_uri, 1, definition);
    client.wait_diagnostics(&[&definition_uri, &consumer_uri]);
    assert!(
        admin_index
            .get_effective_component("sw-live-only")
            .unwrap()
            .is_some()
    );

    client.close_document(&definition_uri);
    let closed = client.wait_diagnostics(&[&definition_uri, &consumer_uri]);
    assert_eq!(closed[&definition_uri]["diagnostics"], json!([]));
    assert!(
        closed[&definition_uri]["version"].as_i64().unwrap_or(0) == 0,
        "closed version: {}",
        closed[&definition_uri]
    );
    assert_eq!(closed[&consumer_uri]["version"], json!(1));
    assert!(
        admin_index
            .get_effective_component("sw-live-only")
            .unwrap()
            .is_none()
    );
    client.shutdown().unwrap();
    admin_index.close().unwrap();
}

#[test]
fn twig_component_props_follow_unsaved_php_and_twig_declarations_and_close() {
    use super::support::write_file;
    use crate::workspace_factory_in;

    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.8.0.0"}}"#,
    );
    write_file(
        root,
        "custom/plugins/Example/src/Example.php",
        r"<?php namespace Vendor\Shop; class Example extends \Shopware\Core\Framework\Plugin {}",
    );
    let class = r"<?php namespace Vendor\Shop\Resources\views\components;
#[\Symfony\UX\TwigComponent\Attribute\AsTwigComponent]
final class Badge { public string $label; }";
    let php = file_uri(&write_file(
        root,
        "custom/plugins/Example/src/Resources/views/components/Badge.php",
        class,
    ));
    write_file(
        root,
        "custom/plugins/Example/src/Resources/views/components/Badge.html.twig",
        "<span>{{ label }}</span>",
    );
    let template = file_uri(&write_file(
        root,
        "templates/components/Alert.html.twig",
        "{% props message %}",
    ));
    let uri = file_uri(&root.join("templates/page.html.twig"));
    let server = Server::new(None, "", "test");
    server.configure_project_detection(true, false);
    server.set_workspace_factory(workspace_factory_in(cache.path().to_path_buf()));
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let source = "{{ component('Example:Badge', {label: text}) }}\n{% component 'Alert' with {message: text} %}{% endcomponent %}";
    client.open(&uri, 1, source);
    let at = |method: &str, line: usize, name: &str| {
        let column = source.lines().nth(line).unwrap().find(name).unwrap() + 1;
        client.call(
            method,
            json!({"textDocument":{"uri":uri},"position":{"line":line,"character":column}}),
        )
    };
    let label = || at("textDocument/hover", 0, "label").to_string();
    let message = || at("textDocument/definition", 1, "message");
    assert!(label().contains("string"));
    assert_eq!(message()[0]["uri"], template);
    client.open(&php, 1, class);
    client.change(&php, 2, &class.replace("public string", "\n\npublic int"));
    assert!(label().contains("int"));
    let definition = at("textDocument/definition", 0, "label");
    assert_eq!(definition[0]["uri"], php);
    assert_eq!(definition[0]["range"]["start"]["line"], 4);
    client.change(&php, 3, &class.replace("$label", "$other"));
    assert!(!label().contains("Example:Badge.label"));
    client.close_document(&php);
    assert!(label().contains("string"));

    client.open(&template, 1, "\n\n🍐{% props message %}");
    assert_eq!(
        message()[0]["range"]["start"],
        json!({"line":2,"character":11})
    );
    client.change(&template, 2, "<p>Empty</p>");
    assert!(message().as_array().is_none_or(Vec::is_empty));
    client.close_document(&template);
    assert_eq!(message()[0]["range"]["start"]["line"], 0);
    client.shutdown().unwrap();
}
