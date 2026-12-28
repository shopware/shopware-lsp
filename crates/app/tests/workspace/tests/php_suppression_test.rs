//! Suppression comments apply to every inspection's PHP problems, not only
//! to analyzers that read them.

use serde_json::{Value, json};

use swlsp_lsp::Server;

use super::support::{TestClient, file_uri, workspace_server, write_file};

fn codes(publication: &Value, code: &str) -> Vec<u64> {
    publication["diagnostics"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["code"] == json!(code))
        .map(|item| item["range"]["start"]["line"].as_u64().unwrap())
        .collect()
}

#[test]
fn php_suppression_comments_hide_framework_diagnostics() {
    let cache = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.call(
        "initialize",
        json!({"rootUri": file_uri(root), "initializationOptions": {}, "capabilities": {}}),
    );
    let uri = file_uri(&root.join("Superglobals.php"));
    let source = "<?php\n\
        $_GET['reported'];\n\
        // @phpstan-ignore-next-line shopware.php.superglobal\n\
        $_GET['by code'];\n\
        // @phpstan-ignore shopware.noSuperGlobals (phpstan-shopware alias)\n\
        $_GET['by phpstan id'];\n\
        /** @phpstan-ignore-next-line */\n\
        $_GET['wildcard'];\n\
        // @phpstan-ignore-next-line php.unusedImport\n\
        $_GET['other code'];\n";
    client.open(&uri, 1, source);
    let publication = client.wait_diagnostics(&[&uri]).remove(&uri).unwrap();
    assert_eq!(
        codes(&publication, "shopware.php.superglobal"),
        [1, 9],
        "{publication}"
    );
}

#[test]
fn phpstan_shopware_ignore_above_attributes_hides_internal_extension_diagnostic() {
    let cache = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "vendor/shopware/core/InternalBase.php",
        "<?php\nnamespace Shopware\\Core;\n/** @internal */\nclass InternalBase {}\n",
    );
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let uri = file_uri(&root.join("src/Child.php"));
    let source = "<?php\n\
        use Shopware\\Core\\InternalBase;\n\
        // @phpstan-ignore shopware.internalClassExtends (intentional)\n\
        #[\\Attribute]\n\
        class SuppressedChild extends InternalBase {}\n\
        class ReportedChild extends InternalBase {}\n";
    client.open(&uri, 1, source);
    let publication = client.wait_diagnostics(&[&uri]).remove(&uri).unwrap();
    assert_eq!(
        codes(&publication, "shopware.php.internal.class_extension"),
        [5],
        "{publication}"
    );
}

#[test]
fn noinspection_comments_hide_twig_diagnostics() {
    let cache = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"name":"acme/plugin","type":"shopware-platform-plugin","require":{"shopware/core":"6.6.0.0"},"autoload":{"psr-4":{"Acme\\":"src/"}}}"#,
    );
    let page = write_file(
        root,
        "src/Resources/views/storefront/page.html.twig",
        "{% import _self as ui %}\n\
        {{ ui.missing() }}\n\
        {# @noinspection twig.macro.missing #}\n\
        {{ ui.missing() }}\n",
    );
    let server = Server::new(None, "", "test");
    server.configure_project_detection(true, false);
    server.set_workspace_factory(crate::workspace_factory_in(cache.path().to_path_buf()));
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let uri = file_uri(&page);
    client.open(&uri, 1, &std::fs::read_to_string(&page).unwrap());
    let publication = client.wait_diagnostics(&[&uri]).remove(&uri).unwrap();
    assert_eq!(
        codes(&publication, "twig.macro.missing"),
        [1],
        "{publication}"
    );
}

#[test]
fn suppressing_a_storefront_key_does_not_leave_a_second_translation_warning() {
    let cache = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(root, "translations/messages.en.yaml", "known: Known\n");
    write_file(
        root,
        ".config/shopware-lsp.yaml",
        "version: 1\ndiagnostics:\n  rules:\n    frontend.snippet.missing: warning\n",
    );
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let uri = file_uri(&root.join("src/Resources/views/storefront/page.html.twig"));
    client.open(
        &uri,
        1,
        "{{ 'meta.xmlLang'|trans|striptags }}\n\
        {# @noinspection frontend.snippet.missing #}\n\
        {{ 'meta.xmlLang'|trans }}\n",
    );
    let publication = client.wait_diagnostics(&[&uri]).remove(&uri).unwrap();
    assert_eq!(codes(&publication, "frontend.snippet.missing"), [0]);
    assert!(codes(&publication, "symfony.translation.key.missing").is_empty());
    let finding = publication["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["code"] == "frontend.snippet.missing")
        .unwrap();
    assert_eq!(finding["severity"], 2);
}
