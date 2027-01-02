//! One field path and the same live service and PHP inputs across providers.
mod write;
mod write_fields;

use super::{TestClient, file_uri, json, write_file};
use crate::tests::{support::workspace_server, twig_app_script_test::repository::fixture};
use serde_json::Value;

const QUERY: &str = r"<?php namespace App;
use Shopware\Core\Framework\DataAbstractionLayer\EntityRepository;
use Shopware\Core\Framework\DataAbstractionLayer\Search\Criteria;
use Shopware\Core\Framework\DataAbstractionLayer\Search\Filter\EqualsFilter as Eq;
class Reader {
    /** @param EntityRepository<ItemList> $items */
    public function __construct(private readonly EntityRepository $items) {}
    public function run($context) {
        $c = new Criteria();
        $c->addFilter(new Eq('productNuber', true));
        $this->items->search($c, $context);
    }
}";
const GENERIC_DOC: &str = "/** @param EntityRepository<ItemList> $items */";
const CONFIG: &str = r#"<container><services><service id="reader.service" class="App\Reader">
    <argument type="service" id="product.repository"/>
</service></services></container>"#;

fn with_reader(config: &str, test: impl FnOnce(&TestClient, &str, &str)) {
    with_reader_options(config, json!({}), test);
}

fn with_reader_options(config: &str, options: Value, test: impl FnOnce(&TestClient, &str, &str)) {
    with_project(config, options, |_| {}, test);
}

/// `prepare` adds files that are read when the server starts.
fn with_project(
    config: &str,
    options: Value,
    prepare: impl FnOnce(&std::path::Path),
    test: impl FnOnce(&TestClient, &str, &str),
) {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    fixture(root);
    write_file(
        root,
        "src/Repository.php",
        r"<?php namespace Shopware\Core\Framework\DataAbstractionLayer;
/** @template TCollection of EntityCollection */
class EntityRepository {
    public function search($criteria, $context) {}
    public function searchIds($criteria, $context) {}
    public function aggregate($criteria, $context) {}
}",
    );
    let services = "src/Resources/config/services.xml";
    if !config.is_empty() {
        write_file(root, services, config);
    }
    prepare(root);
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, options);
    client.wait_notification("shopware/indexingCompleted");
    let uri = file_uri(&root.join("src/Reader.php"));
    client.open(&uri, 1, QUERY);
    test(&client, &uri, &file_uri(&root.join(services)));
    client.shutdown().unwrap();
}

fn problems(client: &TestClient, uri: &str) -> Vec<String> {
    let result = client.call(
        "textDocument/diagnostic",
        json!({"textDocument":{"uri":uri}}),
    );
    result["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|diagnostic| diagnostic["code"] == "shopware.dal.unknown-field")
        .map(|d| d["message"].as_str().unwrap().to_owned())
        .collect()
}

fn request(client: &TestClient, uri: &str, method: &str, source: &str, field: &str) -> Value {
    let prefix = source.split_once(field).unwrap().0;
    let position = json!({"line":prefix.matches('\n').count(), "character":prefix.rsplit('\n').next().unwrap().encode_utf16().count()+1});
    client.call(
        method,
        json!({"textDocument":{"uri":uri}, "position":position}),
    )
}

fn has_label(result: &Value, label: &str) -> bool {
    result["items"]
        .as_array()
        .or_else(|| result.as_array())
        .unwrap()
        .iter()
        .any(|item| item["label"] == label)
}

fn criteria_query(calls: &str) -> String {
    QUERY
        .replace(
            r"use Shopware\Core\Framework\DataAbstractionLayer\Search\Filter\EqualsFilter as Eq;",
            "",
        )
        .replace("$c->addFilter(new Eq('productNuber', true));", calls)
}

#[test]
fn php_criteria_complete_and_navigate_paths_from_the_repository() {
    with_reader("", |client, uri, _| {
        let source = criteria_query(
            "$c->addAssociation('cover.parent')->addFields(['productNumber', 'cover.url']);
             $c->getAssociation(path: 'cover')->addFields(fields: ['createdAt']);",
        );
        client.change(uri, 2, &source);
        assert!(problems(client, uri).is_empty());
        for (field, expected, absent) in [
            ("cover", "cover", ["productNumber", "parent"]),
            ("parent", "parent", ["url", "cover"]),
            ("productNumber", "productNumber", ["parent", "url"]),
            ("url", "url", ["productNumber", "cover"]),
            ("createdAt", "url", ["productNumber", "cover"]),
        ] {
            let items = request(client, uri, "textDocument/completion", &source, field);
            assert!(has_label(&items, expected), "{field}: {items}");
            for name in absent {
                assert!(!has_label(&items, name), "{field}: {items}");
            }
        }
        for (field, class) in [("cover", "ProductDefinition"), ("url", "MediaDefinition")] {
            let hover = request(client, uri, "textDocument/hover", &source, field);
            assert!(
                hover["contents"]["value"].as_str().unwrap().contains(class),
                "{hover}"
            );
            let locations = request(client, uri, "textDocument/definition", &source, field);
            assert_eq!(locations.as_array().unwrap().len(), 1, "{locations}");
            assert!(
                locations[0]["uri"]
                    .as_str()
                    .unwrap()
                    .ends_with(&format!("/{class}.php"))
            );
        }

        let source = criteria_query("$c->addFields(['cover.']);");
        client.change(uri, 3, &source);
        let items = request(client, uri, "textDocument/completion", &source, ".']");
        assert!(
            has_label(&items, "url") && !has_label(&items, "productNumber"),
            "{items}"
        );
        assert!(problems(client, uri).is_empty());
    });
}

#[test]
fn php_criteria_check_associations_and_fix_only_the_incorrect_field_segment() {
    with_reader("", |client, uri, _| {
        let source = criteria_query(
            "$c->addAssociations(paths: ['cover.parent', 'productNumber']);
             $c->getAssociation('cover')->addAssociation('url');
             /* 🔎 */ $c->addFields(['productNumber', 'cover.ulr']);",
        );
        client.change(uri, 2, &source);
        assert_eq!(
            problems(client, uri),
            [
                "Unknown DAL association 'productNumber' on entity 'product'.",
                "Unknown DAL association 'url' on entity 'media'.",
                "Unknown DAL field 'ulr' on entity 'media'. Did you mean 'url'?",
            ]
        );

        let prefix = source.split_once("ulr").unwrap().0;
        let line = prefix.matches('\n').count();
        let start = prefix.rsplit('\n').next().unwrap().encode_utf16().count();
        let range = json!({"start":{"line":line,"character":start},"end":{"line":line,"character":start+3}});
        let report = client.call(
            "textDocument/diagnostic",
            json!({"textDocument":{"uri":uri}}),
        );
        let issue = report["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["code"] == "shopware.dal.unknown-field" && item["range"] == range)
            .unwrap();
        let actions = client.call(
            "textDocument/codeAction",
            json!({"textDocument":{"uri":uri}, "range":range, "context":{"diagnostics":[issue],"only":["quickfix"]}}),
        );
        let edit = &actions
            .as_array()
            .unwrap()
            .iter()
            .find(|action| action["title"] == "Replace with 'url'")
            .unwrap_or_else(|| panic!("{actions}"))["edit"];
        let changes = edit["changes"]
            .get(uri)
            .unwrap_or(&edit["documentChanges"][0]["edits"]);
        assert_eq!(changes, &json!([{"range":range,"newText":"url"}]));
    });
}

#[test]
fn php_criteria_follow_fluent_initializers_and_typed_parameters_until_reassignment() {
    with_reader("", |client, uri, _| {
        let fluent = criteria_query("").replace(
            "new Criteria();",
            "(new Criteria())->addAssociations(['covr'])->setTitle('query');",
        );
        client.change(uri, 2, &fluent);
        assert_eq!(
            problems(client, uri),
            ["Unknown DAL association 'covr' on entity 'product'. Did you mean 'cover'?"]
        );

        let parameter = criteria_query("$c->setTitle('query')->addFields(['productNuber']);")
            .replace(r"Search\Criteria;", r"Search\Criteria as Query;")
            .replace("run($context)", "run(Query $c, $context)")
            .replace("$c = new Criteria();", "");
        client.change(uri, 3, &parameter);
        assert_eq!(
            problems(client, uri),
            ["Unknown DAL field 'productNuber' on entity 'product'. Did you mean 'productNumber'?"]
        );
        let items = request(
            client,
            uri,
            "textDocument/completion",
            &parameter,
            "productNuber",
        );
        assert!(
            has_label(&items, "productNumber") && !has_label(&items, "url"),
            "{items}"
        );

        for (version, source) in [
            (4, parameter.replace("Query $c", r"\Other\Criteria $c")),
            (
                5,
                parameter.replace(
                    "$this->items->search",
                    "$c = new Query(); $this->items->search",
                ),
            ),
            (
                6,
                parameter.replace("setTitle('query')", "cloneForRead([])"),
            ),
        ] {
            client.change(uri, version, &source);
            assert!(problems(client, uri).is_empty(), "{source}");
        }
    });
}

#[test]
fn php_criteria_offer_unscoped_completion_only_for_criteria_receivers() {
    with_reader("", |client, uri, _| {
        let source = r"<?php
use Shopware\Core\Framework\DataAbstractionLayer\Search\Criteria;
function configure(Criteria $query, \Other\Builder $criteria) {
    $query->addAssociation('cover');
    $query->addFields(['cover.url']);
    $criteria->addFields(['productNumber']);
    $criteria->addAssociation('cover.unknown');
}";
        client.change(uri, 2, source);
        assert!(problems(client, uri).is_empty());
        let complete = |field| request(client, uri, "textDocument/completion", source, field);
        let items = complete("cover");
        assert!(
            has_label(&items, "cover") && !has_label(&items, "productNumber"),
            "{items}"
        );
        let items = complete("url");
        assert!(
            has_label(&items, "url") && !has_label(&items, "productNumber"),
            "{items}"
        );
        let items = complete("productNumber");
        assert!(
            items.is_null() || !has_label(&items, "productNumber"),
            "{items}"
        );
    });
}

#[test]
fn php_criteria_require_a_confirmed_owner_for_diagnostics() {
    with_reader(CONFIG, |client, uri, config| {
        let source = criteria_query(
            "$other->addFields(['cover.ulr']);
             $other->addAssociation('cover.unknown');
             $c->addFields(['url', 'cover.' . $key]);",
        )
        .replace(GENERIC_DOC, "");
        client.change(uri, 2, &source);
        let product = problems(client, uri);
        assert_eq!(product, ["Unknown DAL field 'url' on entity 'product'."]);
        client.open(
            config,
            1,
            &CONFIG.replace("product.repository", "media.repository"),
        );
        assert!(problems(client, uri).is_empty());
        client.close_document(config);
        assert_eq!(problems(client, uri), product);

        let inline = criteria_query("").replace(
            "search($c,",
            "search((new Criteria())->addAssociation('cover')->addFields(['cover.ulr']),",
        );
        client.change(uri, 3, &inline);
        assert_eq!(
            problems(client, uri),
            ["Unknown DAL field 'ulr' on entity 'media'. Did you mean 'url'?"]
        );
    });
}

#[test]
fn php_repository_generic_scopes_all_field_providers() {
    with_reader("", |client, uri, _| {
        assert_eq!(
            problems(client, uri),
            ["Unknown DAL field 'productNuber' on entity 'product'. Did you mean 'productNumber'?"]
        );
        let source = QUERY.replace("productNuber", "createdAt");
        client.change(uri, 2, &source);
        let items = request(client, uri, "textDocument/completion", &source, "createdAt");
        assert!(has_label(&items, "productNumber"), "{items}");
        assert!(!has_label(&items, "url"));
        let hover = request(client, uri, "textDocument/hover", &source, "createdAt");
        let text = hover["contents"]["value"].as_str().unwrap();
        assert!(
            text.contains("ProductDefinition") && !text.contains("MediaDefinition"),
            "{hover}"
        );
        let definitions = request(client, uri, "textDocument/definition", &source, "createdAt");
        assert_eq!(definitions.as_array().unwrap().len(), 1, "{definitions}");
        assert!(
            definitions[0]["uri"]
                .as_str()
                .unwrap()
                .ends_with("/ProductDefinition.php")
        );
        client.change(
            uri,
            3,
            &QUERY
                .replace("addFilter(", "getAssociation('cover')->addPostFilter(")
                .replace("productNuber", "ulr"),
        );
        assert_eq!(
            problems(client, uri),
            ["Unknown DAL field 'ulr' on entity 'media'. Did you mean 'url'?"]
        );
    });
}

#[test]
fn php_repository_follows_config_and_open_overrides() {
    with_reader(CONFIG, |client, uri, config| {
        let source = QUERY.replace(GENERIC_DOC, "");
        client.change(uri, 2, &source);
        let product = problems(client, uri);
        assert_eq!(product.len(), 1, "{product:?}");
        assert!(product[0].contains("'product'"));
        client.open(
            config,
            1,
            &CONFIG.replace("product.repository", "media.repository"),
        );
        let media = problems(client, uri);
        assert_eq!(media.len(), 1, "{media:?}");
        assert!(media[0].contains("'media'"), "{media:?}");
        client.change(uri, 3, QUERY);
        assert!(
            problems(client, uri).is_empty(),
            "conflicting type and binding"
        );
        client.change(uri, 4, &source);
        client.change(config, 2, "<container/>");
        assert!(problems(client, uri).is_empty());
        client.close_document(config);
        assert_eq!(problems(client, uri), product);
    });
}

#[test]
fn php_repository_uses_names_only_for_completion() {
    with_reader("", |client, uri, _| {
        let by_name = QUERY
            .replace(GENERIC_DOC, "")
            .replace("items", "productRepository");
        client.change(uri, 2, &by_name);
        assert!(problems(client, uri).is_empty());
        let items = request(
            client,
            uri,
            "textDocument/completion",
            &by_name,
            "productNuber",
        );
        assert!(
            has_label(&items, "productNumber") && !has_label(&items, "url"),
            "{items}"
        );
        let source = by_name.replace("productNuber", "createdAt");
        client.change(uri, 3, &source);
        let definitions = request(client, uri, "textDocument/definition", &source, "createdAt");
        assert!(definitions.as_array().unwrap().len() > 1, "{definitions}");

        let reassigned = QUERY.replace(
            "$this->items->search",
            "$c = new Criteria(); $this->items->search",
        );
        client.change(uri, 4, &reassigned);
        assert!(problems(client, uri).is_empty());
        let ambiguous = QUERY
            .replace(
                "EntityRepository $items)",
                "EntityRepository $items, private EntityRepository $second)",
            )
            .replace(
                "$this->items->search",
                "$this->second->search($c, $context); $this->items->search",
            );
        client.change(uri, 5, &ambiguous);
        assert!(problems(client, uri).is_empty());

        let inline = QUERY.replace("$c = new Criteria();\n        $c->addFilter(new Eq('productNuber', true));\n        $this->items->search($c, $context);",
            "$this->items->searchIds(context: $context, criteria: (new Criteria())->addFilter(new Eq('productNuber', true)));");
        client.change(uri, 6, &inline);
        assert_eq!(problems(client, uri).len(), 1);
        let initialized = QUERY.replace(
            "new Criteria();\n        $c->addFilter",
            "(new Criteria())->addFilter",
        );
        client.change(uri, 7, &initialized);
        assert_eq!(problems(client, uri).len(), 1);
    });
}

#[test]
fn php_repository_matches_constructor_parameters_and_inline_bindings() {
    let config = CONFIG.replace("type=\"service\"", "key=\"$repo\" type=\"service\"");
    with_reader(&config, |client, uri, _| {
        let assigned = QUERY
            .replace(GENERIC_DOC, "")
            .replace(
                "public function __construct(private readonly EntityRepository $items) {}",
                "private EntityRepository $items;
             public function __construct(EntityRepository $repo) { $this->items = $repo; }",
            )
            .replace("->search(", "->aggregate(");
        client.change(uri, 2, &assigned);
        let issue = problems(client, uri);
        assert_eq!(issue.len(), 1, "{issue:?}");
        assert!(issue[0].contains("'product'"));
        let attribute = QUERY.replace(GENERIC_DOC,"").replace(
            "private readonly EntityRepository $items",
            r"#[\Symfony\Component\DependencyInjection\Attribute\Autowire(service: 'media.repository')] private readonly EntityRepository $items",
        );
        client.change(uri, 3, &attribute);
        let issue = problems(client, uri);
        assert_eq!(issue.len(), 1, "{issue:?}");
        assert!(issue[0].contains("'media'"));
        let shorthand = QUERY.replace(GENERIC_DOC, "").replace(
            "private readonly EntityRepository $items",
            r"#[\Symfony\Component\DependencyInjection\Attribute\Autowire('@media.repository')] private readonly EntityRepository $items",
        );
        client.change(uri, 4, &shorthand);
        let issue = problems(client, uri);
        assert_eq!(issue.len(), 1, "{issue:?}");
        assert!(issue[0].contains("'media'"));
        let custom_service_with_doc = QUERY.replace(
            "private readonly EntityRepository $items",
            r"#[\Symfony\Component\DependencyInjection\Attribute\Autowire('@custom.item_repository')] private readonly EntityRepository $items",
        );
        client.change(uri, 5, &custom_service_with_doc);
        let issue = problems(client, uri);
        assert_eq!(issue.len(), 1, "{issue:?}");
        assert!(issue[0].contains("'product'"), "{issue:?}");
    });
}

#[test]
fn php_dal_field_inspection_caches_and_invalidates_input_revision() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    fixture(root);
    write_file(
        root,
        "src/Repository.php",
        r"<?php namespace Shopware\Core\Framework\DataAbstractionLayer;
/** @template TCollection of EntityCollection */
class EntityRepository {
    public function search($criteria, $context) {}
}",
    );
    let services = "src/Resources/config/services.xml";
    write_file(root, services, CONFIG);
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");

    let uri = file_uri(&root.join("src/Reader.php"));
    let service_uri = file_uri(&root.join(services));
    let source = QUERY.replace(GENERIC_DOC, "");
    client.open(&uri, 1, &source);
    client.wait_diagnostics(&[uri.as_str()]);

    let uris = [uri.clone()];
    let key = (uri.clone(), "shopware.dal.field".to_owned());
    let before = super::audit(&server, &uris);
    assert!(
        before[&key].input_revision.is_some(),
        "expected cached input revision for PHP DAL field inspection"
    );
    assert_eq!(before[&key].diagnostics.len(), 1);
    assert!(before[&key].diagnostics[0].message.contains("'product'"));

    client.open(
        &service_uri,
        1,
        &CONFIG.replace("product.repository", "media.repository"),
    );
    let live_problems = problems(&client, &uri);
    assert_eq!(live_problems.len(), 1, "{live_problems:?}");
    assert!(live_problems[0].contains("'media'"));
    let live = super::audit(&server, &uris);
    assert_ne!(before[&key].input_revision, live[&key].input_revision);
    assert_eq!(live[&key].diagnostics.len(), 1);
    assert!(live[&key].diagnostics[0].message.contains("'media'"));

    client.close_document(&service_uri);
    let restored_problems = problems(&client, &uri);
    assert_eq!(restored_problems.len(), 1, "{restored_problems:?}");
    assert!(restored_problems[0].contains("'product'"));
    let closed = super::audit(&server, &uris);
    assert_ne!(live[&key].input_revision, closed[&key].input_revision);
    assert!(closed[&key].diagnostics[0].message.contains("'product'"));

    write_file(
        root,
        services,
        &CONFIG.replace("product.repository", "media.repository"),
    );
    let disk = super::wait_for_index_change(&server, &uris, &closed)
        .expect("services.xml disk change should advance DAL field input_revision");
    assert_ne!(closed[&key].input_revision, disk[&key].input_revision);
    assert_eq!(disk[&key].diagnostics.len(), 1);
    assert!(disk[&key].diagnostics[0].message.contains("'media'"));
    client.shutdown().unwrap();
}

#[test]
fn php_repository_collection_distinguishes_duplicate_dal_names() {
    with_reader(CONFIG, |client, uri, _| {
        let duplicate = uri.replace("Reader.php", "FixtureDefinition.php");
        let source = r"<?php namespace App;
class FixtureDefinition extends EntityDefinition {
    public function getEntityName(): string { return 'product'; }
    public function getCollectionClass(): string { return FixtureList::class; }
    protected function defineFields() { return new FieldCollection([new StringField('extra', 'extra')]); }
}";
        client.open(&duplicate, 1, source);
        let items = request(
            client,
            uri,
            "textDocument/completion",
            QUERY,
            "productNuber",
        );
        assert!(has_label(&items, "productNumber"));
        assert!(!has_label(&items, "extra"));
        assert!(!has_label(&items, "url"));
        assert_eq!(problems(client, uri).len(), 1);
        // The service name alone cannot tell the definitions apart.
        client.change(uri, 2, &QUERY.replace(GENERIC_DOC, ""));
        assert!(problems(client, uri).is_empty());
        client.change(uri, 3, QUERY);
        client.change(&duplicate, 2, &source.replace("FixtureList", "ItemList"));
        assert!(problems(client, uri).is_empty());
        client.close_document(&duplicate);
        assert_eq!(problems(client, uri).len(), 1);
    });
}

#[test]
fn php_filter_choices_require_a_confirmed_unqualified_field_owner() {
    with_reader("", |client, uri, _| {
        let definition = uri.replace("Reader.php", "ProductDefinition.php");
        client.open(
            &definition,
            1,
            r"<?php namespace App;
class ProductDefinition extends EntityDefinition {
    protected function defineFields(): FieldCollection {return new FieldCollection([
        (new StringField('basis','basis'))->addFlags(new Choice(['gross','net'], true)),
    ]);}
    public function getEntityName(): string {return 'product';}
    public function getEntityClass(): string {return Item::class;}
    public function getCollectionClass(): string {return ItemList::class;}
}",
        );
        let query = QUERY.replace("'productNuber', true", "'basis', 'gorss'");
        for (version, source, expected) in [
            (2, query.clone(), 1),
            (3, query.replace(GENERIC_DOC, ""), 0),
        ] {
            client.change(uri, version, &source);
            let result = client.call(
                "textDocument/diagnostic",
                json!({"textDocument":{"uri":uri}}),
            );
            let count = result["items"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|d| d["code"] == "shopware.dal.invalid-filter-choice")
                .count();
            assert_eq!(count, expected, "{result}");
            let items = request(client, uri, "textDocument/completion", &source, "gorss");
            assert_eq!(has_label(&items, "gross"), expected == 1, "{source}");
        }
    });
}

#[test]
fn php_criteria_report_deprecated_fields_of_the_repository() {
    with_reader("", |client, uri, _| {
        let definition = uri.replace("Reader.php", "ProductDefinition.php");
        client.open(
            &definition,
            1,
            r"<?php
namespace App;
class ProductDefinition extends EntityDefinition {
    const ENTITY_NAME = 'product';
    protected function defineFields() {return new FieldCollection([
        (new ManyToOneAssociationField('cover', 'cover_id', MediaDefinition::class))->addFlags(new Deprecated('v6.7.0.0', 'v6.8.0.0', 'media')),
        (new StringField('number', 'number'))->addFlags(new Deprecated('v6.7.0.0', 'v6.8.0.0', 'productNumber')),
        new StringField('product_number', 'productNumber'),
    ]);}
    public function getEntityClass(): string {return Item::class;}
    public function getCollectionClass(): string {return ItemList::class;}
}",
        );
        client.change(
            uri,
            2,
            &criteria_query("$c->addAssociation('cover')->addFields(['number', 'productNumber']);"),
        );
        let result = client.call(
            "textDocument/diagnostic",
            json!({"textDocument":{"uri":uri}}),
        );
        let found: Vec<_> = result["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|d| d["code"] == "shopware.dal.deprecated-field")
            .map(|d| d["message"].as_str().unwrap())
            .collect();
        assert_eq!(
            found,
            [
                "DAL association 'cover' on entity 'product' is deprecated since 6.7 and will be removed in 6.8. Use 'media' instead.",
                "DAL field 'number' on entity 'product' is deprecated since 6.7 and will be removed in 6.8. Use 'productNumber' instead.",
            ]
        );
    });
}
