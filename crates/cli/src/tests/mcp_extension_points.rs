//! The tool that answers "how do I change this?".
use std::fs;

use serde_json::{Value, json};

use super::common::{McpClient, path, temp_dir, write};

const TOOL: &str = "shopware_extension_points";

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
use Symfony\\Contracts\\EventDispatcher\\EventDispatcherInterface;
class MailEvent {}
abstract class AbstractMailer {
    abstract public function getDecorated(): AbstractMailer;
    abstract public function send(string $to): bool;
}
class Mailer extends AbstractMailer {
    public function __construct(private EventDispatcherInterface $dispatcher) {}
    public function getDecorated(): AbstractMailer {}
    public function send(string $to): bool {
        $this->dispatcher->dispatch(new MailEvent(), 'mail.sent');
        return true;
    }
}",
        ),
        (
            "core/services.xml",
            r#"<container><services><service id="Shopware\Core\Mailer"/></services></container>"#,
        ),
    ] {
        write(&path(root.path(), file), source);
    }
    fs::create_dir_all(root.path().join("src")).unwrap();
    root
}

#[test]
fn mcp_extension_points_lead_to_generated_code() {
    let root = project();
    let mut client = McpClient::connect(root.path());
    let found = client.call_ok(TOOL, json!({"target": "Shopware\\Core\\Mailer"}));
    assert_eq!(found["target"]["path"], "core/Mailer.php");
    let ways = found["ways"].as_array().unwrap();
    assert_eq!(ways.len(), 2, "{found}");
    assert_eq!(ways[0]["publishedPath"], "core/Mailer.php");
    assert_eq!(ways[0]["publishedLine"], 12);
    assert_eq!(ways[0]["eventName"], "mail.sent");

    // Each scaffold is a complete call of the scaffold tool.
    for way in ways {
        let scaffold = &way["scaffolds"][0];
        let result = client.call_ok(
            "shopware_scaffold",
            json!({
                "family": "shopware",
                "kind": scaffold["kind"],
                "name": scaffold["name"],
                "options": scaffold["options"],
                "directory": "src",
                "write": true,
            }),
        );
        assert!(!result["diff"].as_str().unwrap().is_empty());
    }
    let listener = fs::read_to_string(root.path().join("src/MailEventListener.php")).unwrap();
    assert!(listener.contains("#[AsEventListener(event: 'mail.sent')]"));
    let decorator = fs::read_to_string(root.path().join("src/MailerDecorator.php")).unwrap();
    assert!(decorator.contains("return $this->decorated->send($to);"));

    let unknown = client.call_tool(TOOL, json!({"target": "Shopware\\Core\\Mailr"}));
    assert!(unknown.is_error);
    assert!(
        unknown.text.contains("Shopware\\Core\\Mailer"),
        "{}",
        unknown.text
    );

    // Every member of the result is declared in the output schema.
    let tools = client.list_tools();
    let tool = tools.iter().find(|tool| tool["name"] == TOOL).unwrap();
    assert_declared(&found, &tool["outputSchema"]);
}

pub(super) fn assert_declared(value: &Value, schema: &Value) {
    match value {
        Value::Object(members) => {
            // The options of a scaffold depend on its kind.
            let Some(properties) = schema["properties"].as_object() else {
                assert_eq!(schema["type"], "object");
                return;
            };
            for (key, member) in members {
                let schema = properties.get(key);
                assert_declared(
                    member,
                    schema.unwrap_or_else(|| panic!("{key} is not declared")),
                );
            }
            for key in schema["required"].as_array().into_iter().flatten() {
                assert!(members.contains_key(key.as_str().unwrap()), "{key}");
            }
        }
        Value::Array(items) => {
            for item in items {
                assert_declared(item, &schema["items"]);
            }
        }
        _ => assert!(schema["type"] != "object" && !value.is_null()),
    }
}

#[test]
fn mcp_extension_points_respect_configuration() {
    for configuration in [
        "domains:\n  symfony.services: false\n",
        "features:\n  commands: false\n",
        "mcp:\n  tools:\n    shopware_extension_points: false\n",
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
