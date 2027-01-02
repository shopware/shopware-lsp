use std::sync::Arc;

use swlsp_lsp::CompletionProvider;

use super::*;
use crate::completion::SymfonyConfigCompletionProvider;

fn config_index(cache: &tempfile::TempDir) -> Arc<swlsp_symfonyconfig::Index> {
    Arc::new(swlsp_symfonyconfig::Index::new(cache.path(), None).unwrap())
}

#[test]
fn symfony_config_completion_for_root_and_conditional_php_arrays() {
    let cache = tempdir();
    let index = config_index(&cache);
    index_file(
        index.as_ref(),
        "/project/src/DependencyInjection/Configuration.php",
        r"<?php
namespace App\DependencyInjection;
use Symfony\Component\Config\Definition\Builder\TreeBuilder;
final class Configuration {
    public function getConfigTreeBuilder(): TreeBuilder {
        return new TreeBuilder('app_root');
    }
}
",
    );
    let provider = SymfonyConfigCompletionProvider::new(index, None);
    for (uri, source) in [
        (
            "file:///project/config/packages/app.php",
            "<?php return ['app_' => []];",
        ),
        (
            "file:///project/config/packages/app.php",
            "<?php return ['when@prod' => ['app_' => []]];",
        ),
        ("file:///project/config/packages/app.yaml", "app_: {}\n"),
        (
            "file:///project/config/packages/app.yaml",
            "when@prod:\n  app_: {}\n",
        ),
    ] {
        let document = document(uri, source);
        let offset = source.rfind("app_").unwrap() + 2;
        let items = provider.get_completions(&ctx(), &request(&document, offset));
        require_completion(&items, "app_root");
    }
}

#[test]
fn symfony_config_completion_rejects_nested_ordinary_arrays() {
    let cache = tempdir();
    let index = config_index(&cache);
    for (uri, source) in [
        (
            "file:///project/config/packages/app.php",
            "<?php return ['data' => ['app_' => []]];",
        ),
        (
            "file:///project/config/packages/app.yaml",
            "data:\n  app_: {}\n",
        ),
    ] {
        let document = document(uri, source);
        let offset = source.rfind("app_").unwrap() + 2;
        assert!(
            SymfonyConfigCompletionProvider::new(index.clone(), None)
                .get_completions(&ctx(), &request(&document, offset))
                .is_empty()
        );
    }
}

const CONFIGURATION: &str = r"<?php
use Symfony\Component\Config\Definition\Builder\TreeBuilder;
class Configuration {
    public function getConfigTreeBuilder(): TreeBuilder {
        $treeBuilder = new TreeBuilder('shopware');
        $treeBuilder->getRootNode()->children()
            ->arrayNode('cache')->children()
                ->booleanNode('compress')->defaultTrue()->info('Smaller entries')->end()
                ->booleanNode('cache_compression')->setDeprecated('shopware/core', '6.8.0', 'Use `compress` instead.')->end()
                ->enumNode('method')->values(['gzip', 'zstd'])->defaultValue('gzip')->end()
                ->scalarNode('prefix')->defaultValue('sw')->end()
                ->arrayNode('pools')->arrayPrototype()->children()->scalarNode('name')->end()->end()->end()->end()
            ->end()->end()
        ->end();
        return $treeBuilder;
    }
}";

/// Label and inserted text of what completes at the `|`.
fn complete(source: &str) -> Vec<(String, String)> {
    let cache = tempdir();
    let index = config_index(&cache);
    index_file(index.as_ref(), "/vendor/Configuration.php", CONFIGURATION);
    let offset = source.find('|').unwrap();
    let document = document(
        "file:///project/config/packages/shopware.yaml",
        &source.replacen('|', "", 1),
    );
    SymfonyConfigCompletionProvider::new(index, None)
        .get_completions(&ctx(), &request(&document, offset))
        .iter()
        .map(|item| (item.label.clone(), text_edit(item).new_text))
        .collect()
}

fn inserted(source: &str) -> Vec<String> {
    complete(source).into_iter().map(|(_, text)| text).collect()
}

#[test]
fn yaml_options_complete_without_the_ones_already_set() {
    assert_eq!(
        inserted("shopware:\n    cache:\n        compress: true\n        |\n"),
        ["cache_compression: ", "method: ", "pools:", "prefix: "]
    );
    assert_eq!(
        inserted("when@prod:\n    shopware: { cache: { met|: gzip } }\n"),
        ["cache_compression", "compress", "method", "pools", "prefix"]
    );
    assert_eq!(
        inserted("shopware:\n    cache:\n        pools:\n            - |"),
        ["name: "]
    );
    assert_eq!(
        inserted("|"),
        ["imports:", "parameters:", "services:", "shopware:"]
    );
    assert!(inserted("other:\n    |").is_empty());
}

#[test]
fn yaml_option_values_complete() {
    let value = |line: &str| inserted(&format!("shopware:\n    cache:\n        {line}\n"));
    assert_eq!(value("compress: |"), ["false", "true"]);
    assert_eq!(value("method: |"), ["gzip", "zstd"]);
    assert_eq!(value("prefix: |"), ["sw"]);
    assert!(value("pools: |").is_empty());
}

#[test]
fn yaml_option_items_describe_the_option() {
    let cache = tempdir();
    let index = config_index(&cache);
    index_file(index.as_ref(), "/vendor/Configuration.php", CONFIGURATION);
    let source = "shopware:\n    cache:\n        'c'\n";
    let document = document("file:///project/config/packages/shopware.yaml", source);
    let items = SymfonyConfigCompletionProvider::new(index, None)
        .get_completions(&ctx(), &request(&document, source.find("c'").unwrap() + 1));
    let compress = require_completion(&items, "compress");
    assert_eq!(compress.detail, "boolean · default true");
    assert_eq!(
        compress.documentation.as_ref().unwrap().value,
        "Smaller entries\n\n- Default: `true`"
    );
    // The edit replaces the quotes, so the filter has to start with one.
    assert_eq!(compress.filter_text, "'compress");
    let edit = text_edit(compress);
    assert_eq!(
        (edit.range.start.character, edit.range.end.character),
        (8, 11)
    );
    let deprecated = require_completion(&items, "cache_compression");
    assert!(deprecated.deprecated);
    assert!(deprecated.sort_text > compress.sort_text);
}

#[test]
fn symfony_config_completion_offers_options_and_values_in_php() {
    const SOURCE: &str = r"<?php
use Symfony\Component\Config\Definition\Builder\TreeBuilder;
class Configuration {
    public function getConfigTreeBuilder(): TreeBuilder {
        $treeBuilder = new TreeBuilder('acme');
        $treeBuilder->getRootNode()->children()
            ->arrayNode('cache')->children()->booleanNode('debug')->end()->end()->end()
            ->enumNode('mode')->values(['fast', 'off', 5])->defaultValue('off')->end()
            ->arrayNode('levels')->enumPrototype()->values(['low', 'high'])->end()->end()
        ->end();
        return $treeBuilder;
    }
}";
    let cache = tempdir();
    let index = config_index(&cache);
    index_file(index.as_ref(), "/project/src/Configuration.php", SOURCE);
    let provider = SymfonyConfigCompletionProvider::new(index, None);
    let completed = |path: &str, source: &str| {
        let offset = source.find('|').unwrap();
        let source = source.replacen('|', "", 1);
        let document = document(&format!("file:///project/{path}"), &source);
        let items = provider.get_completions(&ctx(), &request(&document, offset));
        items
            .into_iter()
            .map(|item| item.text_edit.unwrap().new_text)
            .collect::<Vec<_>>()
    };
    let config = "config/packages/acme.php";
    for (path, source, expected) in [
        (
            config,
            "<?php return App::config(['acme' => ['|', 'mode' => 5]]);",
            vec!["'cache' => ", "'levels' => "],
        ),
        (
            config,
            "<?php return App::config(['acme' => ['cache' => ['|' => 1]]]);",
            vec!["'debug'"],
        ),
        (
            config,
            "<?php return App::config(['acme' => ['mode' => '|']]);",
            vec!["'fast'", "'off'", "5"],
        ),
        (
            config,
            "<?php return ['acme' => ['cache' => ['debug' => |]]];",
            vec!["false", "true"],
        ),
        (
            config,
            "<?php return ['acme' => ['levels' => ['low', '|']]];",
            vec!["'high'", "'low'"],
        ),
        (
            "src/AcmeBundle.php",
            "<?php $container->prependExtensionConfig('|', []);",
            vec!["'acme'"],
        ),
        (
            "src/AcmeBundle.php",
            "<?php $container->prependExtensionConfig('acme', ['mode' => 1, '|']);",
            vec!["'cache' => ", "'levels' => "],
        ),
        ("src/Other.php", "<?php return ['acme' => ['|']];", vec![]),
    ] {
        assert_eq!(completed(path, source), expected, "{source}");
    }
}
