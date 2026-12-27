//! Real PHP method signatures and live Twig criteria drive the result lookup.
use super::{
    SCRIPT, TestClient, Value, file_uri, fixture, has_label, json, live_requests, workspace_server,
    write_file,
};
use std::path::Path;

pub(super) fn result_classes(root: &Path) {
    fixture(root);
    write_file(
        root,
        "src/Aggregations.php",
        r"<?php
namespace Shopware\Core\Framework\DataAbstractionLayer\Search\AggregationResult;
class AggregationResult { public function getName(): string {} }
class AggregationResultCollection {
    public function get($name): ?AggregationResult {}
}",
    );
    write_file(
        root,
        "src/Metrics.php",
        r"<?php
namespace Shopware\Core\Framework\DataAbstractionLayer\Search\AggregationResult\Metric;
use Shopware\Core\Framework\DataAbstractionLayer\Search\AggregationResult\AggregationResult;
use Shopware\Core\Framework\DataAbstractionLayer\EntityCollection;
class StatsResult extends AggregationResult {
    public function getAvg(): ?float {}
    public function getSum(): ?float {}
}
class CountResult extends AggregationResult { public function getCount(): int {} }
/** @template TCollection of EntityCollection */
class EntityResult extends AggregationResult {
    /** @return TCollection */
    public function getEntities(): EntityCollection {}
}",
    );
    write_file(
        root,
        "src/Bucket.php",
        r"<?php
namespace Shopware\Core\Framework\DataAbstractionLayer\Search\AggregationResult\Bucket;
use Shopware\Core\Framework\DataAbstractionLayer\Search\AggregationResult\AggregationResult;
class Bucket {
    public function getKey(): ?string {}
    public function getCount(): int {}
    public function getResult(): ?AggregationResult {}
}
class BucketResult extends AggregationResult {
    /** @return list<Bucket> */
    public function getBuckets(): array {}
    public function get(?string $key): ?Bucket {}
}
class TermsResult extends BucketResult {}
class DateHistogramResult extends BucketResult {}",
    );
}

const SETUP: &str = r#"{% set repo = services.repository %}
{% set criteria = {term: '🔍', aggregations: [
    {name: 'parent-ids', type: 'terms', field: 'productNumber',
        aggregation: {name: 'inner', type: 'stats', field: 'productNumber'}},
    {name: 'inventory', type: 'stats', field: 'productNumber'},
    {name: 'products', type: 'entity', field: 'productNumber', definition: 'product'},
    {name: 'filtered', type: 'filter', filter: filters, aggregation: {name: 'total', type: 'count', field: 'productNumber'}}
]} %}
{% set results = repo.aggregate('product', criteria) %}
{% set page = services.store.search(criteria: criteria, entityName: 'product') %}
"#;

fn with_results(run: impl FnOnce(&mut dyn FnMut(&str, &str) -> Value, &str)) {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    result_classes(root);
    let script = file_uri(&root.join(SCRIPT));
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let mut request = live_requests(&client, &script);
    run(&mut request, &script);
    drop(request);
    client.shutdown().unwrap();
}

fn completion(items: &Value, label: &str) -> Value {
    items
        .get("items")
        .unwrap_or(items)
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["label"] == label)
        .unwrap_or_else(|| panic!("missing {label}: {items}"))
        .clone()
}

#[test]
fn names_replace_only_the_argument_and_navigate_to_the_live_declaration() {
    with_results(|request, script| {
        let source = |body: &str| format!("{SETUP}{body}");
        let marked = "{{ '💡' }}{{ results.get('par<caret>ent-ids') }}";
        let items = request("textDocument/completion", &source(marked));
        for name in ["inventory", "products", "total"] {
            assert!(has_label(&items, name), "{name}: {items}");
        }
        for name in ["filtered", "inner"] {
            assert!(!has_label(&items, name), "{name}: {items}");
        }
        let suggestion = completion(&items, "parent-ids");
        let start = marked
            .split_once("par<caret>")
            .unwrap()
            .0
            .encode_utf16()
            .count();
        let line = SETUP.lines().count();
        let range = json!({"start":{"line":line,"character":start},"end":{"line":line,"character":start+10}});
        assert_eq!(
            suggestion["textEdit"],
            json!({"newText":"parent-ids","range":range})
        );
        assert!(
            suggestion["detail"]
                .as_str()
                .unwrap()
                .contains("TermsResult")
        );
        let hover = request("textDocument/hover", &source(marked));
        assert_eq!(hover["range"], range, "{hover}");
        assert!(
            hover["contents"]["value"]
                .as_str()
                .unwrap()
                .contains("TermsResult")
        );
        let location = request("textDocument/definition", &source(marked));
        assert_eq!(
            location,
            json!([{"uri":script,"range":{"start":{"line":2,"character":12},"end":{"line":2,"character":22}}}])
        );
        let empty = request(
            "textDocument/completion",
            &source("{{ page.getAggregations().get(<caret>) }}"),
        );
        assert_eq!(
            completion(&empty, "inventory")["textEdit"]["newText"],
            "'inventory'"
        );
        let partial = request(
            "textDocument/completion",
            &source("{{ page.aggregations.get('par<caret>"),
        );
        assert!(has_label(&partial, "parent-ids"), "{partial}");
        let renamed = source("{{ results.get('<caret>') }}").replace("parent-ids", "groups");
        let edited = request("textDocument/completion", &renamed);
        assert!(has_label(&edited, "groups") && !has_label(&edited, "parent-ids"));
    });
}

#[test]
fn each_get_call_resolves_its_own_php_result_and_bucket_element() {
    with_results(|request, _| {
        for (body, expected, excluded) in [
            ("{{ results.get('parent-ids').<caret> }}", "buckets", "avg"),
            (
                "{{ page.aggregations.get('inventory').<caret> }}",
                "avg",
                "buckets",
            ),
            (
                "{% set other = page.getAggregations() %}{{ other.get(name: 'total').<caret> }}",
                "count",
                "avg",
            ),
            (
                "{{ results.get('products').entities.first.<caret> }}",
                "productNumber",
                "avg",
            ),
            (
                "{% for row in results.get('parent-ids').buckets %}{{ row.<caret> }}{% endfor %}",
                "key",
                "avg",
            ),
            (
                "{% for row in results.get('parent-ids').buckets %}{% set ids = ids|merge({ (row.<caret>key): true }) %}{% endfor %}",
                "key",
                "avg",
            ),
            (
                "{% for row in results.get('parent-ids').buckets %}{% set ids = ids|merge({ (row.<caret>): true }) %}{% endfor %}",
                "key",
                "avg",
            ),
            (
                "{% for row in results.get('parent-ids').buckets %}{{ row.key|default(row.<caret>) }}{% endfor %}",
                "key",
                "avg",
            ),
            (
                "{% set groups = results.get('parent-ids') %}{% for row in groups.buckets %}{{ row.result.<caret> }}{% endfor %}",
                "avg",
                "buckets",
            ),
            (
                "{{ results.get('parent-ids').get('a').result.<caret> }}",
                "avg",
                "buckets",
            ),
            (
                "{{ services.store.aggregate('product', {aggregations: [{type: 'count', name: 'inventory', field: 'id'}]}).get('inventory').<caret> }}",
                "count",
                "avg",
            ),
            (
                "{% set tags = [{name: 'dates', type: 'histogram', field: 'createdAt', interval: 'day'}] %}{% set opts = {aggregations: tags} %}{% set copy = opts %}{{ repo.aggregate(criteria: copy, entityName: 'product').get('dates').<caret> }}",
                "buckets",
                "avg",
            ),
            (
                "{% set result = results.get('inventory') %}{% if result %}{{ result.<caret> }}{% endif %}",
                "sum",
                "count",
            ),
        ] {
            let items = request("textDocument/completion", &format!("{SETUP}{body}"));
            assert!(
                has_label(&items, expected) && !has_label(&items, excluded),
                "{body}: {items}"
            );
        }
        let php = request(
            "textDocument/definition",
            &format!("{SETUP}{{{{ results.get('inventory').a<caret>vg }}}}"),
        );
        assert!(
            php[0]["uri"].as_str().unwrap().ends_with("/Metrics.php"),
            "{php}"
        );
    });
}

#[test]
fn ambiguous_and_computed_names_do_not_narrow_the_declared_result() {
    with_results(|request, _| {
        let aggregate = "services.repository.aggregate('product', criteria)";
        let changed = format!(
            "{SETUP}{{% set criteria = {{aggregations: []}} %}}{{{{ results.get('<caret>') }}}}"
        );
        let old = request("textDocument/completion", &changed);
        assert!(has_label(&old, "inventory"), "{old}");
        let duplicate = SETUP.replace("name: 'products'", "name: 'inventory'");
        let items = request(
            "textDocument/completion",
            &format!("{duplicate}{{{{ results.get('<caret>') }}}}"),
        );
        assert!(
            !has_label(&items, "inventory") && has_label(&items, "total"),
            "{items}"
        );
        for source in [
            SETUP.replace("name: 'inventory'", "name: dynamic"),
            SETUP.replace("type: 'stats'", "type: kind"),
            SETUP.replace("name: 'inventory'", "name: 'inventory' ~ suffix"),
            SETUP.replace(
                "repo.aggregate('product', criteria)",
                "repo.aggregate('product', criteria|merge(extra))",
            ),
            SETUP.replace(
                "repo.aggregate('product', criteria)",
                "repo.aggregate('unknown', criteria)",
            ),
            SETUP.replace(
                "repo.aggregate('product', criteria)",
                "repo.aggregate(entity, criteria)",
            ),
            SETUP.replace(
                "repo.aggregate('product', criteria)",
                "repo.aggregate('product', {})",
            ),
            format!("{SETUP}{{% if other %}}{{% set results = {aggregate} %}}{{% endif %}}"),
            duplicate,
        ] {
            let items = request(
                "textDocument/completion",
                &format!("{source}{{{{ results.get('inventory').<caret> }}}}"),
            );
            assert!(
                !has_label(&items, "avg") && !has_label(&items, "entities"),
                "{source}: {items}"
            );
        }
        for body in [
            "{{ results.get('inv<caret>' ~ suffix) }}",
            "{{ results.get(other('<caret>')) }}",
            "{{ results.get('parent-ids').get('<caret>') }}",
            "{% set results = {} %}{{ results.get('<caret>') }}",
            "{% for results in list %}{{ results.get('<caret>') }}{% endfor %}",
        ] {
            let items = request("textDocument/completion", &format!("{SETUP}{body}"));
            assert!(!has_label(&items, "inventory"), "{body}: {items}");
        }
        for argument in ["key", "'missing'", "'inventory' ~ suffix"] {
            let items = request(
                "textDocument/completion",
                &format!("{SETUP}{{{{ results.get({argument}).<caret> }}}}"),
            );
            assert!(
                has_label(&items, "name") && !has_label(&items, "avg"),
                "{argument}: {items}"
            );
        }
    });
}

#[test]
fn lookup_warnings_follow_live_result_names_and_highlight_only_the_key() {
    const CODE: &str = "app_script.unknown-aggregation-result";
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    result_classes(root);
    let script = file_uri(&root.join(SCRIPT));
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let diagnostics = || {
        let result = client.call(
            "textDocument/diagnostic",
            json!({"textDocument":{"uri":script}}),
        );
        result["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["code"] == CODE)
            .cloned()
            .collect::<Vec<_>>()
    };
    let prefix = "{{ '🔍' }}{{ page.aggregations.get('";
    let text = [
        SETUP,
        prefix,
        "totla') }}\n{{ results.get('total') }}\n{{ page.getAggregations().get('total') }}",
    ]
    .concat();
    client.open(&script, 1, &text);
    let issues = diagnostics();
    assert_eq!(issues.len(), 1, "{issues:?}");
    let start = prefix.encode_utf16().count();
    let line = SETUP.lines().count();
    let range =
        json!({"start":{"line":line,"character":start},"end":{"line":line,"character":start+5}});
    assert_eq!(issues[0]["range"], range);
    let actions = client.call(
        "textDocument/codeAction",
        json!({
            "textDocument":{"uri":script}, "range":range,
            "context":{"diagnostics":issues,"only":["quickfix"]}
        }),
    );
    let edit = &actions
        .as_array()
        .unwrap()
        .iter()
        .find(|action| action["title"] == "Replace with 'total'")
        .unwrap_or_else(|| panic!("{actions}"))["edit"];
    let changes = edit["changes"]
        .get(&script)
        .unwrap_or(&edit["documentChanges"][0]["edits"]);
    assert_eq!(changes, &json!([{"range":range,"newText":"total"}]));

    let fixed = text.replace("totla", "total");
    client.change(&script, 2, &fixed);
    assert_eq!(diagnostics(), Vec::<Value>::new());
    client.change(
        &script,
        3,
        &fixed.replace("name: 'total'", "name: 'amount'"),
    );
    assert_eq!(diagnostics().len(), 3);
    client.change(&script, 4, &fixed.replace("name: 'total'", "name: dynamic"));
    assert_eq!(diagnostics(), Vec::<Value>::new());
    client.shutdown().unwrap();
}

mod refactor;
