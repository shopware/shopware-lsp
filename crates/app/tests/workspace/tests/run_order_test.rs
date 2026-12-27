//! "What runs here, and in what order?": the lookup and its code action.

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
        "core/Framework.php",
        "<?php
namespace Symfony\\Component\\EventDispatcher { interface EventSubscriberInterface {} }
namespace Shopware\\Core\\Framework\\Extensions { abstract class Extension {} }",
    ),
    (
        "core/Framework/DependencyInjection/CompilerPass/AutoconfigureCompilerPass.php",
        "<?php namespace Shopware\\Core\\Framework\\DependencyInjection\\CompilerPass;
use Shopware\\Core\\StepInterface;
class AutoconfigureCompilerPass {
    public function process($container): void {
        $container->registerForAutoconfiguration(StepInterface::class)->addTag('shop.step');
    }
}",
    ),
    (
        "core/Steps.php",
        "<?php namespace Shopware\\Core;
interface StepInterface {}
class First implements StepInterface {}
class Second implements StepInterface {}
class Runner {
    public function __construct(private iterable $steps) {}
    public function run(): void { foreach ($this->steps as $step) {} }
}
class RunExtension extends \\Shopware\\Core\\Framework\\Extensions\\Extension { public const NAME = 'run'; }
class DoneEvent {}
class Events { const STARTED = 'run.started'; const DONE = DoneEvent::class; }",
    ),
    (
        "core/CoreSubscriber.php",
        "<?php namespace Shopware\\Core;
use Symfony\\Component\\EventDispatcher\\EventSubscriberInterface;
class CoreSubscriber implements EventSubscriberInterface {
    public static function getSubscribedEvents(): array {
        return [Events::STARTED => [['late', -5], ['early', 10]], Events::DONE => 'done'];
    }
    public function late(): void {}
    public function early(): void {}
    public function done(): void {}
}",
    ),
    (
        "core/services.xml",
        r#"<container><services>
    <service id="Shopware\Core\Runner"><argument type="tagged_iterator" tag="shop.step"/></service>
    <service id="Shopware\Core\Second"><tag name="shop.step" priority="10"/></service>
    <service id="Shopware\Core\First"><tag name="shop.step" priority="20"/></service>
    <service id="Shopware\Core\CoreSubscriber"><tag name="kernel.event_subscriber"/></service>
</services></container>"#,
    ),
    (
        "src/Steps.php",
        "<?php namespace Acme;
use Shopware\\Core\\First;
use Shopware\\Core\\StepInterface;
use Symfony\\Component\\DependencyInjection\\Attribute\\AsDecorator;
use Symfony\\Component\\DependencyInjection\\Attribute\\AutoconfigureTag;
#[AsDecorator(decorates: First::class, priority: 5)]
class Inner implements StepInterface {}
#[AsDecorator(First::class)]
class Outer implements StepInterface {}
#[AutoconfigureTag('shop.step', ['priority' => 15])]
class Between implements StepInterface {}
class Last implements StepInterface {}",
    ),
    (
        "src/Listeners.php",
        "<?php namespace Acme;
use Shopware\\Core\\Events;
use Shopware\\Core\\DoneEvent;
use Shopware\\Core\\RunExtension;
use Symfony\\Component\\EventDispatcher\\Attribute\\AsEventListener;
use Symfony\\Component\\EventDispatcher\\EventSubscriberInterface;
class Listener {
    #[AsEventListener(event: Events::STARTED, priority: \\PHP_INT_MAX)]
    public function started(): void {}
    #[AsEventListener]
    public function done(DoneEvent $event): void {}
}
class Phases implements EventSubscriberInterface {
    public static function getSubscribedEvents(): array {
        $events = [RunExtension::NAME . '.pre' => 'before'];
        $events[RunExtension::NAME . '.post'] = ['after', 3];
        return $events;
    }
    public function before(): void {}
    public function after(): void {}
}
class Lost implements EventSubscriberInterface {
    public static function getSubscribedEvents(): array { return ['run.started' => 'never']; }
    public function never(): void {}
}
class Untagged implements EventSubscriberInterface {
    public static function getSubscribedEvents(): array { return ['run.started' => 'silent']; }
    public function silent(): void {}
}",
    ),
    (
        "src/services.yaml",
        "services:
    _defaults:
        autoconfigure: true
    Acme\\Inner: ~
    Acme\\Outer: ~
    Acme\\Between: ~
    Acme\\Last: ~
    Acme\\Listener: ~
    Acme\\Phases: ~
    Acme\\Untagged:
        autoconfigure: false
",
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
        Project::with(&[])
    }

    fn with(more: &[(&str, &str)]) -> Project {
        let root = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        for (path, source) in FILES.iter().chain(more) {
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
                "command": "shopware/run-order/get",
                "arguments": [{"target": target}],
            }),
        )
    }

    /// The title and target of the action at `needle` in a file.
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
            (command["command"] == "shopware.showRunOrder").then(|| {
                assert_eq!(command["arguments"][1], uri);
                (
                    action["title"].as_str().unwrap().to_owned(),
                    command["arguments"][0].as_str().unwrap().to_owned(),
                )
            })
        })
    }
}

impl Project {
    /// The lenses of a file as `line title -> target`.
    fn lenses(&self, path: &str) -> Vec<String> {
        let source = FILES.iter().find(|(name, _)| *name == path).unwrap().1;
        let uri = file_uri(&self.root.path().join(path));
        self.client.open(&uri, 1, source);
        let lenses = self.client.call(
            "textDocument/codeLens",
            json!({"textDocument": {"uri": uri}}),
        );
        lenses
            .as_array()
            .unwrap()
            .iter()
            .filter(|lens| lens["command"]["command"] == "shopware.showRunOrder")
            .map(|lens| {
                let command = &lens["command"];
                assert_eq!(command["arguments"][1], uri);
                format!(
                    "{} {} -> {}",
                    lens["range"]["start"]["line"].as_u64().unwrap() + 1,
                    command["title"].as_str().unwrap(),
                    command["arguments"][0].as_str().unwrap()
                )
            })
            .collect()
    }
}

/// The entries of a chain as `Class::method priority`.
fn entries(found: &Value, name: &str) -> Vec<String> {
    let chains = found["chains"].as_array().unwrap();
    let chain = chains.iter().find(|chain| chain["name"] == name);
    let chain = chain.unwrap_or_else(|| panic!("no chain {name} in {found}"));
    describe(&chain["entries"])
}

fn describe(entries: &Value) -> Vec<String> {
    entries
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            let class = entry["className"].as_str().unwrap();
            let mut text = class.rsplit('\\').next().unwrap().to_owned();
            if let Some(method) = entry["method"].as_str() {
                text = format!("{text}::{method}");
            }
            match entry["priority"].as_i64() {
                Some(priority) => format!("{text} {priority}"),
                None => text,
            }
        })
        .collect()
}

#[test]
fn a_tag_lists_its_services_with_decorators_in_place() {
    let project = Project::open();
    let found = project.get("shop.step");
    assert_eq!(found["target"]["kind"], "tag");
    let steps = ["Outer 20", "Between 15", "Second 10", "Last 0"];
    assert_eq!(entries(&found, "shop.step"), steps, "{found}");
    let outer = &found["chains"][0]["entries"][0];
    assert_eq!(
        outer["wraps"],
        json!(["Acme\\Inner", "Shopware\\Core\\First"])
    );
    assert_eq!(outer["own"], true);
    assert_eq!(outer["line"], 9);
    assert_eq!(outer["registeredLine"], 5);

    // The service that iterates over the tag leads to it, and so does a step.
    for target in ["Shopware\\Core\\Runner", "Acme\\Between"] {
        assert_eq!(entries(&project.get(target), "shop.step"), steps);
    }
}

#[test]
fn decorators_are_listed_outermost_first() {
    let project = Project::open();
    for target in ["Shopware\\Core\\First", "Acme\\Inner"] {
        let found = project.get(target);
        assert_eq!(
            entries(&found, "Shopware\\Core\\First"),
            ["Outer 0", "Inner 5", "First"],
            "{found}"
        );
    }
}

#[test]
fn an_event_lists_its_listeners_and_those_that_never_run() {
    let project = Project::open();
    for target in ["run.started", "Shopware\\Core\\Events::STARTED"] {
        let found = project.get(target);
        assert_eq!(
            entries(&found, "run.started"),
            [
                &format!("Listener::started {}", i64::MAX),
                "CoreSubscriber::early 10",
                "CoreSubscriber::late -5",
            ],
            "{found}"
        );
        let inactive = &found["chains"][0]["inactive"];
        assert_eq!(describe(inactive), ["Lost::never 0", "Untagged::silent 0"]);
        assert!(inactive[1]["reason"].as_str().unwrap().contains("autocon"));
    }

    // Subscribed through a constant with the class name of the event. The
    // tag of an attribute is added before every subscriber.
    let done = project.get("Shopware\\Core\\DoneEvent");
    assert_eq!(
        entries(&done, "Shopware\\Core\\DoneEvent"),
        ["Listener::done 0", "CoreSubscriber::done 0"]
    );

    let extension = project.get("Shopware\\Core\\RunExtension");
    assert_eq!(entries(&extension, "run.pre"), ["Phases::before 0"]);
    assert_eq!(entries(&extension, "run.post"), ["Phases::after 3"]);
    assert_eq!(extension["notes"][0], "Nothing listens to run.error.");

    let unknown = project.get("run.startet");
    assert_eq!(unknown["similar"][0], "run.started");
    assert!(unknown.get("chains").is_none());
}

#[test]
fn equal_priorities_of_different_files_are_marked() {
    let project = Project::open();
    // `Between` and `Last` are registered in one file, `Second` in another.
    let found = project.get("shop.step");
    let uncertain = |found: &Value| {
        let entries = found["chains"][0]["entries"].as_array().unwrap();
        entries
            .iter()
            .map(|entry| entry["orderUncertain"] == true)
            .collect::<Vec<_>>()
    };
    assert_eq!(uncertain(&found), [false; 4]);

    let project = Project::with(&[(
        "src/other.yaml",
        "services:\n    Acme\\Other:\n        class: Acme\\Last\n        tags: [{ name: shop.step }]\n",
    )]);
    let found = project.get("shop.step");
    assert_eq!(uncertain(&found), [false, false, false, true, true]);
}

#[test]
fn the_code_action_opens_the_chain_at_the_cursor() {
    let project = Project::open();
    let title = |name: &str| format!("Shopware: What runs for {name}, in what order?");
    assert_eq!(
        project.action("core/services.xml", "shop.step"),
        Some((title("shop.step"), "shop.step".to_owned()))
    );
    assert_eq!(
        project.action("src/Listeners.php", "run.started"),
        Some((title("run.started"), "run.started".to_owned()))
    );
    assert_eq!(
        project
            .action("core/Steps.php", "Runner {")
            .map(|(title, _)| title),
        Some(title("Runner"))
    );
    // Nothing runs around an event class nobody listens to.
    assert_eq!(project.action("core/Steps.php", "Events {"), None);
}

#[test]
fn code_lenses_tell_the_place_of_a_class_and_its_listeners() {
    let project = Project::open();
    assert_eq!(
        project.lenses("src/Steps.php"),
        [
            "7 2nd of 2 decorators of First -> Shopware\\Core\\First",
            "7 Runs 1st of 4 in shop.step -> shop.step",
            "9 1st of 2 decorators of First -> Shopware\\Core\\First",
            "9 Runs 1st of 4 in shop.step -> shop.step",
            "11 Runs 2nd of 4 in shop.step -> shop.step",
            "12 Runs 4th of 4 in shop.step -> shop.step",
        ]
    );
    assert_eq!(
        project.lenses("src/Listeners.php"),
        [
            "9 Runs 1st of 3 for run.started -> run.started",
            "11 Runs 1st of 2 for DoneEvent -> Shopware\\Core\\DoneEvent",
            "24 Never runs: No service is registered for the class -> run.started",
            "28 Never runs: The service Acme\\Untagged has neither autoconfigure nor the tag \
             kernel.event_subscriber -> run.started",
        ]
    );
    // The abstract extension and the service that runs the steps have none.
    assert_eq!(
        project.lenses("core/Steps.php"),
        [
            "3 Runs 1st of 4 in shop.step -> shop.step",
            "3 Wrapped by 2 decorators -> Shopware\\Core\\First",
            "4 Runs 3rd of 4 in shop.step -> shop.step",
        ]
    );
}
