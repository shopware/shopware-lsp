//! Index changes refresh open documents through the production wiring,
//! including inspections whose results are reused while their declared
//! inputs are unchanged.

use serde_json::{Value, json};
use swlsp_lsp::Server;

use super::support::{TestClient, file_uri, write_file};
use crate::workspace_factory_in;

const CONSUMER: &str = r#"<?php
namespace Acme;

class Consumer {
    #[\Symfony\Component\DependencyInjection\Attribute\Autowire(service: 'acme.greeter')]
    public function __construct(private object $greeter) {}
}
"#;

fn has_code(publication: &Value, code: &str) -> bool {
    publication["diagnostics"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|item| item["code"] == json!(code))
}

#[test]
fn indexing_a_service_definition_refreshes_open_php_documents() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"name":"acme/plugin","type":"shopware-platform-plugin","require":{"shopware/core":"6.6.0.0"},"autoload":{"psr-4":{"Acme\\":"src/"}}}"#,
    );
    let consumer = write_file(root, "src/Consumer.php", CONSUMER);
    // Missing services are only judged against a compiled container.
    write_file(
        root,
        "var/cache/dev/App_KernelDevDebugContainer.xml",
        "<container><services/></container>\n",
    );
    write_file(
        root,
        "src/Resources/config/services.xml",
        "<container><services/></container>\n",
    );

    let server = Server::new(None, "", "test");
    server.configure_project_detection(true, false);
    server.set_workspace_factory(workspace_factory_in(cache.path().to_path_buf()));
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");

    let uri = file_uri(&consumer);
    client.open(&uri, 1, CONSUMER);
    let initial = client.wait_diagnostics(&[&uri]).remove(&uri).unwrap();
    assert!(has_code(&initial, "symfony.service.missing"), "{initial}");

    // A watcher-driven reindex of another file changes the service index.
    write_file(
        root,
        "src/Resources/config/services.xml",
        "<container><services><service id=\"acme.greeter\" class=\"Acme\\Consumer\"/></services></container>\n",
    );
    let refreshed = client.wait_diagnostics(&[&uri]).remove(&uri).unwrap();
    assert!(
        !has_code(&refreshed, "symfony.service.missing"),
        "{refreshed}"
    );
    client.shutdown().unwrap();
}

#[test]
fn unsaved_composer_edit_refreshes_open_php_documents_and_restores_on_close() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    let manifest_disk =
        r#"{"name":"acme/plugin","type":"shopware-platform-plugin","require":{"php":"^8.2"}}"#;
    let manifest = write_file(root, "composer.json", manifest_disk);
    let php_source = "<?php\nreadonly class Subject {}\n";
    let subject = write_file(root, "src/Subject.php", php_source);

    let server = Server::new(None, "", "test");
    server.configure_project_detection(true, false);
    server.set_workspace_factory(workspace_factory_in(cache.path().to_path_buf()));
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");

    let php_uri = file_uri(&subject);
    let manifest_uri = file_uri(&manifest);
    client.open(&php_uri, 1, php_source);
    let initial = client
        .wait_diagnostics(&[&php_uri])
        .remove(&php_uri)
        .unwrap();
    assert!(!has_code(&initial, "php.version"), "{initial}");

    // Lowering the PHP requirement in an unsaved buffer refreshes open PHP files immediately.
    client.open(&manifest_uri, 1, manifest_disk);
    client.notify(
        "textDocument/didChange",
        json!({
            "textDocument": { "uri": manifest_uri, "version": 2 },
            "contentChanges": [{
                "text": r#"{"name":"acme/plugin","type":"shopware-platform-plugin","require":{"php":"^8.1"}}"#
            }],
        }),
    );
    let lowered = client
        .wait_diagnostics(&[&php_uri])
        .remove(&php_uri)
        .unwrap();
    assert!(has_code(&lowered, "php.version"), "{lowered}");

    // Closing the unsaved composer.json restores the persisted disk target.
    client.notify(
        "textDocument/didClose",
        json!({ "textDocument": { "uri": manifest_uri } }),
    );
    let restored = client
        .wait_diagnostics(&[&php_uri])
        .remove(&php_uri)
        .unwrap();
    assert!(!has_code(&restored, "php.version"), "{restored}");
    client.shutdown().unwrap();
}
