//! Store-compliance diagnostics refreshed by extension configuration overlays.

use std::sync::Arc;

use serde_json::json;
use swlsp_extension::{CONFIG_LOCATIONS, ConfigIndex};
use swlsp_ide_shopware_review::diagnostics::{
    ShopwareStoreComposerAnalyzer, StoreComplianceResolver,
};
use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_lsp::Server;

use super::support::{TestClient, file_uri};
use swlsp_ide::{Precedence, Registrar};
use swlsp_ide_shopware::register_extension_config_document_observer;

fn diagnostics_empty(params: &serde_json::Value) -> bool {
    params["diagnostics"].as_array().is_none_or(Vec::is_empty)
}

#[test]
fn store_compliance_overlay_refreshes_composer_diagnostics() {
    let handles: Vec<_> = CONFIG_LOCATIONS
        .iter()
        .map(|location| std::thread::spawn(move || extension_config_overlay(location)))
        .collect();
    for handle in handles {
        handle.join().unwrap();
    }
}

fn extension_config_overlay(location: &str) {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    let compliance = Arc::new(ConfigIndex::new(cache.path(), None).unwrap());
    let server = Server::new(None, &root.to_string_lossy(), "test");
    let registrar = Registrar::new(&server);
    register_extension_config_document_observer(&registrar, &compliance);
    let resolver: Arc<dyn StoreComplianceResolver> = compliance.clone();
    registrar.inspection(swlsp_ide::inspections::analyzer_inspection(
        ShopwareStoreComposerAnalyzer::new(Some(resolver)),
    ));
    registrar.finish(Precedence(&[]));
    let client = TestClient::start(&server);
    // A standalone plugin at the workspace root must support the same opt-in.
    let composer_uri = file_uri(&root.join("composer.json"));
    let config_path = root.join(location);
    let config_path_text = config_path.to_string_lossy().into_owned();
    let config_uri = file_uri(&config_path);
    client.open(&composer_uri, 1, r#"{"type":"shopware-platform-plugin"}"#);
    let initial = client.wait_diagnostics(&[&composer_uri]);
    assert!(
        diagnostics_empty(&initial[&composer_uri]),
        "{location}: initial"
    );
    let config = "validation:\n  store_compliance: true\n";
    client.open(&config_uri, 1, config);
    let opened = client.wait_diagnostics(&[&composer_uri, &config_uri]);
    assert!(
        !diagnostics_empty(&opened[&composer_uri]),
        "{location}: opened"
    );
    client.change(&config_uri, 2, "validation:\n  store_compliance: false\n");
    let changed = client.wait_diagnostics(&[&composer_uri, &config_uri]);
    assert!(
        diagnostics_empty(&changed[&composer_uri]),
        "{location}: disabled"
    );
    client.change(&config_uri, 3, config);
    let changed = client.wait_diagnostics(&[&composer_uri, &config_uri]);
    assert!(
        !diagnostics_empty(&changed[&composer_uri]),
        "{location}: re-enabled"
    );

    compliance
        .index(&ParsedFile::new(
            config_path_text.clone(),
            b"validation: {}".to_vec(),
        ))
        .unwrap();
    client.notify(
        "textDocument/didClose",
        json!({"textDocument": {"uri": config_uri}}),
    );
    let closed = client.wait_diagnostics(&[&composer_uri, &config_uri]);
    assert!(
        diagnostics_empty(&closed[&composer_uri]),
        "{location}: closed"
    );
    compliance
        .index(&ParsedFile::new(
            config_path_text.clone(),
            config.as_bytes().to_vec(),
        ))
        .unwrap();
    let disk = client.wait_diagnostics(&[&composer_uri]);
    assert!(!diagnostics_empty(&disk[&composer_uri]), "{location}: disk");
    compliance.removed_files(&[config_path_text]).unwrap();
    let removed = client.wait_diagnostics(&[&composer_uri]);
    assert!(
        diagnostics_empty(&removed[&composer_uri]),
        "{location}: removed"
    );
    client.shutdown().unwrap();
    Indexer::close(compliance.as_ref()).unwrap();
}

#[test]
fn store_review_rules_apply_to_live_documents_and_follow_configuration() {
    use super::support::{workspace_server, write_file};
    for (configuration, hook, locale) in [
        (json!({}), Some(4), Some(2)),
        (
            json!({"diagnostics":{"rules":{"admin.component.inline-lifecycle":"warning"}}}),
            Some(2),
            Some(2),
        ),
        (
            json!({"diagnostics":{"rules":{"admin.component.inline-lifecycle":"off"}}}),
            None,
            Some(2),
        ),
        (json!({"domains":{"administration":false}}), None, None),
    ] {
        let project = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let root = project.path();
        write_file(
            root,
            "composer.json",
            r#"{"name":"acme/plugin","type":"shopware-platform-plugin","require":{"shopware/core":"6.7.0.0"}}"#,
        );
        let server = workspace_server(root, cache.path());
        let client = TestClient::start(&server);
        client.initialize(root, json!({"configuration":configuration}));
        client.wait_notification("shopware/indexingCompleted");
        let uri = file_uri(&root.join("src/Resources/app/administration/src/main.js"));
        client.open(
            &uri,
            1,
            "import de from './snippet/de-DE.json';
             Shopware.Locale.extend('de-DE', de);
             Component.register('acme', { created() { this.ready = true; } });",
        );
        let diagnostics = client.wait_diagnostics(&[&uri]);
        let severity = |code: &str| {
            diagnostics[&uri]["diagnostics"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|item| item["code"] == code)
                .and_then(|item| item["severity"].as_i64())
        };
        assert_eq!(
            severity("admin.component.inline-lifecycle"),
            hook,
            "{configuration}"
        );
        assert_eq!(
            severity("admin.locale.manual-registration"),
            locale,
            "{configuration}"
        );
        client.shutdown().unwrap();
    }
}
