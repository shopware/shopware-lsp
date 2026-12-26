//! "How do I change this?": the lookup and its code action.

use std::fs;

use serde_json::{Value, json};
use swlsp_lsp::Server;

use super::support::{TestClient, file_uri};
use crate::workspace_factory_in;

const FILES: &[(&str, &str)] = &[
    (".config/shopware-lsp.yaml", "version: 1\n"),
    (
        "composer.json",
        r#"{"autoload":{"psr-4":{"Shopware\\Core\\":"core/","Acme\\":"src/"}}}"#,
    ),
    (
        "core/Extension.php",
        "<?php namespace Shopware\\Core\\Framework\\Extensions;
/** @template T */
abstract class Extension {
    public mixed $result = null;
    public static function onPre(): string {}
    public static function onPost(): string {}
}",
    ),
    (
        "core/ItemRouteExtension.php",
        "<?php namespace Shopware\\Core;
/** @extends Extension<ItemResponse> */
final class ItemRouteExtension extends \\Shopware\\Core\\Framework\\Extensions\\Extension {
    public const NAME = 'item-route';
    public function __construct(public readonly string $itemId, public readonly array $context) {}
}",
    ),
    (
        "core/Events.php",
        "<?php namespace Shopware\\Core;
class ItemLoadedEvent {}
class ItemSavedEvent {}
/** @internal */ class SecretEvent {}
class ItemEvents { const SAVED = 'item.saved'; }",
    ),
    (
        "core/AbstractItemRoute.php",
        "<?php namespace Shopware\\Core;
abstract class AbstractItemRoute {
    abstract public function getDecorated(): AbstractItemRoute;
    abstract public function load(string $itemId): array;
}",
    ),
    (
        "core/ItemRoute.php",
        "<?php namespace Shopware\\Core;

use Shopware\\Core\\Framework\\Extensions\\ExtensionDispatcher;
use Symfony\\Component\\Routing\\Attribute\\Route;
use Symfony\\Contracts\\EventDispatcher\\EventDispatcherInterface;

class ItemRoute extends AbstractItemRoute {
    public function __construct(private readonly EventDispatcherInterface $dispatcher, private readonly ExtensionDispatcher $extensions) {}
    public function getDecorated(): AbstractItemRoute {}

    #[Route(path: '/store-api/item/{itemId}', name: 'store-api.item.detail')]
    public function load(string $itemId): array
    {
        return $this->extensions->publish(ItemRouteExtension::NAME, new ItemRouteExtension($itemId, []), $this->_load(...));
    }

    private function _load(string $itemId): array
    {
        $this->dispatcher->dispatch(new ItemLoadedEvent());
        $this->dispatcher->dispatch(new SecretEvent());
        return [];
    }

    public function save(string $name): void
    {
        $this->dispatcher->dispatch(new ItemSavedEvent(), ItemEvents::SAVED);
        $this->dispatcher->dispatch(new ItemSavedEvent(), $name);
    }
}",
    ),
    (
        "core/services.xml",
        r#"<container><services>
    <service id="Shopware\Core\ItemRoute"/>
    <service id="acme.item_route" class="Acme\ItemRouteDecorator" decorates="Shopware\Core\ItemRoute"/>
</services></container>"#,
    ),
    (
        "src/ItemRouteDecorator.php",
        "<?php namespace Acme;
use Shopware\\Core\\AbstractItemRoute;
use Shopware\\Core\\ItemRoute;
class ItemRouteDecorator extends AbstractItemRoute {
    public function getDecorated(): AbstractItemRoute {}
    public function load(string $itemId): array { return []; }
}",
    ),
    (
        "src/Links.php",
        "<?php namespace Acme;
use Symfony\\Component\\Routing\\Generator\\UrlGeneratorInterface;
class Links {
    public function __construct(private \\Shopware\\Core\\AbstractItemRoute $route) {}
    public function url(UrlGeneratorInterface $router): string { return $router->generate('store-api.item.detail'); }
}",
    ),
];

struct Project {
    root: tempfile::TempDir,
    _cache: tempfile::TempDir,
    client: TestClient,
    _server: Server,
}

impl Project {
    fn open() -> Project {
        let root = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        for (path, source) in FILES {
            let path = root.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, source).unwrap();
        }
        let server = Server::new(None, "", "test");
        server.set_workspace_factory(workspace_factory_in(cache.path().to_path_buf()));
        let client = TestClient::start(&server);
        client.initialize(root.path(), json!({}));
        client.wait_notification("shopware/indexingCompleted");
        Project {
            root,
            _cache: cache,
            client,
            _server: server,
        }
    }

    fn get(&self, target: &str) -> Value {
        self.client.call(
            "workspace/executeCommand",
            json!({
                "command": "shopware/extension-points/get",
                "arguments": [{"target": target}],
            }),
        )
    }

    /// The arguments of the action at `needle` in a file.
    fn action(&self, path: &str, needle: &str) -> Option<(String, String)> {
        let source = FILES.iter().find(|(name, _)| *name == path).unwrap().1;
        let uri = file_uri(&self.root.path().join(path));
        self.client.open(&uri, 1, source);
        let before = &source[..source.find(needle).unwrap() + 1];
        let position = json!({
            "line": before.matches('\n').count(),
            "character": before.rsplit('\n').next().unwrap().len(),
        });
        let actions = self.client.call(
            "textDocument/codeAction",
            json!({
                "textDocument": {"uri": uri},
                "range": {"start": position, "end": position},
                "context": {"diagnostics": [], "only": ["refactor.rewrite"]},
            }),
        );
        actions.as_array()?.iter().find_map(|action| {
            let command = &action["command"];
            (command["command"] == "shopware.showExtensionPoints").then(|| {
                assert_eq!(command["arguments"][1], uri);
                (
                    action["title"].as_str().unwrap().to_owned(),
                    command["arguments"][0].as_str().unwrap().to_owned(),
                )
            })
        })
    }
}

fn kinds(found: &Value) -> Vec<(&str, &str)> {
    found["ways"]
        .as_array()
        .unwrap()
        .iter()
        .map(|way| {
            let class = way["className"].as_str().unwrap();
            (
                way["kind"].as_str().unwrap(),
                class.rsplit('\\').next().unwrap(),
            )
        })
        .collect()
}

#[test]
fn lists_the_ways_to_change_a_route_or_service() {
    let project = Project::open();
    let found = project.get("store-api.item.detail");
    assert_eq!(found["target"]["className"], "Shopware\\Core\\ItemRoute");
    assert_eq!(found["target"]["method"], "load");
    // `_load` is reached through a first-class callable; the event nobody
    // outside may use is left out, and so is what save() publishes.
    let load = [
        ("extension", "ItemRouteExtension"),
        ("event", "ItemLoadedEvent"),
        ("decorate", "AbstractItemRoute"),
    ];
    assert_eq!(kinds(&found), load, "{found}");
    let extension = &found["ways"][0];
    assert_eq!(extension["publishedBy"], "Shopware\\Core\\ItemRoute::load");
    assert_eq!(extension["publishedLine"], 14);
    assert_eq!(
        extension["parameters"],
        json!([
            {"name": "itemId", "type": "string"},
            {"name": "context", "type": "array"},
        ])
    );
    // This Shopware has no error phase.
    let phases: Vec<_> = extension["scaffolds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|scaffold| scaffold["options"]["phase"].as_str().unwrap())
        .collect();
    assert_eq!(phases, ["pre", "post"]);
    let decorate = &found["ways"][2];
    assert_eq!(decorate["decoratedBy"], json!(["acme.item_route"]));
    assert_eq!(
        decorate["scaffolds"][0]["options"],
        json!({
            "service": "Shopware\\Core\\ItemRoute",
            "contract": "Shopware\\Core\\AbstractItemRoute",
        })
    );

    // The path of the route names it too, and a class with its method.
    for target in [
        "/store-api/item/{itemId}",
        "Shopware\\Core\\ItemRoute::load",
        "Shopware\\Core\\AbstractItemRoute::load()",
    ] {
        assert_eq!(kinds(&project.get(target)), load, "{target}");
    }
    // A class lists everything, and its decorator leads to it.
    for target in [
        "Shopware\\Core\\ItemRoute",
        "Shopware\\Core\\AbstractItemRoute",
        "acme.item_route",
    ] {
        let found = project.get(target);
        assert_eq!(found["target"]["service"], "Shopware\\Core\\ItemRoute");
        let ways = found["ways"].as_array().unwrap();
        let saved: Vec<_> = ways
            .iter()
            .filter(|way| way["className"] == "Shopware\\Core\\ItemSavedEvent")
            .collect();
        assert_eq!(saved.len(), 2, "{target}: {found}");
        assert_eq!(saved[0]["eventName"], "Shopware\\Core\\ItemEvents::SAVED");
        assert_eq!(
            saved[0]["scaffolds"][0]["options"]["eventName"],
            saved[0]["eventName"]
        );
        // The other name is only known at runtime.
        assert_eq!(saved[1]["scaffolds"], json!([]));
        assert!(found["notes"][0].as_str().unwrap().contains("at runtime"));
    }

    let unknown = project.get("store-api.item.detial");
    assert_eq!(unknown["similar"][0], "store-api.item.detail");
    assert!(unknown.get("ways").is_none());
}

#[test]
fn the_code_action_opens_them_for_the_target_at_the_cursor() {
    let project = Project::open();
    let load = Some((
        "Shopware: How do I change ItemRoute::load()?".to_owned(),
        "store-api.item.detail".to_owned(),
    ));
    assert_eq!(project.action("src/Links.php", "store-api"), load);
    assert_eq!(
        project.action("core/ItemRoute.php", "load(string"),
        load.map(|(title, _)| (title, "Shopware\\Core\\ItemRoute::load".to_owned()))
    );
    assert_eq!(
        project.action("src/Links.php", "AbstractItemRoute $"),
        Some((
            "Shopware: How do I change ItemRoute?".to_owned(),
            "Shopware\\Core\\AbstractItemRoute".to_owned()
        ))
    );
    // Nothing for one's own class, nor for a class nothing publishes.
    assert_eq!(
        project.action("src/ItemRouteDecorator.php", "ItemRouteDecorator"),
        None
    );
    assert_eq!(project.action("core/Events.php", "ItemLoadedEvent"), None);
}
