//! Exercise highlights, references and rename on the same live document.
use crate::tests::support::occurrences::{self, highlights, rename};
use swlsp_lsp::fixture::parse;

use super::{SCRIPT, SETUP, TestClient, file_uri, json, result_classes, workspace_server};

fn with_script(run: impl FnOnce(&TestClient, &str)) {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    result_classes(root);
    let uri = file_uri(&root.join(SCRIPT));
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    client.open(&uri, 1, "");
    run(&client, &uri);
    client.shutdown().unwrap();
}

fn check_symbol(client: &TestClient, uri: &str, version: i32, marked: &str) {
    occurrences::check_symbol(client, uri, version, marked, "units-sold");
}

#[test]
fn highlights_references_and_rename_share_a_declaration_across_repository_calls() {
    with_script(|client, uri| {
        let source = r#"{% set groups = {type: 'terms', label: '🔎', name: '{|decl:parent-ids|}', field: 'productNumber'} %}
{% set items = [groups] %}
{% set opts = {aggregations: items} %}
{% set copy = opts %}
{% set repo = services.repository %}
{% set result = repo.aggregate('product', copy) %}
{% set page = services.store.search(criteria: opts, entityName: 'product') %}
{% set alias = page.aggregations %}
{{ '🔎' }}{{ result.get('{|ref:parent-ids|}').buckets }}
{{ alias.get(name: "{|ref:parent-ids|}") }}
{{ page.getAggregations().get('{|ref:parent-ids|}').get('parent-ids') }}
{{ result.get('parent-' ~ suffix) }}
{{ result.get(key) }}
{% set other = repo.aggregate('product', {aggregations: [{type: 'count', name: 'parent-ids', field: 'productNumber'}]}) %}
{{ other.get('parent-ids') }}
{{ 'parent-ids' }}{# result.get('parent-ids') #}
{% for result in list %}{{ result.get('parent-ids') }}{% endfor %}"#;
        check_symbol(client, uri, 2, source);
        let shifted = format!(
            "{{# changed #}}\n{}",
            source.replace("parent-ids", "sku-ids")
        );
        check_symbol(client, uri, 3, &shifted);
        check_symbol(
            client,
            uri,
            4,
            r#"{{ services.store.aggregate('product', {aggregations: [
            {type: 'count', name: '{|decl:sales|}', field: 'productNumber'}
        ]}).get("{|ref:sales|}") }}"#,
        );
        check_symbol(
            client,
            uri,
            5,
            &SETUP.replace("'total'", "'{|decl:total|}'"),
        );
        let filtered =
            SETUP.replace("'total'", "'{|decl:total|}'") + "{{ results.get('{|ref:total|}') }}";
        check_symbol(client, uri, 6, &filtered);
        occurrences::check_symbol(
            client,
            uri,
            7,
            "{% foreach item as key => {|decl:item|} %}{% return {|ref:item|}[key] %}{% else %}{{ item }}{% endforeach %}",
            "entry",
        );
    });
}

#[test]
fn highlights_skip_unresolved_lookups_and_clear_after_an_unsaved_edit() {
    with_script(|client, uri| {
        let position = json!({"line":SETUP.lines().count(), "character":20});
        let lookup = "{{ results.get('parent-ids') }}";
        let source = [SETUP, lookup].concat();
        client.change(uri, 2, &source);
        assert_eq!(
            highlights(client, uri, &position).as_array().unwrap().len(),
            2
        );
        for (i, edited) in [
            source.replace("name: 'parent-ids'", "name: 'other'"),
            source.replace("name: 'products'", "name: 'parent-ids'"),
            source.replace(lookup, "{{ results.get('parent-ids' ~ suffix) }}"),
            source.replace(lookup, "{{ results.get('filtered') }}"),
            source.replace(lookup, "{{ results.get('inner') }}"),
            source.replace(lookup, "{# results.get('parent-ids') #}"),
            source.replace(lookup, "{{ results.get('parent-ids"),
        ]
        .into_iter()
        .enumerate()
        {
            client.change(uri, i as i32 + 3, &edited);
            let found = highlights(client, uri, &position);
            assert!(found.is_null(), "{edited}: {found}");
        }
    });
}

#[test]
fn rename_rejects_collisions_unknown_names_and_unsafe_edits() {
    with_script(|client, uri| {
        let tail = "{{ results.get('parent-ids') }}";
        let source = [SETUP, tail].concat();
        client.change(uri, 2, &source);
        let pos = json!({"line":SETUP.lines().count(),"character":20});
        for next in [
            "parent-ids",
            "inventory",
            "filtered",
            "total",
            "",
            " ",
            "1.2e3",
            "a'b",
            "a\"b",
            "a\\b",
            "x#{id}",
            "x\nb",
            "a--b",
            "a/*",
            "a:b",
            "a?",
        ] {
            let edit = rename(client, uri, &pos, next);
            assert!(edit.is_null(), "{next}: {edit}");
        }
        for (i, body) in [
            source.replace("name: 'products'", "name: 'parent-ids'"),
            source.replace("name: 'products'", "name: dynamic"),
            source.replace(
                "repo.aggregate('product', criteria)",
                "repo.aggregate('product', criteria|merge(extra))",
            ),
            source.replace(tail, "{{ results.get('unknown') }}"),
            source.replace(tail, "{{ results.get('parent-ids' ~ suffix) }}"),
            source.replace(tail, "{{ results.get('filtered') }}"),
            source.replace(tail, "{{ results.get('inner') }}"),
            source.clone() + "{{ results.get('new-key') }}",
        ]
        .into_iter()
        .enumerate()
        {
            client.change(uri, i as i32 + 3, &body);
            let edit = rename(client, uri, &pos, "new-key");
            assert!(edit.is_null(), "{body}: {edit}");
        }
    });
}

#[test]
fn all_criteria_sharing_an_entry_must_allow_the_new_name() {
    with_script(|client, uri| {
        let marked = r#"{% set entry = {name: '{|decl:price|}', type: 'sum', field: 'productNumber'} %}
{% set first = services.store.aggregate('product', {aggregations: [entry]}) %}
{{ first.get('{|ref:price|}') }}
{% set second = services.repository.search('product', {aggregations: [
    entry, {name: 'stock', type: 'count', field: 'productNumber'}
]}) %}"#;
        check_symbol(client, uri, 2, marked);
        let (source, _) = parse(marked);
        let position = json!({"line":2,"character":16});
        assert!(rename(client, uri, &position, "stock").is_null());
        client.change(uri, 3, &source.replace("'stock'", "'price'"));
        assert!(rename(client, uri, &position, "sales").is_null());
        client.change(uri, 4, &source.replace("entry, ", ""));
        let edit = rename(client, uri, &position, "stock");
        assert_eq!(edit["changes"][uri].as_array().unwrap().len(), 2);
    });
}
