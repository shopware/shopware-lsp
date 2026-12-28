use std::fs;
use std::path::Path;

use serde_json::{Map, Value, json};
use swlsp_uriutil::file_uri;
use tempfile::TempDir;

use super::{ctx, edit_text, index_source, path_string, php_index, raw};
use crate::scaffold::{Provider, ShopwareRequest, ShopwareResponse};

fn provider(root: &Path) -> Provider {
    Provider::new(&path_string(root), None, None, None)
}

fn create(
    provider: &Provider,
    kind: &str,
    directory: &Path,
    name: &str,
    options: Value,
) -> crate::scaffold::Result<ShopwareResponse> {
    let options: Map<String, Value> = match options {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    let request = ShopwareRequest {
        kind: kind.to_owned(),
        directory_uri: file_uri(&path_string(directory)),
        name: name.to_owned(),
        options,
    };
    provider.create_shopware(&ctx(), Some(&raw(&request)))
}

fn base_name(uri: &str) -> &str {
    uri.rsplit('/').next().unwrap_or(uri)
}

#[test]
fn kinds_produce_validated_atomic_edits() {
    let root = TempDir::new().unwrap();
    let provider = provider(root.path());
    for kind in [
        "plugin",
        "system-config",
        "scheduled-task",
        "migration",
        "app",
        "app-custom-entities",
        "app-cms",
        "app-script",
        "admin-component",
        "admin-module",
        "cms-block",
        "cms-element",
    ] {
        let directory = root.path().join(kind);
        fs::create_dir_all(&directory).unwrap();
        if kind == "admin-component" || kind == "admin-module" {
            fs::write(directory.join("main.js"), "// entry\n").unwrap();
        }
        let response = create(
            &provider,
            kind,
            &directory,
            "acme-example",
            json!({"namespace": "Acme\\Example", "timestamp": "1700000000", "hook": "product-page-loaded"}),
        )
        .unwrap_or_else(|error| panic!("{kind}: {error}"));
        let edit = response.edit.expect("edit");
        assert!(!edit.document_changes.is_empty(), "{kind}");
        assert!(!response.primary_file_uri.is_empty(), "{kind}");
    }
}

#[test]
fn plugin_scaffold_creates_yaml_service_configuration() {
    let root = TempDir::new().unwrap();
    let provider = provider(root.path());
    let response = create(
        &provider,
        "plugin",
        root.path(),
        "FroshTools",
        json!({"namespace": "Frosh\\Tools"}),
    )
    .unwrap();
    let mut service_path = String::new();
    let mut service_source = String::new();
    for change in &response.edit.unwrap().document_changes {
        let uri = change
            .text_document
            .as_ref()
            .map_or(change.uri.as_str(), |document| document.uri.as_str());
        if base_name(uri) != "services.yaml" {
            assert_ne!(base_name(uri), "services.xml");
            continue;
        }
        service_path = uri.to_owned();
        for edit in &change.edits {
            service_source.push_str(&edit.new_text);
        }
    }
    assert!(service_path.contains("FroshTools/src/Resources/config/services.yaml"));
    assert!(service_source.contains("Frosh\\Tools\\:"));
    assert!(service_source.contains("autoconfigure: true"));
}

#[test]
fn rejects_collisions_before_returning_edit() {
    let root = TempDir::new().unwrap();
    fs::write(root.path().join("manifest.xml"), "existing").unwrap();
    let provider = provider(root.path());
    // The custom entities target differs from manifest.xml and remains valid.
    create(
        &provider,
        "app-custom-entities",
        root.path(),
        "existing",
        Value::Null,
    )
    .unwrap();

    let config = root.path().join("Resources/config/config.xml");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(&config, "existing").unwrap();
    assert!(
        create(
            &provider,
            "system-config",
            root.path(),
            "existing",
            Value::Null
        )
        .is_err()
    );
}

#[test]
fn creates_admin_override_and_entrypoint() {
    let root = TempDir::new().unwrap();
    let provider = provider(root.path());
    let response = create(
        &provider,
        "admin-component",
        root.path(),
        "sw-product-list-custom",
        json!({
            "mode": "extend",
            "target": "sw-product-list",
            "method": "loadProducts",
            "methodGroup": "methods",
            "parameters": "criteria, context",
        }),
    )
    .unwrap();
    let edit = response.edit.unwrap();
    let created_main = edit
        .document_changes
        .iter()
        .any(|change| base_name(&change.uri) == "main.js");
    let generated = edit_text(&edit);
    assert!(created_main);
    assert!(generated.contains("Component.extend('sw-product-list-custom', 'sw-product-list'"));
    assert!(generated.contains("loadProducts(criteria, context)"));
    assert!(generated.contains("this.$super('loadProducts', criteria, context)"));
}

#[test]
fn creates_event_listener() {
    let root = TempDir::new().unwrap();
    let provider = provider(root.path());
    let response = create(
        &provider,
        "event-listener",
        root.path(),
        "ProductLoadedEventListener",
        json!({
            "namespace": "Acme\\Example\\EventListener",
            "event": "Shopware\\Core\\Content\\Product\\ProductLoadedEvent",
        }),
    )
    .unwrap();
    assert!(
        response
            .primary_file_uri
            .contains("ProductLoadedEventListener.php")
    );
    let generated = edit_text(&response.edit.unwrap());
    assert!(generated.contains("#[AsEventListener]"));
    assert!(generated.contains("ProductLoadedEvent $event"));
}

#[test]
fn event_listener_names_the_event() {
    let root = TempDir::new().unwrap();
    let provider = provider(root.path());
    let generate = |name: &str| {
        create(
            &provider,
            "event-listener",
            root.path(),
            "MailListener",
            json!({
                "namespace": "Acme",
                "event": "Shopware\\Core\\MailEvent",
                "eventName": name,
            }),
        )
        .map(|response| edit_text(&response.edit.unwrap()))
    };
    let constant = generate("Shopware\\Core\\MailEvents::SENT").unwrap();
    assert!(constant.contains("use Shopware\\Core\\MailEvents;\n"));
    assert!(constant.contains("#[AsEventListener(event: MailEvents::SENT)]"));
    let literal = generate("mail.sent").unwrap();
    assert!(literal.contains("#[AsEventListener(event: 'mail.sent')]"));
    assert!(generate("x')] evil").is_err());
}

#[test]
fn creates_extension_subscriber() {
    let root = TempDir::new().unwrap();
    let provider = provider(root.path());
    let generate = |phase: &str| {
        create(
            &provider,
            "extension-subscriber",
            root.path(),
            "ProductDetailSubscriber",
            json!({
                "namespace": "Acme",
                "extension": "Shopware\\Core\\ProductDetailExtension",
                "phase": phase,
            }),
        )
        .map(|response| edit_text(&response.edit.unwrap()))
    };
    assert_eq!(
        generate("post").unwrap(),
        r#"<?php declare(strict_types=1);

namespace Acme;

use Shopware\Core\ProductDetailExtension;
use Symfony\Component\EventDispatcher\EventSubscriberInterface;

class ProductDetailSubscriber implements EventSubscriberInterface
{
    public static function getSubscribedEvents(): array
    {
        return [
            ProductDetailExtension::onPost() => 'after',
        ];
    }

    public function after(ProductDetailExtension $extension): void
    {
        // Read or change $extension->result here.
    }
}
"#
    );
    assert!(generate("pre").unwrap().contains("::onPre() => 'before'"));
    assert!(
        generate("error")
            .unwrap()
            .contains("::onError() => 'onError'")
    );
    assert!(generate("later").is_err());
}

#[test]
fn extension_subscriber_of_an_older_shopware_joins_the_event_name() {
    let root = TempDir::new().unwrap();
    let cache = TempDir::new().unwrap();
    let php = php_index(cache.path());
    index_source(
        &php,
        root.path().join("Extension.php"),
        "<?php namespace Shopware\\Core; class ProductDetailExtension { const NAME = 'product'; }",
    );
    let provider = Provider::new(&path_string(root.path()), Some(php), None, None);
    let response = create(
        &provider,
        "extension-subscriber",
        root.path(),
        "ProductDetailSubscriber",
        json!({"namespace": "Acme", "extension": "Shopware\\Core\\ProductDetailExtension"}),
    )
    .unwrap();
    assert!(
        edit_text(&response.edit.unwrap())
            .contains("ProductDetailExtension::NAME . '.pre' => 'before'")
    );
}

#[test]
fn creates_service_decorator() {
    let root = TempDir::new().unwrap();
    let cache = TempDir::new().unwrap();
    let php = php_index(cache.path());
    // The defaults are read from the file.
    let path = root.path().join("AbstractRoute.php");
    let source = r#"<?php namespace Shopware\Core;
use Shopware\Core\Pdf\Renderer;
abstract class AbstractRoute {
    const LIMIT = 5;
    abstract protected function getDecorated(): self;
    abstract public function load(?string $id, int|Criteria $criteria, string $type = Renderer::TYPE, int $limit = self::LIMIT, array &$more = [], string ...$rest): Response;
    abstract public function clear(): void;
}
class Route extends AbstractRoute {}
"#;
    fs::write(&path, source).unwrap();
    index_source(&php, &path, source);
    let provider = Provider::new(&path_string(root.path()), Some(php), None, None);
    let generate = |service: &str, contract: &str| {
        create(
            &provider,
            "service-decorator",
            root.path(),
            "RouteDecorator",
            json!({"namespace": "Acme", "service": service, "contract": contract}),
        )
        .map(|response| edit_text(&response.edit.unwrap()))
    };
    assert_eq!(
        generate("Shopware\\Core\\Route", "Shopware\\Core\\AbstractRoute").unwrap(),
        r#"<?php declare(strict_types=1);

namespace Acme;

use Shopware\Core\AbstractRoute;
use Shopware\Core\Criteria;
use Shopware\Core\Pdf\Renderer;
use Shopware\Core\Response;
use Shopware\Core\Route;
use Symfony\Component\DependencyInjection\Attribute\AsDecorator;
use Symfony\Component\DependencyInjection\Attribute\AutowireDecorated;

#[AsDecorator(decorates: Route::class)]
class RouteDecorator extends AbstractRoute
{
    public function __construct(
        #[AutowireDecorated]
        private readonly AbstractRoute $decorated,
    ) {
    }

    protected function getDecorated(): AbstractRoute
    {
        return $this->decorated;
    }

    public function load(?string $id, Criteria|int $criteria, string $type = Renderer::TYPE, int $limit = AbstractRoute::LIMIT, array &$more = [], string ...$rest): Response
    {
        return $this->decorated->load($id, $criteria, $type, $limit, $more, ...$rest);
    }

    public function clear(): void
    {
        $this->decorated->clear();
    }
}
"#
    );
    assert!(
        generate("acme.route", "Shopware\\Core\\AbstractRoute")
            .unwrap()
            .contains("#[AsDecorator(decorates: 'acme.route')]")
    );
    assert!(generate("acme.route", "Shopware\\Core\\Missing").is_err());
}

#[test]
fn appends_import_to_existing_main_js() {
    let root = TempDir::new().unwrap();
    fs::write(root.path().join("main.js"), "import './existing';").unwrap();
    let provider = provider(root.path());
    let response = create(
        &provider,
        "admin-module",
        root.path(),
        "acme-module",
        Value::Null,
    )
    .unwrap();
    let edit = response.edit.unwrap();
    let main = edit
        .document_changes
        .iter()
        .find(|change| {
            change
                .text_document
                .as_ref()
                .is_some_and(|document| base_name(&document.uri) == "main.js")
        })
        .expect("main.js update");
    assert_eq!(main.edits[0].new_text, "\nimport './module/acme-module';\n");
}

/// The paths `kind` writes when it is created in `directory` of a plugin.
fn targets(kind: &str, directory: &str) -> Vec<String> {
    let root = TempDir::new().unwrap();
    let plugin = root.path().join("custom/plugins/AcmeBlog");
    fs::create_dir_all(plugin.join("src")).unwrap();
    fs::create_dir_all(plugin.join(directory)).unwrap();
    fs::write(
        plugin.join("composer.json"),
        r#"{"name": "acme/blog", "type": "shopware-platform-plugin",
            "autoload": {"psr-4": {"Acme\\Blog\\": "src/"}}}"#,
    )
    .unwrap();
    let response = create(
        &provider(root.path()),
        kind,
        &plugin.join(directory),
        "acme-example",
        json!({"timestamp": "1700000000"}),
    )
    .unwrap_or_else(|error| panic!("{kind}: {error}"));
    let prefix = file_uri(&path_string(&plugin)) + "/";
    let mut result: Vec<String> = response
        .edit
        .unwrap()
        .document_changes
        .iter()
        .filter(|change| change.kind == "create")
        .map(|change| change.uri.strip_prefix(&prefix).unwrap().to_owned())
        .collect();
    result.sort();
    result
}

#[test]
fn artifacts_of_a_plugin_go_where_shopware_finds_them() {
    const ADMIN: &str = "src/Resources/app/administration/src";
    for directory in ["", "src"] {
        assert_eq!(
            targets("migration", directory),
            ["src/Migration/Migration1700000000AcmeExample.php"]
        );
        assert_eq!(
            targets("system-config", directory),
            ["src/Resources/config/config.xml"]
        );
        for (kind, index) in [
            ("admin-component", "component/acme-example/index.js"),
            ("admin-module", "module/acme-example/index.js"),
            ("cms-block", "module/sw-cms/blocks/acme-example/index.js"),
            (
                "cms-element",
                "module/sw-cms/elements/acme-example/index.js",
            ),
        ] {
            let written = targets(kind, directory);
            assert!(written.contains(&format!("{ADMIN}/main.js")), "{written:?}");
            assert!(written.contains(&format!("{ADMIN}/{index}")), "{written:?}");
        }
    }
    // Naming the directory the kind creates does not nest it.
    assert_eq!(
        targets("migration", "src/Migration"),
        ["src/Migration/Migration1700000000AcmeExample.php"]
    );
    // Any other directory is the choice of the caller.
    assert_eq!(
        targets("system-config", "src/Custom"),
        ["src/Custom/Resources/config/config.xml"]
    );
}
