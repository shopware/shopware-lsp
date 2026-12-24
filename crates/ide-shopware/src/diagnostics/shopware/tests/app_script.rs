use std::sync::Arc;

use swlsp_appscript::Index as AppScriptIndex;
use swlsp_extension::ExtensionIndexer;
use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_uriutil::file_uri;

use crate::diagnostics::shopware::*;
use crate::diagnostics::test_support::check_problems;

#[test]
fn app_script_analyzer_checks_hook_services_and_manifest_permissions() {
    let cache = tempfile::tempdir().unwrap();
    let hooks = AppScriptIndex::new(cache.path(), None).unwrap();
    let extensions = ExtensionIndexer::new(cache.path(), None).unwrap();
    for (path, source) in [
        (
            "/core/RepositoryFacadeHookFactory.php",
            r"<?php
class RepositoryFacadeHookFactory extends HookServiceFactory {
    public function getName(): string { return 'repository'; }
}",
        ),
        (
            "/core/ProductHook.php",
            r"<?php
class ProductHook extends Hook {
    public const HOOK_NAME = 'product-written';
    public static function getServiceIds(): array { return [RepositoryFacadeHookFactory::class]; }
    public function getName(): string { return self::HOOK_NAME; }
}",
        ),
    ] {
        hooks
            .index(&ParsedFile::new(path, source.as_bytes().to_vec()))
            .unwrap();
    }
    let app_root = cache.path().join("AcmeApp");
    let manifest_path = app_root.join("manifest.xml");
    extensions
        .index(&ParsedFile::new(
            manifest_path.to_string_lossy().as_ref(),
            b"<manifest>
    <meta><name>AcmeApp</name></meta>
    <permissions><read>product</read></permissions>
</manifest>"
                .to_vec(),
        ))
        .unwrap();
    let script_path = app_root.join("Resources/scripts/product-written/script.twig");
    check_problems(
        &AppScriptAnalyzer::new(Some(Arc::new(hooks)), Some(Arc::new(extensions))),
        &file_uri(&script_path.to_string_lossy()),
        "{% set orders = services.repository.search('{|app_script.permission-missing:order|}', hook.criteria) %}
{% set ids = services.repository.ids('{|app_script.permission-missing:customer|}', {}) %}
{% do services.repository.ids('product', {}) %}
{% do services.repository.search('order' ~ suffix, {}) %}
{# services.repository.search('customer', {}) #}
{% do services.{|app_script.service-unavailable:cart|}.add('x') %}",
    );
}

#[test]
fn app_script_analyzer_accepts_wildcard_read_permission() {
    let cache = tempfile::tempdir().unwrap();
    let hooks = AppScriptIndex::new(cache.path(), None).unwrap();
    let extensions = ExtensionIndexer::new(cache.path(), None).unwrap();
    let app_root = cache.path().join("WildcardApp");
    let manifest_path = app_root.join("manifest.xml");
    extensions
        .index(&ParsedFile::new(
            manifest_path.to_string_lossy().as_ref(),
            b"<manifest>
    <meta><name>WildcardApp</name></meta>
    <permissions><read>*</read></permissions>
</manifest>"
                .to_vec(),
        ))
        .unwrap();
    let script_path = app_root.join("Resources/scripts/product-written/script.twig");
    check_problems(
        &AppScriptAnalyzer::new(Some(Arc::new(hooks)), Some(Arc::new(extensions))),
        &file_uri(&script_path.to_string_lossy()),
        "{% set orders = services.repository.search('order', hook.criteria) %}",
    );
}

#[test]
fn app_script_analyzer_checks_named_entity_argument_permissions() {
    let cache = tempfile::tempdir().unwrap();
    let hooks = AppScriptIndex::new(cache.path(), None).unwrap();
    let extensions = ExtensionIndexer::new(cache.path(), None).unwrap();
    let app_root = cache.path().join("NamedApp");
    let manifest_path = app_root.join("manifest.xml");
    extensions
        .index(&ParsedFile::new(
            manifest_path.to_string_lossy().as_ref(),
            b"<manifest><meta><name>NamedApp</name></meta><permissions><read>product</read></permissions></manifest>"
                .to_vec(),
        ))
        .unwrap();
    let script_path = app_root.join("Resources/scripts/product-written/script.twig");
    check_problems(
        &AppScriptAnalyzer::new(Some(Arc::new(hooks)), Some(Arc::new(extensions))),
        &file_uri(&script_path.to_string_lossy()),
        "{% do services.repository.search(criteria: {}, entityName: '{|app_script.permission-missing:order|}') %}",
    );
}

#[test]
fn app_script_services_follow_endpoint_blocks_and_ignore_non_runtime_accesses() {
    let cache = tempfile::tempdir().unwrap();
    let hooks = AppScriptIndex::new(cache.path(), None).unwrap();
    hooks.index(&ParsedFile::new("/core/ApiHook.php", br"<?php
        class StoreApiHook extends InterfaceHook {
            const HOOK_NAME='store-api-{hook}';
            const FUNCTIONS=[RespondHook::FUNCTION_NAME => RespondHook::class, CacheHook::FUNCTION_NAME => CacheHook::class];
        }
        class RespondHook extends FunctionHook {
            const FUNCTION_NAME='response';
            public static function getServiceIds(){return [RepositoryFacadeHookFactory::class];}
        }
        class CacheHook extends FunctionHook { const FUNCTION_NAME='cache_key'; }
        class RepositoryFacadeHookFactory extends HookServiceFactory {
            public function getName(): string {return 'repository';}
        }".to_vec())).unwrap();
    let hooks = Arc::new(hooks);
    check_problems(
        &AppScriptAnalyzer::new(Some(hooks.clone()), None),
        "file:///project/custom/apps/App/Resources/scripts/store-api-example/main.twig",
        r"{% block response %}
               {% block custom_content %}
               {% do services.repository.search('order') %}
               {% do services.{|app_script.service-unavailable:cart|}.add() %}
               {% endblock %}
           {% endblock %}
           {% block cache_key %}
               {# services.repository #}
               {{ 'services.repository' }}
               {{ other.services.repository }}
               {% verbatim %}{{ services.repository }}{% endverbatim %}
               {% do services.{|app_script.service-unavailable:repository|}.search('order') %}
               {% set services = {local: 1} %}
               {{ services.local }}
           {% endblock %}",
    );
    hooks.close().unwrap();
}

#[test]
fn app_script_unused_response_requires_a_known_facade_and_a_discarded_result() {
    use swlsp_ide::inspections::{
        REWRITE_NODE_FIX_ID,
        test_support::{check_diagnostics, check_fix},
    };
    let cache = tempfile::tempdir().unwrap();
    let hooks = Arc::new(AppScriptIndex::new(cache.path(), None).unwrap());
    hooks
        .index(&ParsedFile::new(
            "/core/EndpointHook.php",
            br"<?php
        class EndpointHook {
            const HOOK_NAME='storefront-{hook}';
            public static function getServiceIds(){return [ResponseFacadeHookFactory::class];}
        }
        class ResponseFacadeHookFactory extends HookServiceFactory {
            public function getName(): string {return 'response';}
        }"
            .to_vec(),
        ))
        .unwrap();
    let inspection =
        crate::inspections::new_app_script(AppScriptAnalyzer::new(Some(hooks.clone()), None));
    let uri = "file:///app/Resources/scripts/storefront-test/main.twig";
    for (before, after) in [
        (
            "{% if ready %}\r\n    {|app_script.response-unused:{% set out = services.response.redirect('detail', {}) %}|}\r\n{% endif %}",
            "{% if ready %}\r\n    {% set out = services.response.redirect('detail', {}) %}\r\n    {% do hook.setResponse(out) %}\r\n{% endif %}",
        ),
        (
            "{% do {|app_script.response-unused:services.response.json({ok: true})|} %}",
            "{% do hook.setResponse(services.response.json({ok: true})) %}",
        ),
        (
            "{|app_script.response-unused:{% set r = services.response.render('page.twig') %}|}",
            "{% set r = services.response.render('page.twig') %}\n{% do hook.setResponse(r) %}",
        ),
    ] {
        check_diagnostics(inspection.as_ref(), uri, before);
        let fix = check_fix(inspection.as_ref(), uri, before, REWRITE_NODE_FIX_ID, after);
        assert_eq!(fix.title, "Set the hook response");
        assert!(!fix.preferred);
        check_diagnostics(inspection.as_ref(), uri, after);
    }
    for source in [
        "{% set r = services.response.json({}) %}{% do helper.send(r) %}",
        "{% set r = services.response.json({}) %}{% set alias = r %}{% do hook.setResponse(alias) %}",
        "{% set r = services.response.json({}) %}{% include 'apply.twig' %}",
        "{% set r = services.response.json({}) %}{% do send({r}) %}",
        "{% set services = other %}{% do services.response.json({}) %}",
        "{% set hook = other %}{% do services.response.json({}) %}",
        "{% set r = services.response.unknown({}) %}",
        "{% do hook.setResponse(services.response.redirect('detail', {})) %}",
        "{% if ok %}{% set r = services.response.json({}) %}{% else %}{% set r = services.response.render('x') %}{% endif %}{% do hook.setResponse(r) %}",
        "{% do services.response.json(",
        "{# {% do services.response.json({}) %} #}",
    ] {
        check_diagnostics(inspection.as_ref(), uri, source);
    }
    check_diagnostics(
        inspection.as_ref(),
        "file:///app/Resources/scripts/unknown/main.twig",
        "{% do services.response.json({}) %}",
    );
    hooks.close().unwrap();
}

#[test]
fn app_script_literals_and_association_reads_use_the_owning_app() {
    use crate::dal_criteria::Catalog;
    use crate::script_config::ScriptConfig;
    use swlsp_ide::inspections::{
        REWRITE_NODE_FIX_ID,
        test_support::{check_diagnostics, check_fix},
    };
    let cache = tempfile::tempdir().unwrap();
    let root = cache.path();
    let hooks = Arc::new(AppScriptIndex::new(root, None).unwrap());
    let extensions = Arc::new(ExtensionIndexer::new(root, None).unwrap());
    let dal = Arc::new(swlsp_shopware_dal::Index::new(root, None).unwrap());
    let index = Arc::new(swlsp_systemconfig::SystemConfigIndexer::new(root, None).unwrap());
    let xml_docs = Arc::new(crate::script_xml::ScriptXml::default());
    let xml = |app: &str, name: &str| {
        let app = root.join(app);
        // Match the scanner's native separators for the exact config path lookup.
        let config_dir = app.join("Resources").join("config");
        std::fs::create_dir_all(&config_dir).unwrap();
        let manifest = app.join("manifest.xml");
        let source = "<manifest><meta><name>Demo</name></meta><permissions><read>product</read></permissions></manifest>";
        std::fs::write(&manifest, source).unwrap();
        extensions
            .index(&ParsedFile::new(
                manifest.to_string_lossy().as_ref(),
                source.as_bytes().to_vec(),
            ))
            .unwrap();
        let config = config_dir.join("config.xml");
        let source = format!(
            r#"<config schema="SystemConfig/Schema/config.xsd"><card><input-field type="bool"><name>{name}</name></input-field></card></config>"#
        );
        index
            .index(&ParsedFile::new(
                config.to_string_lossy().as_ref(),
                source.into_bytes(),
            ))
            .unwrap();
    };
    xml("One", "enabled");
    xml("Two", "otherApp");
    for (name, fields) in [
        (
            "Product",
            "new ManyToOneAssociationField('cover', 'cover_id', MediaDefinition::class)",
        ),
        (
            "Media",
            "new ManyToOneAssociationField('owner', 'owner_id', UserDefinition::class)",
        ),
        ("User", "new StringField('name', 'name')"),
    ] {
        let source = format!(
            r"<?php namespace App;
            class {name}Definition extends EntityDefinition {{
                protected function defineFields(): FieldCollection {{ return new FieldCollection([{fields}]); }}
                public function getEntityName(): string {{ return '{}'; }}
            }}",
            name.to_lowercase()
        );
        dal.index(&ParsedFile::new(
            format!("/core/{name}Definition.php"),
            source.into_bytes(),
        ))
        .unwrap();
    }
    let config = ScriptConfig {
        index: index.clone(),
        extensions: extensions.clone(),
        xml: xml_docs.clone(),
    };
    let analyzer = AppScriptAnalyzer::new(Some(hooks.clone()), Some(extensions.clone()))
        .with_resources(
            Some(Arc::new(Catalog::new(dal.clone(), None))),
            Some(Arc::new(config)),
            xml_docs,
        );
    let inspection = crate::inspections::new_app_script(analyzer);
    let uri = file_uri(
        &root
            .join("One/Resources/scripts/sample/test.twig")
            .to_string_lossy(),
    );
    for (marked, fixed) in [
        (
            "{{ services.config.app(key: '{|app_script.unknown-config-key:enabeld|}') }}",
            "{{ services.config.app(key: 'enabled') }}",
        ),
        (
            "{% do services.repository.search('{|app_script.unknown-entity:prodcut|}', {}) %}",
            "{% do services.repository.search('product', {}) %}",
        ),
    ] {
        check_fix(
            inspection.as_ref(),
            &uri,
            marked,
            REWRITE_NODE_FIX_ID,
            fixed,
        );
        check_diagnostics(inspection.as_ref(), &uri, fixed);
    }
    check_diagnostics(
        inspection.as_ref(),
        &uri,
        r#"
        {{ services.config.app('{|app_script.unknown-config-key:otherApp|}', channel) }}
        {{ services.config.{|app_script.permission-missing:get|}('global.key') }}
        {{ services.config.app('prefix' ~ suffix) }}
        {{ services.config.app("key#{number}") }}
        {{ services.config.app('') }}
        {% do services.store.search('{|app_script.unknown-entity:unindexed|}', {}) %}
        {% do services.writer.upsert('{|app_script.unknown-entity:prodct|}', []) %}
        {% do services.writer.delete(entityName: 'media', payload: []) %}
        {% do services.store.ids('custom_entity_foo', {}) %}
        {% do services.store.ids('ce_foo', {}) %}
        {% do services.store.search('media', {term: services.repository}) %}
        {% do services.store.search('product', {associations: {cover: {}}}) %}
        {% do services.repository.search('product', {fields:['cover.owner.name'], includes:{media:['owner']}}) %}
        {% do services.repository.search(entity, {associations: {cover: {}}}) %}
        {% set services = other %}
        {{ services.config.app('ignored') }}
        {% do services.repository.search('typo', {}) %}
    "#,
    );
    check_diagnostics(inspection.as_ref(), &uri, "
        {% set c = {associations: {{|app_script.permission-missing:cover|}: {associations: {'{|app_script.permission-missing:owner|}': {}}}}, sort: '-cover.owner.name'} %}
        {% do services.repository.search('product', c) %}
        {% do services.repository.ids('product', c) %}
        {% do services.repository.search(criteria: {filter: [{type: 'equals', field: '{|app_script.permission-missing:cover|}.{|app_script.permission-missing:owner|}.name', value: 'a'}]}, entityName: 'product') %}
        {% do services.repository.aggregate('product', {aggregations: [{name:'users', type:'entity', field:'id', definition:'{|app_script.permission-missing:user|}'}]}) %}
    ");
    check_diagnostics(
        inspection.as_ref(),
        "file:///missing/Resources/scripts/sample/test.twig",
        "{{ services.config.app('missing') }}",
    );
    hooks.close().unwrap();
    extensions.close().unwrap();
    index.close().unwrap();
    dal.close().unwrap();
}

#[test]
fn app_script_write_privileges_and_sync_operations() {
    use swlsp_ide::inspections::{
        REWRITE_NODE_FIX_ID,
        test_support::{check_diagnostics, check_fix},
    };

    let cache = tempfile::tempdir().unwrap();
    let hooks = Arc::new(AppScriptIndex::new(cache.path(), None).unwrap());
    let extensions = Arc::new(ExtensionIndexer::new(cache.path(), None).unwrap());
    let inspection = crate::inspections::new_app_script(AppScriptAnalyzer::new(
        Some(hooks.clone()),
        Some(extensions.clone()),
    ));
    let app = cache.path().join("Writes");
    let manifest = app.join("manifest.xml");
    let grants = |permissions: &str| {
        let xml = format!(
            "<manifest><meta><name>Writes</name></meta><permissions>{permissions}</permissions></manifest>"
        );
        extensions
            .index(&ParsedFile::new(
                manifest.to_string_lossy().as_ref(),
                xml.into_bytes(),
            ))
            .unwrap();
    };
    grants(
        "<read>product</read><create>customer</create><update>order</update><crud>category</crud><permission>media:delete</permission>",
    );
    let uri = file_uri(
        &app.join("Resources/scripts/sample/main.twig")
            .to_string_lossy(),
    );
    let check = |source: &str| check_diagnostics(inspection.as_ref(), &uri, source);
    check(
        r#"
        {{ services.config.{|app_script.permission-missing:get|}(key: dynamic, salesChannelId: channel) }}
        {{ services.config.app('enabled') }}
        {% do services.writer.delete('{|app_script.write-permission-missing:product|}', [{id: productId}]) %}
        {% do services.writer.upsert(payload: items, entityName: '{|app_script.write-permission-missing:product|}') %}
        {% do services.writer.upsert('customer', items) %}
        {% do services.writer.upsert('order', items) %}
        {% do services.writer.delete('category', items) %}
        {% do services.writer.upsert('category', items) %}
        {% do services.writer.delete('media', items) %}
        {% do services.writer.upsert('{|app_script.write-permission-missing:media|}', items) %}
        {% do services.writer.delete(entity, items) %}
        {% do services.writer.delete('product', []) %}
        {% do services.writer.other('product', items) %}
        {% set services = local %}
        {% do services.writer.upsert('product', items) %}
        {{ services.config.get('other') }}
    "#,
    );
    check(
        r#"
        {% set task = {action: 'delete', entity: '{|app_script.write-permission-missing:order|}', payload: rows} %}
        {% set batch = [task, {entity: 'customer', action:'upsert', payload: [{action:'ignored'}]}] %}
        {% set alias = batch %}
        {% do services.writer.sync(payload: alias) %}
        {% do services.writer.sync(batch) %}
        {% do services.writer.sync({remove: {entity:'{|app_script.write-permission-missing:product|}', action:'delete', payload:rows}}) %}
    "#,
    );
    check(
        r#"
        {% do services.writer.sync([
            {|app_script.invalid-sync-operation:{entity:'product',payload:rows}|},
            {|app_script.invalid-sync-operation:{action:'delete'}|},
            {entity:'product',action:'{|app_script.invalid-sync-operation:remove|}',payload:rows},
            {entity:'product',action:'delete',payload:{|app_script.invalid-sync-operation:[]|}},
            {entity:{|app_script.invalid-sync-operation:42|},action:'upsert',payload:rows},
            {entity:'product',action:{|app_script.invalid-sync-operation:false|},payload:rows}
        ]) %}
    "#,
    );
    check(
        r#"
        {% do services.writer.sync(operations) %}
        {% do services.writer.sync([{entity:dynamic, action:mode, payload:rows}, {...other}, someCall({action:'ignored'})]) %}
        {% do services.writer.sync([{entity:'product', action:'invalid', action:mode, payload:rows}]) %}
        {% if flag %}{% set list = [{entity:'product'}] %}{% endif %}
        {% do services.writer.sync(list) %}
    "#,
    );
    check("{% do services.writer.sync([{action:'delete',");
    check_fix(
        inspection.as_ref(),
        &uri,
        "{% do services.writer.sync([{action:'{|app_script.invalid-sync-operation:upsret|}', entity:'order', payload:rows}]) %}",
        REWRITE_NODE_FIX_ID,
        "{% do services.writer.sync([{action:'upsert', entity:'order', payload:rows}]) %}",
    );
    grants(
        "<permission>system_config:read</permission><delete>*</delete><permission>product:update</permission>",
    );
    check(
        "{{ services.config.get('core.listing.foo') }}{% do services.writer.upsert('product',rows) %}{% do services.writer.delete('order',rows) %}",
    );
    hooks.close().unwrap();
    extensions.close().unwrap();
}
