use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;
use swlsp_ide::codelens::testing::*;
use swlsp_ide_php_support::definition::test_support::php_index;
use swlsp_indexer::Indexer;
use swlsp_lsp::{CodeLensProvider, Context};
use swlsp_symfony::{RouteIndexer, RouteUsageIndexer, ServiceIndex};
use swlsp_uriutil::file_uri;

use super::*;

fn service_index(
    root: &std::path::Path,
    cache: &std::path::Path,
    php: Option<&swlsp_php::PhpIndex>,
) -> Arc<ServiceIndex> {
    let services = Arc::new(ServiceIndex::new(&p(root), cache, None).unwrap());
    if let Some(php) = php {
        services.set_php_index(Some(php.clone()));
    }
    services
}

// -- php service --

#[test]
fn php_service_code_lens_links_autowired_constructor_to_prototype() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let cache = root.join(".cache");
    let php_path = root.join("src/WiredService.php");
    let service_path = root.join("config/services.yaml");
    let php_source = "<?php\nnamespace App;\n\nfinal class WiredService\n{\n    public function __construct() {}\n}\n";
    let service_source =
        "services:\n  _defaults:\n    autowire: true\n  App\\:\n    resource: ../src/\n";
    let php = php_index(&cache);
    let services = service_index(root, &cache, Some(&php));
    php.index(&parsed(&php_path, php_source)).unwrap();
    services
        .index(&parsed(&service_path, service_source))
        .unwrap();

    let provider = PhpServiceCodeLensProvider::new(Some(php), Some(services));
    let lenses = lenses_for(&provider, &php_path, php_source);
    assert_eq!(
        titles(&lenses),
        vec![
            "Open Service Definition",
            "Open autowired service definition"
        ]
    );
    assert_eq!(lenses[0].range.start.line, 3);
    assert_eq!(lenses[1].range.start.line, 5);
    for lens in &lenses {
        assert_eq!(targets(lens), vec![target(&service_path, 4)]);
    }
}

#[test]
fn php_service_code_lens_omits_constructor_for_disabled_autowire() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let cache = root.join(".cache");
    let php_path = root.join("src/ManualService.php");
    let service_path = root.join("config/services.yaml");
    let php_source = "<?php\nnamespace App;\nfinal class ManualService\n{\n    public function __construct() {}\n}\n";
    let service_source = "services:\n  App\\ManualService:\n    autowire: false\n";
    let php = php_index(&cache);
    let services = service_index(root, &cache, Some(&php));
    php.index(&parsed(&php_path, php_source)).unwrap();
    services
        .index(&parsed(&service_path, service_source))
        .unwrap();

    let provider = PhpServiceCodeLensProvider::new(Some(php), Some(services));
    let lenses = lenses_for(&provider, &php_path, php_source);
    assert_eq!(titles(&lenses), vec!["Open Service Definition"]);
}

// -- console commands --

fn console_root() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    write(&root.path().join("bin/console"), "#!/usr/bin/env php\n");
    root
}

#[test]
fn console_command_code_lenses_cover_attribute_and_legacy_declarations() {
    let root = console_root();
    let path = root.path().join("src/Commands.php");
    let source = r"<?php
namespace App\Command;

#[AsCommand(name: 'app:user:create', aliases: ['app:user:add'])]
final class CreateUserCommand {}

final class UserCommands
{
    #[AsCommand('app:user:delete')]
    public function delete(): int { return 0; }
}

final class LegacyCommand
{
    protected static $defaultName = 'app:legacy|app:old';
}

final class ConfiguredCommand
{
    protected function configure(): void
    {
        $this->setName('app:configured');
    }
}
";
    let lenses = lenses_for(
        &ConsoleCommandCodeLensProvider::new(p(root.path())),
        &path,
        source,
    );
    let names = [
        "app:user:create",
        "app:user:delete",
        "app:legacy",
        "app:configured",
    ];
    assert_eq!(
        titles(&lenses),
        names
            .iter()
            .map(|name| format!("Run {name}"))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        lenses
            .iter()
            .map(|lens| lens.range.start.line)
            .collect::<Vec<_>>(),
        vec![3, 8, 14, 21]
    );
    for (lens, name) in lenses.iter().zip(names) {
        let command = lens.command.as_ref().unwrap();
        assert_eq!(command.command, RUN_SYMFONY_COMMAND_ID);
        assert_eq!(
            command.arguments,
            vec![
                Value::String(name.to_owned()),
                Value::String(file_uri(&p(&path)))
            ]
        );
    }
}

#[test]
fn console_command_code_lenses_use_unsaved_command_name() {
    let root = console_root();
    let lenses = lenses_for(
        &ConsoleCommandCodeLensProvider::new(p(root.path())),
        &root.path().join("src/DraftCommand.php"),
        "<?php\n#[AsCommand('app:unsaved')]\nfinal class DraftCommand {}\n",
    );
    assert_eq!(titles(&lenses), vec!["Run app:unsaved"]);
}

#[test]
fn console_command_code_lenses_require_workspace_console() {
    let root = tempfile::tempdir().unwrap();
    let lenses = lenses_for(
        &ConsoleCommandCodeLensProvider::new(p(root.path())),
        &root.path().join("src/DraftCommand.php"),
        "<?php\n#[AsCommand('app:unavailable')]\nfinal class DraftCommand {}\n",
    );
    assert!(lenses.is_empty());
}

// -- controller related --

#[test]
fn controller_related_code_lenses_link_php_and_twig_both_ways() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let cache = root.join(".cache");
    let class_path = root.join("src/NavController.php");
    let twig_path = root.join("templates/navigation.html.twig");
    let class_source = "<?php\nnamespace App\\Controller;\nclass NavController {\n    public function menu(): void {}\n}";
    let twig_source = "{{ render(controller('App\\\\Controller\\\\NavController::menu')) }}\n{{ controller('app.navigation:menu') }}";
    write(&class_path, class_source);
    write(&twig_path, twig_source);
    let php = php_index(&cache);
    php.index(&parsed(&class_path, class_source)).unwrap();
    let services = service_index(root, &cache, None);
    services
        .index(&parsed(
            &root.join("services.yaml"),
            "services:\n  app.navigation:\n    class: App\\Controller\\NavController\n",
        ))
        .unwrap();
    let usages = Arc::new(RouteUsageIndexer::new(&cache, None).unwrap());
    usages.index(&parsed(&twig_path, twig_source)).unwrap();
    let provider = ControllerRelatedCodeLensProvider::new(Some(usages), Some(services), Some(php));

    let php_lenses = lenses_for(&provider, &class_path, class_source);
    assert_eq!(titles(&php_lenses), vec!["Open 2 Twig controller usages"]);
    assert_eq!(
        targets(&php_lenses[0]),
        vec![target(&twig_path, 1), target(&twig_path, 2)]
    );

    let twig_lenses = lenses_for(&provider, &twig_path, twig_source);
    assert_eq!(
        titles(&twig_lenses),
        vec!["Open controller method", "Open controller method"]
    );
    for lens in &twig_lenses {
        assert_eq!(targets(lens), vec![target(&class_path, 4)]);
    }
    assert_eq!(
        provider
            .resolve_code_lens(&Context::background(), &twig_lenses[0])
            .unwrap(),
        None
    );
}

// -- route endpoints --

#[test]
fn route_endpoint_code_lenses_cover_php_yaml_and_xml() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = root.path();
    let php = php_index(cache.path());
    let services = service_index(root, cache.path(), Some(&php));
    let controller_path = root.join("src/CatalogController.php");
    let controller_source = "<?php\nnamespace App\\Controller;\nfinal class CatalogController {\n    public function show(): void {}\n    public function create(): void {}\n    public function __invoke(): void {}\n}\n";
    let service_path = root.join("config/services.yaml");
    let service_source =
        "services:\n  app.catalog_controller:\n    class: App\\Controller\\CatalogController\n";
    write(&controller_path, controller_source);
    write(&service_path, service_source);
    php.index(&parsed(&controller_path, controller_source))
        .unwrap();
    services
        .index(&parsed(&service_path, service_source))
        .unwrap();

    let provider = RouteEndpointCodeLensProvider::new(Some(services), Some(php.clone()));
    let yaml_source = r"catalog.show:
  path: /catalog/{id}
  methods: [GET]
  controller: App\Controller\CatalogController::show
catalog.create:
  path: /catalog
  methods: GET|POST
  controller: app.catalog_controller:create
catalog.invoke:
  path: /catalog/invoke
  controller: App\Controller\CatalogController
catalog.no_controller:
  path: /catalog/orphan
_internal:
  path: /_internal
  controller: App\Controller\CatalogController::show
";
    let yaml = lenses_for(&provider, &root.join("config/routes.yaml"), yaml_source);
    assert_eq!(
        titles(&yaml),
        vec![
            "GET /catalog/{id} · catalog.show",
            "GET|POST /catalog · catalog.create",
            "ANY /catalog/invoke · catalog.invoke",
        ]
    );
    assert_eq!(
        yaml.iter()
            .map(|lens| lens.range.start.line)
            .collect::<Vec<_>>(),
        vec![0, 4, 8]
    );
    assert_eq!(targets(&yaml[0]), vec![target(&controller_path, 4)]);
    assert_eq!(targets(&yaml[1]), vec![target(&controller_path, 5)]);
    assert_eq!(targets(&yaml[2]), vec![target(&controller_path, 6)]);

    let xml_source = r#"<routes>
  <route id="catalog.xml" path="/catalog.xml"
         methods="PUT, PATCH"
         controller="app.catalog_controller:show"/>
  <route id="_internal" path="/_internal"
         controller="App\Controller\CatalogController::show"/>
</routes>"#;
    let xml = lenses_for(&provider, &root.join("config/routes.xml"), xml_source);
    assert_eq!(titles(&xml), vec!["PUT|PATCH /catalog.xml · catalog.xml"]);
    assert_eq!(targets(&xml[0]), vec![target(&controller_path, 4)]);

    let php_path = root.join("src/EndpointController.php");
    let php_source = r"<?php
namespace App\Controller;
use Symfony\Component\Routing\Attribute\Route;
use Symfony\Component\HttpFoundation\Request;
final class EndpointController {
    #[Route('/endpoint', name: 'endpoint.show', methods: [Request::METHOD_PATCH])]
    public function show(): void {}
}
";
    write(&php_path, php_source);
    php.index(&parsed(&php_path, php_source)).unwrap();
    let php_lenses = lenses_for(&provider, &php_path, php_source);
    assert_eq!(titles(&php_lenses), vec!["PATCH /endpoint · endpoint.show"]);
    assert_eq!(php_lenses[0].range.start.line, 5);
    assert_eq!(targets(&php_lenses[0]), vec![target(&php_path, 7)]);
}

#[test]
fn route_endpoint_code_lenses_use_unsaved_route_metadata() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = root.path();
    let php = php_index(cache.path());
    let controller_path = root.join("src/CatalogController.php");
    let controller_source = "<?php\nnamespace App\\Controller;\nfinal class CatalogController {\n    public function show(): void {}\n}";
    write(&controller_path, controller_source);
    php.index(&parsed(&controller_path, controller_source))
        .unwrap();
    let provider = RouteEndpointCodeLensProvider::new(None, Some(php));
    let lenses = lenses_for(
        &provider,
        &root.join("config/routes.yaml"),
        "catalog.show:\n  path: /unsaved\n  methods: [HEAD]\n  controller: App\\Controller\\CatalogController::show\n",
    );
    assert_eq!(titles(&lenses), vec!["HEAD /unsaved · catalog.show"]);
}

// -- route resources --

#[test]
fn route_resource_code_lenses() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let config_dir = root.join("config");
    let controller_dir = root.join("src/Controller");
    let route_file = config_dir.join("catalog.yaml");
    write(&route_file, "catalog: {}\n");
    let controllers: Vec<PathBuf> = ["CatalogController.php", "ProductController.php"]
        .iter()
        .map(|name| {
            let path = controller_dir.join(name);
            write(&path, "<?php");
            path
        })
        .collect();
    let provider = RouteResourceCodeLensProvider::new(None, None);
    let fixtures: Vec<(PathBuf, &str, &str, u32, Vec<PathBuf>)> = vec![
        (
            config_dir.join("routes.yaml"),
            "catalog:\n  resource: catalog.yaml\n",
            "Open routing resource",
            1,
            vec![route_file.clone()],
        ),
        (
            config_dir.join("routes.yaml"),
            "controllers:\n  resource:\n    path: ../src/Controller/\n    namespace: App\\Controller\n  type: attribute\n",
            "Open 2 matching route files",
            2,
            controllers.clone(),
        ),
        (
            config_dir.join("routes.xml"),
            r#"<routes><import resource="../src/Controller/" type="attribute"/></routes>"#,
            "Open 2 matching route files",
            0,
            controllers.clone(),
        ),
        (
            config_dir.join("routes.php"),
            "<?php\nuse Symfony\\Component\\Routing\\Loader\\Configurator\\RoutingConfigurator;\nreturn static function (RoutingConfigurator $routes): void {\n    $routes->import('../src/Controller/', 'attribute');\n};",
            "Open 2 matching route files",
            3,
            controllers.clone(),
        ),
    ];
    for (path, source, title, line, expected) in fixtures {
        let lenses = lenses_for(&provider, &path, source);
        assert_eq!(lenses.len(), 1, "{title}");
        let lens = by_title(&lenses, title);
        assert_eq!(lens.range.start.line, line);
        assert_eq!(
            sorted(targets(lens)),
            sorted(expected.iter().map(|path| target(path, 1)).collect())
        );
    }
}

#[test]
fn route_resource_code_lens_ignores_service_resources() {
    let root = tempfile::tempdir().unwrap();
    let lenses = lenses_for(
        &RouteResourceCodeLensProvider::new(None, None),
        &root.path().join("services.yaml"),
        "services:\n  App\\:\n    resource: ../src/\n",
    );
    assert!(lenses.is_empty());
}

#[test]
fn route_resource_code_lens_links_imported_file_back_to_imports() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let config_dir = root.join("config");
    let controller_path = root.join("src/Controller/CatalogController.php");
    write(&controller_path, "<?php final class CatalogController {}");
    let index = Arc::new(RouteIndexer::new(root.join(".cache"), None).unwrap());
    let mut expected = Vec::new();
    for (name, source) in [
        (
            "routes.yaml",
            "controllers:\n  resource: ../src/Controller/\n  type: attribute\n",
        ),
        (
            "admin_routes.xml",
            "<routes>\n  <import resource=\"../src/Controller/\" type=\"attribute\"/>\n</routes>",
        ),
    ] {
        let config_path = config_dir.join(name);
        write(&config_path, source);
        index.index(&parsed(&config_path, source)).unwrap();
        expected.push(target(&config_path, 2));
    }
    let lenses = lenses_for(
        &RouteResourceCodeLensProvider::new(Some(index), None),
        &controller_path,
        "<?php final class CatalogController {}",
    );
    assert_eq!(lenses.len(), 1);
    let lens = by_title(&lenses, "Open 2 routing imports");
    assert_eq!(lens.range.start.line, 0);
    assert_eq!(sorted(targets(lens)), sorted(expected));
}

#[test]
fn route_resource_code_lens_supports_legacy_bundle_resources() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let php = php_index(&root.join(".php-cache"));
    let interface_path = root.join("BundleInterface.php");
    let interface_source =
        "<?php\nnamespace Symfony\\Component\\HttpKernel\\Bundle;\ninterface BundleInterface {}\n";
    let bundle_root = root.join("vendor/acme/foo-bundle");
    let bundle_path = bundle_root.join("FooBundle.php");
    let bundle_source = "<?php\nnamespace Acme\\Foo;\nfinal class FooBundle implements \\Symfony\\Component\\HttpKernel\\Bundle\\BundleInterface {}\n";
    for (path, source) in [
        (&interface_path, interface_source),
        (&bundle_path, bundle_source),
    ] {
        write(path, source);
        php.index(&parsed(path, source)).unwrap();
    }
    let controller_path = bundle_root.join("Controller/CatalogController.php");
    let controller_source = "<?php final class CatalogController {}";
    write(&controller_path, controller_source);
    let routes = Arc::new(RouteIndexer::new(root.join(".route-cache"), None).unwrap());
    let config_path = root.join("config/routes.yaml");
    let config_source = "controllers:\n  resource: '@FooBundle/Controller/'\n  type: attribute\n";
    write(&config_path, config_source);
    routes.index(&parsed(&config_path, config_source)).unwrap();
    let provider = RouteResourceCodeLensProvider::new(Some(routes), Some(php));

    let forward = lenses_for(&provider, &config_path, config_source);
    assert_eq!(forward.len(), 1);
    assert_eq!(
        targets(by_title(&forward, "Open routing resource")),
        vec![target(&controller_path, 1)]
    );
    let reverse = lenses_for(&provider, &controller_path, controller_source);
    assert_eq!(reverse.len(), 1);
    assert_eq!(
        targets(by_title(&reverse, "Open routing import")),
        vec![target(&config_path, 2)]
    );
}

// -- service related --

#[test]
fn service_related_code_lenses_across_php_xml_and_yaml() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let cache = root.join(".cache");
    let class_path = root.join("src/Services.php");
    let xml_path = root.join("config/services.xml");
    let yaml_path = root.join("config/services.yaml");
    let php_path = root.join("config/services.php");
    let class_source = "<?php\nnamespace App;\nclass Base {}\nclass AbstractService {}\nclass Decorator {}\nclass PHPDecorator {}\n";
    let xml_source = "<container>\n  <services>\n    <service id=\"base\" class=\"App\\Base\"/>\n    <service id=\"abstract\" class=\"App\\AbstractService\"/>\n  </services>\n</container>\n";
    let yaml_source = "services:\n  yaml.decorator:\n    class: App\\Decorator\n    decorates: base\n    parent: abstract\n  'App\\':\n    resource: '../src'\n";
    let php_source = r"<?php
use Symfony\Component\DependencyInjection\Loader\Configurator\ContainerConfigurator;

return static function (ContainerConfigurator $container): void {
    $services = $container->services();
    $services->set('php.decorator', App\PHPDecorator::class)
        ->decorate('base')
        ->parent('abstract');
};
";
    for (path, source) in [
        (&class_path, class_source),
        (&xml_path, xml_source),
        (&yaml_path, yaml_source),
        (&php_path, php_source),
    ] {
        write(path, source);
    }
    let php = php_index(&cache);
    php.index(&parsed(&class_path, class_source)).unwrap();
    let services = service_index(root, &cache, Some(&php));
    for (path, source) in [
        (&xml_path, xml_source),
        (&yaml_path, yaml_source),
        (&php_path, php_source),
    ] {
        services.index(&parsed(path, source)).unwrap();
    }
    let provider = ServiceRelatedCodeLensProvider::new(Some(services), Some(php));

    let xml = lenses_for(&provider, &xml_path, xml_source);
    assert_eq!(xml.len(), 2);
    let expected = sorted(vec![target(&yaml_path, 2), target(&php_path, 6)]);
    assert_eq!(
        sorted(targets(by_title(&xml, "Open 2 decorating services"))),
        expected
    );
    assert_eq!(
        sorted(targets(by_title(&xml, "Open 2 child services"))),
        expected
    );

    let yaml = lenses_for(&provider, &yaml_path, yaml_source);
    assert_eq!(yaml.len(), 3);
    assert_eq!(
        targets(by_title(&yaml, "Open decorated service")),
        vec![target(&xml_path, 3)]
    );
    assert_eq!(
        targets(by_title(&yaml, "Open parent service")),
        vec![target(&xml_path, 4)]
    );
    assert_eq!(
        sorted(targets(by_title(&yaml, "Open 4 prototype classes"))),
        sorted((3..=6).map(|line| target(&class_path, line)).collect())
    );

    let php_lenses = lenses_for(&provider, &php_path, php_source);
    assert_eq!(php_lenses.len(), 2);
    assert_eq!(
        targets(by_title(&php_lenses, "Open decorated service")),
        vec![target(&xml_path, 3)]
    );
    assert_eq!(
        targets(by_title(&php_lenses, "Open parent service")),
        vec![target(&xml_path, 4)]
    );
}

// -- symfony config --

#[test]
fn symfony_config_code_lenses_link_roots_and_resources() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let declaration_path = root.join("src/DependencyInjection/Configuration.php");
    let resource_path = root.join("config/packages/legacy.yaml");
    let declaration_source = r"<?php
namespace App\DependencyInjection;
use Symfony\Component\Config\Definition\Builder\TreeBuilder;
final class Configuration {
    public function getConfigTreeBuilder(): TreeBuilder {
        return new TreeBuilder('app_root');
    }
}
";
    write(&declaration_path, declaration_source);
    write(&resource_path, "framework: {}\n");
    let index = Arc::new(swlsp_symfonyconfig::Index::new(root.join(".cache"), None).unwrap());
    index
        .index(&parsed(&declaration_path, declaration_source))
        .unwrap();
    let provider = SymfonyConfigCodeLensProvider::new(Some(index));
    for (name, source, root_line, resource_line) in [
        (
            "app.yaml",
            "when@prod:\n  app_root: {}\n  imports:\n    - resource: legacy.yaml\n",
            1,
            3,
        ),
        (
            "app.php",
            "<?php\nreturn [\n    'app_root' => [],\n    'imports' => [['resource' => 'legacy.yaml']],\n];\n",
            2,
            3,
        ),
    ] {
        let lenses = lenses_for(&provider, &root.join("config/packages").join(name), source);
        assert_eq!(lenses.len(), 2, "{name}");
        let root_lens = by_title(&lenses, "Open configuration declaration");
        assert_eq!(root_lens.range.start.line, root_line);
        assert_eq!(targets(root_lens), vec![target(&declaration_path, 6)]);
        let resource_lens = by_title(&lenses, "Open configuration resource");
        assert_eq!(resource_lens.range.start.line, resource_line);
        assert_eq!(targets(resource_lens), vec![target(&resource_path, 1)]);
    }
}
