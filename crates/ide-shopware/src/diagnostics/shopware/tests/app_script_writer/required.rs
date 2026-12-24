use super::*;

pub(super) fn index(dal: &swlsp_shopware_dal::Index) {
    dal.index(&ParsedFile::from_source("/project/Item.php", r"<?php
class ItemDefinition extends EntityDefinition {
    const ENTITY_NAME = 'item';
    public function isInheritanceAware(): bool { return true; }
    public function getDefaults(): array {return ['active' => true];}
    public function getChildDefaults(): array {return ['active' => false];}
    protected function defineFields() { return new FieldCollection([
        (new IdField('id', 'id'))->addFlags(new PrimaryKey(), new Required()),
        new VersionField(), new ParentFkField(self::class), new ParentAssociationField(self::class),
        (new IntField('stock', 'stock'))->addFlags(new Required()),
        (new BoolField('active', 'active'))->addFlags(new Required()),
        (new FkField('brand_id', 'brandId', ManufacturerDefinition::class))->addFlags(new Required(), new Inherited()),
        new ManyToOneAssociationField('manufacturer', 'brand_id', ManufacturerDefinition::class),
        (new ReferenceVersionField(ManufacturerDefinition::class))->addFlags(new Required()),
        new TranslatedField('title'),
        (new TranslationsAssociationField(ItemTranslationDefinition::class, 'item_id'))->addFlags(new Required(), new Inherited()),
        new OneToManyAssociationField('children', ItemDefinition::class, 'parent_id'),
    ]); }
}
class ItemTranslationDefinition extends EntityTranslationDefinition {
    const ENTITY_NAME = 'item_translation';
    public function getParentDefinitionClass(): string {return ItemDefinition::class;}
    protected function defineFields() {return new FieldCollection([
        (new StringField('title', 'title'))->addFlags(new Required()),
    ]);}
}
")).unwrap();
}

#[test]
fn checks_required_inputs_only_for_new_rows_in_upserts_and_sync() {
    with_inspection(|inspection| {
        let (_, problems) = check_diagnostics(
            inspection,
            URI,
            r#"
{% set missing = {|app_script.missing-required-field:{active: true}|} %}
{% set payload = [missing, {id: x, active: false}] %}
{% do services.writer.upsert('item', payload) %}
{% do services.writer.upsert('item', payload) %}
{% set emptyId = null %}
{% do services.writer.sync({create: {action: 'upsert', entity: 'item', payload: [
    {|app_script.missing-required-field:{id: emptyId, stock: 1, title: title}|},
    {|app_script.missing-required-field:{id: null, stock: 1, brandId: b}|},
    {id: lookup(), stock: 2}
]}}) %}
{% do services.writer.upsert('item', [{id}, {id: 'literal'}, {id: hook.id}, {id: id|default(null)}]) %}
{% do services.writer.delete('item', [{id: x}]) %}
"#,
        );
        assert_eq!(
            problems[0].payload.as_ref().unwrap()["missing"],
            serde_json::json!(["brandId", "stock", "title"])
        );
        assert_eq!(
            problems[1].message,
            "Missing required field 'brandId' when creating 'item'."
        );
        assert_eq!(
            problems[2].message,
            "Missing required field 'title' when creating 'item'."
        );
        assert!(problems.iter().all(|problem| problem.fixes.len() == 1));
    });
}

#[test]
fn respects_defaults_association_keys_translations_and_inheritance() {
    with_inspection(|inspection| {
        check_diagnostics(
            inspection,
            URI,
            r#"
{% do services.writer.upsert('item', [
    {stock: 1, manufacturer: {name: 'a'}, title: 'b'},
    {stock: 1, brandId: b, translations: {'en-GB': {title: 'b'}}},
    {parentId: p, stock: 2}, {parent: {id: p}, stock: 3},
    {|app_script.missing-required-field:{parentId: p}|},
    {|app_script.missing-required-field:{parentId: null, stock: 3}|},
    {id: i, children: [{active: false}]},
    {{|app_script.unknown-writer-field:stok|}: 1, brandId: b, title: t},
    {{|app_script.unknown-writer-field:idd|}: x, active: true}
]) %}
"#,
        );
    });
}

#[test]
fn incomplete_dynamic_and_ambiguous_payloads_do_not_imply_a_create() {
    with_inspection(|inspection| {
        check_diagnostics(
            inspection,
            URI,
            r#"
{% set shared = [{active: true}] %}
{% do services.writer.upsert('item', shared) %}
{% do services.writer.upsert(runtime, shared) %}
{% do services.writer.upsert('item', [{(key): x, active: false}, {stock: 1, stock: 2}, {active: false}|merge(data)]) %}
{% do services.writer.upsert('link', [{extra: 'hello'}]) %}
{% do services.writer.upsert('item', [{|app_script.invalid-writer-payload:{}|}]) %}
{% do services.writer.upsert('item', [{active: true,
"#,
        );
    });
}

#[test]
fn required_field_command_preserves_row_layout_and_rejects_stale_or_invalid_inputs() {
    use crate::inspections::ADD_REQUIRED_FIELDS;
    use serde_json::json;

    with_inspection(|inspection| {
        let action = inspection
            .quick_fixes()
            .into_iter()
            .find(|fix| fix.id().0 == ADD_REQUIRED_FIELDS)
            .unwrap();
        let ctx = Context::background();
        let command = action.as_command().unwrap();
        assert!(action.as_rewrite().is_none());
        for (row, snippet) in [
            (
                "{active: true|}",
                ", brandId: ${1:brandId}, stock: ${2:stock}, title: ${3:title}$0",
            ),
            (
                "{'active': true|, }",
                ", 'brandId': ${1:brandId}, 'stock': ${2:stock}, 'title': ${3:title}$0",
            ),
            (
                "{\r\n    \"parentId\": p|,\r\n}",
                ",\n\"stock\": ${1:stock}$0",
            ),
            (
                "{\n    title: '🔎',\n    manufacturer: {name: 'x'}|\n}",
                ",\nstock: ${1:stock}$0",
            ),
        ] {
            let (left, right) = row.split_once('|').unwrap();
            let prefix = "🔎 {% set row = ";
            let marked = format!(
                "{prefix}{{|app_script.missing-required-field:{left}{right}|}} %}}{{% do services.writer.upsert('item', [row]) %}}"
            );
            let (doc, problems) = check_diagnostics(inspection, URI, &marked);
            let issue = &problems[0];
            let mut fix = fix_context(&doc, issue, &issue.fixes[0], None);
            let presentation = action.present(&ctx, &fix).unwrap().unwrap();
            assert_eq!(presentation.title, "Insert missing required fields");
            assert!(!presentation.preferred);
            let snippet_action = command.build_command(&ctx, &fix).unwrap().unwrap();
            assert_eq!(
                snippet_action.command,
                "shopware.editor.insertSnippetAtPosition"
            );
            let before = format!("{prefix}{left}");
            let line = before.matches('\n').count();
            let column = before.rsplit('\n').next().unwrap().encode_utf16().count();
            assert_eq!(
                snippet_action.arguments,
                [
                    json!(URI),
                    json!(line),
                    json!(column),
                    json!(snippet),
                    json!(doc.version)
                ]
            );
            let mut after = doc.source().to_owned();
            let filled = snippet
                .replace("${1:brandId}", "brandId")
                .replace("${1:stock}", "stock")
                .replace("${2:stock}", "stock")
                .replace("${3:title}", "title")
                .replace("$0", "");
            after.insert_str(before.len(), &filled);
            check_diagnostics(inspection, URI, &after);
            let mut invalid = fix.clone();
            invalid.problem_payload = Some(json!({"entity":"item", "missing":["active"]}));
            assert!(command.build_command(&ctx, &invalid).unwrap().is_none());
            fix.document = Arc::new(TextDocument::new(URI, &after, doc.version + 1));
            assert!(command.build_command(&ctx, &fix).is_err());
        }
    });
}
