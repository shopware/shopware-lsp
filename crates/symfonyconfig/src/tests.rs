use swlsp_store::{Indexer, ParsedFile};
use swlsp_syntax::{SyntaxNodeExt, TextSize};

use super::*;

fn node_at(file: &ParsedFile, offset: usize) -> swlsp_syntax::SyntaxNode {
    file.syntax_tree()
        .unwrap()
        .root()
        .node_at(TextSize::from(offset as u32))
        .unwrap()
}

#[test]
fn roots_in_php_collect_modern_and_legacy_tree_builders() {
    let source = r"<?php
namespace App\DependencyInjection;

use Symfony\Component\Config\Definition\Builder\TreeBuilder;
use Symfony\Component\Config\Definition\ConfigurationInterface;

final class ModernConfiguration implements ConfigurationInterface
{
    public function getConfigTreeBuilder(): TreeBuilder
    {
        $treeBuilder = new TreeBuilder('app_modern');
        return $treeBuilder;
    }
}

final class LegacyConfiguration implements ConfigurationInterface
{
    public function getConfigTreeBuilder(): TreeBuilder
    {
        return (new TreeBuilder())->root('app_legacy');
    }

    private function helper(): TreeBuilder
    {
        return new TreeBuilder('not_a_root');
    }
}
";
    let file = ParsedFile::new(
        "/project/src/DependencyInjection/Configuration.php",
        source.as_bytes().to_vec(),
    );
    let roots = roots_in_php(file.path(), &file.syntax_tree().unwrap().root());
    assert_eq!(roots.len(), 2);
    assert_eq!(roots[0].name, "app_modern");
    assert_eq!(
        roots[0].class,
        "App\\DependencyInjection\\ModernConfiguration"
    );
    assert_eq!(&source[roots[0].range], "app_modern");
    assert_eq!(roots[1].name, "app_legacy");
    assert_eq!(&source[roots[1].range], "app_legacy");
}

#[test]
fn index_restores_and_removes_configuration_roots() {
    let dir = tempfile::tempdir().unwrap();
    let index = Index::new(dir.path(), None).unwrap();
    let path = "/project/src/DependencyInjection/Configuration.php";
    let source = r"<?php
use Symfony\Component\Config\Definition\Builder\TreeBuilder;
final class Configuration {
    public function getConfigTreeBuilder(): TreeBuilder {
        return new TreeBuilder('app_root');
    }
}
";
    index
        .index(&ParsedFile::new(path, source.as_bytes().to_vec()))
        .unwrap();
    assert_eq!(index.names().unwrap(), ["app_root"]);
    index.close().unwrap();

    let restored = Index::new(dir.path(), None).unwrap();
    let roots = restored.roots("APP_ROOT").unwrap();
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0].file, path);
    restored
        .index(&ParsedFile::new(
            path,
            b"<?php final class Configuration {}".to_vec(),
        ))
        .unwrap();
    assert!(restored.roots("app_root").unwrap().is_empty());
    restored.close().unwrap();
}

#[test]
fn php_config_root_and_resource_references() {
    let source = r"<?php
return [
    'framework' => [],
    'when@prod' => [
        'twig' => [],
        'imports' => [
            ['resource' => 'legacy.php'],
        ],
    ],
    'nested' => ['framework' => []],
];
";
    let file = ParsedFile::new(
        "/project/config/packages/app.php",
        source.as_bytes().to_vec(),
    );
    for name in ["framework", "twig"] {
        let offset = source.find(&format!("'{name}'")).unwrap() + 2;
        let reference = root_reference_at(&node_at(&file, offset)).expect(name);
        assert_eq!(reference.name, name);
    }
    for name in ["when@prod", "imports"] {
        let offset = source.find(&format!("'{name}'")).unwrap() + 2;
        assert!(
            root_reference_at(&node_at(&file, offset)).is_none(),
            "{name}"
        );
    }
    let nested = source.rfind("'framework'").unwrap() + 2;
    assert!(root_reference_at(&node_at(&file, nested)).is_none());

    let resource_offset = source.find("legacy.php").unwrap() + 2;
    let resource = resource_reference_at(&node_at(&file, resource_offset)).unwrap();
    assert_eq!(resource.path, "legacy.php");
    assert_eq!(&source[resource.range], "legacy.php");
}

#[test]
fn php_config_references_accept_config_factory_and_reject_class_returns() {
    let source = r"<?php
App::config(['framework' => []]);
final class NotConfig {
    public function data(): array {
        return ['twig' => []];
    }
}
";
    let file = ParsedFile::new("/project/config/app.php", source.as_bytes().to_vec());
    let offset = source.find("framework").unwrap() + 2;
    assert!(root_reference_at(&node_at(&file, offset)).is_some());
    let offset = source.find("twig").unwrap() + 2;
    assert!(root_reference_at(&node_at(&file, offset)).is_none());
}

#[test]
fn yaml_config_root_and_resource_references() {
    let source = r"framework: {}
when@prod:
  twig: {}
  imports:
    - resource: 'legacy_*.yaml'
nested:
  framework: {}
services:
  App\Service\:
    resource: ../src/
";
    let file = ParsedFile::new(
        "/project/config/packages/app.yaml",
        source.as_bytes().to_vec(),
    );
    for name in ["framework", "twig"] {
        let offset = source.find(name).unwrap() + 2;
        let reference = root_reference_at(&node_at(&file, offset)).expect(name);
        assert_eq!(reference.name, name);
    }
    for name in ["when@prod", "imports"] {
        let offset = source.find(name).unwrap() + 2;
        assert!(
            root_reference_at(&node_at(&file, offset)).is_none(),
            "{name}"
        );
    }
    let nested = source.rfind("framework").unwrap() + 2;
    assert!(root_reference_at(&node_at(&file, nested)).is_none());

    let offset = source.find("legacy_*.yaml").unwrap() + 2;
    let reference = resource_reference_at(&node_at(&file, offset)).unwrap();
    assert_eq!(reference.path, "legacy_*.yaml");
    assert_eq!(&source[reference.range], "legacy_*.yaml");

    let offset = source.find("../src/").unwrap() + 2;
    assert!(resource_reference_at(&node_at(&file, offset)).is_none());
}

#[test]
fn resource_files_resolve_relative_paths_and_globs() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    std::fs::create_dir_all(config.join("packages/sub")).unwrap();
    for name in ["b.yaml", "a.yaml", "c.xml"] {
        std::fs::write(config.join("packages").join(name), "").unwrap();
    }
    std::fs::write(config.join("packages/sub/d.yaml"), "").unwrap();
    let current = config.join("services.yaml");
    let current = current.to_str().unwrap();
    let packages = config.join("packages");
    let packages = packages.to_str().unwrap();

    assert_eq!(
        resource_files(current, "packages/*.yaml"),
        [
            swlsp_uriutil::filepath::join(&[packages, "a.yaml"]),
            swlsp_uriutil::filepath::join(&[packages, "b.yaml"])
        ]
    );
    assert_eq!(
        resource_files(current, "./packages/../packages/c.xml"),
        [swlsp_uriutil::filepath::join(&[packages, "c.xml"])]
    );
    assert!(resource_files(current, "packages").is_empty());
    assert!(resource_files(current, "missing.yaml").is_empty());
    assert!(resource_files(current, "").is_empty());
    assert!(resource_files(current, "bad\0path").is_empty());
    assert_eq!(
        resource_files(
            current,
            &swlsp_uriutil::filepath::join(&[packages, "sub/*.yaml"])
        ),
        [swlsp_uriutil::filepath::join(&[packages, "sub/d.yaml"])]
    );
}

fn options(source: &str) -> Vec<ConfigOption> {
    let file = ParsedFile::new(
        "/project/src/DependencyInjection/Configuration.php",
        source.as_bytes().to_vec(),
    );
    roots_in_php(file.path(), &file.syntax_tree().unwrap().root())
        .into_iter()
        .flat_map(|root| root.options.to_vec())
        .collect()
}

fn deprecated(source: &str) -> Vec<(ConfigOption, Deprecation)> {
    options(source)
        .into_iter()
        .filter_map(|option| Some((option.clone(), option.deprecation?)))
        .collect()
}

#[test]
fn deprecated_options_follow_appended_sections_and_leave_closed_nodes() {
    let options = deprecated(
        r"<?php
use Symfony\Component\Config\Definition\Builder\TreeBuilder;
class Configuration {
    public function getConfigTreeBuilder(): TreeBuilder {
        $treeBuilder = new TreeBuilder('shopware');
        $rootNode = $treeBuilder->getRootNode();
        $rootNode->children()
            ->append($this->createCacheSection())
            ->append($this->createTelemetrySection())
        ->end();
        return $treeBuilder;
    }
    private function createCacheSection(): ArrayNodeDefinition {
        $rootNode = (new TreeBuilder('cache'))->getRootNode();
        $rootNode
            ->beforeNormalization()
                ->always()->then(static function ($config) { return $config; })
            ->end()
            ->children()
                ->booleanNode('cache_compression')
                    ->defaultNull()
                    ->setDeprecated('shopware/core', '6.8.0', 'The `cache_compression` option is deprecated. Please use the `compress` option instead.')
                ->end()
                ->booleanNode('compress')->defaultTrue()->end()
                ->booleanNode('debug')->setDeprecated('shopware/core', '6.8.0', 'Use per-pool `compress` instead.')->end()
                ->scalarNode('limit')->setDeprecated('shopware/core', '6.8.0', 'Use `compress` instead.')->end()
                ->arrayNode('invalidation')->children()
                    ->arrayNode('http_cache')
                        ->setDeprecated('shopware/core', '6.8.0', 'The \'%node%\' option has no effect.')
                        ->prototype('scalar')->end()
                    ->end()
                ->end()->end()
                ->scalarNode($dynamic)->setDeprecated('shopware/core', '6.8.0')->end()
                ->append($this->createNested())
            ->end();
        return $rootNode;
    }
    private function createNested() {
        return (new TreeBuilder('nested'))->getRootNode()->children()
            ->scalarNode('deep')->setDeprecated('shopware/core', '6.8.0')->end()
        ->end();
    }
    private function createTelemetrySection(): ArrayNodeDefinition {
        $treeBuilder = new TreeBuilder('telemetry');
        $rootNode = $treeBuilder->getRootNode();
        $rootNode->children()->arrayNode('definitions')->arrayPrototype()->children()
            ->scalarNode('type')->validate()->ifTrue()->thenInvalid('x')->end()->end()
            ->scalarNode('unit')->setDeprecated('shopware/core', '6.8.0')->end();
        return $rootNode;
    }
    private function createUnused() {
        $rootNode = (new TreeBuilder('unused'))->getRootNode();
        $rootNode->children()->scalarNode('a')->setDeprecated('shopware/core', '6.8.0')->end();
    }
}",
    );
    let found: Vec<_> = options
        .iter()
        .map(|(option, deprecation)| (option.path.join("."), deprecation.replacement.as_deref()))
        .collect();
    assert_eq!(
        found,
        [
            (
                "shopware.cache.cache_compression".to_owned(),
                Some("compress")
            ),
            ("shopware.cache.debug".to_owned(), None),
            ("shopware.cache.invalidation.http_cache".to_owned(), None),
            // Another type.
            ("shopware.cache.limit".to_owned(), None),
            ("shopware.cache.nested.deep".to_owned(), None),
            ("shopware.telemetry.definitions.*.unit".to_owned(), None),
        ]
    );
    assert_eq!(options[0].1.package, "shopware/core");
    assert_eq!(options[0].1.version, "6.8.0");
    assert_eq!(
        options[4].1.message,
        "The child node \"deep\" at path \"shopware.cache.nested\" is deprecated."
    );
}

#[test]
fn deprecated_options_follow_the_root_node_passed_to_a_method() {
    let options = deprecated(
        r#"<?php
namespace Symfony\Bundle\FrameworkBundle\DependencyInjection;
use Symfony\Component\Config\Definition\Builder\TreeBuilder;
class Configuration {
    public function getConfigTreeBuilder(): TreeBuilder {
        $treeBuilder = new TreeBuilder('framework');
        $rootNode = $treeBuilder->getRootNode();
        $rootNode->children()->scalarNode('ide')
            ->setDeprecated('symfony/framework-bundle', '8.2', 'Setting the "%path%.%node%" configuration option is deprecated.')
        ->end()->end();
        $this->addProfilerSection($rootNode, true);
        return $treeBuilder;
    }
    private function addProfilerSection(ArrayNodeDefinition $rootNode, bool $enabled): void {
        $rootNode->children()->arrayNode('profiler')->canBeEnabled()->children()
            ->enumNode('collect')->setDeprecated('symfony/framework-bundle', '8.1')->end();
    }
}"#,
    );
    let paths: Vec<_> = options
        .iter()
        .map(|(option, _)| option.path.join("."))
        .collect();
    assert_eq!(paths, ["framework.ide", "framework.profiler.collect"]);
    assert_eq!(
        options[0].1.message,
        "Setting the \"framework.ide\" configuration option is deprecated."
    );
}

const CONFIGURATION: &str = r#"<?php
namespace Acme\DependencyInjection;
use Acme\Strategy;
use Symfony\Component\Config\Definition\Builder\NodeBuilder;
use Symfony\Component\Config\Definition\Builder\TreeBuilder;
class Configuration {
    private const FAST = 'fast';
    public function getConfigTreeBuilder(): TreeBuilder {
        $treeBuilder = new TreeBuilder('acme');
        $treeBuilder->getRootNode()->fixXmlConfig('server')->children()
            ->enumNode('mode')
                ->values(['off', self::FAST, null, 5, Strategy::Slow->value])
                ->defaultValue('off')
                ->info('How it\'s ' . 'done')
                ->isRequired()
            ->end()
            ->enumNode('strategy')->values(Strategy::values())->defaultValue(Strategy::Slow->value)->end()
            ->arrayNode('cache')->canBeEnabled('Turns it on')->children()
                ->booleanNode('debug')->{$this->toggle()}()->end()
            ->end()->end()
            ->arrayNode('limiter')->canBeDisabled()->children()
                ->arrayNode('limits')->useAttributeAsKey('name')->arrayPrototype()->children()
                    ->integerNode('amount')->defaultValue(1_000)->end()
                ->end()->end()->end()
            ->end()->end()
            ->arrayNode('servers')->scalarPrototype()->end()->end()
            ->arrayNode('adapters', 'adapter')->prototype('scalar')->end()->end()
            ->append($this->retry())
        ->end();
        return $treeBuilder;
    }
    private function retry() {
        $root = new NodeBuilder();
        return $root->arrayNode('retry')->{$this->toggle()}()->children()->floatNode('delay')->end()->end();
    }
}
"#;

#[test]
fn options_carry_what_the_tree_says_about_them() {
    let options = options(CONFIGURATION);
    let found: Vec<_> = options
        .iter()
        .map(|option| {
            format!(
                "{}: {} = {}",
                option.path.join("."),
                option.kind.as_str(),
                option.default.as_ref().map_or("", OptionDefault::as_str)
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            "acme: array = ",
            "acme.adapters: array = ",
            "acme.adapters.*: scalar = ",
            "acme.cache: array = ",
            "acme.cache.debug: boolean = ",
            "acme.cache.enabled: boolean = false",
            "acme.limiter: array = ",
            "acme.limiter.enabled: boolean = true",
            "acme.limiter.limits: array = ",
            "acme.limiter.limits.*: array = ",
            "acme.limiter.limits.*.amount: integer = 1000",
            "acme.mode: enum = 'off'",
            "acme.retry: array = ",
            "acme.retry.delay: float = ",
            "acme.retry.enabled: boolean = ",
            "acme.servers: array = ",
            "acme.servers.*: scalar = ",
            "acme.strategy: enum = Strategy::Slow->value",
        ]
    );
    let mode = &options[11];
    assert_eq!(&CONFIGURATION[mode.range], "mode");
    assert_eq!(mode.info, "How it's done");
    assert!(mode.required);
    assert_eq!(options[5].info, "Turns it on");
    assert_eq!(mode.yaml_values(None), ["'off'", "null", "5"]);

    let cache = tempfile::tempdir().unwrap();
    let php = swlsp_php::PhpIndex::open(cache.path(), None).unwrap();
    for (path, source) in [
        ("/project/Configuration.php", CONFIGURATION),
        (
            "/project/Strategy.php",
            "<?php namespace Acme; enum Strategy: string { case Slow = 'slow'; case Yes = 'yes'; }",
        ),
    ] {
        php.index(&ParsedFile::from_source(path, source)).unwrap();
    }
    assert_eq!(
        mode.yaml_values(Some(&php)),
        ["'off'", "fast", "null", "5", "slow"]
    );
    assert_eq!(options[17].yaml_values(Some(&php)), ["slow", "'yes'"]);
}

#[test]
fn options_are_found_by_the_keys_in_a_config_file() {
    let dir = tempfile::tempdir().unwrap();
    let index = Index::new(dir.path(), None).unwrap();
    index
        .index(&ParsedFile::from_source("/project/C.php", CONFIGURATION))
        .unwrap();
    let options = index.options("acme").unwrap();
    for (keys, expected) in [
        ("acme", "acme"),
        (
            "acme.limiter.limits.login.amount",
            "acme.limiter.limits.*.amount",
        ),
        // What belongs in the only map may stand above it.
        ("acme.limiter.login.amount", "acme.limiter.limits.*.amount"),
        ("acme.servers.-", "acme.servers.*"),
        ("acme.server", "acme.servers"),
        ("acme.adapter", "acme.adapters"),
        ("acme.unknown", ""),
        ("acme.cache.unknown", ""),
    ] {
        let path: KeyPath = keys
            .split('.')
            .map(|key| (key != "-").then(|| key.to_owned()))
            .collect();
        let found = options
            .find(&path)
            .map(|found| found.option.path.join("."))
            .unwrap_or_default();
        assert_eq!(found, expected, "{keys}");
    }
    index.close().unwrap();
}

#[test]
fn unknown_keys_are_told_only_where_the_tree_shows_every_option() {
    let dir = tempfile::tempdir().unwrap();
    let index = Index::new(dir.path(), None).unwrap();
    let source = r#"<?php
use Symfony\Component\Config\Definition\Builder\TreeBuilder;
class Configuration {
    public function getConfigTreeBuilder(): TreeBuilder {
        $treeBuilder = new TreeBuilder('acme');
        $root = $treeBuilder->getRootNode();
        $known = $root->children()->arrayNode('captured');
        $known->children()->scalarNode('one')->end();
        $add = function () use ($known) { $known->children()->scalarNode('two')->end(); };
        $root->children()
            ->append($this->section())
            ->arrayNode('extra')->ignoreExtraKeys()->children()->scalarNode('one')->end()->end()->end()
            ->arrayNode('computed')->children()->scalarNode('one')->end()->scalarNode($this->name)->end()->end()->end()
            ->arrayNode('foreign')->children()->scalarNode('one')->end()->append(Other::section())->end()->end()
            ->arrayNode('legacy')
                ->beforeNormalization()->always()->then(static function ($value) {
                    if (\array_key_exists('old', $value)) { unset($value['old']); }
                    return $value;
                })->end()
                ->children()->scalarNode('one')->end()->end()
            ->end()
            ->arrayNode('rewritten')
                ->beforeNormalization()->ifArray()->then(static function ($value) {
                    foreach ($value as $key => $entry) { $value[strtolower($key)] = $entry; }
                    return $value;
                })->end()
                ->children()->scalarNode('one')->end()->end()
            ->end()
            ->arrayNode('named')->useAttributeAsKey('id')->arrayPrototype()
                ->children()->scalarNode('one')->end()->end()
            ->end()->end()
            ->arrayNode('any')->end()
            ->scalarNode('scalar')->end()
        ->end();
        $passed = $root->children()->arrayNode('passed');
        $passed->children()->scalarNode('one')->end();
        (new Extender())->extend($passed);
        return $treeBuilder;
    }
    private function section() {
        $node = (new TreeBuilder('section'))->getRootNode();
        $node->children()->scalarNode('one')->end()->end();
        return $node;
    }
}
"#;
    index
        .index(&ParsedFile::from_source("/project/C.php", source))
        .unwrap();
    let options = index.options("acme").unwrap();
    let choices = |keys: &str| {
        let mut keys: Vec<&str> = keys.split('.').collect();
        let key = keys.pop().unwrap();
        let parent: KeyPath = keys.iter().map(|key| Some((*key).to_owned())).collect();
        options.choices_instead_of(&parent, key)
    };
    assert!(choices("acme.sectoin").unwrap().contains(&"section"));
    assert_eq!(choices("acme.section.two"), Some(vec!["one"]));
    assert_eq!(choices("acme.captured.three"), Some(vec!["one", "two"]));
    assert_eq!(choices("acme.legacy.two"), Some(vec!["one"]));
    assert_eq!(choices("acme.named.entry.two"), Some(vec!["one"]));
    for accepted in [
        "acme.section",
        "acme.section.one",
        "acme.extra.two",
        "acme.computed.two",
        "acme.foreign.two",
        "acme.passed.two",
        "acme.legacy.old",
        "acme.rewritten.two",
        "acme.named.entry",
        "acme.named.entry.id",
        "acme.any.two",
        "acme.scalar.two",
        "acme.missing.two",
    ] {
        assert_eq!(choices(accepted), None, "{accepted}");
    }
    index.close().unwrap();
}

#[test]
fn cursor_finds_the_place_of_what_is_typed() {
    let key = |path: &str, siblings: &[&str]| Some((path.to_owned(), siblings.join(","), "key"));
    let item = |path: &str| Some((path.to_owned(), String::new(), "item"));
    let value = |path: &str| Some((path.to_owned(), String::new(), "value"));
    for (source, expected) in [
        ("|", key("", &[])),
        ("a: 1\n|", key("", &["a"])),
        ("when@prod:\n    a:\n        |", key("a", &[])),
        ("a:\n    b: 1\n    c|\n    d: 2\n", key("a", &["b", "d"])),
        ("a:\n    b: 1\n\n    |\nc: 1\n", key("a", &["b"])),
        ("a:\r\n    b|\r\n    d: 2\r\n", key("a", &["d"])),
        ("a: { b: 1, c| }", key("a", &["b"])),
        ("a: { b: 1, c|: 2 }", key("a", &["b"])),
        ("a:\n    'b|'\n", key("a", &[])),
        ("a:\n    - |", item("a.-")),
        ("a: [b, |]", item("a.-")),
        ("a:\n    - b: 1\n      |", key("a.-", &["b"])),
        ("a:\n    b: |\n    c: 1\n", value("a.b")),
        ("a:\n    b: tr|ue\n", value("a.b")),
        ("a:\n    b: \"x|\"\n", value("a.b")),
        ("a: { b: | }", value("a.b")),
        ("a:\n    # b|", None),
        ("a:\n    b: |-\n", value("a.b")),
        ("a:\n    b: some te|xt\n", None),
    ] {
        let offset = source.find('|').unwrap();
        let source = source.replacen('|', "", 1);
        let found = cursor_at("/project/config/acme.yaml", &source, offset).map(|cursor| {
            let path: Vec<String> = cursor
                .path
                .iter()
                .map(|key| key.clone().unwrap_or_else(|| "-".to_owned()))
                .collect();
            let (siblings, position) = match cursor.position {
                Position::Value => (String::new(), "value"),
                Position::Key { item: true, .. } => (String::new(), "item"),
                Position::Key { siblings, .. } => (siblings.join(","), "key"),
                Position::Entry { siblings } => (siblings.join(","), "entry"),
                Position::Root => (String::new(), "root"),
            };
            (path.join("."), siblings, position)
        });
        assert_eq!(found, expected, "{source:?} at {offset}");
    }
}

const BUNDLE: &str = r#"<?php
namespace Acme\Map;
use Symfony\Component\Config\Definition\Configurator\DefinitionConfigurator;
use Symfony\Component\DependencyInjection\Loader\Configurator\ContainerConfigurator;
use Symfony\Component\HttpKernel\Bundle\AbstractBundle;
final class UXMapBundle extends AbstractBundle {
    public function configure(DefinitionConfigurator $definition): void {
        $definition->import('../config/definition.php');
        $root = $definition->rootNode();
        $root->children()
            ->scalarNode('renderer')->defaultNull()->end()
            ->append($this->cache())
        ->end();
    }
    private function cache() {
        $node = new ArrayNodeDefinition('cache');
        $node->children()->integerNode('ttl')->end();
        return $node;
    }
    public function loadExtension(array $config, ContainerConfigurator $container, $builder): void {
        $container->import('../config/services.php');
        $container->services()->scalarNode('no_option');
    }
}
"#;
const DEFINITION: &str = r#"<?php
namespace Symfony\Component\Config\Definition\Configurator;
return static function (DefinitionConfigurator $configurator): void {
    $list = static fn (string $name) => (new ArrayNodeDefinition('patterns'))->scalarPrototype()->end();
    $session = (new ArrayNodeDefinition('session'))->info('Where it is kept')
        ->children()->stringNode('store')->setDeprecated('acme/map', '2.0')->end()->end();
    $add = function (ArrayNodeDefinition $node) { $node->children()->booleanNode('added')->end(); };
    $add($configurator->rootNode());
    $configurator->rootNode()->children()
        ->append($list('patterns'))
        ->append($session)
        ->append(new ScalarNodeDefinition('direct'))
        ->arrayNode('aliases')->{$new ? 'stringPrototype' : 'scalarPrototype'}()->end()->end()
        ->arrayNode('tools')
            ->beforeNormalization()->ifArray()->then(static function (array $v): array {
                $services = $v['services'] ?? $v;
                return ['services' => $services];
            })->end()
            ->children()->arrayNode('services')->end()->end()
        ->end()
        ->arrayNode('normalized')
            ->beforeNormalization()->ifArray()->then($normalizer)->end()
            ->children()->scalarNode('one')->end()->end()
        ->end()
    ->end();
};
"#;

fn bundle_index(dir: &tempfile::TempDir, files: &[(&str, &str)]) -> Index {
    let index = Index::new(dir.path(), None).unwrap();
    for (path, source) in files {
        index
            .index(&ParsedFile::from_source(*path, *source))
            .unwrap();
    }
    index
}

#[test]
fn bundles_declare_options_in_configure_and_in_the_files_it_imports() {
    let dir = tempfile::tempdir().unwrap();
    let index = bundle_index(
        &dir,
        &[
            ("/vendor/acme/src/UXMapBundle.php", BUNDLE),
            ("/vendor/acme/config/definition.php", DEFINITION),
        ],
    );
    assert_eq!(index.names().unwrap(), ["ux_map"]);
    let root = &index.roots("ux_map").unwrap()[0];
    assert_eq!(root.class, "Acme\\Map\\UXMapBundle");
    assert_eq!(&BUNDLE[root.range], "configure");

    let options = index.options("ux_map").unwrap();
    let found = |keys: &str| {
        let path: KeyPath = keys.split('.').map(|key| Some(key.to_owned())).collect();
        options.find(&path).map(|found| {
            (
                found.option.kind.as_str().to_owned(),
                found.file().rsplit('/').next().unwrap().to_owned(),
            )
        })
    };
    let bundle = |kind: &str| Some((kind.to_owned(), "UXMapBundle.php".to_owned()));
    let imported = |kind: &str| Some((kind.to_owned(), "definition.php".to_owned()));
    assert_eq!(found("ux_map.renderer"), bundle("scalar"));
    assert_eq!(found("ux_map.cache.ttl"), bundle("integer"));
    assert_eq!(found("ux_map.patterns.x"), imported("scalar"));
    assert_eq!(found("ux_map.session.store"), imported("string"));
    assert_eq!(found("ux_map.direct"), imported("scalar"));
    assert_eq!(found("ux_map.added"), imported("boolean"));
    assert_eq!(found("ux_map.aliases.any"), imported("mixed"));
    assert_eq!(found("ux_map.no_option"), None);
    assert_eq!(
        options.deprecated()[0]
            .deprecation
            .as_ref()
            .unwrap()
            .message,
        "The child node \"store\" at path \"ux_map.session\" is deprecated."
    );

    let root = [Some("ux_map".to_owned())];
    let choices = options.choices_instead_of(&root, "rendrer").unwrap();
    assert!(choices.contains(&"renderer") && choices.contains(&"session"));
    for open in ["tools", "normalized"] {
        let path = [Some("ux_map".to_owned()), Some(open.to_owned())];
        assert_eq!(options.choices_instead_of(&path, "other"), None, "{open}");
    }
    index.close().unwrap();
}

#[test]
fn unread_definition_files_leave_the_root_open() {
    for (import, known) in [
        ("'../config/definition.php'", true),
        ("__DIR__.'/../config/definition.php'", true),
        ("\\dirname(__DIR__).'/config/definition.php'", true),
        ("'../config/*.php'", true),
        ("'../config/other.php'", false),
        ("$this->file", false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let source = BUNDLE.replace("'../config/definition.php'", import);
        let index = bundle_index(
            &dir,
            &[
                ("/vendor/acme/src/UXMapBundle.php", source.as_str()),
                ("/vendor/acme/config/definition.php", DEFINITION),
            ],
        );
        let options = index.options("ux_map").unwrap();
        let root = [Some("ux_map".to_owned())];
        assert_eq!(
            options.choices_instead_of(&root, "other").is_some(),
            known,
            "{import}"
        );
        index.close().unwrap();
    }
}

#[test]
fn bundle_roots_are_named_like_symfony_names_them() {
    for (class, body, expected) in [
        ("AcmeFooBundle extends AbstractBundle", "", Some("acme_foo")),
        (
            "DHAuditorBundle extends AbstractBundle",
            "",
            Some("dh_auditor"),
        ),
        (
            "AcmeCookies extends AbstractBundle",
            "",
            Some("acme_cookies"),
        ),
        ("AcmeExtension extends AbstractExtension", "", Some("acme")),
        (
            "AcmeBundle extends AbstractBundle",
            "protected string $extensionAlias = 'other';",
            Some("other"),
        ),
        (
            "AcmeBundle extends AbstractBundle",
            "private const ALIAS = 'other'; protected string $extensionAlias = self::ALIAS;",
            Some("other"),
        ),
        (
            "AcmeExtension extends AbstractExtension",
            "public function getAlias(): string { return 'other'; }",
            Some("other"),
        ),
        (
            "AcmeBundle extends AbstractBundle",
            "public function getContainerExtension() { return new AcmeExtension(); }",
            None,
        ),
        ("AcmeDefinition", "", None),
    ] {
        let source = format!(
            "<?php use Symfony\\Component\\Config\\Definition\\Configurator\\DefinitionConfigurator;
            class {class} {{ {body} public function configure(DefinitionConfigurator $d): void {{}} }}"
        );
        let file = ParsedFile::from_source("/project/A.php", source.as_str());
        let roots = roots_in_php("/project/A.php", &file.syntax_tree().unwrap().root());
        let name = roots.first().map(|root| root.name.as_str());
        assert_eq!(name, expected, "{class} {body}");
    }
}

#[test]
fn php_cursor_finds_the_place_of_what_is_typed() {
    let found = |path: &str, siblings: &str, position: &'static str| {
        Some((path.to_owned(), siblings.to_owned(), position))
    };
    for (source, expected) in [
        ("return [|];", found("", "", "entry")),
        ("return ['|'];", found("", "", "entry")),
        ("return ['a' => ['b' => 1, '|']];", found("a", "b", "entry")),
        // Nothing closes the quote, and the comma is missing.
        (
            "return ['a' => [\n'|\n'b' => 1]];",
            found("a", "b", "entry"),
        ),
        (
            "return ['a' => ['c|' => 2, 'b' => 1]];",
            found("a", "b", "key"),
        ),
        (
            "return ['when@prod' => ['a' => [c|]]];",
            found("a", "", "entry"),
        ),
        ("return ['a' => ['b' => |]];", found("a.b", "", "value")),
        (
            "return ['a' => ['b' => 'x|', 'c' => 1]];",
            found("a.b", "", "value"),
        ),
        (
            "return ['a' => [['b' => tr|ue]]];",
            found("a.-.b", "", "value"),
        ),
        (
            "return App::config(['a' => ['|']]);",
            found("a", "", "entry"),
        ),
        (
            "return static function (ContainerConfigurator $c): void { $c->extension('a', ['b' => ['|']]); };",
            found("a.b", "", "entry"),
        ),
        (
            "$b->prependExtensionConfig('|', []);",
            found("", "", "root"),
        ),
        ("return ['a' => [$|]];", None),
        ("return ['a' => [Foo::|]];", None),
        ("return ['a' => [foo(|)]];", None),
        ("return ['a' => [NAME => ['|']]];", None),
        ("$x = ['a' => ['|']];", None),
        ("class A { function b() { return ['a' => ['|']]; } }", None),
    ] {
        let source = format!("<?php {source}");
        let offset = source.find('|').unwrap();
        let source = source.replacen('|', "", 1);
        let cursor = cursor_at("/project/config/acme.php", &source, offset).map(|cursor| {
            let path: Vec<String> = cursor
                .path
                .iter()
                .map(|key| key.clone().unwrap_or_else(|| "-".to_owned()))
                .collect();
            let (siblings, position) = match cursor.position {
                Position::Value => (String::new(), "value"),
                Position::Root => (String::new(), "root"),
                Position::Key { siblings, .. } => (siblings.join(","), "key"),
                Position::Entry { siblings } => (siblings.join(","), "entry"),
            };
            (path.join("."), siblings, position)
        });
        assert_eq!(cursor, expected, "{source}");
    }
    // Outside of a config directory, `return []` can be anything.
    let source = "<?php return ['a' => ['']];";
    let offset = source.rfind("''").unwrap() + 1;
    assert_eq!(cursor_at("/project/src/a.php", source, offset), None);
}

#[test]
fn values_are_written_as_php_literals() {
    for (yaml, expected) in [
        ("true", "true"),
        ("null", "null"),
        ("1000", "1000"),
        ("fast", "'fast'"),
        ("'off'", "'off'"),
        ("'it''s'", r"'it\'s'"),
        ("/a/b", "'/a/b'"),
    ] {
        assert_eq!(php_literal(yaml), expected);
    }
}
