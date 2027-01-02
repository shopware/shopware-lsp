//! Names and values of the fields PHP code writes through a repository.
use super::{TestClient, Value, json, with_project, write_file};

const UNKNOWN: &str = "shopware.dal.unknown-write-field";
const VALUE: &str = "shopware.dal.invalid-write-value";
const DEPRECATED: &str = "shopware.dal.deprecated-write-field";

const PRODUCT: &str = r"<?php namespace App;
class ProductDefinition extends EntityDefinition {
    const ENTITY_NAME = 'product';
    protected function defineFields(): FieldCollection {return new FieldCollection([
        (new IdField('id', 'id'))->addFlags(new PrimaryKey(), new Required()),
        new StringField('product_number', 'productNumber'),
        (new StringField('number', 'number'))->addFlags(new Deprecated('v6.7.0.0', 'v6.8.0.0', 'productNumber')),
        new BoolField('active', 'active'),
        new IntField('stock', 'stock'),
        new FloatField('weight', 'weight'),
        new FkField('cover_id', 'coverId', MediaDefinition::class),
        new ManyToOneAssociationField('cover', 'cover_id', MediaDefinition::class),
        new OneToManyAssociationField('gallery', MediaDefinition::class, 'product_id'),
        new JsonField('config', 'config'),
        new TranslatedField('name'),
    ]);}
    public function getEntityClass(): string {return Item::class;}
    public function getCollectionClass(): string {return ItemList::class;}
}";

const MEDIA: &str = r"<?php namespace App;
class MediaDefinition extends EntityDefinition {
    const ENTITY_NAME = 'media';
    protected function defineFields(): FieldCollection {return new FieldCollection([
        (new IdField('id', 'id'))->addFlags(new PrimaryKey(), new Required()),
        new StringField('url', 'url'),
        new BoolField('private', 'private'),
    ]);}
}";

const WRITER: &str = r"<?php namespace App;
use Shopware\Core\Framework\DataAbstractionLayer\EntityRepository;
class Reader {
    private const KEY = 'key';
    /** @param EntityRepository<ItemList> $items */
    public function __construct(private readonly EntityRepository $items) {}
    public function run($context, string $id, $data, int $count, ?bool $flag, int|string $mixed, array $list) {
        $this->items->upsert([['id' => $id, BODY]], $context);
    }
}";

fn with_rows(test: impl FnOnce(&TestClient, &str, &mut dyn FnMut(&str) -> Vec<Value>)) {
    let plugins = |root: &std::path::Path| {
        // The fields are deprecated since Shopware 6.7.
        for (plugin, version) in [("Old", "~6.6.0"), ("New", "~6.7.0")] {
            let composer = json!({
                "name":"acme/plugin", "type":"shopware-platform-plugin",
                "require":{"shopware/core":version}
            });
            let path = format!("custom/plugins/{plugin}/composer.json");
            write_file(root, &path, &composer.to_string());
        }
    };
    with_project("", json!({}), plugins, |client, uri, _| {
        for (name, source) in [("Product", PRODUCT), ("Media", MEDIA)] {
            let definition = uri.replace("Reader.php", &format!("{name}Definition.php"));
            client.open(&definition, 1, source);
        }
        let mut version = 1;
        let mut check = |source: &str| {
            version += 1;
            client.change(uri, version, source);
            let result = client.call(
                "textDocument/diagnostic",
                json!({"textDocument":{"uri":uri}}),
            );
            let mut found = result["items"].as_array().unwrap().clone();
            found.retain(|d| {
                [UNKNOWN, VALUE, DEPRECATED]
                    .iter()
                    .any(|code| d["code"] == *code)
            });
            found
        };
        test(client, uri, &mut check);
    });
}

fn messages(problems: &[Value]) -> Vec<&str> {
    problems
        .iter()
        .map(|d| d["message"].as_str().unwrap())
        .collect()
}

#[test]
fn unknown_keys_are_reported_in_every_row() {
    with_rows(|_, _, check| {
        for (body, expected) in [
            (
                "'productNumbr' => $id, 'other' => 1",
                &[
                    "Unknown DAL field 'productNumbr' on entity 'product'. Did you mean 'productNumber'?",
                    "Unknown DAL field 'other' on entity 'product'.",
                ][..],
            ),
            // The correct key is already in the row.
            (
                "'productNumbr' => $id, 'productNumber' => $id",
                &["Unknown DAL field 'productNumbr' on entity 'product'."],
            ),
            // Other keys of a row with a computed key or a spread still count.
            (
                "self::KEY => 1, $id => 1, ...$data, 'other' => 1",
                &["Unknown DAL field 'other' on entity 'product'."],
            ),
            (
                "'cover' => ['urll' => $id], 'gallery' => [['url' => $id], 'key' => ['urls' => $id]]",
                &[
                    "Unknown DAL field 'urll' on entity 'media'. Did you mean 'url'?",
                    "Unknown DAL field 'urls' on entity 'media'. Did you mean 'url'?",
                ],
            ),
            (
                "'config' => ['any' => 1], 'name' => ['en-GB' => $id], 'versionId' => $id, 'extensions' => ['other' => []], 'createdAt' => $data",
                &[],
            ),
        ] {
            assert_eq!(
                messages(&check(&WRITER.replace("BODY", body))),
                expected,
                "{body}"
            );
        }
        for call in ["create", "update"] {
            let source = WRITER
                .replace("upsert", call)
                .replace("BODY", "'other' => 1");
            assert_eq!(check(&source).len(), 1, "{call}");
        }
        let search = WRITER
            .replace("upsert", "search")
            .replace("BODY", "'other' => 1");
        assert!(check(&search).is_empty());
    });
}

#[test]
fn values_are_reported_when_no_possible_type_fits() {
    with_rows(|_, _, check| {
        for (body, expected) in [
            (
                "'active' => 1",
                "product.active' expects a boolean, got an integer",
            ),
            (
                "'active' => $id",
                "product.active' expects a boolean, got a string",
            ),
            (
                "'active' => (int) $data",
                "product.active' expects a boolean, got an integer",
            ),
            (
                "'stock' => '5'",
                "product.stock' expects an integer, got a string",
            ),
            (
                "'stock' => 1.5",
                "product.stock' expects an integer, got a float",
            ),
            (
                "'weight' => 'heavy'",
                "product.weight' expects a number or numeric string, got a string",
            ),
            (
                "'productNumber' => $count",
                "product.productNumber' expects a string, got an integer",
            ),
            (
                "'productNumber' => ['en-GB' => $id]",
                "product.productNumber' expects a string, got an array",
            ),
            (
                "'productNumber' => new \\stdClass()",
                "product.productNumber' expects a string, got an object",
            ),
            (
                "'cover' => $id",
                "product.cover' expects a single associated row, got a string",
            ),
            (
                "'cover' => [['url' => $id]]",
                "product.cover' expects a single associated row, got a list",
            ),
            (
                "'gallery' => $id",
                "product.gallery' expects a collection of associated rows, got a string",
            ),
            (
                "'gallery' => ['id' => $id]",
                "product.gallery' expects an array for each associated row, got a string",
            ),
            (
                "'cover' => ['private' => 0]",
                "media.private' expects a boolean, got an integer",
            ),
            (
                "'extensions' => ['stock' => '5']",
                "product.stock' expects an integer, got a string",
            ),
            (
                "'active' => $mixed",
                "product.active' expects a boolean, got a string",
            ),
        ] {
            let found = check(&WRITER.replace("BODY", body));
            assert_eq!(messages(&found), [format!("Field '{expected}.")], "{body}");
        }
        for body in [
            "'active' => $flag, 'stock' => $count, 'weight' => $count, 'productNumber' => $id",
            "'active' => null, 'stock' => null, 'cover' => null",
            "'active' => $data, 'stock' => $mixed, 'productNumber' => $mixed",
            "'active' => $data['active'] ?? true, 'active' => !$id, 'stock' => $count + 1",
            "'weight' => '1.5', 'weight' => $id, 'weight' => 1",
            "'cover' => $list, 'gallery' => $list, 'cover' => [], 'gallery' => [$list]",
            "'config' => 1, 'name' => 1, 'coverId' => 1",
        ] {
            assert_eq!(
                messages(&check(&WRITER.replace("BODY", body))),
                [""; 0],
                "{body}"
            );
        }
    });
}

#[test]
fn deprecated_fields_name_their_replacement() {
    with_rows(|_, _, check| {
        let found = check(&WRITER.replace("BODY", "'number' => $id"));
        assert_eq!(
            messages(&found),
            [
                "DAL field 'number' on entity 'product' is deprecated since 6.7 and will be removed in 6.8. Use 'productNumber' instead."
            ]
        );
        assert_eq!(found[0]["code"], DEPRECATED);
        assert_eq!(found[0]["severity"], 2);
    });
}

#[test]
fn deprecated_fields_are_hints_while_a_plugin_supports_older_versions() {
    with_rows(|client, uri, _| {
        for (plugin, severity) in [("Old", 4), ("New", 2)] {
            let writer = uri.replace("src/Reader.php", &format!("custom/plugins/{plugin}/W.php"));
            let source = WRITER
                .replace("Reader", plugin)
                .replace("BODY", "'number' => $id");
            client.open(&writer, 1, &source);
            let result = client.call(
                "textDocument/diagnostic",
                json!({"textDocument":{"uri":writer}}),
            );
            let found = result["items"].as_array().unwrap();
            let problem = found.iter().find(|d| d["code"] == DEPRECATED).unwrap();
            assert_eq!(problem["severity"], severity, "{plugin}");
        }
    });
}

#[test]
fn fixes_correct_the_key_or_the_literal() {
    with_rows(|client, uri, check| {
        for (body, edit) in [
            ("'productNumbr' => $id", Some("productNumber")),
            ("'number' => $id", Some("productNumber")),
            ("'number' => $id, 'productNumber' => $id", None),
            ("'active' => 1", Some("true")),
            ("'active' => 'false'", Some("false")),
            ("'active' => 2", None),
            ("'stock' => '5'", Some("5")),
            ("'stock' => '05'", None),
            ("'stock' => 5.0", None),
        ] {
            let found = check(&WRITER.replace("BODY", body));
            assert_eq!(found.len(), 1, "{body}");
            let actions = client.call(
                "textDocument/codeAction",
                json!({
                    "textDocument":{"uri":uri}, "range":found[0]["range"],
                    "context":{"diagnostics":[found[0]],"only":["quickfix"]}
                }),
            );
            let title = edit.map(|text| match found[0]["code"].as_str() {
                Some(VALUE) => format!("Use {text}"),
                _ => format!("Replace with '{text}'"),
            });
            // Null without an action.
            let titles: Vec<_> = actions
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|action| action["title"].as_str())
                .filter(|title| title.starts_with("Use ") || title.starts_with("Replace with"))
                .collect();
            assert_eq!(
                titles,
                title.as_deref().into_iter().collect::<Vec<_>>(),
                "{body}"
            );
        }
    });
}
