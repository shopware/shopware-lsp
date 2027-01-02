use std::sync::Arc;

use swlsp_ide::inspections::analyzer_inspection;
use swlsp_ide::inspections::test_support::{check_diagnostics, check_fix};
use swlsp_lsp::Inspection;
use swlsp_lsp_protocol::{DiagnosticSeverity, DiagnosticTag};
use swlsp_shopware::{ResolvedVersion, SupportedVersions, VersionSource};
use swlsp_store::{Indexer, ParsedFile};

use crate::diagnostics::ConfigOptionAnalyzer;

const URI: &str = "file:///project/config/packages/shopware.yaml";
const CONFIGURATION: &str = r#"<?php
use Symfony\Component\Config\Definition\Builder\TreeBuilder;
class Configuration {
    public function getConfigTreeBuilder(): TreeBuilder {
        $treeBuilder = new TreeBuilder('shopware');
        $treeBuilder->getRootNode()->children()
            ->arrayNode('cache')->children()
                ->booleanNode('cache_compression')
                    ->setDeprecated('shopware/core', '6.8.0', 'The `cache_compression` option is deprecated. Please use the `compress` option instead.')
                ->end()
                ->booleanNode('compress')->end()
            ->end()->end()
            ->arrayNode('reverse_proxy')->children()
                ->arrayNode('hosts')->end()
                ->arrayNode('purge_all')
                    ->setDeprecated('shopware/core', '6.8.0', 'The "%node%" option has no effect anymore.')
                    ->children()
                        ->scalarNode('ban_method')->setDeprecated('shopware/core', '6.8.0')->end()
                    ->end()
                ->end()
            ->end()->end()
            ->arrayNode('metrics')->arrayPrototype()->children()
                ->scalarNode('unit')->setDeprecated('acme/metrics', '2.1', 'No longer used.')->end()
            ->end()->end()->end()
        ->end();
        return $treeBuilder;
    }
}"#;

fn with_inspection(versions: SupportedVersions, test: impl FnOnce(&dyn Inspection)) {
    let cache = tempfile::tempdir().unwrap();
    let index = Arc::new(swlsp_symfonyconfig::Index::new(cache.path(), None).unwrap());
    index
        .index(&ParsedFile::from_source(
            "/project/vendor/shopware/core/Configuration.php",
            CONFIGURATION,
        ))
        .unwrap();
    let inspection = analyzer_inspection(ConfigOptionAnalyzer::new(index.clone(), versions));
    test(inspection.as_ref());
    index.close().unwrap();
}

#[test]
fn renames_an_option_to_the_one_beside_it() {
    with_inspection(SupportedVersions::default(), |inspection| {
        const BEFORE: &str = "shopware:
    cache:
        {|symfony.config.deprecated:cache_compression|}: true # keep
";
        let (doc, problems) = check_diagnostics(inspection, URI, BEFORE);
        assert_eq!(
            problems[0].message,
            "The `cache_compression` option is deprecated. Please use the `compress` option instead."
        );
        assert_eq!(problems[0].severity, Some(DiagnosticSeverity::WARNING));
        assert_eq!(problems[0].tags, [DiagnosticTag::DEPRECATED]);
        let after = doc.source().replace("cache_compression", "compress");
        let fix = check_fix(
            inspection,
            URI,
            BEFORE,
            swlsp_ide::inspections::REWRITE_NODE_FIX_ID,
            &after,
        );
        assert_eq!(fix.title, "Replace with 'compress'");
        check_diagnostics(inspection, URI, &after);

        let (_, problems) = check_diagnostics(
            inspection,
            URI,
            "shopware:
    cache:
        {|symfony.config.deprecated:cache_compression|}: true
        compress: true
",
        );
        assert!(problems[0].fixes.is_empty(), "already there");
    });
}

#[test]
fn removes_an_option_without_effect_with_all_below_it() {
    with_inspection(SupportedVersions::default(), |inspection| {
        const BEFORE: &str = "when@prod:
    shopware:
        reverse_proxy:
            {|symfony.config.deprecated:purge_all|}:
                ban_method: 'BAN' # old
            # All proxies
            hosts: ['http://varnish']
";
        let fix = check_fix(
            inspection,
            URI,
            BEFORE,
            swlsp_ide::inspections::EDIT_FIX_ID,
            "when@prod:
    shopware:
        reverse_proxy:
            # All proxies
            hosts: ['http://varnish']
",
        );
        assert_eq!(fix.title, "Remove 'purge_all'");
        let (_, problems) = check_diagnostics(
            inspection,
            URI,
            "shopware: { reverse-proxy: { {|symfony.config.deprecated:purge-all|}: { ban_method: BAN }, hosts: [] } }
",
        );
        assert!(problems[0].fixes.is_empty(), "shares its line");
    });
}

#[test]
fn matches_map_entries_and_ignores_other_keys_and_files() {
    with_inspection(SupportedVersions::default(), |inspection| {
        let (_, problems) = check_diagnostics(
            inspection,
            URI,
            "parameters:
    shopware: { cache: { cache_compression: true } }
other:
    cache: { cache_compression: true }
shopware:
    {|symfony.config.unknown:cache_compression|}: true
    metrics:
        requests: { {|symfony.config.deprecated:unit|}: ms }
        errors:
            '{|symfony.config.deprecated:unit|}': 1
        unit: { {|symfony.config.unknown:type|}: counter }
",
        );
        assert!(
            problems
                .iter()
                .any(|problem| problem.message == "Since acme/metrics 2.1: No longer used.")
        );
        check_diagnostics(
            inspection,
            "file:///project/docs/shopware.yaml",
            "shopware: { cache: { cache_compression: true } }",
        );
    });
}

#[test]
fn an_unknown_option_offers_the_similar_one_that_is_not_set() {
    with_inspection(SupportedVersions::default(), |inspection| {
        const BEFORE: &str = "when@prod:
    shopware:
        reverse_proxy: {}
        cache:
            '{|symfony.config.unknown:comprss|}': true
";
        let (doc, problems) = check_diagnostics(inspection, URI, BEFORE);
        assert_eq!(
            problems[0].message,
            "Unknown option \"comprss\" under \"shopware.cache\""
        );
        assert_eq!(problems[0].severity, Some(DiagnosticSeverity::WARNING));
        check_fix(
            inspection,
            URI,
            BEFORE,
            swlsp_ide::inspections::SUGGESTION_FIX_ID,
            &doc.source().replace("comprss", "compress"),
        );
        let (_, problems) = check_diagnostics(
            inspection,
            URI,
            "shopware:
    cache: { compress: true, {|symfony.config.unknown:comprss|}: true }
",
        );
        assert!(
            problems[0]
                .fixes
                .iter()
                .all(|fix| !format!("{fix:?}").contains("\"compress\""))
        );
    });
}

#[test]
fn accepts_merge_keys_and_names_of_routes() {
    with_inspection(SupportedVersions::default(), |inspection| {
        check_diagnostics(
            inspection,
            URI,
            "shopware:
    cache: { <<: { compress: true } }
",
        );
        check_diagnostics(
            inspection,
            "file:///project/config/routes/shopware.yaml",
            "shopware: { resource: ., type: attribute }",
        );
    });
}

#[test]
fn an_extension_for_older_versions_gets_a_hint_without_a_fix() {
    let project = tempfile::tempdir().unwrap();
    let plugin = project.path().join("custom/plugins/Demo");
    std::fs::create_dir_all(&plugin).unwrap();
    std::fs::write(
        plugin.join("composer.json"),
        r#"{"type":"shopware-platform-plugin","require":{"shopware/core":"~6.6.0 || ~6.7.0"}}"#,
    )
    .unwrap();
    let mut installed = ResolvedVersion {
        known: true,
        source: VersionSource::default(),
        ..ResolvedVersion::default()
    };
    installed.version.major = 6;
    installed.version.minor = 7;
    with_inspection(
        SupportedVersions::discover(project.path(), installed),
        |inspection| {
            let uri = swlsp_uriutil::file_uri(
                plugin
                    .join("src/Resources/config/packages/shopware.yaml")
                    .to_str()
                    .unwrap(),
            );
            let (_, problems) = check_diagnostics(
                inspection,
                &uri,
                "shopware:
    cache:
        {|symfony.config.deprecated:cache_compression|}: true
",
            );
            assert_eq!(problems[0].severity, Some(DiagnosticSeverity::HINT));
            assert!(problems[0].fixes.is_empty());
        },
    );
}

#[test]
fn checks_the_options_in_php_configuration() {
    with_inspection(SupportedVersions::default(), |inspection| {
        for (uri, source, unknown) in [
            (
                "file:///project/config/packages/shopware.php",
                "<?php return ['shopware' => ['cache' => ['{|symfony.config.deprecated:cache_compression|}' => true, {|X:compres|} => 1], ...$more]];",
                true,
            ),
            (
                "file:///project/config/packages/shopware.php",
                "<?php return App::config(['when@prod' => ['shopware' => ['{|symfony.config.unknown:cahce|}' => [], NAME => 1, 'cache' => $cache]]]);",
                false,
            ),
            (
                "file:///project/src/AcmeBundle.php",
                "<?php class A { function p($c) { $c->prependExtensionConfig('shopware', ['{|symfony.config.unknown:cahce|}' => []]); } }",
                false,
            ),
            (
                "file:///project/src/services.php",
                "<?php use X\\ContainerConfigurator; return static function (ContainerConfigurator $c) { $c->extension('shopware', ['metrics' => [['{|symfony.config.deprecated:unit|}' => 1]]]); };",
                false,
            ),
            // Not the configuration of a bundle.
            (
                "file:///project/src/other.php",
                "<?php return ['shopware' => ['cahce' => []]];",
                false,
            ),
            (
                "file:///project/config/routes.php",
                "<?php return ['shopware' => ['path' => '/']];",
                false,
            ),
        ] {
            let source = if unknown {
                source.replace("{|X:compres|}", "'{|symfony.config.unknown:compres|}'")
            } else {
                source.to_owned()
            };
            check_diagnostics(inspection, uri, &source);
        }
    });
}

#[test]
fn fixes_the_options_in_php_configuration() {
    const PHP: &str = "file:///project/config/packages/shopware.php";
    with_inspection(SupportedVersions::default(), |inspection| {
        let before = "<?php
return App::config([
    'shopware' => [
        'cache' => ['{|symfony.config.deprecated:cache_compression|}' => true],
    ],
]);
";
        let (doc, _) = check_diagnostics(inspection, PHP, before);
        check_fix(
            inspection,
            PHP,
            before,
            swlsp_ide::inspections::REWRITE_NODE_FIX_ID,
            &doc.source().replace("cache_compression", "compress"),
        );
        check_fix(
            inspection,
            PHP,
            "<?php
return App::config([
    'shopware' => [
        'reverse_proxy' => [
            '{|symfony.config.deprecated:purge_all|}' => [
                'ban_method' => 'BAN',
            ], // old
            // All proxies
            'hosts' => [],
        ],
    ],
]);
",
            swlsp_ide::inspections::EDIT_FIX_ID,
            "<?php
return App::config([
    'shopware' => [
        'reverse_proxy' => [
            // All proxies
            'hosts' => [],
        ],
    ],
]);
",
        );
    });
}
