//! The MCP server: tool listing, argument validation and tool results.

use serde_json::{Value, json};
use swlsp_lsp_protocol::{DocumentChange, WorkspaceEdit};

use super::common::{ENV_LOCK, McpClient, action_titles, path, temp_dir, test_options, write};
use crate::mcp::McpRuntime;

fn output_schema_properties(tool: &Value) -> Vec<String> {
    let properties = tool["outputSchema"]["properties"]
        .as_object()
        .unwrap_or_else(|| panic!("{} has no output schema properties", tool["name"]));
    assert!(!properties.is_empty());
    properties.keys().cloned().collect()
}

#[test]
fn mcp_server_advertises_analysis_and_write_tools() {
    let root = temp_dir();
    let mut client = McpClient::connect(root.path());
    let instructions = client.initialize["instructions"]
        .as_str()
        .unwrap()
        .to_owned();
    for needle in [
        "always call shopware_entity_schema_write once",
        "only what differs",
        "definitionBehavior",
        "definitionMetadata",
        r#"kind="hierarchy""#,
        "inheritanceAware=true",
        "reverseInheritedProperty",
        "allowDestructive=true",
        "always use shopware_scaffold",
        "always use shopware_admin_api_service",
        "call shopware_admin_module",
    ] {
        assert!(
            instructions.contains(needle),
            "instructions lack {needle:?}"
        );
    }
    let leading: String = instructions.chars().take(512).collect();
    assert!(leading.contains("Never handwrite entity PHP"));
    assert!(leading.contains(r#"kind="plugin""#));

    let tools = client.list_tools();
    let by_name = |name: &str| -> Value {
        tools
            .iter()
            .find(|tool| tool["name"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("missing tool {name}"))
    };
    let mut registered: Vec<String> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_owned())
        .collect();
    let mut catalog: Vec<String> = swlsp_projectconfig::MCP_TOOL_CATALOG
        .iter()
        .map(|tool| tool.id.to_owned())
        .collect();
    registered.sort();
    catalog.sort();
    assert_eq!(catalog, registered);
    for name in [
        "shopware_diagnostics",
        "shopware_check_changes",
        "shopware_code_actions",
        "shopware_apply_code_action",
        "shopware_hover",
        "shopware_type_definition",
        "shopware_declaration",
        "shopware_definition",
        "shopware_references",
        "shopware_workspace_symbols",
        "shopware_explain_diagnostic",
        "shopware_admin_components",
        "shopware_admin_component",
        "shopware_dal_entities",
        "shopware_extension_points",
        "shopware_run_order",
        "shopware_scaffold_catalog",
        "shopware_scaffold",
        "shopware_admin_api_service",
        "shopware_admin_module",
        "shopware_entity_schema_field_types",
        "shopware_entity_schema_write",
        "shopware_entity_schema_reconcile",
    ] {
        assert!(
            by_name(name)["outputSchema"].is_object(),
            "{name} has no output schema"
        );
    }
    for (tool, property) in [
        ("shopware_diagnostics", "diagnostics"),
        ("shopware_check_changes", "problems"),
        ("shopware_code_actions", "actions"),
        ("shopware_apply_code_action", "diff"),
        ("shopware_hover", "hover"),
        ("shopware_type_definition", "locations"),
        ("shopware_declaration", "locations"),
        ("shopware_definition", "locations"),
        ("shopware_references", "locations"),
        ("shopware_workspace_symbols", "symbols"),
        ("shopware_explain_diagnostic", "rules"),
        ("shopware_admin_components", "components"),
        ("shopware_admin_component", "component"),
        ("shopware_dal_entities", "entity"),
        ("shopware_extension_points", "ways"),
        ("shopware_run_order", "chains"),
        ("shopware_scaffold_catalog", "scaffolds"),
        ("shopware_scaffold", "diff"),
        ("shopware_admin_api_service", "methods"),
        ("shopware_admin_module", "modules"),
        ("shopware_entity_schema_field_types", "fieldTypes"),
        ("shopware_entity_schema_write", "diff"),
    ] {
        assert!(
            output_schema_properties(&by_name(tool)).contains(&property.to_owned()),
            "{tool} lacks {property}"
        );
    }
    let text = |name: &str, field: &str| by_name(name)[field].as_str().unwrap().to_owned();
    assert!(text("shopware_scaffold", "title").contains("plugin"));
    assert!(text("shopware_scaffold", "description").contains("Always use"));
    assert!(text("shopware_scaffold", "description").contains("kind=plugin"));
    for needle in [
        "Always use this for DAL entities",
        "renameTo",
        "removeFields",
    ] {
        assert!(text("shopware_entity_schema_write", "description").contains(needle));
    }
    assert_eq!(
        by_name("shopware_diagnostics")["annotations"]["readOnlyHint"],
        true
    );
    assert_eq!(
        by_name("shopware_apply_code_action")["annotations"]["readOnlyHint"],
        false
    );
    assert_eq!(
        by_name("shopware_apply_code_action")["annotations"]["destructiveHint"],
        true
    );
}

#[test]
fn mcp_configuration_disables_exact_tools() {
    let root = temp_dir();
    write(
        &path(root.path(), ".config/shopware-lsp.yaml"),
        r#"{"version": 1, "mcp": {"tools": {"shopware_hover": false, "shopware_scaffold": false}}}"#,
    );
    let names = McpClient::connect(root.path()).tool_names();
    assert!(!names.contains(&"shopware_hover".to_owned()));
    assert!(!names.contains(&"shopware_scaffold".to_owned()));
    assert!(names.contains(&"shopware_diagnostics".to_owned()));
    assert!(names.contains(&"shopware_scaffold_catalog".to_owned()));
}

/// Connects with `SHOPWARE_LSP_EDITOR_CONFIGURATION` set for the startup.
fn connect_with_editor_configuration(root: &std::path::Path, configuration: &str) -> McpClient {
    let _guard = ENV_LOCK.write().unwrap_or_else(|p| p.into_inner());
    // SAFETY: every other run and MCP startup is excluded by the lock.
    unsafe { std::env::set_var("SHOPWARE_LSP_EDITOR_CONFIGURATION", configuration) };
    let client = std::panic::catch_unwind(|| McpClient::connect_unlocked(root));
    unsafe { std::env::remove_var("SHOPWARE_LSP_EDITOR_CONFIGURATION") };
    client.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

#[test]
fn mcp_configuration_uses_project_and_editor_layers() {
    let root = temp_dir();
    write(
        &swlsp_projectconfig::path(root.path().to_str().unwrap()),
        r#"{
        "version": 1,
        "mcp": {"tools": {"shopware_scaffold": false}}
    }"#,
    );
    let mut client = connect_with_editor_configuration(
        root.path(),
        r#"{"mcp": {"tools": {"shopware_scaffold": true, "shopware_hover": false}}}"#,
    );
    let names = client.tool_names();
    assert!(names.contains(&"shopware_scaffold".to_owned()));
    assert!(!names.contains(&"shopware_hover".to_owned()));
}

#[test]
fn mcp_editor_configuration_reads_diagnostic_overrides() {
    // The decoded overrides are observed through the server: the tool switch and a diagnostics
    // override that disables a file that otherwise reports a finding.
    let root = temp_dir();
    let relative = "custom/plugins/Test/src/Resources/app/administration/src/component.js";
    write(
        &path(root.path(), relative),
        "this.$tc('translation.key');\n",
    );
    let mut client = connect_with_editor_configuration(
        root.path(),
        r#"{
        "mcp": {"tools": {"shopware_scaffold": false}},
        "diagnostics": {
            "overrides": [{"files":["custom/plugins/Test/**"],"enabled":false}]
        }
    }"#,
    );
    assert!(
        !client
            .tool_names()
            .contains(&"shopware_scaffold".to_owned())
    );
    let diagnostics = client.call_ok("shopware_diagnostics", json!({"path": relative}));
    assert_eq!(diagnostics["total"], 0, "{diagnostics}");
}

#[test]
fn mcp_scaffold_catalog_and_shopware_preview_write() {
    let root = temp_dir();
    let mut client = McpClient::connect(root.path());
    let catalog = client.call_ok("shopware_scaffold_catalog", json!({}));
    assert_eq!(catalog["entitySchema"], true);
    let kinds: Vec<String> = catalog["scaffolds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            format!(
                "{}:{}",
                item["family"].as_str().unwrap(),
                item["kind"].as_str().unwrap()
            )
        })
        .collect();
    assert!(kinds.contains(&"shopware:app-cms".to_owned()));
    assert!(kinds.contains(&"symfony:controller".to_owned()));

    let mut arguments =
        json!({"family": "shopware", "kind": "app-cms", "directory": ".", "name": "cms"});
    let preview = client.call_ok("shopware_scaffold", arguments.clone());
    assert_eq!(preview["applied"], false);
    assert!(
        preview["diff"]
            .as_str()
            .unwrap()
            .contains("Resources/cms.xml")
    );
    assert!(!root.path().join("Resources/cms.xml").exists());

    arguments["write"] = json!(true);
    let applied = client.call_ok("shopware_scaffold", arguments);
    assert_eq!(applied["applied"], true);
    assert_eq!(applied["primaryFile"], "Resources/cms.xml");
    assert!(root.path().join("Resources/cms.xml").exists());
}

#[test]
fn mcp_scaffold_adds_the_test_setup_without_a_name() {
    let root = temp_dir();
    write(
        &path(root.path(), "custom/plugins/AcmeBlog/composer.json"),
        r#"{
    "name": "acme/blog",
    "type": "shopware-platform-plugin",
    "extra": {"shopware-plugin-class": "Acme\\Blog\\AcmeBlog"},
    "autoload": {"psr-4": {"Acme\\Blog\\": "src/"}}
}
"#,
    );
    let mut client = McpClient::connect(root.path());
    let created = client.call_ok(
        "shopware_scaffold",
        json!({"family": "shopware", "kind": "test-setup", "directory": "custom/plugins/AcmeBlog", "write": true}),
    );
    assert_eq!(
        created["primaryFile"],
        "custom/plugins/AcmeBlog/phpunit.xml.dist"
    );
    assert!(
        root.path()
            .join("custom/plugins/AcmeBlog/.github/workflows/ci.yml")
            .exists()
    );
}

#[test]
fn mcp_admin_api_service_is_created_and_then_extended() {
    let root = temp_dir();
    let plugin = "custom/plugins/SwagExample/src";
    write(
        &path(root.path(), "vendor/framework.php"),
        r"<?php
namespace Shopware\Core\Framework;
abstract class Bundle {}
abstract class Plugin extends Bundle {}
namespace Shopware\Core\Framework\Routing;
class ApiRouteScope { public const ID = 'api'; }
namespace Symfony\Component\Routing\Attribute;
class Route {}
namespace Symfony\Component\HttpFoundation;
class Response {}
class JsonResponse extends Response { public function __construct(mixed $data = null) {} }
",
    );
    write(
        &path(root.path(), &format!("{plugin}/SwagExample.php")),
        r"<?php
namespace Swag\Example;
use Shopware\Core\Framework\Plugin;
class SwagExample extends Plugin {}
",
    );
    let controller = |actions: &str| {
        format!(
            r"<?php
namespace Swag\Example\Controller;

use Shopware\Core\Framework\Routing\ApiRouteScope;
use Symfony\Component\HttpFoundation\JsonResponse;
use Symfony\Component\Routing\Attribute\Route;

#[Route(defaults: ['_routeScope' => [ApiRouteScope::ID]])]
class SyncController
{{
    #[Route(path: '/api/_action/swag-example/sync', name: 'api.action.swag-example.sync', methods: ['POST'])]
    public function sync(): JsonResponse
    {{
        return new JsonResponse(['synced' => 3]);
    }}
{actions}}}
"
        )
    };
    let controller_path = format!("{plugin}/Controller/SyncController.php");
    write(&path(root.path(), &controller_path), &controller(""));
    let service = format!("{plugin}/Resources/app/administration/src/service/sync.api.service.ts");
    let mut client = McpClient::connect(root.path());

    let preview = client.call_ok(
        "shopware_admin_api_service",
        json!({"path": controller_path}),
    );
    assert_eq!(preview["applied"], false);
    assert_eq!(preview["created"], true);
    assert_eq!(preview["methods"], json!(["sync"]));
    assert!(!root.path().join(&service).exists());

    let applied = client.call_ok(
        "shopware_admin_api_service",
        json!({"path": controller_path, "write": true}),
    );
    assert_eq!(applied["primaryFile"], service);
    assert_eq!(
        applied["files"],
        json!([
            format!("{plugin}/Resources/app/administration/src/main.ts"),
            service
        ])
    );
    let read = || std::fs::read_to_string(root.path().join(&service)).unwrap();
    assert!(read().contains("public async sync("));
    drop(client);

    // A new action reaches the service the first call wrote.
    write(
        &path(root.path(), &controller_path),
        &controller(
            r"
    #[Route(path: '/api/_action/swag-example/reset', name: 'api.action.swag-example.reset', methods: ['POST'])]
    public function reset(): JsonResponse
    {
        return new JsonResponse(['reset' => true]);
    }
",
        ),
    );
    let mut client = McpClient::connect(root.path());
    let added = client.call_ok(
        "shopware_admin_api_service",
        json!({"path": controller_path, "method": "reset", "write": true}),
    );
    assert_eq!(added["created"], false);
    assert_eq!(added["methods"], json!(["reset"]));
    assert_eq!(added["files"], json!([service]));
    let source = read();
    assert!(source.contains("public async sync("));
    assert!(source.contains("public async reset("));
    assert!(source.contains("export type ResetResponse = {"));
}

#[test]
fn mcp_symfony_scaffold_writes_through_production_command() {
    let root = temp_dir();
    std::fs::create_dir_all(root.path().join("src/Controller")).unwrap();
    write(
        &path(root.path(), "composer.json"),
        r#"{
        "name": "acme/example",
        "autoload": {"psr-4": {"App\\": "src/"}}
    }"#,
    );
    let mut client = McpClient::connect(root.path());
    let output = client.call_ok(
        "shopware_scaffold",
        json!({"family": "symfony", "kind": "controller", "directory": "src/Controller", "name": "Product", "write": true}),
    );
    assert_eq!(output["applied"], true);
    assert_eq!(
        output["primaryFile"],
        "src/Controller/ProductController.php"
    );
    let content =
        std::fs::read_to_string(root.path().join("src/Controller/ProductController.php")).unwrap();
    assert!(content.contains("namespace App\\Controller;"));
}

fn write_plugin_composer(plugin: &std::path::Path, name: &str, namespace: &str, class: &str) {
    write(
        plugin.join("composer.json").to_str().unwrap(),
        &format!(
            r#"{{
        "name": "{name}",
        "type": "shopware-platform-plugin",
        "require": {{"shopware/core": "~6.7"}},
        "autoload": {{"psr-4": {{"{namespace}\\": "src/"}}}},
        "extra": {{"shopware-plugin-class": "{class}"}}
    }}"#
        ),
    );
}

/// The entities of `custom/plugins/{plugin}` as described.
fn write_entities(client: &mut McpClient, plugin: &str, entities: Value) -> Value {
    client.call_ok(
        "shopware_entity_schema_write",
        json!({"directory": format!("custom/plugins/{plugin}"), "entities": entities}),
    )
}

/// Why a write is refused.
fn refused(client: &mut McpClient, arguments: Value) -> String {
    let answer = client.call_tool("shopware_entity_schema_write", arguments);
    assert!(answer.is_error, "{}", answer.text);
    answer.text
}

/// The action per entity of an answer, as `name action`.
fn actions(answer: &Value) -> Vec<String> {
    answer["entities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entity| {
            format!(
                "{} {}",
                entity["entityName"].as_str().unwrap(),
                entity["action"].as_str().unwrap()
            )
        })
        .collect()
}

#[test]
fn mcp_lists_entity_field_types() {
    let root = temp_dir();
    let plugin = root.path().join("custom/plugins/Example");
    std::fs::create_dir_all(plugin.join("src")).unwrap();
    write_plugin_composer(
        &plugin,
        "acme/example",
        "Acme\\\\Example",
        "Acme\\\\Example\\\\Example",
    );
    let mut client = McpClient::connect(root.path());
    let dir = "custom/plugins/Example";

    let list = client.call_ok(
        "shopware_entity_schema_field_types",
        json!({"directory": dir, "definitionKind": "entity", "query": "custom fields"}),
    );
    let list_types = list["fieldTypes"].as_array().unwrap();
    assert_eq!(list_types.len(), 1);
    assert_eq!(list_types[0]["id"], "specialized:CustomFields");
    assert!(list_types[0].get("template").is_none());
    assert!(list["nextAction"].as_str().unwrap().contains("exact id"));

    let detail = client.call_ok(
        "shopware_entity_schema_field_types",
        json!({"directory": dir, "id": "specialized:CustomFields"}),
    );
    let detail_types = detail["fieldTypes"].as_array().unwrap();
    assert_eq!(detail_types.len(), 1);
    let template = &detail_types[0]["template"];
    assert_eq!(template["id"], "replace-me");
    assert_eq!(
        template["implementation"]["class"],
        "Shopware\\Core\\Framework\\DataAbstractionLayer\\Field\\CustomFields"
    );
    assert!(
        detail["nextAction"]
            .as_str()
            .unwrap()
            .contains("shopware_entity_schema_write")
    );

    let scalar = client.call_ok(
        "shopware_entity_schema_field_types",
        json!({"directory": dir, "id": "string"}),
    );
    let scalar_types = scalar["fieldTypes"].as_array().unwrap();
    assert_eq!(scalar_types.len(), 1);
    assert_eq!(scalar_types[0]["template"]["kind"], "string");
    assert_eq!(scalar_types[0]["template"]["id"], "replace-me");
    assert!(scalar_types[0]["template"].get("translated").is_none());
    assert!(
        scalar_types[0]["usage"]
            .as_str()
            .unwrap()
            .contains("translated=true")
    );

    let unknown = client.call_tool(
        "shopware_entity_schema_field_types",
        json!({"directory": dir, "id": "not-a-field"}),
    );
    assert!(unknown.is_error);
    assert!(
        unknown
            .text
            .contains("field type \"not-a-field\" is unavailable"),
        "{}",
        unknown.text
    );
}

/// What a definition says beyond its fields survives a change of one field.
#[test]
fn mcp_changes_keep_the_behavior_of_a_definition() {
    let root = temp_dir();
    let plugin = root.path().join("custom/plugins/Example");
    std::fs::create_dir_all(plugin.join("src")).unwrap();
    write_plugin_composer(
        &plugin,
        "acme/example",
        "Acme\\\\Example",
        "Acme\\\\Example\\\\Example",
    );
    let mut client = McpClient::connect(root.path());
    write_entities(
        &mut client,
        "Example",
        json!([{
            "className": "Example",
            "entityName": "example",
            "inheritanceAware": true,
            "fields": [
                {"kind": "version"},
                {"kind": "hierarchy", "propertyName": "children"},
                {"kind": "string", "propertyName": "name", "inherited": true},
            ],
            "definitionBehavior": {
                "parentDefinitionClass": "Shopware\\Core\\Content\\Product\\ProductDefinition",
                "versionAware": true,
                "restrictDeleteMetaProperties": ["id"],
            },
            "definitionMetadata": {
                "since": "6.7.1.0",
                "defaults": [{"propertyName": "name", "valueExpression": "'default'"}],
                "childDefaults": [{"propertyName": "name", "valueExpression": "'child'"}],
            },
        }]),
    );
    let changed = write_entities(
        &mut client,
        "Example",
        json!([{
            "entityName": "example",
            "definitionMetadata": {"since": "6.7.2.0"},
            "fields": [{"kind": "int", "propertyName": "position"}],
        }]),
    );
    assert_eq!(actions(&changed), ["example updated"]);
    let directory = plugin.join("src/Content/Example");
    let definition = std::fs::read_to_string(directory.join("ExampleDefinition.php")).unwrap();
    for needle in [
        "new ParentFkField(ExampleDefinition::class)",
        "new ReferenceVersionField(ExampleDefinition::class, 'parent_version_id')",
        "new ParentAssociationField(ExampleDefinition::class, 'id')",
        "new ChildrenAssociationField(ExampleDefinition::class)",
        "public function isInheritanceAware(): bool",
        "protected function getParentDefinitionClass(): ?string",
        "public function isVersionAware(): bool",
        "return '6.7.2.0'",
        "public function getDefaults(): array",
        "public function getChildDefaults(): array",
        "public function getRestrictDeleteMetaFields(): FieldCollection",
        "new StringField('name', 'name'))->addFlags(new Inherited())",
        "new IntField('position', 'position')",
    ] {
        assert!(definition.contains(needle), "definition lacks {needle}");
    }
}

/// A plugin, an entity and its Administration module, each described in a
/// few words and without reading anything first.
#[test]
fn mcp_builds_an_entity_with_its_administration_module() {
    let root = temp_dir();
    write(
        &path(root.path(), "vendor/framework.php"),
        r"<?php
namespace Shopware\Core\Framework;
abstract class Bundle {}
abstract class Plugin extends Bundle {}
namespace Shopware\Core\Framework\DataAbstractionLayer;
abstract class EntityDefinition {}
",
    );
    std::fs::create_dir_all(root.path().join("custom/plugins")).unwrap();
    let mut client = McpClient::connect(root.path());
    client.call_ok(
        "shopware_scaffold",
        json!({"family": "shopware", "kind": "plugin", "directory": "custom/plugins", "name": "AcmeBlog", "write": true}),
    );
    let plugin = "custom/plugins/AcmeBlog";
    let written = write_entities(
        &mut client,
        "AcmeBlog",
        json!([{
            "className": "BlogPost",
            "entityName": "acme_blog_post",
            "fields": [
                {"kind": "string", "propertyName": "title", "required": true, "translated": true},
                {"kind": "bool", "propertyName": "active"},
            ],
        }]),
    );
    let files = written["files"].to_string();
    assert!(files.contains("AcmeBlog/src/Content/BlogPost/BlogPostDefinition.php"));
    assert!(files.contains("/Migration/"));
    assert!(written.get("diff").is_none(), "new files are only listed");

    // A wrong name says which one is right, and nothing is written.
    let unknown = client.call_tool(
        "shopware_admin_module",
        json!({"directory": plugin, "entities": ["acme_post"], "write": true}),
    );
    assert!(unknown.is_error);
    assert!(
        unknown.text.contains("the plugin defines acme_blog_post"),
        "{}",
        unknown.text
    );
    let description = "custom/plugins/AcmeBlog/src/Resources/shopware-lsp/admin-modules.yaml";
    let mut arguments = json!({"directory": plugin, "entities": ["acme_blog_post"]});
    let preview = client.call_ok("shopware_admin_module", arguments.clone());
    assert_eq!(preview["applied"], false);
    // Whoever adds a module learns how to describe it.
    assert!(
        preview["format"]
            .as_str()
            .unwrap()
            .contains("entity-select")
    );
    assert!(!root.path().join(description).exists());

    arguments["write"] = json!(true);
    let created = client.call_ok("shopware_admin_module", arguments.clone());
    assert_eq!(created["applied"], true);
    assert_eq!(created["description"], description);
    assert_eq!(created["modules"], json!(["acme-blog-post"]));
    assert!(created["files"].as_array().unwrap().len() > 5);
    // New files are listed, only the description is shown.
    let diff = created["diff"].as_str().unwrap();
    assert!(diff.contains("entity: acme_blog_post"));
    assert!(!diff.contains("Component.register"), "{diff}");
    assert!(
        root.path()
            .join(plugin)
            .join("src/Resources/app/administration/src/main.js")
            .exists()
    );

    let again = client.call_ok("shopware_admin_module", arguments);
    assert_eq!(again["applied"], false);
    assert_eq!(again["files"], json!([]));

    // An error says where it is; an association gets its input, its data and
    // its rights, and one that has none is named.
    let describe = |text: &str| std::fs::write(root.path().join(description), text).unwrap();
    let arguments = json!({"directory": plugin, "write": true});
    write_entities(
        &mut client,
        "AcmeBlog",
        json!([
            {"entityName": "acme_blog_post", "fields": [
                {"kind": "many-to-many", "propertyName": "topics", "targetEntityName": "acme_blog_topic"},
                {"kind": "one-to-many", "propertyName": "comments", "targetEntityName": "acme_blog_comment", "referenceStorageName": "post_id"},
            ]},
            {"className": "BlogTopic", "entityName": "acme_blog_topic", "fields": [{"kind": "string", "propertyName": "name"}]},
            {"className": "BlogComment", "entityName": "acme_blog_comment", "fields": [
                {"kind": "string", "propertyName": "text"},
                {"kind": "many-to-one", "propertyName": "post", "targetEntityName": "acme_blog_post"},
            ]},
        ]),
    );
    describe(
        "modules:\n  acme-blog-post:\n    entity: acme_blog_post\n    listing: { limit: many }\n",
    );
    let wrong = client.call_tool("shopware_admin_module", arguments.clone());
    assert!(
        wrong
            .text
            .contains("modules.acme-blog-post.listing.limit: invalid type"),
        "{}",
        wrong.text
    );
    describe("modules:\n  acme-blog-post:\n    entity: acme_blog_post\n");
    let updated = client.call_ok("shopware_admin_module", arguments);
    assert!(updated.get("format").is_none());
    let notes = updated["notes"].to_string();
    assert!(notes.contains("to-many associations comments."), "{notes}");
    let module = root
        .path()
        .join(plugin)
        .join("src/Resources/app/administration/src/module/acme-blog-post/generated");
    let acl = std::fs::read_to_string(module.join("acl.js")).unwrap();
    assert!(
        acl.contains("'acme_blog_post_acme_blog_topic:create'"),
        "{acl}"
    );
}

/// Every id the field types list is a kind of a field.
#[test]
fn mcp_fields_take_the_id_of_a_special_type() {
    let root = temp_dir();
    let plugin = shop_with_plugin(root.path(), "~6.7.0");
    let mut client = McpClient::connect(root.path());
    let post = |fields: Value| json!([{"className": "BlogPost", "entityName": "acme_blog_post", "fields": fields}]);
    write_entities(
        &mut client,
        "AcmeBlog",
        post(json!([
            {"kind": "specialized:EmailField", "propertyName": "authorEmail", "required": true},
            {"kind": "specialized:CreatedByField"},
        ])),
    );
    let definition =
        std::fs::read_to_string(plugin.join("src/Content/BlogPost/BlogPostDefinition.php"))
            .unwrap();
    assert!(
        definition.contains("new EmailField('author_email', 'authorEmail')")
            && definition.contains("new CreatedByField("),
        "{definition}"
    );
    let answer = refused(
        &mut client,
        json!({"directory": "custom/plugins/AcmeBlog", "entities": [
            {"entityName": "acme_blog_post", "fields": [{"kind": "specialized:Nope", "propertyName": "nope"}]},
        ]}),
    );
    assert!(
        answer.contains("field type \"specialized:Nope\" is unavailable"),
        "{answer}"
    );
}

/// Every file below `directory` with its content.
fn file_contents(directory: &std::path::Path) -> std::collections::BTreeMap<String, String> {
    let mut result = std::collections::BTreeMap::new();
    let mut open = vec![directory.to_path_buf()];
    while let Some(directory) = open.pop() {
        for entry in std::fs::read_dir(&directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                result.insert(path.to_string_lossy().into_owned(), String::new());
                open.push(path);
            } else {
                let content = std::fs::read_to_string(&path).unwrap();
                result.insert(path.to_string_lossy().into_owned(), content);
            }
        }
    }
    result
}

/// Related entities in one call: given in the wrong order, with associations
/// in both directions.
#[test]
fn mcp_creates_related_entities_in_one_call() {
    let root = temp_dir();
    let plugin = root.path().join("custom/plugins/AcmeBlog");
    std::fs::create_dir_all(plugin.join("src")).unwrap();
    write_plugin_composer(
        &plugin,
        "acme/blog",
        "Acme\\\\Blog",
        "Acme\\\\Blog\\\\AcmeBlog",
    );
    let mut client = McpClient::connect(root.path());
    let comment = json!({
        "className": "BlogComment",
        "entityName": "acme_blog_comment",
        "fields": [
            {"kind": "many-to-one", "propertyName": "post", "targetEntityName": "acme_blog_post", "required": true},
            {"kind": "long-text", "propertyName": "content"},
        ],
    });
    let post = json!({
        "className": "BlogPost",
        "entityName": "acme_blog_post",
        "fields": [
            {"kind": "string", "propertyName": "title", "required": true, "translated": true},
            {"kind": "one-to-many", "propertyName": "comments", "targetEntityName": "acme_blog_comment"},
            {"kind": "many-to-many", "propertyName": "tags", "targetEntityName": "acme_blog_tag"},
        ],
    });
    let tag = json!({
        "className": "BlogTag",
        "entityName": "acme_blog_tag",
        "fields": [
            {"kind": "string", "propertyName": "name", "required": true},
            {"kind": "many-to-many", "propertyName": "posts", "targetEntityName": "acme_blog_post"},
        ],
    });

    // The last entity is refused: nothing of the others stays.
    let before = file_contents(&plugin);
    let mut wrong = tag.clone();
    wrong["fields"][1]["targetEntityName"] = json!("acme_blog_pots");
    let refused = client.call_tool(
        "shopware_entity_schema_write",
        json!({"directory": "custom/plugins/AcmeBlog", "entities": [comment, post, wrong]}),
    );
    assert!(refused.is_error);
    assert!(
        refused.text.contains("acme_blog_tag: field posts: The entity acme_blog_pots does not exist; did you mean acme_blog_post"),
        "{}",
        refused.text
    );
    assert!(
        refused.text.contains("every file is as before"),
        "{}",
        refused.text
    );
    assert_eq!(file_contents(&plugin), before);

    let created = client.call_ok(
        "shopware_entity_schema_write",
        json!({"directory": "custom/plugins/AcmeBlog", "entities": [comment, post, tag]}),
    );
    let names: Vec<&str> = created["entities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entity| entity["entityName"].as_str().unwrap())
        .collect();
    // One mapping serves both sides.
    assert_eq!(
        names,
        [
            "acme_blog_post",
            "acme_blog_comment",
            "acme_blog_tag",
            "acme_blog_tag_acme_blog_post"
        ]
    );
    let read = |path: &str| std::fs::read_to_string(plugin.join("src/Content").join(path)).unwrap();
    let definition = read("BlogPost/BlogPostDefinition.php");
    assert!(
        definition.contains("BlogCommentDefinition::class, 'post_id'"),
        "{definition}"
    );
    assert!(
        definition.contains("BlogTagBlogPostDefinition::class"),
        "{definition}"
    );
    assert!(read("BlogTag/BlogTagDefinition.php").contains("BlogTagBlogPostDefinition::class"));
    // Tables come before the foreign keys to them.
    let migrations: Vec<String> = created["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|file| file.as_str())
        .filter(|file| file.contains("/Migration/"))
        .map(|file| std::fs::read_to_string(root.path().join(file)).unwrap())
        .filter(|content| content.contains("CREATE TABLE"))
        .collect();
    assert!(
        migrations[0].contains("CREATE TABLE IF NOT EXISTS `acme_blog_post`"),
        "{}",
        migrations[0]
    );
    assert!(migrations[1].contains("`acme_blog_comment`"));
}

/// Entities outside of the plugin get their side of an association from the
/// extension class the supported Shopware versions have.
#[test]
fn mcp_new_entities_extend_the_entities_they_refer_to() {
    for (constraint, bulk) in [("~6.7.0", true), ("~6.5.0 || ~6.6.0", false)] {
        let root = temp_dir();
        for (directory, class, entity) in [
            ("Content\\Product", "ProductDefinition", "product"),
            ("Content\\Media", "MediaDefinition", "media"),
            ("System\\Language", "LanguageDefinition", "language"),
        ] {
            write_definition(
                &root
                    .path()
                    .join("vendor/shopware/core")
                    .join(directory.replace('\\', "/")),
                &format!("Shopware\\Core\\{directory}"),
                class,
                entity,
            );
        }
        let plugin = root.path().join("custom/plugins/AcmeBlog");
        std::fs::create_dir_all(plugin.join("src")).unwrap();
        write(
            plugin.join("composer.json").to_str().unwrap(),
            &json!({
                "name": "acme/blog",
                "type": "shopware-platform-plugin",
                "require": {"shopware/core": constraint},
                "autoload": {"psr-4": {"Acme\\Blog\\": "src/"}},
                "extra": {"shopware-plugin-class": "Acme\\Blog\\AcmeBlog"},
            })
            .to_string(),
        );
        let mut client = McpClient::connect(root.path());
        let post = |class: &str, entity: &str| {
            json!({"className": class, "entityName": entity, "fields": [
                {"kind": "string", "propertyName": "title", "translated": true, "required": true},
                {"kind": "many-to-one", "propertyName": "cover", "targetEntityName": "media"},
                {"kind": "many-to-one", "propertyName": "video", "targetEntityName": "media"},
                {"kind": "one-to-one", "propertyName": "product", "targetEntityName": "product"},
                {"kind": "many-to-many", "propertyName": "products", "targetEntityName": "product"},
                {"kind": "many-to-one", "propertyName": "parent", "targetEntityName": entity},
            ]})
        };
        let create = |client: &mut McpClient, spec: Value| {
            client.call_ok(
                "shopware_entity_schema_write",
                json!({"directory": "custom/plugins/AcmeBlog", "entities": [spec]}),
            )
        };
        let created = create(&mut client, post("BlogPost", "acme_blog_post"));
        assert!(
            created["notes"][0]
                .as_str()
                .unwrap()
                .starts_with("acme_blog_post has no one-to-many back to acme_blog_post.parent"),
            "{created}"
        );
        // A second call adds to the classes of the first.
        create(&mut client, post("BlogStory", "acme_blog_story"));

        let directory = plugin.join("src/Extension");
        let mut files: Vec<String> = std::fs::read_dir(&directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        files.sort();
        if bulk {
            assert_eq!(files, ["AcmeBlogBulkEntityExtension.php"]);
        } else {
            assert_eq!(
                files,
                [
                    "LanguageExtension.php",
                    "MediaExtension.php",
                    "ProductExtension.php"
                ]
            );
        }
        let source: String = files
            .iter()
            .map(|file| std::fs::read_to_string(directory.join(file)).unwrap())
            .collect();
        for needle in [
            "OneToManyAssociationField('acmeBlogPostTranslations', BlogPostTranslationDefinition::class, 'language_id')",
            "OneToManyAssociationField('acmeBlogPosts', BlogPostDefinition::class, 'cover_id')",
            "OneToManyAssociationField('acmeBlogPostsAsVideo', BlogPostDefinition::class, 'video_id')",
            "OneToOneAssociationField('acmeBlogPost', 'id', 'product_id', BlogPostDefinition::class, false)",
            "ManyToManyAssociationField('acmeBlogPosts', BlogPostDefinition::class, BlogPostProductDefinition::class, 'product_id', 'acme_blog_post_id'",
            "OneToManyAssociationField('acmeBlogStories', BlogStoryDefinition::class, 'cover_id')",
        ] {
            assert!(source.contains(needle), "{needle}\n{source}");
        }
        assert_eq!(source.matches("'acmeBlogPosts'").count(), 2, "{source}");
    }
}

#[test]
fn mcp_entity_schema_creates_mapping_definition() {
    let root = temp_dir();
    let plugin = root.path().join("custom/plugins/Example");
    let directory = plugin.join("src/Content/ProductTag");
    std::fs::create_dir_all(&directory).unwrap();
    write_plugin_composer(
        &plugin,
        "acme/example",
        "Acme\\\\Example",
        "Acme\\\\Example\\\\Example",
    );
    let mut client = McpClient::connect(root.path());
    let written = write_entities(
        &mut client,
        "Example",
        json!([{
            "className": "ProductTag",
            "entityName": "product_tag",
            "definitionKind": "mapping",
            "fields": [
                {"kind": "foreign-key", "propertyName": "productId", "targetDefinitionClass": "Shopware\\Core\\Content\\Product\\ProductDefinition", "targetEntityName": "product", "required": true, "primary": true},
                {"kind": "foreign-key", "propertyName": "tagId", "targetDefinitionClass": "Shopware\\Core\\System\\Tag\\TagDefinition", "targetEntityName": "tag", "required": true, "primary": true},
            ],
        }]),
    );
    assert_eq!(actions(&written), ["product_tag created"]);
    let content = std::fs::read_to_string(directory.join("ProductTagDefinition.php")).unwrap();
    assert!(content.contains("extends MappingEntityDefinition"));
    assert!(!content.contains("getEntityClass"));
    assert!(!directory.join("ProductTagEntity.php").exists());
    assert!(!directory.join("ProductTagCollection.php").exists());
}

fn write_definition(directory: &std::path::Path, namespace: &str, class: &str, entity: &str) {
    write(
        directory.join(format!("{class}.php")).to_str().unwrap(),
        &format!(
            "<?php declare(strict_types=1);\nnamespace {namespace};\nuse Shopware\\Core\\Framework\\DataAbstractionLayer\\EntityDefinition;\nuse Shopware\\Core\\Framework\\DataAbstractionLayer\\Field\\IdField;\nuse Shopware\\Core\\Framework\\DataAbstractionLayer\\FieldCollection;\nclass {class} extends EntityDefinition {{\n    public const ENTITY_NAME = '{entity}';\n    protected function defineFields(): FieldCollection {{ return new FieldCollection([new IdField('id', 'id')]); }}\n}}"
        ),
    );
}

/// A plugin beside the Shopware entities `product` and `media`.
fn shop_with_plugin(root: &std::path::Path, constraint: &str) -> std::path::PathBuf {
    for (directory, class, entity) in [
        ("Content\\Product", "ProductDefinition", "product"),
        ("Content\\Media", "MediaDefinition", "media"),
    ] {
        write_definition(
            &root
                .join("vendor/shopware/core")
                .join(directory.replace('\\', "/")),
            &format!("Shopware\\Core\\{directory}"),
            class,
            entity,
        );
    }
    let plugin = root.join("custom/plugins/AcmeBlog");
    std::fs::create_dir_all(plugin.join("src")).unwrap();
    write(
        plugin.join("composer.json").to_str().unwrap(),
        &json!({
            "name": "acme/blog",
            "type": "shopware-platform-plugin",
            "require": {"shopware/core": constraint},
            "autoload": {"psr-4": {"Acme\\Blog\\": "src/"}},
            "extra": {"shopware-plugin-class": "Acme\\Blog\\AcmeBlog"},
        })
        .to_string(),
    );
    plugin
}

/// A call names what differs: the rest of the entity, its data and whatever
/// refers to it stay in step.
#[test]
fn mcp_changes_entities_by_what_differs() {
    let root = temp_dir();
    let plugin = shop_with_plugin(root.path(), "~6.7.0");
    let mut client = McpClient::connect(root.path());
    write_entities(
        &mut client,
        "AcmeBlog",
        json!([
            {"className": "BlogPost", "entityName": "acme_blog_post", "fields": [
                {"kind": "string", "propertyName": "title", "translated": true, "required": true},
                {"kind": "string", "propertyName": "code"},
                {"kind": "int", "propertyName": "position"},
                {"kind": "many-to-one", "propertyName": "cover", "targetEntityName": "media"},
                {"kind": "many-to-one", "propertyName": "category", "targetEntityName": "acme_blog_category"},
            ], "indexes": [{"name": "idx.position", "kind": "index", "columns": ["position"]}]},
            {"className": "BlogCategory", "entityName": "acme_blog_category", "fields": [
                {"kind": "string", "propertyName": "name"},
                {"kind": "one-to-many", "propertyName": "posts", "targetEntityName": "acme_blog_post", "referenceStorageName": "category_id"},
            ]},
        ]),
    );
    let before = file_contents(&plugin);
    let arguments =
        |entity: Value| json!({"directory": "custom/plugins/AcmeBlog", "entities": [entity]});

    // Everything that needs an answer says what to do, and nothing is written.
    for (change, expected) in [
        (
            json!({"fields": [{"propertyName": "positon", "required": true}]}),
            "there is no field \"positon\" to change; did you mean position?",
        ),
        (
            json!({"fields": [{"propertyName": "coverId", "required": true}]}),
            "coverId is the foreign key of cover; change cover instead",
        ),
        (
            json!({"fields": [{"propertyName": "position", "required": true}]}),
            "give the field a migrationDefault",
        ),
        (
            json!({"fields": [{"propertyName": "code", "maxLength": 20}]}),
            "acme_blog_post.code changes from VARCHAR(255) to VARCHAR(20)",
        ),
        (
            json!({"removeFields": ["cover"]}),
            "the column acme_blog_post.cover_id is dropped",
        ),
        (
            json!({"className": "Post"}),
            "already defined by Acme\\Blog\\Content\\BlogPost\\BlogPostDefinition",
        ),
    ] {
        let mut entity = change;
        entity["entityName"] = json!("acme_blog_post");
        let error = refused(&mut client, arguments(entity));
        assert!(error.contains(expected), "{expected}\n{error}");
    }
    let error = refused(
        &mut client,
        arguments(json!({"entityName": "acme_blog_pots", "fields": []})),
    );
    assert!(error.contains("did you mean acme_blog_post"), "{error}");
    let same = write_entities(
        &mut client,
        "AcmeBlog",
        json!([{"entityName": "acme_blog_post", "fields": [{"kind": "int", "propertyName": "position"}]}]),
    );
    assert_eq!(same["applied"], false);
    assert_eq!(actions(&same), ["acme_blog_post unchanged"]);
    assert_eq!(file_contents(&plugin), before);

    let changed = write_entities(
        &mut client,
        "AcmeBlog",
        json!([
            {"entityName": "acme_blog_post", "fields": [
                {"propertyName": "code", "maxLength": 500},
                {"propertyName": "position", "renameTo": "sortOrder", "required": true, "migrationDefault": "0"},
                {"propertyName": "cover", "renameTo": "image"},
                {"propertyName": "category", "renameTo": "section"},
                {"kind": "int", "propertyName": "readingTime"},
                {"kind": "one-to-many", "propertyName": "ratings", "targetEntityName": "acme_blog_rating"},
            ]},
            {"className": "BlogRating", "entityName": "acme_blog_rating", "fields": [
                {"kind": "int", "propertyName": "stars"},
                {"kind": "many-to-one", "propertyName": "post", "targetEntityName": "acme_blog_post", "required": true},
            ]},
        ]),
    );
    assert_eq!(
        actions(&changed),
        [
            "acme_blog_rating created",
            "acme_blog_post updated",
            "media updated",
            "acme_blog_category updated"
        ],
    );
    let diff = changed["diff"].as_str().unwrap();
    for needle in [
        "CHANGE COLUMN `position` `sort_order` INT NULL",
        "UPDATE `acme_blog_post` SET `sort_order` = 0 WHERE `sort_order` IS NULL",
        "CHANGE COLUMN `cover_id` `image_id` BINARY(16) NULL",
        "MODIFY COLUMN `code` VARCHAR(500) NULL",
        "ADD COLUMN `reading_time` INT NULL",
        "ADD INDEX `idx.position` (`sort_order`)",
        "OneToManyAssociationField('ratings', BlogRatingDefinition::class, 'post_id')",
        "OneToManyAssociationField('posts', BlogPostDefinition::class, 'section_id')",
        "OneToManyAssociationField('acmeBlogPosts', BlogPostDefinition::class, 'image_id')",
        "protected int $sortOrder",
    ] {
        assert!(diff.contains(needle), "{needle}\n{diff}");
    }
    assert!(!diff.contains("DROP COLUMN"), "{diff}");
    assert!(!diff.contains(".json"), "snapshots are not shown: {diff}");

    let mut removal = arguments(json!({"entityName": "acme_blog_post", "removeFields": ["image"]}));
    removal["allowDestructive"] = json!(true);
    let removed = client.call_ok("shopware_entity_schema_write", removal);
    let diff = removed["diff"].as_str().unwrap();
    assert!(diff.contains("DROP COLUMN `image_id`"), "{diff}");
    let extension =
        std::fs::read_to_string(plugin.join("src/Extension/AcmeBlogBulkEntityExtension.php"))
            .unwrap();
    assert!(!extension.contains("image_id"), "{extension}");
    let again = write_entities(
        &mut client,
        "AcmeBlog",
        json!([{"entityName": "acme_blog_post", "fields": [{"kind": "many-to-one", "propertyName": "cover", "targetEntityName": "media"}]}]),
    );
    assert_eq!(
        actions(&again),
        ["acme_blog_post updated", "media updated"],
        "the way back goes into the same class"
    );
}

/// A many-to-many field takes the mapping the other side already has.
#[test]
fn mcp_new_side_of_an_association_shares_its_mapping() {
    let root = temp_dir();
    let plugin = shop_with_plugin(root.path(), "~6.7.0");
    let mut client = McpClient::connect(root.path());
    let first = write_entities(
        &mut client,
        "AcmeBlog",
        json!([
            {"className": "BlogPost", "entityName": "acme_blog_post", "fields": [{"kind": "int", "propertyName": "position"}]},
            {"className": "BlogTag", "entityName": "acme_blog_tag", "fields": [
                {"kind": "many-to-many", "propertyName": "posts", "targetEntityName": "acme_blog_post"},
            ]},
        ]),
    );
    let note = first["notes"][0].as_str().unwrap();
    assert!(
        note.starts_with("acme_blog_post has no many-to-many back to acme_blog_tag.posts"),
        "{note}"
    );
    let second = write_entities(
        &mut client,
        "AcmeBlog",
        json!([{"entityName": "acme_blog_post", "fields": [
            {"kind": "many-to-many", "propertyName": "tags", "targetEntityName": "acme_blog_tag"},
        ]}]),
    );
    assert_eq!(actions(&second), ["acme_blog_post updated"]);
    assert!(second.get("notes").is_none(), "{second}");
    let definition =
        std::fs::read_to_string(plugin.join("src/Content/BlogPost/BlogPostDefinition.php"))
            .unwrap();
    assert!(
        definition
            .contains("BlogTagBlogPostDefinition::class, 'acme_blog_post_id', 'acme_blog_tag_id'")
    );
}

/// Fields for an entity of Shopware go into the extension class the supported
/// versions have, and are changed there by the name of the entity.
#[test]
fn mcp_extends_an_entity_of_shopware() {
    for (constraint, file) in [
        ("~6.7.0", "AcmeBlogBulkEntityExtension.php"),
        ("~6.5.0 || ~6.6.0", "ProductExtension.php"),
    ] {
        let root = temp_dir();
        let plugin = shop_with_plugin(root.path(), constraint);
        let mut client = McpClient::connect(root.path());
        let written = write_entities(
            &mut client,
            "AcmeBlog",
            json!([
                {"entityName": "product", "fields": [
                    {"kind": "many-to-one", "propertyName": "acmeGuide", "targetEntityName": "acme_guide"},
                ], "indexes": [{"name": "uniq.product.acme_guide", "kind": "unique", "columns": ["acme_guide_id", "id"]}]},
                {"className": "Guide", "entityName": "acme_guide", "fields": [{"kind": "string", "propertyName": "name"}]},
            ]),
        );
        assert_eq!(actions(&written), ["acme_guide created", "product created"]);
        let path = plugin.join("src/Extension").join(file);
        let source = std::fs::read_to_string(&path).unwrap();
        assert!(
            source.contains("ManyToOneAssociationField('acmeGuide', 'acme_guide_id'"),
            "{source}"
        );

        let changed = write_entities(
            &mut client,
            "AcmeBlog",
            json!([{"entityName": "product", "fields": [{"propertyName": "acmeGuide", "renameTo": "acmeManual"}]}]),
        );
        assert_eq!(actions(&changed), ["product updated"]);
        let diff = changed["diff"].as_str().unwrap();
        for needle in [
            "ALTER TABLE `product` CHANGE COLUMN `acme_guide_id` `acme_manual_id`",
            "ADD UNIQUE INDEX `uniq.product.acme_guide` (`acme_manual_id`, `id`)",
        ] {
            assert!(diff.contains(needle), "{needle}\n{diff}");
        }
        let source = std::fs::read_to_string(&path).unwrap();
        assert!(
            source.contains("'acmeManual', 'acme_manual_id'"),
            "{source}"
        );
    }
}

/// Definitions changed by hand get their migration once the call says so.
#[test]
fn mcp_writes_the_migration_of_a_hand_edit() {
    let root = temp_dir();
    let plugin = shop_with_plugin(root.path(), "~6.7.0");
    let mut client = McpClient::connect(root.path());
    write_entities(
        &mut client,
        "AcmeBlog",
        json!([{"className": "Guide", "entityName": "acme_guide", "fields": [{"kind": "string", "propertyName": "name"}]}]),
    );
    let path = plugin.join("src/Content/Guide/GuideDefinition.php");
    let source = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, source.replace("'name', 'name'", "'label', 'label'")).unwrap();

    let mut arguments = json!({
        "directory": "custom/plugins/AcmeBlog",
        "entities": [{"entityName": "acme_guide", "fields": [{"kind": "int", "propertyName": "pages"}]}],
    });
    let error = refused(&mut client, arguments.clone());
    assert!(
        error.contains("new column acme_guide.label, removed column acme_guide.name"),
        "{error}"
    );
    arguments["driftDecision"] = json!("migrate");
    let error = refused(&mut client, arguments.clone());
    assert!(
        error.contains("is the column acme_guide.label the renamed acme_guide.name?"),
        "{error}"
    );
    arguments["renamed"] = json!([{"entity": "acme_guide", "from": "name", "to": "label"}]);
    let written = client.call_ok("shopware_entity_schema_write", arguments);
    let diff = written["diff"].as_str().unwrap();
    assert!(diff.contains("CHANGE COLUMN `name` `label`"), "{diff}");
    assert!(diff.contains("ADD COLUMN `pages`"), "{diff}");

    // The table as well.
    let source = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, source.replace("'acme_guide'", "'acme_manual'")).unwrap();
    // The file watcher reports it with a delay.
    let known = |client: &mut McpClient| {
        let found = client.call_ok("shopware_dal_entities", json!({"search": "acme_manual"}));
        found.to_string().contains("GuideDefinition")
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !known(&mut client) {
        assert!(std::time::Instant::now() < deadline, "not reindexed");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let mut arguments = json!({
        "directory": "custom/plugins/AcmeBlog",
        "entities": [{"entityName": "acme_manual"}],
        "driftDecision": "migrate",
    });
    let error = refused(&mut client, arguments.clone());
    assert!(
        error.contains("is the table acme_manual the renamed acme_guide?"),
        "{error}"
    );
    arguments["renamed"] = json!([{"from": "acme_guide", "to": "acme_manual"}]);
    let written = client.call_ok("shopware_entity_schema_write", arguments);
    let diff = written["diff"].as_str().unwrap();
    assert!(
        diff.contains("RENAME TABLE `acme_guide` TO `acme_manual`"),
        "{diff}"
    );
}

#[test]
fn mcp_diagnostics_and_code_action_use_production_lsp() {
    let root = temp_dir();
    let relative = "custom/plugins/Test/src/Resources/app/administration/src/component.js";
    let file = path(root.path(), relative);
    write(&file, "this.$tc('translation.key');\n");
    let mut client = McpClient::connect(root.path());
    let diagnostics = client.call_ok("shopware_diagnostics", json!({"path": relative}));
    assert!(diagnostics["total"].as_i64().unwrap() >= 1);
    let found = diagnostics["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["code"] == "admin.vue-i18n.tc-deprecated");
    let found =
        found.unwrap_or_else(|| panic!("expected admin.vue-i18n.tc-deprecated in {diagnostics}"));
    assert_eq!(found["range"]["start"]["line"], 1);
    assert_eq!(found["range"]["start"]["column"], 6);

    let args = json!({"path": relative, "line": 1, "column": 6, "kind": "quickfix"});
    let actions = client.call_ok("shopware_code_actions", args.clone());
    let title = "Replace deprecated $tc() with $t()";
    assert!(
        action_titles(&actions).contains(&title.to_owned()),
        "{actions}"
    );
    let mut apply_args = args;
    apply_args["title"] = json!(title);
    let applied = client.call_ok("shopware_apply_code_action", apply_args);
    assert_eq!(applied["applied"], true);
    assert!(
        applied["diff"]
            .as_str()
            .unwrap()
            .contains("+this.$t('translation.key');")
    );
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "this.$t('translation.key');\n"
    );
}

#[test]
fn mcp_twig_versioning_quick_fix_uses_production_index() {
    let root = temp_dir();
    write(
        &path(
            root.path(),
            "src/Storefront/Resources/views/storefront/page/example.html.twig",
        ),
        "{% block content %}upstream{% endblock %}\n",
    );
    let relative = "custom/plugins/Test/src/Resources/views/storefront/page/example.html.twig";
    let override_path = path(root.path(), relative);
    write(
        &override_path,
        "{% sw_extends '@Storefront/storefront/page/example.html.twig' %}\n{# shopware-block: deadbeef@6.6.0.0 #}\n{% block content %}local{% endblock %}\n",
    );
    let mut client = McpClient::connect(root.path());
    let diagnostics = client.call_ok("shopware_diagnostics", json!({"path": relative}));
    let items = diagnostics["diagnostics"].as_array().unwrap();
    assert!(
        items
            .iter()
            .any(|item| item["code"] == "twig.versioning.outdated"),
        "{diagnostics}"
    );
    assert!(
        !items
            .iter()
            .any(|item| item["code"] == "twig.versioning.comment_missing")
    );

    let args = json!({"path": relative, "line": 3, "column": 10, "kind": "quickfix"});
    let actions = client.call_ok("shopware_code_actions", args.clone());
    let title = "Shopware: Update Twig block version comment";
    assert!(
        action_titles(&actions).contains(&title.to_owned()),
        "{actions}"
    );
    let mut apply_args = args;
    apply_args["title"] = json!(title);
    let applied = client.call_ok("shopware_apply_code_action", apply_args);
    assert_eq!(applied["applied"], true);
    assert!(
        applied["diff"]
            .as_str()
            .unwrap()
            .contains("-{# shopware-block: deadbeef@6.6.0.0 #}")
    );
    let content = std::fs::read_to_string(&override_path).unwrap();
    assert!(!content.contains("deadbeef"));
    assert!(content.contains("{# shopware-block: "));
}

#[test]
fn mcp_explains_diagnostic_codes_and_inspections() {
    let root = temp_dir();
    let mut client = McpClient::connect(root.path());

    let explained = client.call_ok(
        "shopware_explain_diagnostic",
        json!({"code": "shopware.php.route.acl_missing"}),
    );
    let [rule] = explained["rules"].as_array().unwrap().as_slice() else {
        panic!("expected one rule: {explained}");
    };
    assert_eq!(rule["code"], "shopware.php.route.acl_missing");
    assert_eq!(rule["inspection"], "shopware.php.semantic");
    assert_eq!(rule["defaultSeverity"], "warning");
    assert_eq!(rule["enabledByDefault"], true);
    assert!(rule["fix"].as_str().unwrap().contains("_acl"), "{rule}");
    assert!(
        rule["exceptions"].as_str().unwrap().contains("GET-only"),
        "{rule}"
    );
    assert!(
        rule["optOut"].as_str().unwrap().contains("'_acl' => []"),
        "{rule}"
    );
    assert_eq!(
        rule["url"],
        "https://github.com/shopware/shopware-lsp/blob/main/docs/store-review-rules.md#php-preflight-checks"
    );
    assert_eq!(
        explained["configuration"]["file"],
        ".config/shopware-lsp.yaml"
    );

    // An inspection ID explains all of its codes.
    let inspection = client.call_ok(
        "shopware_explain_diagnostic",
        json!({"code": "twig.markup"}),
    );
    let codes: Vec<&str> = inspection["rules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|rule| rule["code"].as_str().unwrap())
        .collect();
    assert!(codes.contains(&"twig.html.button_type"), "{codes:?}");
    assert!(codes.len() > 1);
    for rule in inspection["rules"].as_array().unwrap() {
        assert!(!rule["fix"].as_str().unwrap().is_empty(), "{rule}");
        assert_eq!(
            rule["url"],
            "https://github.com/shopware/shopware-lsp/blob/main/docs/twig-markup-rules.md"
        );
    }

    let unknown = client.call_tool(
        "shopware_explain_diagnostic",
        json!({"code": "shopware.php.route.acl"}),
    );
    assert!(unknown.is_error);
    assert!(
        unknown.text.contains("shopware.php.route.acl_missing"),
        "{}",
        unknown.text
    );
}

/// A client starts the server for every project it opens. Outside a
/// Shopware or Symfony project it must still answer, with no tools and the
/// reason why.
#[test]
fn mcp_starts_inactive_outside_a_supported_project() {
    let root = temp_dir();
    write(&path(root.path(), "README.md"), "not a shop");
    let mut client = McpClient::connect_guarded(root.path());
    let instructions = client.initialize["instructions"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        instructions.starts_with("The Shopware MCP server is inactive"),
        "{instructions}"
    );
    assert!(
        instructions.contains("no Shopware or Symfony project markers found"),
        "{instructions}"
    );
    assert!(client.initialize["capabilities"]["tools"].is_null());
    assert_eq!(client.tool_names(), Vec::<String>::new());
    let response = client.request(
        "tools/call",
        json!({"name": "shopware_diagnostics", "arguments": {"path": "README.md"}}),
    );
    assert!(
        response["error"]["message"]
            .as_str()
            .unwrap()
            .contains("unknown tool"),
        "{response}"
    );
}

#[test]
fn mcp_is_active_in_a_supported_project_without_the_override() {
    let root = temp_dir();
    write(
        &path(root.path(), ".config/shopware-lsp.yaml"),
        "version: 1\n",
    );
    let mut client = McpClient::connect_guarded(root.path());
    assert!(
        client
            .tool_names()
            .contains(&"shopware_diagnostics".to_owned())
    );
    assert!(
        !client.initialize["instructions"]
            .as_str()
            .unwrap()
            .contains("inactive")
    );
}

/// A configuration that cannot be read is the project's problem to fix, not
/// a reason for the client to show a failed server.
#[test]
fn mcp_starts_inactive_with_an_invalid_configuration() {
    let root = temp_dir();
    write(
        &path(root.path(), ".config/shopware-lsp.yaml"),
        "version: 1\nmcp:\n  tools:\n    shopware_no_such_tool: true\n",
    );
    let mut client = McpClient::connect_guarded(root.path());
    let instructions = client.initialize["instructions"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        instructions.contains("invalid project configuration"),
        "{instructions}"
    );
    assert_eq!(client.tool_names(), Vec::<String>::new());

    let root = temp_dir();
    write(
        &path(root.path(), ".config/shopware-lsp.yaml"),
        "version: 1\n",
    );
    let mut client = {
        let _guard = ENV_LOCK.write().unwrap_or_else(|p| p.into_inner());
        // SAFETY: every other run and MCP startup is excluded by the lock.
        unsafe { std::env::set_var("SHOPWARE_LSP_EDITOR_CONFIGURATION", "[]") };
        let client = std::panic::catch_unwind(|| McpClient::connect_unlocked(root.path()));
        unsafe { std::env::remove_var("SHOPWARE_LSP_EDITOR_CONFIGURATION") };
        client.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    };
    let instructions = client.initialize["instructions"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        instructions.contains("decode MCP editor configuration"),
        "{instructions}"
    );
    assert_eq!(client.tool_names(), Vec::<String>::new());
}

#[test]
fn mcp_rejects_paths_outside_workspace_before_indexing() {
    let root = temp_dir();
    let mut client = McpClient::connect(root.path());
    let outside = root.path().parent().unwrap().join("outside.php");
    let result = client.call_tool(
        "shopware_diagnostics",
        json!({"path": outside.to_str().unwrap()}),
    );
    assert!(result.is_error);
    assert!(
        result.text.contains("outside workspace root"),
        "{}",
        result.text
    );
}

#[test]
fn mcp_rejects_unsafe_workspace_edits() {
    let root = temp_dir();
    let root_path = root.path().to_str().unwrap().to_owned();
    let runner = crate::new_runner(test_options());
    let effective = swlsp_projectconfig::resolve(&Default::default(), &Default::default());
    let runtime = McpRuntime::new(&runner, root_path, None, effective, None);
    let outside = swlsp_uriutil::file_uri(
        root.path()
            .parent()
            .unwrap()
            .join("outside.php")
            .to_str()
            .unwrap(),
    );

    let mut edit = WorkspaceEdit::default();
    edit.changes.insert(outside.clone(), Vec::new());
    let error = runtime.validate_workspace_edit(&edit).unwrap_err();
    assert!(error.message.contains("outside workspace root"), "{error}");

    let change = |kind: &str| WorkspaceEdit {
        document_changes: vec![DocumentChange {
            kind: kind.into(),
            uri: outside.clone(),
            ..DocumentChange::default()
        }],
        ..WorkspaceEdit::default()
    };
    let error = runtime
        .validate_workspace_edit(&change("delete"))
        .unwrap_err();
    assert!(error.message.contains("outside workspace root"), "{error}");
    let error = runtime
        .validate_workspace_edit(&change("rename"))
        .unwrap_err();
    assert!(
        error
            .message
            .contains("unsupported workspace resource operation"),
        "{error}"
    );
}

#[test]
fn mcp_php_navigation_distinguishes_method_contract_and_return_type() {
    let root = temp_dir();
    write(
        &path(root.path(), "Test.php"),
        "<?php
class Item {}
interface Factory { public function make(): Item; }
class Builder implements Factory {
    public function make(): Item { return new Item(); }
}
",
    );
    let mut client = McpClient::connect(root.path());
    for (tool, line) in [("shopware_type_definition", 2), ("shopware_declaration", 3)] {
        let result = client.call_ok(tool, json!({"path":"Test.php","line":5,"column":22}));
        assert_eq!(
            result["locations"][0]["range"]["start"]["line"], line,
            "{result}"
        );
    }
}

/// `apiAware` of a relation is not only about its foreign key.
#[test]
fn mcp_exposes_the_association_of_an_api_aware_relation() {
    let root = temp_dir();
    let plugin = shop_with_plugin(root.path(), "~6.7.0");
    let mut client = McpClient::connect(root.path());
    write_entities(
        &mut client,
        "AcmeBlog",
        json!([
            {"className": "Author", "entityName": "acme_author", "fields": [{"kind": "string", "propertyName": "name"}]},
            {"className": "Guide", "entityName": "acme_guide", "fields": [
                {"kind": "many-to-one", "propertyName": "author", "targetEntityName": "acme_author", "apiAware": true},
                {"kind": "many-to-one", "propertyName": "editor", "targetEntityName": "acme_author", "apiAware": true, "associationApiAware": false},
            ]},
        ]),
    );
    let source =
        std::fs::read_to_string(plugin.join("src/Content/Guide/GuideDefinition.php")).unwrap();
    let flagged = |start: &str| {
        let line = source.lines().find(|line| line.contains(start)).unwrap();
        line.contains("new ApiAware()")
    };
    assert!(
        flagged("FkField('author_id'") && flagged("AssociationField('author'"),
        "{source}"
    );
    assert!(
        flagged("FkField('editor_id'") && !flagged("AssociationField('editor'"),
        "{source}"
    );
}
