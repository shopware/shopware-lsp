use super::*;

#[test]
fn checks_serializer_types_and_preserves_numeric_strings_for_floats() {
    with_inspection(|inspection| {
        let (_, problems) = check_diagnostics(
            inspection,
            URI,
            r##"
{% do services.writer.upsert('link', [
    {active: {|app_script.invalid-writer-value:'false'|}, stock: {|app_script.invalid-writer-value:-1.5|}},
    {rating: {|app_script.invalid-writer-value:'NaN'|}, extra: {|app_script.invalid-writer-value:42|}},
    {rating: {|app_script.invalid-writer-value:false|}, stock: {|app_script.invalid-writer-value:true|}},
    {rating: {|app_script.invalid-writer-value:'12x'|}, stock: {|app_script.invalid-writer-value:3.0|}},
    {active: {|app_script.invalid-writer-value:[]|}, stock: {|app_script.invalid-writer-value:{x: 1}|}},
    {stock: {|app_script.invalid-writer-value:1e+3|}, rating: 1e-2},
    {stock: {|app_script.invalid-writer-value:9223372036854775808|}},
    {active: false, stock: -3, rating: ' 1.25e-3 ', extra: 'ok'},
    {active: true, stock: +1, rating: '.5'},
    {rating: -1.5}, {rating: 4}, {rating: '0'}, {rating: '1.'}
]) %}
"##,
        );
        assert_eq!(
            problems[0].message,
            "Field 'link.active' expects a boolean, got a string."
        );
        assert_eq!(
            problems[1].payload.as_ref().unwrap()["expected"],
            "an integer"
        );
        assert!(problems[1..].iter().all(|p| p.fixes.is_empty()));
    });
}

#[test]
fn checks_association_cardinality_and_nested_row_values() {
    with_inspection(|inspection| {
        check_diagnostics(
            inspection,
            URI,
            r##"
{% do services.writer.upsert('link', [
    {products: {|app_script.invalid-writer-value:'id'|}},
    {products: [dynamic, {|app_script.invalid-writer-value:'id'|}]},
    {products: {id: {|app_script.invalid-writer-value:'id'|} }},
    {products: [{|app_script.invalid-writer-value:[{id: x}]|}]},
    {products: [{manufacturer: {|app_script.invalid-writer-value:[{name: 'x'}]|}}]},
    {products: {first: {manufacturer: {link: {|app_script.invalid-writer-value:true|} }}}},
    {products: [{manufacturer: {|app_script.invalid-writer-value:'x'|}}]},
    {products: [{productNumber: 'x', manufacturer: {name: {en: 'x'}}}]},
    {products: {a: {manufacturer: null}, b: other}},
    {products: []}, {products: {}}, {products: null}
]) %}
"##,
        );
    });
}

#[test]
fn follows_local_values_in_sync_but_never_rewrites_shared_literals() {
    with_inspection(|inspection| {
        let (_, problems) = check_diagnostics(
            inspection,
            URI,
            r##"
{% set flag = 'true' %}
{% set alias = flag %}
{% set rows = [{active: {|app_script.invalid-writer-value:alias|}, products: [{|app_script.invalid-writer-value:flag|}]}] %}
{% set others = [123] %}
{% do services.writer.sync({save: {entity: 'link', action: 'upsert', payload: rows}}) %}
{% do services.writer.upsert('link', rows) %}
{% do services.writer.upsert('link', [{products: {|app_script.invalid-writer-value:others|}}]) %}
{% if condition %}{% set flag = true %}{% endif %}
{% do services.writer.upsert('link', [{active: flag}]) %}
{% for alias in items %}{% do services.writer.upsert('link', [{active: alias}]) %}{% endfor %}
"##,
        );
        assert!(problems.iter().all(|p| p.fixes.is_empty()));
    });
}

#[test]
fn skips_uncertain_values_and_unchecked_write_contexts() {
    with_inspection(|inspection| {
        check_diagnostics(
            inspection,
            URI,
            r##"
{% set shared = [{active: 4}] %}
{% do services.writer.upsert('link', shared) %}
{% do services.writer.upsert(other, shared) %}
{% do services.writer.upsert('link', [
    {stock: null, active: null, rating: null, extra: null},
    {stock: '2'|someFilter, active: check(0), rating: "#{this.value}", extra: a ~ 1},
    {stock: hook.stock, active: condition ? true : false, rating: '1' ~ '2'},
    {options: {stock: 'x'}, counter: '1', visible: 'false'},
    {stock: 1.5, stock: 2}, {active}, {products: makeList('x')},
    {products: {(key): value}}, {products: [row|merge(extra)]}
]) %}
{% do services.writer.delete('link', [{itemId: i, brandId: b, {|app_script.invalid-delete-field:active|}: 1}]) %}
{% do services.writer.sync([{entity: 'link', action: action, payload: [{active: 1}]}]) %}
"##,
        );
        check_diagnostics(
            inspection,
            URI,
            "{% do services.writer.upsert('link', [{stock: '2",
        );
    });
}

#[test]
fn offers_manual_conversions_only_for_unambiguous_direct_literals() {
    with_inspection(|inspection| {
        for (field, value, replacement) in [
            ("active", "'true'", "true"),
            ("active", "\"false\"", "false"),
            ("active", "0", "false"),
            ("active", "1", "true"),
            ("stock", "'-2'", "-2"),
            ("stock", "'0'", "0"),
        ] {
            let row = |value: &str| {
                format!("🔎 {{% do services.writer.upsert('link', [{{{field}: ({value})}}]) %}}")
            };
            let source = row(&format!("{{|app_script.invalid-writer-value:{value}|}}"));
            let after = row(replacement);
            let presentation = check_fix(inspection, URI, &source, REWRITE_NODE_FIX_ID, &after);
            assert_eq!(presentation.title, format!("Use {replacement}"));
            assert!(!presentation.preferred);
            check_diagnostics(inspection, URI, &after);
            let (doc, problems) = check_diagnostics(inspection, URI, &source);
            let problem = &problems[0];
            let mut fix = fix_context(&doc, problem, &problem.fixes[0], None);
            fix.document = Arc::new(TextDocument::new(URI, &after, 2));
            let action = quick_fix_with_id(inspection, REWRITE_NODE_FIX_ID);
            assert!(
                action
                    .as_rewrite()
                    .unwrap()
                    .build(&Context::background(), &fix)
                    .is_err()
            );
        }
        let (_, problems) = check_diagnostics(
            inspection,
            URI,
            r##"
{% do services.writer.upsert('link', [
    {stock: {|app_script.invalid-writer-value:'02'|}, active: {|app_script.invalid-writer-value:2|}},
    {stock: {|app_script.invalid-writer-value:'9223372036854775808'|}, active: {|app_script.invalid-writer-value:'no'|}}
]) %}
"##,
        );
        assert!(problems.iter().all(|p| p.fixes.is_empty()));
    });
}
