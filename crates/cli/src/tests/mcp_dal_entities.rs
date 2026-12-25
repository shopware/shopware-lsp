//! The DAL entity tool.
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::common::{McpClient, path, temp_dir, write};

const TOOL: &str = "shopware_dal_entities";

fn definition(class: &str, entity: &str, fields: &str) -> String {
    format!(
        "<?php declare(strict_types=1);
namespace Acme;

use Shopware\\Core\\Framework\\DataAbstractionLayer\\EntityDefinition;

class {class} extends EntityDefinition
{{
    final public const ENTITY_NAME = '{entity}';

    public function getEntityName(): string {{ return self::ENTITY_NAME; }}

    protected function defineFields(): FieldCollection
    {{
        return new FieldCollection([
            (new IdField('id', 'id'))->addFlags(new PrimaryKey(), new Required()),
            {fields}
        ]);
    }}
}}
"
    )
}

fn project() -> tempfile::TempDir {
    let root = temp_dir();
    write(
        &path(root.path(), "src/BookDefinition.php"),
        &definition(
            "BookDefinition",
            "acme_book",
            "(new StringField('format', 'format'))->addFlags(new Required(), new Choice(['paper', 'digital'])),
            new FkField('author_id', 'authorId', AuthorDefinition::class),
            new ManyToOneAssociationField('author', 'author_id', AuthorDefinition::class),",
        ),
    );
    write(
        &path(root.path(), "src/AuthorDefinition.php"),
        &definition("AuthorDefinition", "acme_author", ""),
    );
    root
}

#[test]
fn mcp_dal_entities_search_describe_and_follow_associations() {
    let root = project();
    let mut client = McpClient::connect(root.path());
    let listed = client.call_ok(TOOL, json!({"search": "acme", "maxResults": 1}));
    assert_eq!(listed["total"], 2, "{listed}");
    assert_eq!(listed["truncated"], true);
    assert_eq!(listed["entities"][0]["path"], "src/AuthorDefinition.php");

    let found = client.call_ok(TOOL, json!({"entity": "acme_book"}));
    assert!(found["entities"].is_null());
    let book = &found["entity"];
    assert_eq!(book["path"], "src/BookDefinition.php");
    assert_eq!(book["associations"][0]["entity"], "acme_author");
    let author = client.call_ok(
        TOOL,
        json!({"entity": "acme_book", "associationPath": "author"}),
    );
    assert_eq!(author["entity"]["name"], "acme_author");

    for (arguments, message) in [
        (json!({"entity": "acme_bok"}), "acme_book"),
        (
            json!({"entity": "acme_book", "associationPath": "autor"}),
            "similar names: author",
        ),
        (json!({"associationPath": "author"}), "requires entity"),
        (
            json!({"entity": "acme_book", "search": "book"}),
            "either entity or search",
        ),
        (json!({"maxResults": 201}), "maxResults"),
    ] {
        let result = client.call_tool(TOOL, arguments);
        assert!(result.is_error);
        assert!(result.text.contains(message), "{}", result.text);
    }

    // Every member of the results is declared in the output schema.
    let tools = client.list_tools();
    let schema = &tools.iter().find(|tool| tool["name"] == TOOL).unwrap()["outputSchema"];
    for output in [&listed, &found] {
        assert_declared(output, schema);
    }
}

fn assert_declared(value: &Value, schema: &Value) {
    match value {
        Value::Object(members) => {
            for (key, member) in members {
                let schema = &schema["properties"][key];
                assert!(schema.is_object(), "{key} is not declared");
                assert_declared(member, schema);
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
fn mcp_dal_entities_follow_file_changes() {
    let root = project();
    let mut client = McpClient::connect(root.path());
    client.call_ok(TOOL, json!({}));
    let file = path(root.path(), "src/AuthorDefinition.php");
    write(
        &file,
        &definition(
            "AuthorDefinition",
            "acme_author",
            "new OneToManyAssociationField('books', BookDefinition::class, 'author_id'),",
        ),
    );
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let author = client.call_ok(TOOL, json!({"entity": "acme_author"}));
        if author["entity"]["associations"][0]["entity"] == "acme_book" {
            break;
        }
        assert!(Instant::now() < deadline, "{author}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn mcp_dal_entities_respect_configuration() {
    for configuration in [
        "domains:\n  shopware.dal: false\n",
        "domains:\n  shopware: false\n",
        "features:\n  commands: false\n",
        "mcp:\n  tools:\n    shopware_dal_entities: false\n",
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
