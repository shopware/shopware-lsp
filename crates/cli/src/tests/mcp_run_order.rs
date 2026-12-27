//! The tool that answers "what runs here, and in what order?".

use serde_json::json;

use super::common::{McpClient, path, temp_dir, write};
use super::mcp_extension_points::assert_declared;

const TOOL: &str = "shopware_run_order";

fn project() -> tempfile::TempDir {
    let root = temp_dir();
    for (file, source) in [
        (
            "composer.json",
            r#"{"autoload":{"psr-4":{"Acme\\":"src/"}}}"#,
        ),
        (
            "core/Mailer.php",
            "<?php namespace Shopware\\Core;
class Mailer {}",
        ),
        (
            "core/services.xml",
            r#"<container><services>
    <service id="Shopware\Core\Mailer"><tag name="mail.sender"/></service>
</services></container>"#,
        ),
        (
            "src/Mail.php",
            "<?php namespace Acme;
class Decorator {}
class Listener { public function run(): void {} }
class Lost implements \\Symfony\\Component\\EventDispatcher\\EventSubscriberInterface {
    public static function getSubscribedEvents(): array { return ['mail.sent' => 'run']; }
    public function run(): void {}
}",
        ),
        (
            "src/services.xml",
            r#"<container><services>
    <service id="Acme\Decorator" decorates="Shopware\Core\Mailer"/>
    <service id="Acme\Listener">
        <tag name="kernel.event_listener" event="mail.sent" method="run" priority="7"/>
    </service>
    <service id="acme.second" class="Acme\Decorator"><tag name="mail.sender" priority="%unknown%"/></service>
</services></container>"#,
        ),
    ] {
        write(&path(root.path(), file), source);
    }
    root
}

#[test]
fn mcp_run_order_lists_every_kind_of_chain() {
    let root = project();
    let mut client = McpClient::connect(root.path());
    let tools = client.list_tools();
    let tool = tools.iter().find(|tool| tool["name"] == TOOL).unwrap();

    let service = client.call_ok(TOOL, json!({"target": "Shopware\\Core\\Mailer"}));
    let chain = &service["chains"][0];
    assert_eq!(chain["kind"], "decoration", "{service}");
    assert_eq!(chain["entries"][0]["className"], "Acme\\Decorator");
    assert_eq!(chain["entries"][0]["registeredPath"], "src/services.xml");
    assert_eq!(chain["entries"][0]["registeredLine"], 2);
    assert_eq!(chain["entries"][1]["path"], "core/Mailer.php");

    let event = client.call_ok(TOOL, json!({"target": "mail.sent"}));
    let chain = &event["chains"][0];
    assert_eq!(chain["entries"][0]["priority"], 7, "{event}");
    assert_eq!(chain["entries"][0]["line"], 3);
    assert_eq!(chain["inactive"][0]["className"], "Acme\\Lost");

    let tag = client.call_ok(TOOL, json!({"target": "mail.sender"}));
    assert_eq!(tag["chains"][0]["entries"].as_array().unwrap().len(), 2);

    // Every member of the results is declared in the output schema.
    for found in [service, event, tag] {
        assert_declared(&found, &tool["outputSchema"]);
    }

    let unknown = client.call_tool(TOOL, json!({"target": "mail.sendr"}));
    assert!(unknown.is_error);
    assert!(unknown.text.contains("mail.sender"), "{}", unknown.text);
}

#[test]
fn mcp_run_order_respects_configuration() {
    for configuration in [
        "domains:\n  symfony.services: false\n",
        "features:\n  commands: false\n",
        "mcp:\n  tools:\n    shopware_run_order: false\n",
    ] {
        let root = temp_dir();
        write(
            &path(root.path(), ".config/shopware-lsp.yaml"),
            &format!("version: 1\n{configuration}"),
        );
        let mut client = McpClient::connect(root.path());
        assert!(
            !client.tool_names().contains(&TOOL.to_owned()),
            "{configuration}"
        );
    }
}
