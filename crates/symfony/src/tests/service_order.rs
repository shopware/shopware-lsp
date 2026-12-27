//! What decides the order of services: priorities, decorators and iterators.

use std::collections::HashMap;

use swlsp_syntax::LineIndex;

use crate::{IteratedTag, Service};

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
