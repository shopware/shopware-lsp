use super::{SUGGESTION_FIX_ID, URI, check_diagnostics, check_fix, with_inspection};

#[test]
fn required_properties_depend_on_the_aggregation_type() {
    with_inspection(|inspection| {
        let (_, problems) = check_diagnostics(
            inspection,
            URI,
            r#"{% set criteria = {
            aggregations: [
                {|app_script.missing-criteria-property:{}|},
                {type: '{|app_script.missing-criteria-property:sum|}'},
                {name: 'byManufacturer', type: '{|app_script.missing-criteria-property:entity|}', field: 'manufacturer'},
                {name: 'buckets', type: '{|app_script.missing-criteria-property:range|}', field: 'createdAt'},
                {name: 'dates', type: '{|app_script.missing-criteria-property:histogram|}', field: 'createdAt'},
                {name: 'active', type: '{|app_script.missing-criteria-property:filter|}'},
                {name: 'codes', type: 'terms', field: 'productNumber',
                    sort: {|app_script.missing-criteria-property:{order: 'DESC'}|},
                    aggregation: {name: 'total', type: '{|app_script.missing-criteria-property:count|}'}
                }
            ]
        } %}
        {% do services.repository.aggregate('product', criteria) %}
        {% do services.repository.search('product', criteria) %}"#,
        );
        for (problem, missing) in problems.iter().zip([
            "'name' and 'type'",
            "'name' and 'field'",
            "'definition'",
            "'ranges'",
            "'interval'",
            "'filter' and 'aggregation'",
            "'field'",
            "'field'",
        ]) {
            assert!(problem.message.contains(missing), "{problem:?}");
            assert!(problem.fixes.is_empty());
        }
    });
}

#[test]
fn nested_bucket_filters_sorts_and_fields_use_the_association_scope() {
    with_inspection(|inspection| {
        check_diagnostics(
            inspection,
            URI,
            r#"{% do services.repository.aggregate('product', {
            associations: {manufacturer: {aggregations: [
                {name: 'makers', type: 'terms', field: 'name', sort: {field: '_count', order: 'desc'},
                 aggregation: {name: 'matching', type: 'filter',
                    filter: [{type: 'multi', queries: [
                        {type: 'equals', field: '{|app_script.unknown-field:naem|}', value: {|app_script.invalid-filter-value:[]|}},
                        {type: '{|app_script.invalid-filter-type:equlas|}', field: 'link', value: 'A'}
                    ]}],
                    aggregation: {name: 'days', type: 'histogram', field: 'createdAt', interval: 'Day',
                        sort: {field: '{|app_script.unknown-field:productNumber|}', order: '{|app_script.invalid-sort-direction:DECS|}'},
                        aggregation: {name: 'total', type: 'count', field: '{|app_script.unknown-field:nmae|}'}
                    }
                 }}
            ]}}
        }) %}"#,
        );
    });
}

#[test]
fn aggregation_choices_offer_precise_spelling_fixes() {
    with_inspection(|inspection| {
        for (before, after) in [
            (
                "type: '{|app_script.invalid-aggregation-type:sttas|}'",
                "type: 'stats'",
            ),
            (
                "type: '{|app_script.invalid-aggregation-type:SUM|}'",
                "type: 'sum'",
            ),
            (
                "type: 'histogram', interval: '{|app_script.invalid-aggregation-value:montn|}'",
                "type: 'histogram', interval: 'month'",
            ),
        ] {
            let script = |body| {
                format!(
                    "{{% do services.repository.aggregate('product', {{aggregations: [{{name: '🔎', field: 'createdAt', {body}}}]}}) %}}"
                )
            };
            let after = script(after);
            check_fix(inspection, URI, &script(before), SUGGESTION_FIX_ID, &after);
            check_diagnostics(inspection, URI, &after);
        }
    });
}

#[test]
fn invalid_literals_are_distinct_from_missing_keys_or_dynamic_values() {
    with_inspection(|inspection| {
        let (_, issues) = check_diagnostics(
            inspection,
            URI,
            r#"{% do services.repository.aggregate('product', {aggregations: [
            {name: {|app_script.invalid-aggregation-value:'12'|}, type: 'sum', field: 'productNumber'},
            {name: {|app_script.invalid-aggregation-value:''|}, type: 'count', field: {|app_script.invalid-aggregation-value:null|}},
            {name: 'total', type: {|app_script.invalid-aggregation-type:false|}},
            {name: 'buckets', type: 'range', field: 'productNumber', ranges: {|app_script.invalid-aggregation-value:1|}},
            {name: 'filtered', type: 'filter', filter: {|app_script.invalid-aggregation-value:[]|}, aggregation: {|app_script.invalid-aggregation-value:[]|}},
            {name: 'dates', type: 'histogram', field: 'createdAt', interval: {|app_script.invalid-aggregation-value:null|}},
            {name: 'codes', type: 'terms', field: 'productNumber', sort: {|app_script.invalid-aggregation-value:'DESC'|}}
        ]}) %}"#,
        );
        assert!(issues.iter().all(|p| p.fixes.is_empty()));
    });
}

#[test]
fn aggregation_checks_skip_unknown_contexts_and_ignore_unused_nested_data() {
    with_inspection(|inspection| {
        check_diagnostics(
            inspection,
            URI,
            r#"{% do services.repository.aggregate('product', {aggregations: [
            {name: 'avg', type: 'avg', field: 'productNumber', aggregation: {type: 'invalid'}},
            {name: 'largest', type: 'max', field: 'createdAt'},
            {name: 'smallest', type: 'min', field: 'createdAt'},
            {name: 'categories', type: 'entity', field: 'manufacturer', definition: 'product_manufacturer'},
            {name: 'ranges', type: 'range', field: 'createdAt', ranges: [{to: upper}, {from: lower}]},
            {name: 'buckets', type: 'terms', field: 'productNumber', sort: null, aggregation: null},
            {name: 'dates', type: 'histogram', field: 'createdAt', interval: 'QUARTER', format: 'Y'},
            {name: label, type: 'filter', filter: filters, aggregation: nested},
            {name, type: kind, aggregation: {type: 'invalid'}, filter: [{type: 'invalid'}]},
            {name: 'other', type: 'histogram', field, interval: interval|lower},
            {type: 'terms', (key): value}, {type: 'sum', type: kind},
            {type: 'sum'}|merge(options)
        ]}) %}
        {% do services.repository.aggregate('unknown', {aggregations: [{type: 'invalid'}]}) %}
        {% do services.repository.aggregate('product', {aggregations: [{type: 'terms', field: 'unfinished"#,
        );
    });
}
