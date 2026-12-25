//! The Administration component tools and resources.
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::common::{McpClient, path, temp_dir, write};

const ADMIN: &str = "custom/plugins/Test/src/Resources/app/administration/src";
const OVERVIEW: &str = "shopware-admin://components";

fn project() -> tempfile::TempDir {
    let root = temp_dir();
    let file = |relative: &str, content: &str| {
        write(&path(root.path(), &format!("{ADMIN}/{relative}")), content);
    };
    file(
        "main.js",
        "Shopware.Component.register('acme-field', () => import('./component/acme-field'));
Shopware.Component.extend('acme-field-large', 'acme-field', () => import('./component/acme-field-large'));
",
    );
    file(
        "component/acme-field/index.js",
        "import template from './acme-field.html.twig';
export default {
    template,
    props: {
        label: { type: String, required: true },
        size: { type: String, default: 'small', validValues: ['small', 'large'] },
    },
    emits: ['change'],
    methods: { save() {} },
};
",
    );
    file(
        "component/acme-field/acme-field.html.twig",
        "{% block acme_field %}<div><slot name=\"suffix\" :size=\"size\"></slot></div>{% endblock %}\n",
    );
    file(
        "component/acme-field-large/index.js",
        "export default { props: { rows: Number } };\n",
    );
    root
}

fn read(client: &mut McpClient, uri: &str) -> Value {
    client.request("resources/read", json!({"uri": uri}))
}

fn markdown(client: &mut McpClient, uri: &str) -> String {
    let response = read(client, uri);
    let content = &response["result"]["contents"][0];
    assert_eq!(content["uri"], uri, "{response}");
    assert_eq!(content["mimeType"], "text/markdown");
    content["text"].as_str().unwrap().to_owned()
}

fn names(items: &Value) -> Vec<&str> {
    items
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["name"].as_str().unwrap())
        .collect()
}

#[test]
fn mcp_admin_component_tools_search_and_describe() {
    let root = project();
    let mut client = McpClient::connect(root.path());

    let listed = client.call_ok("shopware_admin_components", json!({"search": "acme"}));
    assert_eq!(listed["total"], 2, "{listed}");
    assert_eq!(listed["truncated"], false);
    assert_eq!(
        names(&listed["components"]),
        ["acme-field", "acme-field-large"]
    );
    assert_eq!(
        listed["components"][0]["path"],
        format!("{ADMIN}/component/acme-field/index.js")
    );
    let limited = client.call_ok("shopware_admin_components", json!({"maxResults": 1}));
    assert_eq!(limited["truncated"], true);
    assert_eq!(limited["components"].as_array().unwrap().len(), 1);
    let excessive = client.call_tool("shopware_admin_components", json!({"maxResults": 201}));
    assert!(excessive.is_error);

    let found = client.call_ok("shopware_admin_component", json!({"name": "acme-field"}));
    let component = &found["component"];
    assert_eq!(names(&component["props"]), ["label", "size"]);
    assert_eq!(
        component["definitionPath"],
        format!("{ADMIN}/component/acme-field/index.js")
    );
    assert_eq!(
        component["templatePath"],
        format!("{ADMIN}/component/acme-field/acme-field.html.twig")
    );
    assert_eq!(names(&component["events"]), ["change"]);
    assert_eq!(names(&component["slots"]), ["suffix"]);
    assert_eq!(names(&component["blocks"]), ["acme_field"]);
    assert!(component["props"][0]["path"].is_null(), "{component}");
    assert!(component["slots"][0]["path"].is_null(), "{component}");
    assert!(component["methods"].is_null(), "{component}");

    let large = client.call_ok(
        "shopware_admin_component",
        json!({"name": "acme-field-large", "sections": ["methods", "props"]}),
    );
    let large = &large["component"];
    assert_eq!(names(&large["methods"]), ["save"]);
    assert_eq!(names(&large["props"]), ["label", "size", "rows"]);
    assert_eq!(
        large["props"][0]["path"],
        format!("{ADMIN}/component/acme-field/index.js")
    );
    assert!(large["events"].is_null());

    let section = client.call_tool(
        "shopware_admin_component",
        json!({"name": "acme-field", "sections": ["watch"]}),
    );
    assert!(section.is_error && section.text.contains("unknown section"));
    let unknown = client.call_tool("shopware_admin_component", json!({"name": "acme-fild"}));
    assert!(unknown.is_error);
    assert!(unknown.text.contains("acme-field"), "{}", unknown.text);
}

/// Every member of a result is declared: clients validate structured output.
#[test]
fn mcp_admin_component_output_matches_its_schema() {
    fn check(value: &Value, schema: &Value, at: &str) {
        match value {
            Value::Object(members) => {
                for (key, member) in members {
                    let schema = &schema["properties"][key];
                    assert!(schema.is_object(), "{at}.{key} is not declared");
                    check(member, schema, &format!("{at}.{key}"));
                }
                for key in schema["required"].as_array().unwrap() {
                    assert!(members.contains_key(key.as_str().unwrap()), "{at}: {key}");
                }
            }
            Value::Array(items) => {
                assert_eq!(schema["type"], "array", "{at}");
                for item in items {
                    check(item, &schema["items"], at);
                }
            }
            Value::String(_) => assert_eq!(schema["type"], "string", "{at}"),
            Value::Bool(_) => assert_eq!(schema["type"], "boolean", "{at}"),
            Value::Number(_) => assert_eq!(schema["type"], "integer", "{at}"),
            Value::Null => panic!("{at} is null"),
        }
    }
    let root = project();
    let mut client = McpClient::connect(root.path());
    let tools = client.list_tools();
    let sections = json!([
        "props", "events", "models", "slots", "blocks", "methods", "computed", "data", "inject"
    ]);
    for (tool, arguments) in [
        ("shopware_admin_components", json!({})),
        (
            "shopware_admin_component",
            json!({"name": "acme-field-large", "sections": sections}),
        ),
    ] {
        let definition = tools.iter().find(|item| item["name"] == tool).unwrap();
        let output = client.call_ok(tool, arguments);
        check(&output, &definition["outputSchema"], tool);
    }
}

#[test]
fn mcp_admin_component_resources_are_markdown() {
    let root = project();
    let mut client = McpClient::connect(root.path());
    let listed = client.request("resources/list", json!({}));
    let uris: Vec<&str> = listed["result"]["resources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|resource| resource["uri"].as_str().unwrap())
        .collect();
    // One entry however many components there are.
    assert_eq!(
        uris.iter()
            .filter(|uri| uri.starts_with("shopware-admin:"))
            .collect::<Vec<_>>(),
        [&OVERVIEW]
    );
    let templates = client.request("resources/templates/list", json!({}));
    assert_eq!(
        templates["result"]["resourceTemplates"][0]["uriTemplate"],
        "shopware-admin://component/{name}"
    );
    let cursor = client.request("resources/templates/list", json!({"cursor": "bogus"}));
    assert_eq!(cursor["error"]["code"], -32602, "{cursor}");

    let overview = markdown(&mut client, OVERVIEW);
    assert!(overview.contains("2 registered components"), "{overview}");
    assert!(
        overview.contains("## acme-field\n\nacme-field, acme-field-large"),
        "{overview}"
    );
    let component = markdown(&mut client, "shopware-admin://component/acme-field");
    assert!(component.starts_with("# acme-field\n"), "{component}");
    assert!(
        component.contains("- `label`: `String`; required\n"),
        "{component}"
    );
    assert!(component.contains("one of `small`, `large`"), "{component}");
    assert!(component.contains("## Slots\n\n- `suffix`"), "{component}");
    assert!(component.contains("## Methods\n\n- `save`"), "{component}");

    let missing = read(&mut client, "shopware-admin://component/acme-fild");
    assert_eq!(missing["error"]["code"], -32002, "{missing}");
    assert!(
        missing["error"]["message"]
            .as_str()
            .unwrap()
            .contains("acme-field"),
        "{missing}"
    );
}

#[test]
fn mcp_admin_components_follow_file_changes() {
    let root = project();
    let mut client = McpClient::connect(root.path());
    let search = json!({"search": "acme-late"});
    let listed = client.call_ok("shopware_admin_components", search.clone());
    assert_eq!(listed["total"], 0);
    write(
        &path(root.path(), &format!("{ADMIN}/late.js")),
        "Shopware.Component.register('acme-late', { props: { a: String } });\n",
    );
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let listed = client.call_ok("shopware_admin_components", search.clone());
        if listed["total"] == 1 {
            break;
        }
        assert!(Instant::now() < deadline, "the new component never appears");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn mcp_admin_components_respect_configuration() {
    for (configuration, list, get) in [
        ("domains:\n  administration: false\n", false, false),
        ("features:\n  commands: false\n", false, false),
        (
            "mcp:\n  tools:\n    shopware_admin_components: false\n",
            false,
            true,
        ),
        (
            "mcp:\n  tools:\n    shopware_admin_component: false\n",
            true,
            false,
        ),
    ] {
        let root = project();
        write(
            &path(root.path(), ".config/shopware-lsp.yaml"),
            &format!("version: 1\n{configuration}"),
        );
        let mut client = McpClient::connect(root.path());
        let tools = client.tool_names();
        let has = |name: &str| tools.iter().any(|tool| tool == name);
        assert_eq!(has("shopware_admin_components"), list, "{configuration}");
        assert_eq!(has("shopware_admin_component"), get, "{configuration}");
        let resources = client.request("resources/list", json!({}));
        assert_eq!(
            resources.to_string().contains(OVERVIEW),
            list,
            "{configuration}"
        );
        let templates = client.request("resources/templates/list", json!({}));
        assert_eq!(
            templates["result"]["resourceTemplates"]
                .as_array()
                .unwrap()
                .len(),
            usize::from(get),
            "{configuration}"
        );
        if !list {
            let response = read(&mut client, OVERVIEW);
            assert_eq!(response["error"]["code"], -32002, "{response}");
        }
        if !get {
            let response = read(&mut client, "shopware-admin://component/acme-field");
            assert_eq!(response["error"]["code"], -32002, "{response}");
        }
    }
}
