//! Required fields of the rows PHP code creates through a repository.
use super::{CONFIG, GENERIC_DOC, TestClient, Value, json, with_reader, with_reader_options};

const CODE: &str = "shopware.dal.missing-required-field";

const DEFINITIONS: &str = r"<?php namespace App;
class ProductDefinition extends EntityDefinition {
    const ENTITY_NAME = 'product';
    public function getDefaults(): array {return ['active' => true];}
    public function isInheritanceAware(): bool {return true;}
    protected function defineFields(): FieldCollection {return new FieldCollection([
        (new IdField('id', 'id'))->addFlags(new PrimaryKey(), new Required()),
        new ParentFkField(self::class),
        (new StringField('product_number', 'productNumber'))->addFlags(new Required()),
        (new FkField('cover_id', 'coverId', MediaDefinition::class))->addFlags(new Required(), new Inherited()),
        (new BoolField('active', 'active'))->addFlags(new Required(), new Inherited()),
        new ManyToOneAssociationField('cover', 'cover_id', MediaDefinition::class),
    ]);}
    public function getEntityClass(): string {return Item::class;}
    public function getCollectionClass(): string {return ItemList::class;}
}";

const WRITER: &str = r"<?php namespace App;
use Shopware\Core\Framework\DataAbstractionLayer\EntityRepository;
class Reader {
    /** @param EntityRepository<ItemList> $items */
    public function __construct(private readonly EntityRepository $items, private $container) {}
    public function run($context, $id, $data) {
        BODY
    }
}";

fn problems(client: &TestClient, uri: &str) -> Vec<Value> {
    let result = client.call(
        "textDocument/diagnostic",
        json!({"textDocument":{"uri":uri}}),
    );
    result["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|diagnostic| diagnostic["code"] == CODE)
        .cloned()
        .collect()
}

fn with_writer(config: &str, test: impl FnOnce(&TestClient, &str, &mut dyn FnMut(&str) -> String)) {
    with_reader(config, |client, uri, _| {
        let definition = uri.replace("Reader.php", "ProductDefinition.php");
        client.open(&definition, 1, DEFINITIONS);
        let mut version = 1;
        let mut check = |source: &str| {
            version += 1;
            client.change(uri, version, source);
            problems(client, uri)
                .iter()
                .map(|d| d["message"].as_str().unwrap())
                .collect::<Vec<_>>()
                .join("\n")
        };
        test(client, uri, &mut check);
    });
}

fn message(fields: &str) -> String {
    let word = if fields.contains(" and ") {
        "fields"
    } else {
        "field"
    };
    format!("Missing required {word} {fields} when creating 'product'.")
}

#[test]
fn literal_rows_of_a_create_need_every_required_field() {
    with_writer("", |_, _, check| {
        let both = message("'coverId' and 'productNumber'");
        for (body, expected) in [
            // A create always inserts, even with an ID.
            (
                "$this->items->create([['id' => $id]], $context);",
                both.clone(),
            ),
            (
                "$this->items->create(context: $context, data: array(array('productNumber' => $id)));",
                message("'coverId'"),
            ),
            (
                "$this->items->create([['productNumber' => $id, 'coverId' => $id], ['productNumber' => $id]], $context);",
                message("'coverId'"),
            ),
            // The association supplies its foreign key, a parent inherited fields.
            (
                "$this->items->create([['productNumber' => $id, 'cover' => $data]], $context);",
                String::new(),
            ),
            (
                "$this->items->create([['productNumber' => $id, 'parentId' => $id]], $context);",
                String::new(),
            ),
            // The correction of the misspelled key supplies the field.
            (
                "$this->items->create([['productNumbr' => $id]], $context);",
                message("'coverId'"),
            ),
            // An upsert inserts for certain only without an ID.
            (
                "$this->items->upsert([['active' => true]], $context);",
                both.clone(),
            ),
            (
                "$this->items->upsert([['id' => null, 'active' => true]], $context);",
                both,
            ),
            (
                "$this->items->upsert([['id' => $id, 'active' => true]], $context);",
                String::new(),
            ),
            (
                "$this->items->update([['active' => true]], $context);",
                String::new(),
            ),
        ] {
            assert_eq!(check(&WRITER.replace("BODY", body)), expected, "{body}");
        }
    });
}

#[test]
fn rows_that_are_not_fully_literal_are_not_checked() {
    with_writer("", |_, _, check| {
        for body in [
            "$this->items->create($data, $context);",
            "$this->items->create([$data], $context);",
            "$row = ['active' => true]; $this->items->create([$row], $context);",
            "$this->items->create([['active' => true, ...$data]], $context);",
            "$this->items->create([[$id => true]], $context);",
            "$this->items->create([[self::KEY => true]], $context);",
            "$this->items->create([array_merge(['active' => true], $data)], $context);",
            "$this->items->create([...[['active' => true]]], $context);",
            "$this->items->create(['cover' => ['url' => $id]], $context);",
            "$data->create([['active' => true]], $context);",
        ] {
            assert_eq!(check(&WRITER.replace("BODY", body)), "", "{body}");
        }
    });
}

#[test]
fn the_entity_comes_from_a_binding_or_a_container_lookup() {
    let missing = message("'coverId' and 'productNumber'");
    let call = "$this->items->create([['active' => true]], $context);";
    let untyped = WRITER.replace(GENERIC_DOC, "");
    with_writer(CONFIG, |_, _, check| {
        assert_eq!(check(&untyped.replace("BODY", call)), missing);
    });
    with_writer("", |_, _, check| {
        assert_eq!(check(&untyped.replace("BODY", call)), "");
        for (body, expected) in [
            (
                "$this->container->get('product.repository')->create([['active' => true]], $context);",
                missing.as_str(),
            ),
            (
                "$this->container->get(ProductDefinition::ENTITY_NAME . '.repository')->create([['active' => true]], $context);",
                &missing,
            ),
            (
                "$repo = $this->container->get('product.repository'); $repo->create([['active' => true]], $context);",
                &missing,
            ),
            (
                "$this->repo = $this->container->get('product.repository'); $this->repo->create([['active' => true]], $context);",
                &missing,
            ),
            (
                "$this->container->get('media.repository')->create([['active' => true]], $context);",
                "",
            ),
            (
                "$this->container->get('product.factory')->create([['active' => true]], $context);",
                "",
            ),
            (
                "$this->container->get('sales_channel.product.repository')->create([['active' => true]], $context);",
                "",
            ),
            // The variable is not always this repository.
            (
                "$repo = $this->container->get('product.repository'); if ($id) { $repo = $data; } $repo->create([['active' => true]], $context);",
                "",
            ),
            (
                "$data = $this->container->get('product.repository'); $data->create([['active' => true]], $context);",
                "",
            ),
        ] {
            assert_eq!(check(&untyped.replace("BODY", body)), expected, "{body}");
        }
    });
}

#[test]
fn a_definition_edit_refreshes_the_check() {
    with_writer("", |client, uri, check| {
        let source = WRITER.replace(
            "BODY",
            "$this->items->create([['coverId' => $id]], $context);",
        );
        assert_eq!(check(&source), message("'productNumber'"));
        let definition = uri.replace("Reader.php", "ProductDefinition.php");
        client.change(
            &definition,
            2,
            &DEFINITIONS.replace(
                "'productNumber'))->addFlags(new Required())",
                "'productNumber'))",
            ),
        );
        assert!(problems(client, uri).is_empty());
    });
}

#[test]
fn the_fix_inserts_the_missing_fields_as_a_snippet() {
    let command = "shopware.editor.insertSnippetAtPosition";
    let options = json!({"shopwareClient":{
        "protocolVersion": swlsp_lsp::CLIENT_PROTOCOL_VERSION,
        "supportedCommands": [command]
    }});
    with_reader_options("", options, |client, uri, _| {
        let definition = uri.replace("Reader.php", "ProductDefinition.php");
        client.open(&definition, 1, DEFINITIONS);
        for (version, body, inserted) in [
            (
                2,
                "$this->items->create([[/* 🔎 */ 'active' => true|]], $context);",
                r", 'coverId' => ${1:\$coverId}, 'productNumber' => ${2:\$productNumber}$0",
            ),
            (
                3,
                "$this->items->create([[\n            'coverId' => $id|,\n        ]], $context);",
                ",\n'productNumber' => ${1:\\$productNumber}$0",
            ),
        ] {
            let marked = WRITER.replace("BODY", body);
            let (prefix, _) = marked
                .split_once("|]]")
                .or(marked.split_once("|,"))
                .unwrap();
            client.change(uri, version, &marked.replacen('|', "", 1));
            let issue = &problems(client, uri)[0];
            let actions = client.call(
                "textDocument/codeAction",
                json!({
                    "textDocument":{"uri":uri}, "range":issue["range"],
                    "context":{"diagnostics":[issue],"only":["quickfix"]}
                }),
            );
            let action = actions
                .as_array()
                .unwrap()
                .iter()
                .find(|item| item["command"]["command"] == command)
                .unwrap_or_else(|| panic!("{actions}"));
            assert_eq!(
                action["command"]["arguments"],
                json!([
                    uri,
                    prefix.matches('\n').count(),
                    prefix.rsplit('\n').next().unwrap().encode_utf16().count(),
                    inserted,
                    version
                ])
            );
        }
    });
}
