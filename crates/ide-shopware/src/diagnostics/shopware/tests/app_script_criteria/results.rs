use std::collections::BTreeMap;
use std::sync::Arc;

use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_lsp::{Context, Inspection, TextDocument};
use swlsp_php::PhpIndex;
use swlsp_twig::{DalProvider, EntityClasses, TranslatedField};

use super::{
    AppScriptCriteria, SUGGESTION_FIX_ID, ScriptCriteria, URI, analyzer_inspection,
    check_diagnostics, check_fix, fix_context, quick_fix_with_id, with_indexes,
};

struct Product;

impl DalProvider for Product {
    fn revision(&self) -> u64 {
        0
    }

    fn entity_classes(&self, name: &str) -> Option<EntityClasses> {
        (name == "product").then(|| EntityClasses {
            entity: "App\\Product".into(),
            collection: "App\\Products".into(),
        })
    }

    fn translated_fields_by_entity_class(&self) -> Option<BTreeMap<String, Vec<TranslatedField>>> {
        None
    }
}

fn with_results(test: impl FnOnce(&dyn Inspection)) {
    with_indexes(|dal, twig| {
        let cache = tempfile::tempdir().unwrap();
        let php = PhpIndex::open(cache.path(), None).unwrap();
        php.index(&ParsedFile::from_source("/project/Facade.php", r"<?php
namespace Shopware\Core\Framework\DataAbstractionLayer\Facade;
use Shopware\Core\Framework\DataAbstractionLayer\Search\AggregationResult\AggregationResultCollection;
class RepositoryFacade {
    public function aggregate(string $entityName, array $criteria): AggregationResultCollection {}
}
namespace Shopware\Core\Framework\DataAbstractionLayer\Search\AggregationResult;
class AggregationResultCollection {
    public function get($name): ?AggregationResult {}
}
namespace App;
class Product {}")).unwrap();
        twig.set_dal_provider(Arc::new(Product));
        let scripts = ScriptCriteria::new(
            Arc::new(crate::dal_criteria::Catalog::new(dal, None)),
            twig,
            Some(php.clone()),
        );
        let inspection = analyzer_inspection(AppScriptCriteria(Some(Arc::new(scripts))));
        test(inspection.as_ref());
        php.close().unwrap();
    });
}

const SETUP: &str = r#"{% set criteria = {aggregations: [
    {type: 'terms', name: 'parent-ids', field: 'productNumber'},
    {type: 'count', name: 'count', field: 'productNumber'},
    {type: 'sum', name: 'court', field: 'productNumber'}
]} %}
{% set results = services.repository.aggregate('product', criteria) %}
"#;

#[test]
fn corrects_only_the_quoted_lookup_and_rejects_a_stale_fix() {
    with_results(|inspection| {
        let before = [
            SETUP,
            r#"{{ '🔎 parnet-ids' }}{{ results.get(name: "{|app_script.unknown-aggregation-result:parnet-ids|}") }}"#,
        ].concat();
        let (doc, problems) = check_diagnostics(inspection, URI, &before);
        let problem = &problems[0];
        assert_eq!(
            problem.message,
            "Unknown aggregation result 'parnet-ids'. Did you mean 'parent-ids'?"
        );
        let after = doc.source().replace("\"parnet-ids\"", "\"parent-ids\"");
        let fix = check_fix(inspection, URI, &before, SUGGESTION_FIX_ID, &after);
        assert_eq!(fix.title, "Replace with 'parent-ids'");
        check_diagnostics(inspection, URI, &after);
        let mut stale = fix_context(&doc, problem, &problem.fixes[0], None);
        let edited = doc.source().replace("parent-ids", "other-name");
        stale.document = Arc::new(TextDocument::new(URI, &edited, 2));
        let action = quick_fix_with_id(inspection, SUGGESTION_FIX_ID);
        assert!(
            action
                .as_rewrite()
                .unwrap()
                .build(&Context::background(), &stale)
                .is_err()
        );
    });
}

#[test]
fn checks_only_the_originating_collection_and_skips_ambiguous_fixes() {
    with_results(|inspection| {
        let source = [
            SETUP,
            r#"
{% set other = services.repository.aggregate('product', {aggregations: [
    {type: 'count', name: 'parnet-ids', field: 'productNumber'}
]}) %}
{% set copy = results %}
{{ other.get('parnet-ids') }}
{{ copy.get('{|app_script.unknown-aggregation-result:parnet-ids|}') }}
{{ results.get('{|app_script.unknown-aggregation-result:couxt|}') }}
{{ results.get('{|app_script.unknown-aggregation-result:unrelated|}') }}
{{ results.get('parent-ids').get('bucket-key') }}
{{ results.get('') }}
{{ results.get('parent-' ~ key) }}
{{ results.get("parent-#{id}") }}
{{ results.get(dynamic) }}
{{ results.get(inner('parnet-ids')) }}
{{ results.get('parnet-ids', other) }}
{{ results.get('parnet-ids'
"#,
        ]
        .concat();
        let (_, problems) = check_diagnostics(inspection, URI, &source);
        assert_eq!(problems[0].fixes.len(), 1);
        assert!(problems[1].fixes.is_empty());
        assert!(problems[2].fixes.is_empty());
    });
}

#[test]
fn aliases_preserve_filter_results_and_exclude_bucket_children() {
    with_results(|inspection| {
        check_diagnostics(
            inspection,
            URI,
            r#"
{% set groups = {type: 'terms', name: 'groups', field: 'productNumber',
    aggregation: {name: 'inner', type: 'count', field: 'productNumber'}} %}
{% set list = [{type: 'filter', name: 'wrapper', filter: filters, aggregation: groups}] %}
{% set original = {aggregations: list} %}
{% set criteria = original %}
{% set results = services.repository.aggregate(criteria: criteria, entityName: 'product') %}
{{ results.get('groups') }}
{{ results.get('{|app_script.unknown-aggregation-result:wrapper|}') }}
{{ results.get('{|app_script.unknown-aggregation-result:inner|}') }}
"#,
        );
    });
}

#[test]
fn partial_or_ambiguous_criteria_cannot_prove_a_lookup_is_missing() {
    with_results(|inspection| {
        for setup in [
            SETUP.replace("name: 'count'", "name: dynamic"),
            SETUP.replace("type: 'count'", "type: dynamic"),
            SETUP.replace("name: 'count'", "name: 'court'"),
            SETUP.replace("aggregations: [", "aggregations: [extra,"),
            SETUP.replace("'product', criteria", "'product', criteria|merge(extra)"),
            SETUP.replace("'product', criteria", "entity, criteria"),
            SETUP.replace("'product', criteria", "'unknown', criteria"),
            format!("{SETUP}{{% if other %}}{{% set results = other %}}{{% endif %}}"),
        ] {
            check_diagnostics(
                inspection,
                URI,
                &[&setup, "{{ results.get('parnet-ids') }}"].concat(),
            );
        }
    });
}

#[test]
fn colliding_filter_outer_name_marks_results_incomplete() {
    with_results(|inspection| {
        for source in [
            r#"{% set results = services.repository.aggregate('product', {aggregations: [
    {type: 'filter', name: 'shared', filter: filters, aggregation: {type: 'count', name: 'inner-count', field: 'productNumber'}},
    {type: 'sum', name: 'shared', field: 'productNumber'}
]}) %}
{{ results.get('inner-count') }}
{{ results.get('parnet-ids') }}"#,
            r#"{% set results = services.repository.aggregate('product', {aggregations: [
    {type: 'sum', name: 'shared', field: 'productNumber'},
    {type: 'filter', name: 'shared', filter: filters, aggregation: {type: 'count', name: 'inner-count', field: 'productNumber'}}
]}) %}
{{ results.get('inner-count') }}
{{ results.get('parnet-ids') }}"#,
        ] {
            check_diagnostics(inspection, URI, source);
        }
    });
}
