//! MCP prompts, which send a shipped skill as a user message.
use serde_json::{Value, json};

use super::common::{McpClient, temp_dir};

const NAME: &str = "shopware-route-decorator-migration";
const SKILL: &str = include_str!("../../skills/shopware-route-decorator-migration/SKILL.md");

fn message(client: &mut McpClient, arguments: &Value) -> String {
    let response = client.request("prompts/get", json!({"name": NAME, "arguments": arguments}));
    let messages = response["result"]["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 1, "{response}");
    assert_eq!(messages[0]["role"], "user");
    assert_eq!(messages[0]["content"]["type"], "text");
    messages[0]["content"]["text"].as_str().unwrap().to_owned()
}

#[test]
fn mcp_prompt_sends_the_skill_with_its_scope() {
    let root = temp_dir();
    let guide = SKILL.splitn(3, "---\n").nth(2).unwrap().trim_start();
    for mut client in [
        McpClient::connect(root.path()),
        McpClient::discover(root.path()),
    ] {
        assert!(client.initialize["capabilities"]["prompts"].is_object());
        let list = client.request("prompts/list", json!({}));
        let prompts = list["result"]["prompts"].as_array().unwrap();
        assert_eq!(prompts.len(), 1, "{list}");
        assert_eq!(prompts[0]["name"], NAME);
        assert_eq!(prompts[0]["arguments"][0]["name"], "path");
        assert_eq!(prompts[0]["arguments"][0]["required"], false);
        assert!(SKILL.contains(prompts[0]["description"].as_str().unwrap()));

        let scoped = message(&mut client, &json!({"path": "custom/plugins/Example"}));
        assert!(
            scoped.contains("in \"custom/plugins/Example\"."),
            "{scoped}"
        );
        assert!(scoped.ends_with(guide));
        for arguments in [json!({}), json!({"path": " "})] {
            let all = message(&mut client, &arguments);
            assert!(all.contains("of the plugins in this workspace."), "{all}");
            assert!(all.ends_with(guide));
        }
    }
}

#[test]
fn mcp_prompts_reject_unknown_names_and_arguments() {
    let root = temp_dir();
    let mut client = McpClient::connect(root.path());
    for (method, params) in [
        ("prompts/list", json!({"cursor": "bogus"})),
        ("prompts/get", json!({"name": "shopware-store-review"})),
        (
            "prompts/get",
            json!({"name": NAME, "arguments": {"plugin": "Example"}}),
        ),
        (
            "prompts/get",
            json!({"name": NAME, "arguments": {"path": 1}}),
        ),
    ] {
        let response = client.request(method, params);
        assert_eq!(response["error"]["code"], -32602, "{response}");
    }
}

#[test]
fn mcp_prompts_stay_hidden_in_an_inactive_workspace() {
    let root = temp_dir();
    let mut client = McpClient::connect_guarded(root.path());
    assert!(client.initialize["capabilities"]["prompts"].is_null());
    let list = client.request("prompts/list", json!({}));
    assert_eq!(list["result"]["prompts"], json!([]), "{list}");
    let response = client.request("prompts/get", json!({"name": NAME}));
    assert!(response["error"].is_object(), "{response}");
}
