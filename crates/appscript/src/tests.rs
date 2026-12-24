use super::*;

#[test]
fn resolves_inherited_hook_services_and_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let index = Index::new(dir.path(), None).unwrap();
    let files = [
        (
            "/src/RepositoryFacadeHookFactory.php",
            "<?php\nclass RepositoryFacadeHookFactory extends HookServiceFactory {\n    public function getName(): string { return 'repository'; }\n}",
        ),
        (
            "/src/AclFacadeHookFactory.php",
            "<?php\nclass AclFacadeHookFactory extends HookServiceFactory {\n    public function getName(): string { return 'acl'; }\n}",
        ),
        (
            "/src/PageLoadedHook.php",
            "<?php\nabstract class PageLoadedHook extends Hook {\n    public static function getServiceIds(): array {\n        return [RepositoryFacadeHookFactory::class];\n    }\n}",
        ),
        (
            "/src/ProductPageLoadedHook.php",
            "<?php\nclass ProductPageLoadedHook extends PageLoadedHook {\n    public const HOOK_NAME = 'product-page-loaded';\n    public function getName(): string { return self::HOOK_NAME; }\n}",
        ),
    ];
    for (path, source) in files {
        index
            .index(&ParsedFile::new(path, source.as_bytes().to_vec()))
            .unwrap();
    }

    let services = index.services_for_hook("product-page-loaded").unwrap();
    assert!(services.found);
    assert!(services.services.contains_key("repository"));
    assert!(services.services.contains_key("acl"));

    assert!(!index.services_for_hook("unknown").unwrap().found);
    index.close().unwrap();
}

#[test]
fn prepared_indexing_matches_direct_indexing() {
    let dir = tempfile::tempdir().unwrap();
    let direct = Index::new(dir.path().join("direct"), None).unwrap();
    let prepared = Index::new(dir.path().join("prepared"), None).unwrap();
    let path = "/src/PageHooks.php";
    let source = "<?php\nclass RepositoryFacadeHookFactory extends HookServiceFactory {\n    public function getName(): string { return 'repository'; }\n}\nclass PageLoadedHook extends Hook {\n    public const HOOK_NAME = 'page-loaded';\n    public static function getServiceIds(): array { return [RepositoryFacadeHookFactory::class]; }\n}";
    direct
        .index(&ParsedFile::new(path, source.as_bytes().to_vec()))
        .unwrap();
    let file = ParsedFile::new(path, source.as_bytes().to_vec());
    let data = prepared.prepare(&file).unwrap();
    prepared.index_prepared(&file, data.as_ref()).unwrap();

    assert_eq!(direct.hooks().unwrap().len(), 1);
    assert_eq!(direct.facades().unwrap().len(), 1);
    assert_eq!(prepared.hooks().unwrap(), direct.hooks().unwrap());
    assert_eq!(prepared.facades().unwrap(), direct.facades().unwrap());

    let cleared = ParsedFile::new(path, b"<?php class Other {}".to_vec());
    let data = prepared.prepare(&cleared).unwrap();
    prepared.index_prepared(&cleared, data.as_ref()).unwrap();
    assert!(prepared.hooks().unwrap().is_empty());
    assert!(prepared.facades().unwrap().is_empty());
    direct.close().unwrap();
    prepared.close().unwrap();
}

#[test]
fn files_without_candidates_clear_previous_rows() {
    let dir = tempfile::tempdir().unwrap();
    let index = Index::new(dir.path(), None).unwrap();
    let path = "/src/DemoHook.php";
    index
        .index(&ParsedFile::new(
            path,
            b"<?php class DemoHook { const HOOK_NAME = 'demo'; }".to_vec(),
        ))
        .unwrap();
    assert_eq!(index.hooks().unwrap().len(), 1);
    assert_eq!(index.hooks().unwrap()[0].name, "demo");
    index
        .index(&ParsedFile::new(path, b"<?php class Other {}".to_vec()))
        .unwrap();
    assert!(index.hooks().unwrap().is_empty());
    index.close().unwrap();
}
#[test]
fn resolves_dynamic_names_aliased_factories_and_function_hooks_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let index = Index::new(dir.path(), None).unwrap();
    for (path, source) in [
        (
            "Api.php",
            r"<?php namespace Test;
            class EndpointHook extends InterfaceHook {
                const HOOK_NAME = 'store-api-{hook}';
                const FUNCTIONS = [ResponseHook::FUNCTION_NAME => ResponseHook::class, KeyHook::FUNCTION_NAME => KeyHook::class];
                function getName() { return str_replace('{hook}', 'a', self::HOOK_NAME); }
            }
            class KeyHook extends FunctionHook { const FUNCTION_NAME = 'cache_key'; }
            class StaticHook { const HOOK_NAME = 'store-api-special'; }
            class WrongHook { const MY_HOOK_NAME = 'bad'; /* HOOK_NAME = 'bad' */ }",
        ),
        (
            "Response.php",
            r"<?php namespace Test;
            use Shop\DecoratedFacadeFactory as Factory;
            class ResponseHook extends FunctionHook {
                const FUNCTION_NAME = 'response';
                public static function getServiceIds() { return [Factory::class]; }
            }",
        ),
        (
            "Factory.php",
            r"<?php namespace Shop;
            use Other\Concrete;
            class ResponseFacadeFactory extends HookServiceFactory { function getName(){ return 'response'; } }
            class DecoratedFacadeFactory extends ResponseFacadeFactory {
                function factory(): Base { return new Concrete(); }
            }",
        ),
        (
            "Cart.php",
            r"<?php namespace Shop;
            class PriceFactoryFactory extends HookServiceFactory { function getName() {return 'price';} }
            class CartHook {
                const HOOK_NAME = 'cart';
                function getName(){return self::HOOK_NAME . '-' . $this->source;}
                public static function getServiceIds() {return [PriceFactoryFactory::class];}
            }",
        ),
    ] {
        index
            .index(&ParsedFile::new(path, source.as_bytes().to_vec()))
            .unwrap();
    }
    index.close().unwrap();
    let index = Index::new(dir.path(), None).unwrap();
    assert!(!index.services_for_hook("bad").unwrap().found);
    assert!(
        index
            .services_for_hook("cart")
            .unwrap()
            .services
            .contains_key("price")
    );
    let api = |name, block| index.services_for_block(name, Some(block)).unwrap();
    let response = api("store-api-test", "response");
    assert_eq!(response.hook.unwrap().class, r"Test\ResponseHook");
    assert_eq!(
        response.services["response"].implementation,
        r"Other\Concrete"
    );
    assert!(api("store-api-test", "cache_key").services.is_empty());
    assert!(!api("store-api-test", "other").found);
    let nested = index
        .services_for_blocks("store-api-test", &["custom", "response", "cache_key"])
        .unwrap();
    assert_eq!(nested.hook.unwrap().class, r"Test\ResponseHook");
    assert_eq!(
        api("store-api-special", "response").hook.unwrap().class,
        r"Test\StaticHook"
    );
    index.removed_files(&["Factory.php".into()]).unwrap();
    assert!(api("store-api-test", "response").services.is_empty());
    index
        .index(&ParsedFile::new(
            "Response.php",
            b"<?php class Unrelated {}".to_vec(),
        ))
        .unwrap();
    assert!(!api("store-api-test", "response").found);
    index.close().unwrap();
}

#[test]
fn scopes_hook_names_to_script_files() {
    for path in [
        "/app/Resources/scripts/cart/sub/add.twig",
        r"C:\app\Resources\scripts\cart\main.twig",
        "/app/Resources/scripts/cart.twig",
    ] {
        assert_eq!(script_hook_name(path).as_deref(), Some("cart"));
    }
    for path in [
        "/app/Resources/views/cart.twig",
        "/app/Resources/scripts/cart/main.php",
        "/app/Resources/scripts/.twig",
    ] {
        assert!(script_hook_name(path).is_none());
    }
}

#[test]
fn child_hook_factory_overrides_parent_and_default_facades() {
    let dir = tempfile::tempdir().unwrap();
    let index = Index::new(dir.path(), None).unwrap();
    let source = r"<?php namespace Demo;
    class BaseRepoHookFactory extends HookServiceFactory {
        public function getName(): string { return 'repository'; }
        public function factory(): BaseRepo { return new BaseRepo(); }
    }
    class ChildRepoHookFactory extends HookServiceFactory {
        public function getName(): string { return 'repository'; }
        public function factory(): ChildRepo { return new ChildRepo(); }
    }
    class AclFacadeHookFactory extends HookServiceFactory {
        public function getName(): string { return 'acl'; }
        public function factory(): DefaultAcl { return new DefaultAcl(); }
    }
    class CustomAclHookFactory extends HookServiceFactory {
        public function getName(): string { return 'acl'; }
        public function factory(): CustomAcl { return new CustomAcl(); }
    }
    class ParentHook {
        public static function getServiceIds(): array {
            return [BaseRepoHookFactory::class];
        }
    }
    class ChildHook extends ParentHook {
        const HOOK_NAME = 'demo-child';
        public static function getServiceIds(): array {
            return [ChildRepoHookFactory::class, CustomAclHookFactory::class];
        }
    }";
    index
        .index(&ParsedFile::new("Hooks.php", source.as_bytes().to_vec()))
        .unwrap();
    let resolved = index.services_for_hook("demo-child").unwrap();
    assert!(resolved.found);
    assert_eq!(
        resolved.services["repository"].implementation,
        r"Demo\ChildRepo"
    );
    assert_eq!(resolved.services["acl"].implementation, r"Demo\CustomAcl");
    index.close().unwrap();
}

#[test]
fn explicit_registrations_follow_the_exact_script_across_edits_and_restart() {
    use swlsp_indexer::Revisioned;
    let cache = tempfile::tempdir().unwrap();
    let open = || Index::new(cache.path(), None).unwrap();
    let index = open();
    let script = "/project/fixtures/Demo/Resources/scripts/country-loaded/loaded.script.twig";
    let source = r#"<?php
    $data = [
        'path' => __DIR__ . '/../fixtures/Demo',
        'scripts' => [
            ['name' => 'country-loaded/loaded.script.twig', 'hook' => 'country-state-data-pagelet-loaded'],
            ['name' => 'country-loaded/other.twig', 'hook' => $dynamic],
            ['name' => 'country-loaded/../escape.twig', 'hook' => 'unknown'],
        ],
    ];"#;
    let file = "/project/tests/Registration.php";
    let register = |index: &Index, path: &str, text: &str| {
        index
            .index(&ParsedFile::new(path, text.as_bytes().to_vec()))
            .unwrap();
    };
    let before = index.revision();
    register(&index, file, source);
    assert_ne!(index.revision(), before);
    index.close().unwrap();
    let index = open();
    let resolve = |path: &str| index.hook_for_script(path).unwrap();
    assert_eq!(
        resolve(script).as_deref(),
        Some("country-state-data-pagelet-loaded")
    );
    for other in [
        script.replace("Demo/", "Other/"),
        script.replace("loaded.script.twig", "other.twig"),
    ] {
        assert_eq!(resolve(&other).as_deref(), Some("country-loaded"));
    }
    assert_eq!(
        resolve("/project/fixtures/Demo/Resources/scripts/escape.twig").as_deref(),
        Some("escape")
    );
    let second = "/project/tests/Second.php";
    register(
        &index,
        second,
        &source.replace("country-state-data-pagelet-loaded", "alt"),
    );
    assert_eq!(resolve(script), None);
    index.removed_files(&[second.into()]).unwrap();
    assert_eq!(
        resolve(script).as_deref(),
        Some("country-state-data-pagelet-loaded")
    );
    register(&index, file, "<?php");
    assert_eq!(resolve(script).as_deref(), Some("country-loaded"));
    index.close().unwrap();
}
