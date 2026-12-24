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
