//! Repository searches go through the real hook, PHP and DAL indexes.
use super::{
    TestClient, Value, file_uri, has_label, json, live_requests, suggestion, workspace_server,
    write_file,
};
use std::path::Path;

mod aggregation_results;
mod deprecations;
mod navigation;

pub(in crate::tests) const SCRIPT: &str = "custom/apps/Demo/Resources/scripts/sample/main.twig";

pub(in crate::tests) fn fixture(root: &Path) {
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    write_file(root, SCRIPT, "");
    write_file(
        root,
        "src/Collection.php",
        r"<?php
namespace Shopware\Core\Framework\DataAbstractionLayer;
/**
 * @template TElement
 * @implements \IteratorAggregate<string,TElement>
 */
class EntityCollection implements \IteratorAggregate {
    /** @return TElement|null */
    public function first() {}
    /** @return array<string,TElement> */
    public function getElements(): array {}
}",
    );
    write_file(
        root,
        "src/Result.php",
        r"<?php
namespace Shopware\Core\Framework\DataAbstractionLayer\Search;
use Shopware\Core\Framework\DataAbstractionLayer\EntityCollection;
/**
 * @template TCollection of EntityCollection
 * @extends EntityCollection<TElement>
 */
class EntitySearchResult extends EntityCollection {
    /** @return TCollection */
    public function getEntities(): EntityCollection {}
    public function getTotal(): int {}
    public function getAggregations(): AggregationResult\AggregationResultCollection {}
}",
    );
    write_file(
        root,
        "src/Facades.php",
        r"<?php
namespace Shopware\Core\Framework\DataAbstractionLayer\Facade;
use Shopware\Core\Framework\DataAbstractionLayer\Search\EntitySearchResult;
class SampleHook {
    const HOOK_NAME = 'sample';
    public static function getServiceIds(): array {
        return [RepositoryFacadeHookFactory::class, SalesChannelRepositoryFacadeHookFactory::class];
    }
}
class RepositoryFacadeHookFactory extends HookServiceFactory {
    public function getName(): string {return 'repository';}
    public function factory(): RepositoryFacade {}
}
class SalesChannelRepositoryFacadeHookFactory extends HookServiceFactory {
    public function getName(): string {return 'store';}
    public function factory(): SalesChannelRepositoryFacade {}
}
class RepositoryFacade {
    public function aggregate(string $entityName, array $criteria): \Shopware\Core\Framework\DataAbstractionLayer\Search\AggregationResult\AggregationResultCollection {}
    public function search(string $entityName, array $criteria): EntitySearchResult {}
    public function ids(string $entityName, array $criteria): array {}
}
class SalesChannelRepositoryFacade extends RepositoryFacade {}",
    );
    write_file(
        root,
        "src/Item.php",
        r"<?php namespace App;
use Shopware\Core\Framework\DataAbstractionLayer\EntityCollection;
class Item { public function getProductNumber(): string {} }
/** @extends EntityCollection<Item> */
class ItemList extends EntityCollection { public function getNumbers(): array {} }
class Image { public function getUrl(): string {} }",
    );
    write_file(
        root,
        "src/ProductDefinition.php",
        r"<?php namespace App;
class ProductDefinition extends EntityDefinition {
    protected function defineFields(): FieldCollection {return new FieldCollection([
        new StringField('product_number', 'productNumber'),
        new ManyToOneAssociationField('cover', 'cover_id', MediaDefinition::class),
    ]);}
    public function getEntityName(): string {return 'product';}
    public function getEntityClass(): string {return Item::class;}
    public function getCollectionClass(): string {return ItemList::class;}
}",
    );
    write_file(
        root,
        "src/MediaDefinition.php",
        r"<?php namespace App;
class MediaDefinition extends EntityDefinition {
    protected function defineFields(): FieldCollection {return new FieldCollection([
        new StringField('url', 'url'),
        new ManyToOneAssociationField('parent', 'parent_id', MediaDefinition::class),
    ]);}
    public function getEntityName(): string {return 'media';}
    public function getEntityClass(): string {return Image::class;}
}",
    );
}

#[test]
fn search_uses_the_entity_of_each_call_in_the_live_script() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    fixture(root);
    let script = file_uri(&root.join(SCRIPT));
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let mut request = live_requests(&client, &script);

    let prefix = "{% set repo = services.repository %}{% set items = repo.search('product', {}) %}{% set images = repo.search('media', {}) %}";
    for (suffix, label) in [
        (
            "{% for item in items %}{{ item.<caret> }}{% endfor %}",
            "productNumber",
        ),
        (
            "{% foreach items.entities as id => item %}{{ item.<caret> }}{% endforeach %}",
            "productNumber",
        ),
        ("{{ items.getEntities().first().<caret> }}", "productNumber"),
        ("{{ items.first.<caret> }}", "productNumber"),
        ("{{ items.elements[0].<caret> }}", "productNumber"),
        ("{{ (items|first).<caret> }}", "productNumber"),
        ("{{ items.<caret> }}", "total"),
        ("{{ items.entities.<caret> }}", "numbers"),
        ("{{ images.entities.first.<caret> }}", "url"),
        (
            "{{ services.store.search(criteria: {}, entityName: 'media').first().<caret> }}",
            "url",
        ),
    ] {
        let result = request("textDocument/completion", &format!("{prefix}{suffix}"));
        assert!(has_label(&result, label), "{suffix}: {result}");
    }
    let member = format!(
        "{prefix}{{% foreach items as item %}}{{{{ item.productNu<caret>mber }}}}{{% endforeach %}}"
    );
    let location = request("textDocument/definition", &member);
    assert_eq!(location[0]["uri"], file_uri(&root.join("src/Item.php")));
    for (marked, expected) in [
        (member.as_str(), r"App\Item::getProductNumber"),
        (
            "{{ services.repository.sear<caret>ch('product', {}) }}",
            r"EntitySearchResult<App\ItemList>",
        ),
        (
            "{% for item in services.repository.search('product', {}) %}{{ it<caret>em }}{% endfor %}",
            r"App\Item",
        ),
    ] {
        let hover = request("textDocument/hover", marked);
        assert!(
            hover["contents"]["value"]
                .as_str()
                .is_some_and(|text| text.contains(expected)),
            "{marked}: {hover}"
        );
    }
    for source in [
        "{{ services.repository.search(entity, {}).first.<caret> }}",
        "{{ services.repository.search('unknown', {}).first.<caret> }}",
        "{{ services.repository.search('product' ~ suffix, {}).first.<caret> }}",
        "{{ services.repository.ids('product', {}).first.<caret> }}",
        "{% set services = {} %}{{ services.repository.search('product', {}).first.<caret> }}",
    ] {
        let result = request("textDocument/completion", source);
        assert!(!has_label(&result, "productNumber"), "{source}: {result}");
    }
    drop(request);
    client.shutdown().unwrap();
}

#[test]
fn cached_searches_follow_the_indexed_definition_and_enabled_domains() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    aggregation_results::result_classes(root);
    let script = file_uri(&root.join(SCRIPT));
    let complete = |options: Value| {
        let server = workspace_server(root, cache.path());
        let client = TestClient::start(&server);
        client.initialize(root, options);
        client.wait_notification("shopware/indexingCompleted");
        let mut request = live_requests(&client, &script);
        let result = request(
            "textDocument/completion",
            "{{ services.repository.search('product', {}).entities.first.<caret> }}",
        );
        let criteria = request(
            "textDocument/completion",
            "{{ services.repository.search('product', {fields: ['<caret>']}) }}",
        );
        let field =
            "{{ services.repository.search('product', {fields: ['prod<caret>uctNumber']}) }}";
        let hover = request("textDocument/hover", field);
        let target = request("textDocument/definition", field);
        let enabled = has_label(&criteria, "productNumber");
        let aggregation = "{% set totals = services.repository.aggregate('product', {aggregations: [{name: 'sales', type: 'stats', field: 'productNumber'}]}) %}";
        for (suffix, label) in [
            ("{{ totals.get('<caret>') }}", "sales"),
            ("{{ totals.get('sales').<caret> }}", "avg"),
        ] {
            let items = request("textDocument/completion", &format!("{aggregation}{suffix}"));
            assert_eq!(has_label(&items, label), enabled, "{suffix}: {items}");
        }
        assert_eq!(hover["contents"]["value"].is_string(), enabled, "{hover}");
        assert_eq!(target[0]["uri"].is_string(), enabled, "{target}");
        drop(request);
        client.change(
            &script,
            10,
            &format!("{aggregation}\n{{{{ totals.get('sales') }}}}"),
        );
        let position = json!({"line":1, "character":17});
        let highlights = client.call(
            "textDocument/documentHighlight",
            json!({"textDocument":{"uri":script}, "position":position}),
        );
        let references = client.call(
            "textDocument/references",
            json!({
                "textDocument":{"uri":script}, "position":position,
                "context":{"includeDeclaration":true}
            }),
        );
        if enabled {
            assert_eq!(highlights.as_array().unwrap().len(), 2);
            assert_eq!(references.as_array().unwrap().len(), 2);
        } else {
            assert!(highlights.is_null(), "{highlights}");
            assert!(references.is_null(), "{references}");
        }
        let edit = client.call(
            "textDocument/rename",
            json!({
                "textDocument":{"uri":script}, "position":position, "newName":"total"
            }),
        );
        assert_eq!(edit["changes"][&script].is_array(), enabled, "{edit}");
        client.shutdown().unwrap();
        (result, criteria)
    };
    for _ in 0..2 {
        let (result, criteria) = complete(json!({}));
        assert!(has_label(&result, "productNumber"));
        assert!(has_label(&criteria, "productNumber"));
    }
    let path = root.join("src/ProductDefinition.php");
    let original = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, original.replace("Item::class", "Image::class")).unwrap();
    let (result, _) = complete(json!({}));
    assert!(has_label(&result, "url"), "{result}");
    assert!(!has_label(&result, "productNumber"));
    std::fs::remove_file(&path).unwrap();
    let (result, criteria) = complete(json!({}));
    assert!(!has_label(&result, "url"));
    assert!(!has_label(&criteria, "productNumber"));
    std::fs::write(path, original).unwrap();
    for domain in ["shopware.dal", "shopware.appScripts"] {
        let (result, criteria) = complete(json!({"configuration":{"domains":{(domain):false}}}));
        assert!(!has_label(&result, "productNumber"), "{domain}: {result}");
        assert!(
            !has_label(&criteria, "productNumber"),
            "{domain}: {criteria}"
        );
    }
}

#[test]
fn script_criteria_completion_follows_the_live_hash_and_repository() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    fixture(root);
    let script = file_uri(&root.join(SCRIPT));
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let mut request = live_requests(&client, &script);

    for (marked, present, absent) in [
        (
            "{% do services.repository.search('product', {limit: 1, <caret>}) %}",
            "associations",
            "limit",
        ),
        (
            "{% do services.repository.search('product', {associations: {'<caret>': {}}}) %}",
            "cover",
            "productNumber",
        ),
        (
            "{% do services.store.ids('product', {associations: {cover: {associations: { <caret> }}}}) %}",
            "parent",
            "cover",
        ),
        (
            "{% set repo = services.repository %}{% do repo.search('product', {filter: [{field: '<caret>'}]}) %}",
            "productNumber",
            "url",
        ),
        (
            "{% do services.store.search(criteria: {fields: ['<caret>']}, entityName: 'media') %}",
            "url",
            "productNumber",
        ),
        (
            "{% do services.repository.aggregate('product', {'post-filter': [{type: 'multi', queries: [{field: 'cover.<caret>'}]}]}) %}",
            "url",
            "productNumber",
        ),
        (
            "{% do services.store.search('product', {filter: [{type: 'range', <caret>}]}) %}",
            "parameters",
            "value",
        ),
        (
            "{% do services.store.search('product', {filter: [{type: '<caret>'}]}) %}",
            "equalsAny",
            "productNumber",
        ),
        (
            "{% do services.store.search('product', {sort: [{field: 'product.cover.<caret>'}]}) %}",
            "url",
            "productNumber",
        ),
        (
            "{% do services.store.search('product', {filter: [{type: 'not', operator: '<caret>'}]}) %}",
            "XOR",
            "productNumber",
        ),
        (
            "{% do services.repository.search('product', {filter: [{type: 'multi', operator: '<caret>'}]}) %}",
            "OR",
            "XOR",
        ),
        (
            "{% do services.store.search('product', {sort: [{order: '<caret>'}]}) %}",
            "DESC",
            "productNumber",
        ),
        (
            "{% set c = {filter: {'<caret>': 1}} %}\n{% do services.repository.search('product', c) %}\n{% set c = {} %}{% do services.repository.search('media', c) %}",
            "productNumber",
            "url",
        ),
        (
            "{% set c = {associations: {cover: {fields: ['<caret>']}}} %}{% do services.repository.search('product', c) %}",
            "url",
            "productNumber",
        ),
        (
            "{% do services.repository.search('product', {includes: {media: ['<caret>']}}) %}",
            "url",
            "productNumber",
        ),
        (
            "{% do services.repository.search('product', {filter: [{type: 'since', parameters: {<caret>}}]}) %}",
            "operator",
            "gte",
        ),
        (
            "{% do services.repository.search('product', { filter: [{field: 'cover.<caret>",
            "url",
            "productNumber",
        ),
    ] {
        let result = request("textDocument/completion", marked);
        assert!(has_label(&result, present), "{marked}: {result}");
        assert!(!has_label(&result, absent), "{marked}: {result}");
    }

    let types = request(
        "textDocument/completion",
        "{% do services.store.search('product', {filter: [{type: '<caret>'}]}) %}",
    );
    assert_eq!(
        suggestion(&types, "range")["detail"],
        "Requires field, parameters"
    );
    assert_eq!(
        suggestion(&types, "multi")["detail"],
        "queries, operator (optional)"
    );
    let range = request(
        "textDocument/completion",
        "{% do services.store.search('product', {filter: [{type: 'range', field: 'productNumber', <caret>}]}) %}",
    );
    assert_eq!(
        suggestion(&range, "parameters")["detail"],
        "Required filter property"
    );
    assert!(!has_label(&range, "field"));
    assert!(!has_label(&range, "ranges"));
    let multi = request(
        "textDocument/completion",
        "{% do services.store.search('product', {filter: [{type: 'multi', <caret>}]}) %}",
    );
    let queries = suggestion(&multi, "queries");
    assert_eq!(queries["detail"], "Optional filter property");
    assert_eq!(queries["textEdit"]["newText"], "'queries': ");
    assert!(!has_label(&multi, "field"));

    let marked = "{% do services.repository.search('product', {term: '🔎', sort: 'productNumber,-cover.u<caret>rl,cover'}) %}";
    let result = request("textDocument/completion", marked);
    let field = result
        .get("items")
        .unwrap_or(&result)
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["label"] == "url")
        .unwrap();
    let start = marked
        .split_once("u<caret>")
        .unwrap()
        .0
        .encode_utf16()
        .count();
    assert_eq!(
        field["textEdit"],
        json!({"newText":"url","range":{
            "start":{"line":0,"character":start},"end":{"line":0,"character":start+3}
        }})
    );
    for marked in [
        "{% do services.repository.search(entity, {fields: ['<caret>']}) %}",
        "{% do services.repository.search('missing', {fields: ['<caret>']}) %}",
        "{% do services.repository.search('product', {filter: [{value: '<caret>'}]}) %}",
        "{% do services.repository.search('product', {sort: [{field: 'missing.<caret>'}]}) %}",
        "{% do services.repository.search('product', {fields: ['<caret>' ~ suffix]}) %}",
        "{% set services = {} %}{% do services.repository.search('product', {fields: ['<caret>']}) %}",
        "{% set c = {fields: ['<caret>']} %}{% set c = {} %}{% do services.repository.search('product', c) %}",
        "{% set c = {fields: ['<caret>']} %}{% do services.repository.search('product', c) %}{% do services.repository.search('media', c) %}",
    ] {
        let result = request("textDocument/completion", marked);
        assert!(
            !has_label(&result, "productNumber") && !has_label(&result, "url"),
            "{marked}: {result}"
        );
    }
    drop(request);
    client.shutdown().unwrap();
}

#[test]
fn criteria_warnings_honor_the_rule_and_both_domains() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    aggregation_results::result_classes(root);
    let script = file_uri(&root.join(SCRIPT));
    let codes = [
        "app_script.unknown-field",
        "app_script.unknown-aggregation-result",
        "app_script.invalid-aggregation-type",
        "app_script.invalid-aggregation-value",
        "app_script.invalid-filter-type",
        "app_script.invalid-filter-value",
        "app_script.invalid-filter-operator",
        "app_script.invalid-sort-direction",
        "app_script.missing-criteria-property",
    ];
    let config = |level: &str| {
        let mut rules = json!({});
        for code in codes {
            rules[code] = json!(level);
        }
        json!({"diagnostics":{"rules":rules}})
    };
    for (configuration, severity) in [
        (config("error"), Some(1)),
        (config("off"), None),
        (json!({"domains":{"shopware.dal":false}}), None),
        (json!({"domains":{"shopware.appScripts":false}}), None),
    ] {
        let server = workspace_server(root, cache.path());
        let client = TestClient::start(&server);
        client.initialize(root, json!({"configuration":configuration}));
        client.wait_notification("shopware/indexingCompleted");
        client.open(
            &script,
            1,
            "{% do services.repository.search('product', {
                fields: ['productNuber'],
                aggregations: [
                    {name: 'total', type: 'smm', field: 'productNumber'},
                    {name: 'dates', type: 'histogram', field: 'createdAt', interval: 'daily'}
                ],
                filter: [
                    {type: 'equlas'}, {type: 'multi', operator: 'XOR'},
                    {type: 'equals', field: 'productNumber'},
                    {type: 'equals', field: 'productNumber', value: [1]}
                ],
                sort: [{field: 'productNumber', order: 'DECS'}]
            }) %}
            {% set results = services.repository.aggregate('product', {
                aggregations: [{name: 'total', type: 'count', field: 'productNumber'}]
            }) %}
            {{ results.get('totla') }}",
        );
        let result = client.call(
            "textDocument/diagnostic",
            json!({"textDocument":{"uri":script}}),
        );
        for code in codes {
            let diagnostic = result["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|d| d["code"] == code);
            assert_eq!(
                diagnostic.map(|d| d["severity"].as_u64().unwrap()),
                severity,
                "{code} {configuration} {result}"
            );
        }
        client.shutdown().unwrap();
    }
}

#[test]
fn invalid_filter_values_follow_unsaved_store_criteria_in_utf16() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    fixture(root);
    let script = file_uri(&root.join(SCRIPT));
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    client.open(&script, 1, "");
    let prefix = "{% do services.store.search('product', {term: '🔎', filter: [{type: 'equals', field: 'productNumber', value: ";
    let value = "['💡', 'A']";
    let source = [prefix, value, "}]}) %}"].concat();
    let diagnostics = || {
        let result = client.call(
            "textDocument/diagnostic",
            json!({"textDocument":{"uri":script}}),
        );
        result["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|d| d["code"] == "app_script.invalid-filter-value")
            .map(|d| d["range"].clone())
            .collect::<Vec<_>>()
    };
    client.change(&script, 2, &source);
    let start = prefix.encode_utf16().count();
    assert_eq!(
        diagnostics(),
        [json!({
            "start":{"line":0,"character":start},
            "end":{"line":0,"character":start+value.encode_utf16().count()}
        })]
    );
    client.change(&script, 3, &source.replace("'equals'", "'equalsAny'"));
    assert!(diagnostics().is_empty());
    client.shutdown().unwrap();
}

#[test]
fn aggregation_completions_follow_the_live_type_and_nested_criteria() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    fixture(root);
    let script = file_uri(&root.join(SCRIPT));
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let mut request = live_requests(&client, &script);
    let mut complete = |body: &str| {
        let marked = format!(
            "{{% set c = {{aggregations: [{{{body}}}]}} %}}{{% do services.store.aggregate('product', c) %}}"
        );
        request("textDocument/completion", &marked)
    };
    let types = complete("type: '<caret>'");
    for name in [
        "avg",
        "max",
        "min",
        "stats",
        "sum",
        "count",
        "range",
        "entity",
        "terms",
        "histogram",
        "filter",
    ] {
        assert!(has_label(&types, name), "{name}: {types}");
    }
    assert!(!has_label(&types, "equals"));
    assert_eq!(
        suggestion(&types, "range")["detail"],
        "Requires name, field, ranges"
    );
    assert_eq!(
        suggestion(&types, "filter")["detail"],
        "Requires name, filter, aggregation"
    );
    let properties = complete("type: 'histogram', name: 'monthly', <caret>");
    let interval = suggestion(&properties, "interval");
    assert_eq!(interval["detail"], "Required aggregation property");
    assert_eq!(interval["textEdit"]["newText"], "'interval': ");
    assert_eq!(
        suggestion(&properties, "format")["detail"],
        "Optional aggregation property"
    );
    for (body, expected, excluded) in [
        ("<caret>", "name", "limit"),
        ("type: 'stats', name: 'prices', <caret>", "field", "name"),
        ("type: 'terms', <caret>", "limit", "interval"),
        ("type: 'filter', <caret>", "aggregation", "field"),
        ("type: 'histogram', <caret>", "timeZone", "limit"),
        (
            "type: 'histogram', interval: '<caret>'",
            "quarter",
            "weekend",
        ),
        ("type: 'range', ranges: [{from: 0, <caret>}]", "to", "from"),
        (
            "type: 'entity', definition: '<caret>'",
            "media",
            "productNumber",
        ),
        ("type: 'terms', sort: {<caret>}", "naturalSorting", "type"),
        ("type: 'terms', sort: {order: '<caret>'}", "DESC", "limit"),
        ("type: 'terms', sort: {field: '<caret>'}", "_count", "url"),
        (
            "type: 'terms', sort: {field: 'cover.<caret>'}",
            "url",
            "_count",
        ),
        (
            "type: 'filter', filter: [{type: '<caret>'}]",
            "equalsAny",
            "terms",
        ),
        (
            "type: 'filter', filter: [{type: 'range', parameters: {<caret>}}]",
            "lte",
            "interval",
        ),
        (
            "type: 'histogram', aggregation: {type: 'terms', aggregation: {type: 'sum', field: 'cover.<caret>'}}",
            "url",
            "productNumber",
        ),
    ] {
        let result = complete(body);
        assert!(has_label(&result, expected), "{body}: {result}");
        assert!(!has_label(&result, excluded), "{body}: {result}");
    }
    for body in [
        "type: 'avg', aggregation: {type: '<caret>'}",
        "type: kind, aggregation: {type: '<caret>'}",
        "type: 'sum', filter: [{type: '<caret>'}]",
    ] {
        let result = complete(body);
        assert!(
            !has_label(&result, "terms") && !has_label(&result, "equals"),
            "{body}: {result}"
        );
    }
    let partial = request(
        "textDocument/completion",
        "{% do services.repository.aggregate('product', {aggregations: [{type: 'histogram', interval: 'mo<caret>",
    );
    assert!(has_label(&partial, "month"), "{partial}");
    drop(request);
    client.shutdown().unwrap();
}

#[test]
fn search_ignores_fake_definitions_in_test_directories() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    fixture(root);
    let fake = |class: &str| {
        format!(
            r"<?php namespace App\Test;
class {class} extends EntityDefinition {{
    protected function defineFields(): FieldCollection {{return new FieldCollection([
        new StringField('fake', 'fake'),
    ]);}}
    public function getEntityName(): string {{return 'product';}}
}}"
        )
    };
    write_file(root, "src/Test/FakeDefinition.php", &fake("FakeDefinition"));
    let script = file_uri(&root.join(SCRIPT));
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let mut request = live_requests(&client, &script);
    let member = "{{ services.repository.search('product', {}).entities.first.<caret> }}";
    let items = request("textDocument/completion", member);
    assert!(has_label(&items, "productNumber"), "{items}");
    let items = request(
        "textDocument/completion",
        "{{ services.repository.search('product', {fields: ['<caret>']}) }}",
    );
    assert!(has_label(&items, "productNumber"), "{items}");
    assert!(!has_label(&items, "fake"), "{items}");
    let target = request(
        "textDocument/definition",
        "{{ services.repository.search('prod<caret>uct', {}) }}",
    );
    assert_eq!(target.as_array().map(Vec::len), Some(1), "{target}");
    assert_eq!(
        target[0]["uri"],
        file_uri(&root.join("src/ProductDefinition.php"))
    );
    drop(request);
    client.shutdown().unwrap();
}
