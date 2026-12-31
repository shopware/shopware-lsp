use std::sync::Arc;

use swlsp_ide::inspections::test_support::{
    check_diagnostics, check_fix, fix_context, quick_fix_with_id,
};
use swlsp_ide::inspections::{SUGGESTION_FIX_ID, analyzer_inspection};
use swlsp_lsp::{Context, Inspection, TextDocument};
use swlsp_store::{Indexer, ParsedFile};

use crate::diagnostics::AppScriptCriteria;
use crate::script_criteria::ScriptCriteria;

const URI: &str = "file:///project/custom/apps/Demo/Resources/scripts/sample/test.twig";

fn with_inspection(test: impl FnOnce(&dyn Inspection)) {
    with_indexes(|dal, twig| {
        let scripts = ScriptCriteria::new(
            Arc::new(crate::dal_criteria::Catalog::new(dal, None)),
            twig,
            None,
        );
        let inspection = analyzer_inspection(AppScriptCriteria(Some(Arc::new(scripts))));
        test(inspection.as_ref());
    });
}

fn with_indexes(test: impl FnOnce(Arc<swlsp_shopware_dal::Index>, Arc<swlsp_twig::TwigIndexer>)) {
    let cache = tempfile::tempdir().unwrap();
    let hooks = Arc::new(swlsp_appscript::Index::new(cache.path(), None).unwrap());
    let twig = Arc::new(swlsp_twig::TwigIndexer::new(cache.path(), None).unwrap());
    let dal = Arc::new(swlsp_shopware_dal::Index::new(cache.path(), None).unwrap());
    hooks
        .index(&ParsedFile::from_source(
            "/project/Hook.php",
            r"<?php
namespace Shopware\Core\Framework\DataAbstractionLayer\Facade;
class SampleHook {
    const HOOK_NAME = 'sample';
    public static function getServiceIds() {return [RepositoryFacadeHookFactory::class];}
}
class RepositoryFacadeHookFactory extends HookServiceFactory {
    public function getName(): string {return 'repository';}
    public function factory() {return new RepositoryFacade();}
}",
        ))
        .unwrap();
    twig.set_app_scripts(hooks.clone());
    super::index_product_fields(&dal);
    test(dal.clone(), twig.clone());
    dal.close().unwrap();
    twig.close().unwrap();
    hooks.close().unwrap();
}

#[test]
fn criteria_fix_replaces_only_the_unknown_segment_and_rejects_stale_text() {
    with_inspection(|inspection| {
        const BEFORE: &str = "{% set criteria = {term: '🔎', filter: [{type: 'equals', field: 'product.manufacturer.{|app_script.unknown-field:nmae|}', value: 'nmae'}]} %}
{% set repo = services.repository %}
{% do repo.search('product', criteria) %}
{% do repo.ids('product', criteria) %}";
        let (doc, problems) = check_diagnostics(inspection, URI, BEFORE);
        let problem = &problems[0];
        assert_eq!(
            problem.message,
            "Unknown DAL field 'nmae' on entity 'product_manufacturer'. Did you mean 'name'?"
        );
        let after = doc
            .source()
            .replace("manufacturer.nmae", "manufacturer.name");
        let presentation = check_fix(inspection, URI, BEFORE, SUGGESTION_FIX_ID, &after);
        assert_eq!(presentation.title, "Replace with 'name'");
        check_diagnostics(inspection, URI, &after);
        let mut fix = fix_context(&doc, problem, &problem.fixes[0], None);
        fix.document = Arc::new(TextDocument::new(URI, &after, 2));
        let action = quick_fix_with_id(inspection, SUGGESTION_FIX_ID);
        assert!(
            action
                .as_rewrite()
                .unwrap()
                .build(&Context::background(), &fix)
                .is_err()
        );
    });
}

#[test]
fn criteria_check_paths_in_their_own_entity_and_stop_at_the_first_unknown() {
    with_inspection(|inspection| {
        let (_, problems) = check_diagnostics(
            inspection,
            URI,
            r#"{% do services.repository.aggregate(criteria: {
            'associations': {
                {|app_script.unknown-field:manufcturer|}: {fields: ['anything']},
                manufacturer: {sort: [{field: '{|app_script.unknown-field:naem|}'}]},
                '{|app_script.unknown-field:productNumber|}': {}
            },
            sort: 'productNumber,-manufacturer.{|app_script.unknown-field:naem|},{|app_script.unknown-field:manufaturer|}.other',
            fields: ['manufacturer.{|app_script.unknown-field:productNumber|}', 'manufacturer.{|app_script.unknown-field:linx|}'],
            'post-filter': {'manufacturer.{|app_script.unknown-field:nmae|}': 'ok'},
            filter: [{type: 'not', queries: [{type: 'equals', field: "{|app_script.unknown-field:unknown|}.other.bad", value: null}]}],
            aggregations: [{name: 'makers', type: 'terms', field: 'manufacturer.{|app_script.unknown-field:bad|}'}],
            includes: {product_manufacturer: ['{|app_script.unknown-field:naem|}']}
        }, entityName: 'product') %}"#,
        );
        assert!(problems[0].fixes.is_empty(), "already supplied key");
        assert_eq!(problems[1].fixes.len(), 1);
        assert!(problems[2].message.contains("association"));
        assert_eq!(problems[4].fixes.len(), 1);
        assert!(problems[5].fixes.is_empty(), "unrelated entity");
        assert!(
            problems[6].fixes.is_empty(),
            "three equally close candidates"
        );
    });
}

#[test]
fn criteria_leave_dynamic_incomplete_runtime_and_unresolved_paths_alone() {
    with_inspection(|inspection| {
        let source = r#"{% do services.repository.search('product', {
            fields: ['manufacturer.name', 'product.productNumber', 'other.anything', 'customFields.foo',
                'extensions.someApp', 'translated.name', 'manufacturer.', 'bad..path', 'foo' ~ suffix, "dynamic#{key}"],
            filter: [{type: 'equals', field: 'productNumber', value: 'unknown'}, {type: kind, field: name}],
            associations: {other: {fields: ['anything']}, (dynamic): {}},
            includes: {unknown: ['anything']},
            sort: '-_score,manufacturer.link'
        }) %}
        {% do services.repository.search('unknown', {fields: ['bad']}) %}
        {% do services.store.search('product', {fields: ['bad']}) %}
        {% do services.repository.search(entity, {fields: ['bad']}) %}
        {% do services.repository.search('product', {fields: ['bad']}|merge(extra)) %}
        {% set criteria = {fields: ['bad']} %}
        {% do services.repository.search('product', criteria) %}
        {% do services.repository.search('product_manufacturer', criteria) %}
        {% set dynamic = {sort: 'bad'} %}
        {% do services.repository.search('product', dynamic) %}
        {% do services.repository.ids(entity, dynamic) %}
        {% do services.repository.search('product', dynamic) %}
        {% do services.repository.search('product', {fields: ['unfinished"#;
        check_diagnostics(inspection, URI, source);
        let bad = "{% do services.repository.search('product', {fields: ['bad']}) %}";
        check_diagnostics(inspection, &URI.replace("sample", "unknown-hook"), bad);
        check_diagnostics(inspection, &URI.replace("scripts", "views"), bad);
    });
}

#[test]
fn criteria_warn_on_missing_properties_in_complete_objects() {
    with_inspection(|inspection| {
        let (_, issues) = check_diagnostics(
            inspection,
            URI,
            r#"{% set criteria = {
            filter: [
                {|app_script.missing-criteria-property:{field: 'productNumber', value: null}|},
                {type: '{|app_script.missing-criteria-property:equals|}', field: 'productNumber'},
                {type: '{|app_script.missing-criteria-property:prefix|}'},
                {type: '{|app_script.missing-criteria-property:range|}', field: 'productNumber'},
                {type: 'range', field: 'productNumber', {|app_script.missing-criteria-property:parameters|}: {}},
                {type: 'until', field: 'createdAt', value: 'P1D', {|app_script.missing-criteria-property:parameters|}: {}},
                {type: 'multi', queries: [{type: '{|app_script.missing-criteria-property:equalsAny|}', value: ids}]}
            ],
            sort: [{|app_script.missing-criteria-property:{order: 'DESC'}|}],
            query: [{|app_script.missing-criteria-property:{score: 3}|}, {query: {type: '{|app_script.missing-criteria-property:contains|}', value: key}}],
            associations: {manufacturer: {'post-filter': [{type: '{|app_script.missing-criteria-property:suffix|}', field: 'name'}]}}
        } %}
        {% do services.repository.search('product', criteria) %}
        {% do services.repository.ids('product', criteria) %}"#,
        );
        assert!(issues.iter().all(|issue| issue.fixes.is_empty()));
        assert!(issues[0].message.contains("'type'"));
        assert!(issues[1].message.contains("'value'"));
        assert!(issues[2].message.contains("'field' and 'value'"));
        assert!(issues[5].message.contains("'operator'"));
        assert!(issues[8].message.contains("'query'"));
        check_diagnostics(
            inspection,
            URI,
            "{% do services.repository.search('product', {filter: [{type: 'range', field: 'createdAt', {|app_script.missing-criteria-property:parameters|}: []}]}) %}",
        );
    });
}

#[test]
fn criteria_validate_choices_in_context_and_fix_only_the_literal() {
    with_inspection(|inspection| {
        let before = r#"{% do services.repository.search('product', {
            term: '🔎', filter: [
                {type: '{|app_script.invalid-filter-type:equlas|}', field: 'productNumber', value: 'equlas'},
                {type: 'not', operator: '{|app_script.invalid-filter-operator:ADN|}', queries: []},
                {type: 'multi', operator: '{|app_script.invalid-filter-operator:XOR|}', queries: []},
                {type: 'range', field: 'createdAt', parameters: {{|app_script.invalid-filter-operator:GTE|}: time, lt: now}},
                {type: 'range', field: 'createdAt', parameters: {'{|app_script.invalid-filter-operator:GTE|}': time, gte: now}},
                {type: 'since', field: 'createdAt', value: 'P1D', parameters: {operator: '{|app_script.invalid-filter-operator:nope|}'}}
            ],
            associations: {manufacturer: {sort: [{field: 'name', order: "{|app_script.invalid-sort-direction:DECS|}"}]}}
        }) %}"#;
        let (_, issues) = check_diagnostics(inspection, URI, before);
        for (i, value) in [(0, "equals"), (1, "AND"), (3, "gte"), (6, "DESC")] {
            assert_eq!(issues[i].payload.as_ref().unwrap()["suggestions"][0], value);
        }
        for i in [2, 4, 5] {
            assert!(issues[i].fixes.is_empty(), "{:?}", issues[i]);
        }
        let (_, shorthand) = check_diagnostics(
            inspection,
            URI,
            "{% do services.repository.search('product', {filter: [{type: 'range', field: 'createdAt', parameters: {{|app_script.invalid-filter-operator:GTE|}}}]}) %}",
        );
        assert!(shorthand[0].fixes.is_empty());
        for (marked, corrected) in [
            (
                "filter: [{type: '{|app_script.invalid-filter-type:equalAny|}', field: 'productNumber', value: ids}]",
                "filter: [{type: 'equalsAny', field: 'productNumber', value: ids}]",
            ),
            (
                "filter: [{type: 'range', field: 'createdAt', parameters: {{|app_script.invalid-filter-operator:GTE|}: from}}]",
                "filter: [{type: 'range', field: 'createdAt', parameters: {gte: from}}]",
            ),
            (
                "sort: [{field: 'productNumber', order: '{|app_script.invalid-sort-direction:DECS|}'}]",
                "sort: [{field: 'productNumber', order: 'DESC'}]",
            ),
        ] {
            let script = |body| {
                format!("{{% do services.repository.search('product', {{term: '🔎', {body}}}) %}}")
            };
            let after = script(corrected);
            check_fix(inspection, URI, &script(marked), SUGGESTION_FIX_ID, &after);
            check_diagnostics(inspection, URI, &after);
        }
    });
}

#[test]
fn criteria_respect_defaults_dynamic_values_and_distinct_operator_sets() {
    with_inspection(|inspection| {
        let source = r#"{% do services.repository.search('product', {
            filter: [
                {type: 'not', operator: ' xor ', queries: [{type: 'equals', field: 'productNumber', value: null}]},
                {type: 'multi', operator: 'oR'}, {type: 'and'}, {type: 'not'},
                {type: 'since', field: 'createdAt', value: interval, parameters: {operator: 'NeQ'}},
                {type: 'range', field: 'createdAt', parameters: {gte: from, lt: to}},
                {type: 'equals', field, value}, {type: kind, queries: [{extra: true}]},
                {type: 'multi', operator: 'A' ~ suffix}, {type: 'not', operator: "x#{variable}"},
                {type: 'equals', (key): 1}, {type: 'equals', type: other},
                {type: 'range', field: name, parameters: options},
                {type: 'equals'}|merge(other), {type: 'equals', field: 'productNumber', value: false}
            ],
            'post-filter': {productNumber: 'test'},
            sort: [{field: key}, {field: key, order: 'Asc'}, {field: key, order: sortOrder}],
            query: [{query: {type: 'equals', field: 'productNumber', value: q}}]
        }) %}
        {% do services.repository.search('product', {sort: '-createdAt,productNumber'}) %}
        {% do services.repository.search('missing', {filter: [{type: 'bad'}]}) %}
        {% do services.repository.search(entity, {filter: [{type: 'bad'}]}) %}
        {% do services.repository.search('product', {filter: [{type: 'equals', field: }]}) %}
        {% do services.repository.search('product', {sort: [{order: 'unfinished"#;
        check_diagnostics(inspection, URI, source);
    });
}

#[test]
fn criteria_underline_only_the_invalid_literal_in_resolved_filters() {
    with_inspection(|inspection| {
        let (_, issues) = check_diagnostics(
            inspection,
            URI,
            r#"{% set criteria = {
                term: '🔎',
                filter: [
                    {type: 'equals', field: 'productNumber', value: ({|app_script.invalid-filter-value:['A', 'B']|})},
                    {type: 'equalsAny', field: 'productNumber', value: {|app_script.invalid-filter-value:[]|}},
                    {type: 'equalsAll', field: 'productNumber', value: {|app_script.invalid-filter-value:{}|}},
                    {type: 'equalsAny', field: 'productNumber', value: {|app_script.invalid-filter-value:'0'|}},
                    {type: 'equalsAll', field: 'productNumber', value: {|app_script.invalid-filter-value:'||0|'|}},
                    {type: 'equalsAny', field: 'productNumber', value: [id, {|app_script.invalid-filter-value:{key: 'A'}|}]},
                    {type: 'equalsAll', field: 'productNumber', value: {first: {|app_script.invalid-filter-value:[id]|}}},
                    {type: 'multi', queries: [{type: 'contains', field: 'productNumber', value: {|app_script.invalid-filter-value:null|}}]}
                ],
                'post-filter': {productNumber: {|app_script.invalid-filter-value:''|}},
                query: [{query: {type: 'prefix', field: 'productNumber', value: {|app_script.invalid-filter-value:{}|}}}],
                associations: {manufacturer: {filter: [{type: 'suffix', field: 'name', value: {|app_script.invalid-filter-value:""|}}]}}
            } %}
            {% set repo = services.repository %}
            {% do repo.search('product', criteria) %}
            {% do repo.ids('product', criteria) %}"#,
        );
        assert!(issues.iter().all(|issue| issue.fixes.is_empty()));
        assert!(issues[0].message.contains("'equalsAny' or 'equalsAll'"));
        assert_eq!(issues[0].payload.as_ref().unwrap()["actual"], "an array");
        assert_eq!(
            issues[8].payload.as_ref().unwrap()["property"],
            "productNumber"
        );
    });
}

#[test]
fn criteria_validate_range_comparisons_and_relative_intervals() {
    with_inspection(|inspection| {
        let (_, issues) = check_diagnostics(
            inspection,
            URI,
            r#"{% do services.repository.aggregate('product', {filter: [
                {type: 'range', field: 'createdAt', parameters: {
                    gte: {|app_script.invalid-filter-value:false|}, lt: {|app_script.invalid-filter-value:''|},
                    gt: {|app_script.invalid-filter-value:[1]|}, lte: {|app_script.invalid-filter-value:{}|}
                }},
                {type: 'range', field: 'createdAt', parameters: {|app_script.invalid-filter-value:'gte'|}},
                {type: 'range', field: 'createdAt', parameters: {|app_script.invalid-filter-value:[1]|}},
                {type: 'range', field: 'createdAt', parameters: {{|app_script.invalid-filter-operator:GTE|}: false}},
                {type: 'since', field: 'createdAt', value: {|app_script.invalid-filter-value:-12.5|}, parameters: {operator: 'gt'}},
                {type: 'until', field: 'createdAt', value: {|app_script.invalid-filter-value:''|}, parameters: {|app_script.invalid-filter-value:null|}}
            ]}) %}"#,
        );
        assert_eq!(issues[0].payload.as_ref().unwrap()["property"], "gte");
        assert_eq!(
            issues[4].payload.as_ref().unwrap()["property"],
            "parameters"
        );
    });
}

#[test]
fn criteria_accept_shopware_scalars_and_leave_computed_or_unfinished_values_alone() {
    with_inspection(|inspection| {
        check_diagnostics(
            inspection,
            URI,
            r##"{% do services.repository.search('product', {filter: [
                {type: 'equals', field: 'productNumber', value: ''},
                {type: 'contains', field: 'productNumber', value: false},
                {type: 'prefix', field: 'productNumber', value: null},
                {type: 'suffix', field: 'productNumber', value: 0},
                {type: 'equalsAny', field: 'productNumber', value: 0},
                {type: 'equalsAny', field: 'productNumber', value: '0|A'},
                {type: 'equalsAll', field: 'productNumber', value: null},
                {type: 'equalsAll', field: 'productNumber', value: ['0', '', null, false, id]},
                {type: 'equalsAny', field: 'productNumber', value: {key: 'A'}},
                {type: 'equalsAny', field: key, value: {k: [id], k: id}},
                {type: 'equalsAll', field: key, value: {(k): [id], name: id}},
                {type: 'since', field: 'createdAt', value: 'P1D', parameters: {operator: 'gte'}},
                {type: 'range', field: 'createdAt', parameters: {gt: -12.5, lte: 0, gte: null, lt: '2026-01-01'}},
                {type: 'equals', field: key, value: [id]|first},
                {type: 'equalsAny', field: key, value: []|merge(ids)},
                {type: 'equalsAll', field: key, value: "#{ids}"},
                {type: 'contains', field: key, value: '' ~ suffix},
                {type: 'range', field: key, parameters: {gte: false ? 1 : 2}},
                {type: kind, field: key, value: []},
                {type: 'equals', field: key, value: [], value: id}
            ], 'post-filter': {productNumber: false}}) %}
            {% do services.repository.search('product', {filter: {productNumber: 0}}) %}
            {% do services.repository.search('product', {filter: {'0': {type: 'equals', field: key, value: 1}}}) %}
            {% do services.repository.search('missing', {filter: [{type: 'equals', field: key, value: []}]}) %}
            {% do services.repository.search('product', {filter: [{type: 'equals', field: key, value: [id"##,
        );
    });
}

#[test]
fn store_facade_accepts_sales_channel_fields_and_follows_chained_aliases() {
    let cache = tempfile::tempdir().unwrap();
    let hooks = Arc::new(swlsp_appscript::Index::new(cache.path(), None).unwrap());
    let twig = Arc::new(swlsp_twig::TwigIndexer::new(cache.path(), None).unwrap());
    let dal = Arc::new(swlsp_shopware_dal::Index::new(cache.path(), None).unwrap());
    hooks
        .index(&ParsedFile::from_source(
            "/project/Hook.php",
            r"<?php
namespace Shopware\Core\Framework\DataAbstractionLayer\Facade;
class SampleHook {
    const HOOK_NAME = 'sample';
    public static function getServiceIds() {
        return [RepositoryFacadeHookFactory::class, SalesChannelRepositoryFacadeHookFactory::class];
    }
}
class RepositoryFacadeHookFactory extends HookServiceFactory {
    public function getName(): string {return 'repository';}
    public function factory() {return new RepositoryFacade();}
}
class SalesChannelRepositoryFacadeHookFactory extends HookServiceFactory {
    public function getName(): string {return 'store';}
    public function factory() {return new SalesChannelRepositoryFacade();}
}",
        ))
        .unwrap();
    twig.set_app_scripts(hooks.clone());
    super::index_product_fields(&dal);
    dal.index(&ParsedFile::from_source(
        "/project/SalesChannelProductDefinition.php",
        r"<?php
class SalesChannelProductDefinition extends ProductDefinition implements SalesChannelDefinitionInterface {
    protected function defineFields() {
        $fields = parent::defineFields();
        $fields->add(new CheapestPriceField('cheapest_price_blob', 'cheapestPrice'));
        return $fields;
    }
}",
    ))
    .unwrap();
    let scripts = ScriptCriteria::new(
        Arc::new(crate::dal_criteria::Catalog::new(dal.clone(), None)),
        twig.clone(),
        None,
    );
    let inspection = analyzer_inspection(AppScriptCriteria(Some(Arc::new(scripts))));
    check_diagnostics(
        inspection.as_ref(),
        URI,
        r"{% set storeBase = {filter: [{type: 'equals', field: 'cheapestPrice', value: 1}]} %}
{% set storeAlias = storeBase %}
{% do services.store.search('product', storeAlias) %}
{% set adminBase = {filter: [{type: 'equals', field: '{|app_script.unknown-field:cheapestPrice|}', value: 1}]} %}
{% set adminAlias = adminBase %}
{% do services.repository.search('product', adminAlias) %}
{% set mixed = {filter: [{type: 'equals', field: '{|app_script.unknown-field:cheapestPrice|}', value: 1}]} %}
{% do services.store.search('product', mixed) %}
{% do services.repository.search('product', mixed) %}",
    );
    dal.close().unwrap();
    twig.close().unwrap();
    hooks.close().unwrap();
}

mod aggregations;
mod results;

#[test]
fn filter_choices_in_shorthand_lists_and_nested_queries() {
    use crate::inspections::{CHANGE_FILTER_CHOICE, filter_inspection};
    with_indexes(|dal, twig| {
        let cache = tempfile::tempdir().unwrap();
        let php = swlsp_php::PhpIndex::open(cache.path(), None).unwrap();
        super::app_script_writer::choice::index(&dal, &php);
        let scripts = ScriptCriteria::new(
            Arc::new(crate::dal_criteria::Catalog::with_php(
                dal,
                None,
                Some(php.clone()),
            )),
            twig,
            None,
        );
        let inspection = filter_inspection(AppScriptCriteria(Some(Arc::new(scripts))));
        let inspection = inspection.as_ref();
        let source = r#"🔎 {% set filters={filter: [{type:'equals',field:'listing.children.state',value:{|app_script.invalid-filter-choice:"dratf"|}}]} %}
{% do services.repository.search('listing',filters) %}
{% do services.repository.ids('listing',filters) %}"#;
        let (doc, issues) = check_diagnostics(inspection, URI, source);
        assert_eq!(issues.len(), 1);
        let after = doc.source().replace("dratf", "draft");
        let fix = check_fix(inspection, URI, source, CHANGE_FILTER_CHOICE, &after);
        assert_eq!(fix.title, r#"Use "draft""#);
        check_diagnostics(inspection, URI, &after);
        check_diagnostics(
            inspection,
            URI,
            r#"
{% do services.repository.search('listing', {
    filter:{state: {|app_script.invalid-filter-choice:'dratf'|}, level:'10', hint:'other'},
    'post-filter':[
        {type:'equalsAny',field:'state',value:['live',dynamic,{|app_script.invalid-filter-choice:'dratf'|}]},
        {type:'equalsAll',field:'state',value:'draft|{|app_script.invalid-filter-choice:unknown|}|0|live'},
        {type:'equals',field:'limited',value:{|app_script.invalid-filter-choice:'archived'|}},
        {type:'equals',field:'state',value: null},
        {type:'equals',field:'basis',value: hook.dynamic},
        {type:'equals',field:'basis',value: 'net' ~ suffix},
        {type:'prefix',field:'state',value:'dra'},
        {type:'equals',field:'partial',value:'future'},
        {type:'equals',field:'uncertain',value:'future'},
        {type:'multi',operator:'or',queries:[{type:'equals',field:'level',value:{|app_script.invalid-filter-choice:15|}}]}
    ],
    associations:{children:{filter:[{type:'equals',field:'basis',value:{|app_script.invalid-filter-choice:'gorss'|}}]}}
}) %}
"#,
        );
        php.close().unwrap();
    });
}

#[test]
fn criteria_report_deprecated_fields_and_keep_existing_keys() {
    with_indexes(|dal, twig| {
        super::index_deprecated_fields(&dal);
        let scripts = ScriptCriteria::new(
            Arc::new(crate::dal_criteria::Catalog::new(dal, None)),
            twig,
            None,
        );
        let inspection =
            crate::inspections::filter_inspection(AppScriptCriteria(Some(Arc::new(scripts))));
        let inspection = inspection.as_ref();
        const BEFORE: &str = "{% do services.repository.search('channel', {filter: [{type: 'equals', field: '{|app_script.deprecated-field:ipWhitelist|}', value: null}]}) %}";
        let (doc, _) = check_diagnostics(inspection, URI, BEFORE);
        let after = doc.source().replace("ipWhitelist", "ipAllowlist");
        check_fix(inspection, URI, BEFORE, SUGGESTION_FIX_ID, &after);
        let (_, problems) = check_diagnostics(
            inspection,
            URI,
            "{% do services.repository.search('channel', {
    associations: {{|app_script.deprecated-field:kind|}: {}},
    fields: ['{|app_script.deprecated-field:ipWhitelist|}'],
    includes: {channel: ['{|app_script.deprecated-field:ipWhitelist|}']},
    filter: {{|app_script.deprecated-field:ipWhitelist|}: 'a', ipAllowlist: 'b'}
}) %}",
        );
        assert!(problems.iter().all(|problem| problem.fixes.is_empty()));
    });
}
