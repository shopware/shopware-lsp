pub(super) mod choice;
mod required;
mod value;

use crate::inspections::new_app_script_writer;
use std::sync::Arc;
use swlsp_ide::inspections::test_support::{
    check_diagnostics, check_fix, fix_context, quick_fix_with_id,
};
use swlsp_ide::inspections::{REWRITE_NODE_FIX_ID, SUGGESTION_FIX_ID};
use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_lsp::{Context, Inspection, TextDocument};

use crate::dal_criteria::Catalog;
use crate::diagnostics::AppScriptWriter;

const URI: &str = "file:///project/custom/apps/Demo/Resources/scripts/sample/test.twig";

fn with_inspection(test: impl FnOnce(&dyn Inspection)) {
    let cache = tempfile::tempdir().unwrap();
    let dal = Arc::new(swlsp_shopware_dal::Index::new(cache.path(), None).unwrap());
    super::index_product_fields(&dal);
    required::index(&dal);
    dal.index(&ParsedFile::from_source("/project/Link.php", r"<?php
class LinkDefinition extends MappingEntityDefinition {
    const ENTITY_NAME = 'link';
    protected function defineFields() {return new FieldCollection([
        (new FkField('item_id', 'itemId', ProductDefinition::class))->addFlags(new PrimaryKey()),
        (new FkField('brand_id', 'brandId', ManufacturerDefinition::class))->addFlags(new PrimaryKey()),
        new VersionField(),
        (new ReferenceVersionField(ProductDefinition::class, 'item_version_id'))->addFlags(new PrimaryKey()),
        new IdField('foreign_key', 'foreignKey'),
        new StringField('extra', 'extra'),
        new BoolField('active', 'active'),
        new IntField('stock', 'stock'),
        new FloatField('rating', 'rating'),
        new JsonField('options', 'options'),
        (new IntField('counter', 'counter'))->addFlags(new Computed()),
        (new BoolField('visible', 'visible'))->addFlags(new Runtime()),
        new OneToManyAssociationField('products', ProductDefinition::class, 'link_id'),
    ]);}
}")).unwrap();
    let extensions = Arc::new(swlsp_extension::ExtensionIndexer::new(cache.path(), None).unwrap());
    let php = swlsp_php::PhpIndex::open(cache.path().join("php"), None).unwrap();
    choice::index(&dal, &php);
    let inspection = new_app_script_writer(AppScriptWriter(Some(Arc::new(
        crate::script_writer::ScriptWriter {
            catalog: Arc::new(Catalog::with_php(dal.clone(), None, Some(php.clone()))),
            extensions: extensions.clone(),
            xml: Arc::default(),
        },
    ))));
    test(inspection.as_ref());
    php.close().unwrap();
    dal.close().unwrap();
    extensions.close().unwrap();
}

#[test]
fn writer_fix_preserves_quotes_and_rejects_stale_edits() {
    with_inspection(|inspection| {
        let source = "{% set brand = {'{|app_script.unknown-writer-field:nmae|}': '🔎 nmae'} %}
{% set rows = [{manufacturer: brand}] %}
{% set batch = rows %}
{% do services.writer.upsert(payload: batch, entityName: 'product') %}
{% do services.writer.upsert('product', rows) %}";
        let (doc, problems) = check_diagnostics(inspection, URI, source);
        let after = doc.source().replace("'nmae':", "'name':");
        assert_eq!(
            check_fix(inspection, URI, source, SUGGESTION_FIX_ID, &after).title,
            "Replace with 'name'"
        );
        check_diagnostics(inspection, URI, &after);
        let problem = &problems[0];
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
fn writer_sync_scopes_rows_and_delete_keys_to_each_operation() {
    with_inspection(|inspection| {
        let (_, problems) = check_diagnostics(
            inspection,
            URI,
            r#"
{% set remove = {entity: 'link', action: 'delete', payload: [{itemId: a, brandId: b, {|app_script.invalid-delete-field:extra|}: true}]} %}
{% do services.writer.sync({remove: remove, write: {entity: 'link', action: 'upsert',
    payload: [{extra: 'text', products: [{productNumber: a, {|app_script.unknown-writer-field:brandId|}: b}]}]}}) %}
{% do services.writer.delete('link', [{itemId: a, {|app_script.unknown-writer-field:brnadId|}: b}]) %}
{% do services.writer.upsert('product', [{manufacturer: {name: a, {|app_script.unknown-writer-field:nmae|}: b}}]) %}
"#,
        );
        assert!(problems[0].fixes.is_empty());
        assert!(!problems[2].fixes.is_empty());
        assert!(problems[3].fixes.is_empty());
    });
}

#[test]
fn writer_checks_nested_rows_inside_keyed_collections() {
    with_inspection(|inspection| {
        check_diagnostics(
            inspection,
            URI,
            r#"
{% do services.writer.upsert('link', [{products: {
    first: {productNumber: a},
    second: {manufacturer: {{|app_script.unknown-writer-field:nmae|}: b}}
}}]) %}"#,
        );
    });
}

#[test]
fn writer_ignores_ambiguous_or_non_row_keys() {
    with_inspection(|inspection| {
        let source = r#"
{% set rows = [{manufacturer: {typo: 1}, typo: true}] %}
{% do services.writer.upsert('product', rows) %}
{% do services.writer.upsert(other, rows) %}
{% do services.writer.upsert(dynamic, [{typo: false}]) %}
{% do services.writer.upsert('product', [{customFields: {typo: true}, other: {typo: true}, productNumber: fn({typo: true})}]) %}
{% do services.writer.upsert('product', [{typo: 1, typo: 2}, {(field): value, typo: 1}, {typo}]) %}
{% do services.writer.upsert('product', [{typo: 1}]|merge(other)) %}
{% do services.writer.sync([{entity: 'product', action: method, payload: [{typo: true}]}]) %}
{% do services.writer.delete('product', [{productNumber: value}]) %}
{% set services = local %}
{% do services.writer.upsert('product', [{typo: 1}]) %}
"#;
        check_diagnostics(inspection, URI, source);
        check_diagnostics(
            inspection,
            "file:///project/page.html.twig",
            "{% do services.writer.upsert('product', [{typo: 1}]) %}",
        );
        check_diagnostics(
            inspection,
            URI,
            "{% do services.writer.upsert('product', [{typo: 1,",
        );
    });
}

#[test]
fn deletes_require_each_primary_key_except_context_versions() {
    with_inspection(|inspection| {
        let (_, problems) = check_diagnostics(
            inspection,
            URI,
            r#"
{% set row = {|app_script.missing-delete-key:{itemId: item}|} %}
{% set batch = [row, {itemId, brandId}, {itemId: x, brandId: y, versionId: v, itemVersionId: iv}] %}
{% do services.writer.delete('link', batch) %}
{% do services.writer.sync({remove: {action: 'delete', entity: 'link', payload: batch}}) %}
{% do services.writer.sync([{entity: 'link', action: 'delete', payload: [
    {|app_script.missing-delete-key:{versionId: v}|}
]}]) %}
{% do services.writer.upsert('link', [{itemId: item}]) %}
{% do services.writer.delete('link', [{(field): x}, dynamic, row|merge(extra)]) %}
"#,
        );
        assert_eq!(
            problems[0].message,
            "Missing primary key 'brandId' in delete row for 'link'."
        );
        assert!(problems[1].message.contains("'itemId' and 'brandId'"));
        assert!(problems.iter().all(|problem| problem.fixes.is_empty()));
    });
}

#[test]
fn wrap_writer_row_only_at_the_use_and_reject_stale_edits() {
    with_inspection(|inspection| {
        for (source, after) in [
            (
                "🔎 {% do services.writer.upsert('product', {|app_script.invalid-writer-payload:{'productNumber': value}|}) %}",
                "🔎 {% do services.writer.upsert('product', [{'productNumber': value}]) %}",
            ),
            (
                "{% set row = {itemId, brandId} %}{% do services.writer.delete(payload: {|app_script.invalid-writer-payload:row|}, entityName: 'link') %}",
                "{% set row = {itemId, brandId} %}{% do services.writer.delete(payload: [row], entityName: 'link') %}",
            ),
            (
                "{% do services.writer.sync({save: {entity:'product', action:'upsert', payload:{|app_script.invalid-writer-payload:{productNumber: x}|}}}) %}",
                "{% do services.writer.sync({save: {entity:'product', action:'upsert', payload:[{productNumber: x}]}}) %}",
            ),
        ] {
            let presentation = check_fix(inspection, URI, source, REWRITE_NODE_FIX_ID, after);
            assert_eq!(presentation.title, "Wrap writer row in a list");
            assert!(!presentation.preferred);
            check_diagnostics(inspection, URI, after);
            let (doc, problems) = check_diagnostics(inspection, URI, source);
            let problem = &problems[0];
            let mut fix = fix_context(&doc, problem, &problem.fixes[0], None);
            fix.document = Arc::new(TextDocument::new(URI, after, 2));
            let action = quick_fix_with_id(inspection, REWRITE_NODE_FIX_ID);
            assert!(
                action
                    .as_rewrite()
                    .unwrap()
                    .build(&Context::background(), &fix)
                    .is_err()
            );
        }
    });
}

#[test]
fn writer_input_rejects_invalid_lists_and_rows_without_guessing_dynamic_values() {
    with_inspection(|inspection| {
        let (_, problems) = check_diagnostics(
            inspection,
            URI,
            r#"
{% do services.writer.upsert('product', {|app_script.invalid-writer-payload:{first: {productNumber: x}}|}) %}
{% do services.writer.delete('link', {|app_script.invalid-writer-payload:{itemId: a}|}) %}
{% do services.writer.upsert('product', {|app_script.invalid-writer-payload:null|}) %}
{% do services.writer.delete('link', [{|app_script.invalid-writer-payload:'abc'|}, {|app_script.invalid-writer-payload:{}|}]) %}
{% do services.writer.sync([{entity:'link', action:'delete', payload:[{|app_script.invalid-writer-payload:[1,2]|}]}]) %}
{% do services.writer.upsert('product', []) %}
{% do services.writer.upsert('product', [{|app_script.invalid-writer-payload:{0: value}|}, {|app_script.invalid-writer-payload:{'1': a, productNumber: b}|}]) %}
{% do services.writer.upsert('product', [dynamic, makeRow({}), row|merge(other), {'01': a}]) %}
{% do services.writer.upsert('product', { (key): data }) %}
{% do services.writer.upsert('product', {productNumber: x}|merge(other)) %}
{% do services.writer.sync([{entity:'link', action:'delete', payload: false}]) %}
{% do services.writer.delete(entity, [{itemId}]) %}
{% set services = other %}
{% do services.writer.upsert('product', {productNumber: x}) %}
"#,
        );
        assert!(problems.iter().all(|problem| problem.fixes.is_empty()));
    });
}
