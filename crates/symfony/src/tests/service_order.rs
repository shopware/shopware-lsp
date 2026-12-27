//! What decides the order of services: priorities, decorators and iterators.

use std::collections::HashMap;

use swlsp_php::PhpIndex;
use swlsp_store::{Indexer, ParsedFile};
use swlsp_syntax::LineIndex;

use crate::{IteratedTag, Service, ServiceIndex};

fn parse_services(name: &str, path: &str, source: &str) -> Vec<Service> {
    match name {
        "yaml" => crate::parse_yaml_services(path, source).0,
        "xml" => crate::parse_xml_services(path, source).0,
        _ => {
            let parse = swlsp_parser_php::parse(source);
            crate::php_service_config(path, &parse.root(), &LineIndex::new(source)).services
        }
    }
}

#[test]
fn service_parsers_read_what_decides_the_order() {
    let cases = [
        (
            "yaml",
            "services:
  _defaults:
    autoconfigure: true
  App\\Step:
    tags:
      - { name: app.step, priority: 20 }
      - app.plain
  App\\Decorator:
    autoconfigure: false
    decorates: App\\Step
    decoration_priority: -5
  App\\Runner:
    arguments:
      - !tagged_iterator app.step
",
        ),
        (
            "xml",
            r#"<container><services>
    <defaults autoconfigure="true"/>
    <service id="App\Step">
        <tag name="app.step" priority="20"/>
        <tag name="app.plain"/>
    </service>
    <service id="App\Decorator" autoconfigure="false" decorates="App\Step" decoration-priority="-5"/>
    <service id="App\Runner"><argument type="tagged_iterator" tag="app.step"/></service>
</services></container>"#,
        ),
        (
            "php fluent",
            r"<?php
use Symfony\Component\DependencyInjection\Loader\Configurator\ContainerConfigurator;
use function Symfony\Component\DependencyInjection\Loader\Configurator\tagged_iterator;
return static function (ContainerConfigurator $container): void {
    $services = $container->services();
    $services->defaults()->autoconfigure();
    $services->set(App\Step::class)->tag('app.step', ['priority' => 20])->tag('app.plain');
    $services->set(App\Decorator::class)->autoconfigure(false)->decorate(App\Step::class, null, -5);
    $services->set(App\Runner::class)->args([tagged_iterator('app.step')]);
};",
        ),
        (
            "php array",
            r"<?php
use function Symfony\Component\DependencyInjection\Loader\Configurator\tagged_iterator;
return ['services' => [
    '_defaults' => ['autoconfigure' => true],
    App\Step::class => ['tags' => [['name' => 'app.step', 'priority' => 20], 'app.plain']],
    App\Decorator::class => [
        'autoconfigure' => false,
        'decorates' => App\Step::class,
        'decoration_priority' => -5,
    ],
    App\Runner::class => ['arguments' => [tagged_iterator('app.step')]],
]];",
        ),
    ];
    for (name, source) in cases {
        let services = parse_services(name, &format!("/project/config/services.{name}"), source);
        let by_id: HashMap<&str, &Service> = services
            .iter()
            .map(|service| (service.id.as_str(), service))
            .collect();
        let step = by_id[r"App\Step"];
        assert!(step.autoconfigure, "{name}");
        assert_eq!(step.tag_priorities["app.step"], "20", "{name}");
        assert!(!step.tag_priorities.contains_key("app.plain"), "{name}");
        let decorator = by_id[r"App\Decorator"];
        assert!(!decorator.autoconfigure, "{name}");
        assert_eq!(decorator.decorates, r"App\Step", "{name}");
        assert_eq!(decorator.decoration_priority, "-5", "{name}");
        assert_eq!(
            by_id[r"App\Runner"].iterates,
            [IteratedTag {
                tag: "app.step".to_owned(),
                argument: "0".to_owned(),
            }],
            "{name}"
        );
    }
}

#[test]
fn yaml_iterated_tags_are_read_from_options() {
    let source = r"services:
  App\List:
    arguments:
      - '@logger'
      - !tagged_iterator { tag: app.step, index_by: key }
      - !tagged_locator { tag: app.other }
  App\Named:
    arguments:
      $steps: !tagged_iterator
        tag: app.step
      $plain: { tag: app.other }
  App\Last: ~
";
    let services = parse_services("yaml", "/project/config/services.yaml", source);
    let iterates: Vec<_> = services
        .iter()
        .map(|service| {
            let tags: Vec<_> = service
                .iterates
                .iter()
                .map(|iterated| (iterated.argument.as_str(), iterated.tag.as_str()))
                .collect();
            (service.id.as_str(), tags)
        })
        .collect();
    assert_eq!(
        iterates,
        [
            (r"App\List", vec![("1", "app.step")]),
            (r"App\Named", vec![("$steps", "app.step")]),
            (r"App\Last", vec![]),
        ]
    );
}

#[test]
fn a_tag_named_by_a_constant_is_found_by_its_value() {
    let configurations = [
        (
            "/project/config/a.yaml",
            r"services:
  App\Yaml:
    tags: [{ name: !php/const App\Step::TAG, priority: !php/const App\Step::FIRST }]
  App\Plain:
    tags:
      - !php/const \App\Step::TAG
  App\YamlRunner:
    arguments: [!tagged_iterator { tag: !php/const App\Step::TAG }]
",
        ),
        (
            "/project/config/b.php",
            r"<?php
namespace Symfony\Component\DependencyInjection\Loader\Configurator;
use App\Step as Contract;
return static function (ContainerConfigurator $container): void {
    $services = $container->services();
    $services->set(\App\Fluent::class)->tag(Contract::TAG, ['priority' => 7]);
    $services->set(\App\Lost::class)->tag(Contract::MISSING);
    $services->set(\App\FluentRunner::class)->args([tagged_iterator(Contract::TAG)]);
};",
        ),
        (
            "/project/config/c.php",
            r"<?php
use App\Step;
return ['services' => [App\Listed::class => ['tags' => [Step::TAG]]]];",
        ),
    ];
    let cache = tempfile::tempdir().unwrap();
    let php = PhpIndex::open(cache.path(), None).unwrap();
    let index = ServiceIndex::new("/project", cache.path(), None).unwrap();
    index.set_php_index(Some(php.clone()));
    for (path, source) in configurations {
        index
            .index(&ParsedFile::new(path, source.as_bytes().to_vec()))
            .unwrap();
    }
    assert!(index.get_all_tags().unwrap().is_empty());

    // The value of the constant is read when it is asked for.
    php.index(&ParsedFile::new(
        "/project/src/Step.php",
        b"<?php namespace App; interface Step { const TAG = 'app.step'; const FIRST = 9; }"
            .to_vec(),
    ))
    .unwrap();
    assert_eq!(index.get_all_tags().unwrap(), ["app.step"]);
    assert_eq!(
        index.get_services_by_tag("app.step").unwrap(),
        [r"App\Fluent", r"App\Listed", r"App\Plain", r"App\Yaml"]
    );
    let service = |id: &str| index.get_service_by_id(id).unwrap().unwrap();
    assert_eq!(service(r"App\Fluent").tag_priorities["app.step"], "7");
    assert_eq!(
        service(r"App\Yaml").tag_priorities["app.step"],
        r"App\Step::FIRST"
    );
    assert!(service(r"App\Lost").tags.contains_key(r"App\Step::MISSING"));
    for runner in [r"App\YamlRunner", r"App\FluentRunner"] {
        assert_eq!(service(runner).iterates[0].tag, "app.step", "{runner}");
    }
    index.close().unwrap();
    php.close().unwrap();
}

#[test]
fn a_compiled_container_tells_the_state_of_the_plugins() {
    let container = |environment: &str| {
        format!(
            r#"<container><parameters>
    <parameter key="kernel.environment">{environment}</parameter>
    <parameter key="kernel.plugin_infos" type="collection">
      <parameter type="collection">
        <parameter key="baseClass">Acme\On</parameter>
        <parameter key="name">On</parameter>
        <parameter key="active">true</parameter>
        <parameter key="autoload" type="collection"><parameter key="name">x</parameter></parameter>
      </parameter>
      <parameter type="collection">
        <parameter key="baseClass">Acme\Off</parameter>
        <parameter key="name">Off</parameter>
        <parameter key="active">false</parameter>
      </parameter>
    </parameter>
</parameters></container>"#
        )
    };
    let states = |environment: &str| -> Vec<(String, bool)> {
        let parse = swlsp_parser_xml::parse(&container(environment));
        crate::compiled_plugins::parse_xml_plugins_tree(Some(&parse.tree))
            .into_iter()
            .map(|plugin| (plugin.name, plugin.active))
            .collect()
    };
    let expected = [("On".to_owned(), true), ("Off".to_owned(), false)];
    assert_eq!(states("dev"), expected);
    // Tests activate plugins on their own.
    assert!(states("test").is_empty());
}
