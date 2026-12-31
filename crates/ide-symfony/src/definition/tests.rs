use super::*;
use crate::definition::php_common::test_support::*;
use std::path::Path;
use std::sync::Arc;
use swlsp_indexer::Indexer;
use swlsp_uriutil::file_uri;

fn cache(dir: &Path) -> std::path::PathBuf {
    dir.join("cache")
}

fn index_file(indexer: &dyn Indexer, path: &str, source: &str) {
    index(indexer, path, source);
}

// -- translation --------------------------------------------------------------

fn translation_index(root: &Path) -> Arc<swlsp_translation::Index> {
    let index = Arc::new(swlsp_translation::Index::new(cache(root), None).unwrap());
    index_file(
        &*index,
        "/project/translations/admin.en.yaml",
        "admin.dashboard: Dashboard\n",
    );
    index
}

/// A translation request with an explicit node at position 0:0.
fn node_request(
    document: &Arc<swlsp_lsp::TextDocument>,
    offset: usize,
) -> swlsp_lsp::DefinitionRequest {
    let mut request = request_at(document, offset);
    request.params.position = Default::default();
    request
}

// -- symfony config -----------------------------------------------------------

fn symfony_config_index(root: &Path) -> Arc<swlsp_symfonyconfig::Index> {
    Arc::new(swlsp_symfonyconfig::Index::new(cache(root), None).unwrap())
}

#[test]
fn translation_definition_resolves_twig_key_and_domain() {
    let root = tempfile::tempdir().unwrap();
    let provider = TranslationDefinitionProvider::new(Some(translation_index(root.path())), None);
    let source = "{{ 'admin.dashboard'|trans({}, 'admin') }}";
    let document = document("file:///project/template.twig", source);
    let locations = definitions(
        &provider,
        &node_request(&document, index_of(source, "admin.dashboard") + 2),
    );
    assert_eq!(locations.len(), 1);
    assert_eq!(
        locations[0].uri,
        file_uri("/project/translations/admin.en.yaml")
    );
    assert_eq!(locations[0].range.start.line, 0);

    let locations = definitions(
        &provider,
        &node_request(&document, last_index_of(source, "admin") + 2),
    );
    assert_eq!(locations.len(), 1);
    assert_eq!(
        locations[0].uri,
        file_uri("/project/translations/admin.en.yaml")
    );
}

#[test]
fn phpdoc_translation_assistant_tag_definition() {
    let root = tempfile::tempdir().unwrap();
    let php = php_index(&root.path().join("php"));
    index(
        &php,
        "/project/TranslationAssistant.php",
        "<?php
/**
 * @param string $key #TranslationKey
 * @param string $domain #TranslationDomain
 */
function resolve_translation(string $key, string $domain): void {}

/** @param string $domain #TranslationDomain */
function resolve_domain(string $domain): void {}
",
    );
    let provider =
        TranslationDefinitionProvider::new(Some(translation_index(root.path())), Some(php));
    for (name, source, needle) in [
        (
            "key with named sibling domain",
            "<?php resolve_translation(\n    domain: 'admin',\n    key: 'admin.dashboard',\n);",
            "admin.dashboard",
        ),
        ("domain", "<?php resolve_domain('admin');", "admin"),
    ] {
        let document = document("file:///project/Usage.php", source);
        let locations = definitions(
            &provider,
            &node_request(&document, last_index_of(source, needle) + 2),
        );
        assert_eq!(locations.len(), 1, "{name}");
        assert_eq!(
            locations[0].uri,
            file_uri("/project/translations/admin.en.yaml")
        );
    }
}

#[test]
fn symfony_config_definition_navigates_to_tree_root() {
    let root = tempfile::tempdir().unwrap();
    let declaration_path = p(&root
        .path()
        .join("src/DependencyInjection/Configuration.php"));
    let declaration_source = "<?php
namespace App\\DependencyInjection;
use Symfony\\Component\\Config\\Definition\\Builder\\TreeBuilder;
final class Configuration {
    public function getConfigTreeBuilder(): TreeBuilder {
        return new TreeBuilder('app_root');
    }
}
";
    write(Path::new(&declaration_path), declaration_source);
    let index = symfony_config_index(root.path());
    index_file(&*index, &declaration_path, declaration_source);
    let provider = SymfonyConfigDefinitionProvider::new(Some(index));
    for (name, source) in [
        (
            "app.php",
            "<?php return ['when@prod' => ['app_root' => []]];",
        ),
        ("app.yaml", "when@prod:\n  app_root: {}\n"),
    ] {
        let path = p(&root.path().join("config/packages").join(name));
        let document = document(&file_uri(&path), source);
        let locations = definitions(
            &provider,
            &request_at(&document, index_of(source, "app_root") + 2),
        );
        assert_eq!(locations.len(), 1, "{name}");
        assert_eq!(locations[0].uri, file_uri(&declaration_path));
        assert_eq!(locations[0].range.start.line, 5);
        assert_eq!(locations[0].range.start.character, 32);
    }
}

#[test]
fn symfony_config_definition_navigates_to_imported_php_resource() {
    let root = tempfile::tempdir().unwrap();
    let config_dir = root.path().join("config/packages");
    let target = p(&config_dir.join("legacy.php"));
    write(Path::new(&target), "<?php return [];");
    let provider = SymfonyConfigDefinitionProvider::new(Some(symfony_config_index(root.path())));
    for (name, source) in [
        (
            "app.php",
            "<?php\nreturn [\n    'imports' => [\n        ['resource' => 'legacy.php'],\n    ],\n];\n",
        ),
        ("app.yaml", "imports:\n  - resource: legacy.php\n"),
    ] {
        let document = document(&file_uri(&p(&config_dir.join(name))), source);
        let locations = definitions(
            &provider,
            &request_at(&document, index_of(source, "legacy.php") + 2),
        );
        assert_eq!(locations.len(), 1, "{name}");
        assert_eq!(locations[0].uri, file_uri(&target));
    }
}

#[test]
fn symfony_config_definition_navigates_to_imported_resource_glob() {
    let root = tempfile::tempdir().unwrap();
    let config_dir = root.path().join("config/packages");
    let mut expected = Vec::new();
    for name in ["legacy_a.php", "legacy_b.php"] {
        let path = p(&config_dir.join(name));
        write(Path::new(&path), "<?php return [];");
        expected.push(file_uri(&path));
    }
    let source = "<?php\nreturn ['imports' => [['resource' => 'legacy_*.php']]];\n";
    let document = document(&file_uri(&p(&config_dir.join("app.php"))), source);
    let provider = SymfonyConfigDefinitionProvider::new(Some(symfony_config_index(root.path())));
    let locations = definitions(
        &provider,
        &request_at(&document, index_of(source, "legacy_") + 2),
    );
    let uris: Vec<_> = locations.into_iter().map(|location| location.uri).collect();
    assert_eq!(uris, expected);
}

#[test]
fn symfony_config_definition_navigates_to_the_option() {
    let root = tempfile::tempdir().unwrap();
    let declaration = p(&root.path().join("vendor/Configuration.php"));
    let declaration_source = "<?php
use Symfony\\Component\\Config\\Definition\\Builder\\TreeBuilder;
class Configuration {
    public function getConfigTreeBuilder(): TreeBuilder {
        $treeBuilder = new TreeBuilder('acme');
        $treeBuilder->getRootNode()->children()
            ->arrayNode('pools')->arrayPrototype()->children()
                ->scalarNode('default_ttl')->end();
        return $treeBuilder;
    }
}
";
    write(Path::new(&declaration), declaration_source);
    let index = symfony_config_index(root.path());
    index_file(&*index, &declaration, declaration_source);
    let provider = SymfonyConfigDefinitionProvider::new(Some(index));
    let source = "acme:\n    pools:\n        main: { default-ttl: 5, other: 1 }\n";
    let locations = |file: &str, needle: &str| {
        let document = document(&file_uri(&p(&root.path().join(file))), source);
        definitions(
            &provider,
            &request_at(&document, index_of(source, needle) + 2),
        )
    };
    for (needle, expected) in [
        ("default-ttl", "default_ttl"),
        // An entry of a map leads to the map.
        ("main", "pools"),
    ] {
        let found = locations("config/packages/acme.yaml", needle);
        assert_eq!(found.len(), 1, "{needle}");
        assert_eq!(found[0].uri, file_uri(&declaration));
        assert_eq!(location_text(declaration_source, &found[0]), expected);
    }
    assert!(locations("config/packages/acme.yaml", "other").is_empty());
    assert!(locations("docs/acme.yaml", "default-ttl").is_empty());
}
