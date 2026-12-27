use std::sync::Arc;

use swlsp_ide::codelens::testing::*;
use swlsp_ide_php_support::definition::test_support::php_index;
use swlsp_store::Indexer;
use swlsp_symfony::{RouteIndexer, ServiceIndex};
use swlsp_twig::TwigIndexer;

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

// -- twig --

#[test]
fn twig_code_lens_links_references_inheritance_and_blocks() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let base_path = root.join("templates/base.html.twig");
    let child_path = root.join("templates/child.html.twig");
    let grand_path = root.join("templates/grand.html.twig");
    let page_path = root.join("templates/page.html.twig");
    let base_source = "{% block title %}Base{% endblock %}\n{% block body %}Body{% endblock %}\n";
    let child_source = "{% extends 'base.html.twig' %}\n{% block title %}Child{% endblock %}\n";
    let grand_source = "{% extends 'child.html.twig' %}\n{% block title %}Grand{% endblock %}\n{% block body %}Grand body{% endblock %}\n";
    let page_source = "{% include 'base.html.twig' %}\n";
    let sources = [
        (&base_path, base_source),
        (&child_path, child_source),
        (&grand_path, grand_source),
        (&page_path, page_source),
    ];
    for (path, source) in sources {
        write(path, source);
    }
    let twig = Arc::new(TwigIndexer::new(root.join(".cache"), None).unwrap());
    for (path, source) in sources {
        twig.index(&parsed(path, source)).unwrap();
    }
    let provider = TwigCodeLensProvider::new(Some(twig));

    let base = lenses_for(&provider, &base_path, base_source);
    assert_eq!(
        targets(by_title(&base, "Open extending template")),
        vec![target(&child_path, 1)]
    );
    assert_eq!(
        targets(by_title(&base, "Open template reference")),
        vec![target(&page_path, 1)]
    );
    let title_implementations = by_title(&base, "Open 2 block implementations");
    assert_eq!(title_implementations.range.start.line, 0);
    assert_eq!(
        targets(title_implementations),
        vec![target(&child_path, 2), target(&grand_path, 2)]
    );
    let body_implementation = by_title(&base, "Open block implementation");
    assert_eq!(body_implementation.range.start.line, 1);
    assert_eq!(targets(body_implementation), vec![target(&grand_path, 3)]);

    let child = lenses_for(&provider, &child_path, child_source);
    assert_eq!(
        targets(by_title(&child, "Open extending template")),
        vec![target(&grand_path, 1)]
    );
    assert_eq!(
        targets(by_title(&child, "Open parent block")),
        vec![target(&base_path, 1)]
    );
    assert_eq!(
        targets(by_title(&child, "Open block implementation")),
        vec![target(&grand_path, 2)]
    );

    let grand = lenses_for(&provider, &grand_path, grand_source);
    assert_eq!(
        targets(by_title(&grand, "Open 2 parent blocks")),
        vec![target(&base_path, 1), target(&child_path, 2)]
    );
    assert_eq!(
        targets(by_title(&grand, "Open parent block")),
        vec![target(&base_path, 2)]
    );

    let unsaved = lenses_for(
        &provider,
        &grand_path,
        "{% extends 'base.html.twig' %}\n{% block title %}Grand{% endblock %}\n",
    );
    assert_eq!(
        targets(by_title(&unsaved, "Open parent block")),
        vec![target(&base_path, 1)]
    );
}

#[test]
fn twig_code_lens_links_same_name_template_overrides() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let first = root.join("app/templates/card.html.twig");
    let second = root.join("plugin/templates/card.html.twig");
    let twig = Arc::new(TwigIndexer::new(root.join(".cache"), None).unwrap());
    for path in [&first, &second] {
        write(path, "card");
        twig.index(&parsed(path, "card")).unwrap();
    }
    let lenses = lenses_for(&TwigCodeLensProvider::new(Some(twig)), &first, "card");
    assert_eq!(titles(&lenses), vec!["Open template override"]);
    assert_eq!(targets(&lenses[0]), vec![target(&second, 1)]);
}

// -- twig components --

#[test]
fn twig_component_related_code_lens_links_template_class_usages_and_blocks() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let cache = root.join(".cache");
    let class_path = root.join("src/Twig/Components/Alert.php");
    let template_path = root.join("templates/components/alert.html.twig");
    let usage_path = root.join("templates/page.html.twig");
    let class_source = r"<?php
namespace App\Twig\Components;

use Symfony\UX\TwigComponent\Attribute\AsTwigComponent;

#[AsTwigComponent(name: 'Alert', template: 'components/alert.html.twig')]
final class Alert {}
";
    let template_source = "{% block headline %}Default headline{% endblock %}";
    let usage_source = "{{ component('Alert') }}\n<twig:Alert>\n    <twig:block name=\"headline\">Custom headline</twig:block>\n</twig:Alert>\n";
    let files = [
        (&class_path, class_source),
        (&template_path, template_source),
        (&usage_path, usage_source),
    ];
    for (path, source) in files {
        write(path, source);
    }
    let php = php_index(&cache);
    let twig = Arc::new(TwigIndexer::new(&cache, None).unwrap());
    let components = Arc::new(swlsp_twigcomponent::Index::new(&cache, None).unwrap());
    crate::set_component_test_deps(&components, Some(php.clone()), None, Some(twig.clone()));
    for (path, source) in files {
        let file = parsed(path, source);
        twig.index(&file).unwrap();
        components.index(&file).unwrap();
        if path.extension().is_some_and(|ext| ext == "php") {
            php.index(&file).unwrap();
        }
    }
    let provider = TwigComponentRelatedCodeLensProvider::new(Some(components), Some(php));
    let template = lenses_for(&provider, &template_path, template_source);
    assert_eq!(titles(&template), vec!["Open UX component"]);
    assert_eq!(
        targets(&template[0]),
        vec![
            target(&class_path, 7),
            target(&usage_path, 1),
            target(&usage_path, 2),
        ]
    );
    let usage = lenses_for(&provider, &usage_path, usage_source);
    assert_eq!(titles(&usage), vec!["Open component block"]);
    assert_eq!(usage[0].range.start.line, 2);
    assert_eq!(targets(&usage[0]), vec![target(&template_path, 1)]);
}

#[test]
fn twig_component_related_code_lens_skips_unrelated_twig() {
    let root = tempfile::tempdir().unwrap();
    let components =
        Arc::new(swlsp_twigcomponent::Index::new(root.path().join(".cache"), None).unwrap());
    let lenses = lenses_for(
        &TwigComponentRelatedCodeLensProvider::new(Some(components), None),
        &root.path().join("templates/page.html.twig"),
        "<h1>Page</h1>",
    );
    assert!(lenses.is_empty());
}

// -- related navigation --

#[test]
fn related_navigation_code_lenses_link_controller_route_and_template() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let controller_path = root.join("src/Controller/ProductController.php");
    let template_path = root.join("templates/product/show.html.twig");
    let controller_source = r"<?php
namespace App\Controller;

use Symfony\Component\Routing\Attribute\Route;

final class ProductController
{
    #[Route('/products/{id}', name: 'product.show')]
    public function show(): void
    {
        $this->render('product/show.html.twig');
    }
}
";
    let template_source = "{% block content %}Product{% endblock %}\n";
    write(&controller_path, controller_source);
    write(&template_path, template_source);
    let cache = root.join(".cache");
    let php = php_index(&cache);
    let twig = Arc::new(TwigIndexer::new(&cache, None).unwrap());
    let routes = Arc::new(RouteIndexer::new(&cache, None).unwrap());
    let controller_file = parsed(&controller_path, controller_source);
    php.index(&controller_file).unwrap();
    twig.index(&controller_file).unwrap();
    routes.index(&controller_file).unwrap();
    twig.index(&parsed(&template_path, template_source))
        .unwrap();

    let provider =
        RelatedNavigationCodeLensProvider::new(Some(twig), Some(php), Some(routes), None);
    let controller = lenses_for(&provider, &controller_path, controller_source);
    assert_eq!(
        sorted(titles(&controller)),
        vec!["Open related template", "Open route definition"]
    );
    assert_eq!(
        targets(by_title(&controller, "Open related template")),
        vec![target(&template_path, 1)]
    );
    assert_eq!(
        targets(by_title(&controller, "Open route definition")),
        vec![target(&controller_path, 8)]
    );

    let template = lenses_for(&provider, &template_path, template_source);
    assert_eq!(
        titles(&template),
        vec!["Open rendering PHP location", "Open related route"]
    );
    assert_eq!(targets(&template[0]), vec![target(&controller_path, 11)]);
    assert_eq!(targets(&template[1]), vec![target(&controller_path, 8)]);
}

#[test]
fn related_navigation_code_lenses_resolve_service_controller_routes() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let controller_path = root.join("src/ProductController.php");
    let template_path = root.join("templates/product/show.html.twig");
    let service_path = root.join("config/services.yaml");
    let route_path = root.join("config/routes.yaml");
    let controller_source = "<?php\nnamespace App\\Controller;\n\nfinal class ProductController\n{\n    public function show(): void\n    {\n        $this->render('product/show.html.twig');\n    }\n}\n";
    let template_source = "Product\n";
    let service_source =
        "services:\n  app.product_controller:\n    class: App\\Controller\\ProductController\n";
    let route_source =
        "product.show:\n  path: /products/{id}\n  controller: app.product_controller:show\n";
    for (path, source) in [
        (&controller_path, controller_source),
        (&template_path, template_source),
        (&service_path, service_source),
        (&route_path, route_source),
    ] {
        write(path, source);
    }
    let cache = root.join(".cache");
    let php = php_index(&cache);
    let twig = Arc::new(TwigIndexer::new(&cache, None).unwrap());
    let routes = Arc::new(RouteIndexer::new(&cache, None).unwrap());
    let services = service_index(root, &cache, None);
    let controller_file = parsed(&controller_path, controller_source);
    php.index(&controller_file).unwrap();
    twig.index(&controller_file).unwrap();
    twig.index(&parsed(&template_path, template_source))
        .unwrap();
    services
        .index(&parsed(&service_path, service_source))
        .unwrap();
    routes.index(&parsed(&route_path, route_source)).unwrap();

    let provider =
        RelatedNavigationCodeLensProvider::new(Some(twig), Some(php), Some(routes), Some(services));
    let controller = lenses_for(&provider, &controller_path, controller_source);
    assert_eq!(
        targets(by_title(&controller, "Open route definition")),
        vec![target(&route_path, 1)]
    );
    let template = lenses_for(&provider, &template_path, template_source);
    assert_eq!(
        targets(by_title(&template, "Open related route")),
        vec![target(&route_path, 1)]
    );
}

const VIEW: &str = "Resources/views/storefront/page.html.twig";
const EXTENDS: &str = "{% sw_extends '@Storefront/storefront/page.html.twig' %}\n";

/// Indexes `page.html.twig` of every package and returns its lenses in the
/// first one.
fn page_lenses(
    root: &std::path::Path,
    packages: &[(&str, String)],
) -> Vec<swlsp_lsp_protocol::CodeLens> {
    let twig = Arc::new(TwigIndexer::new(root.join(".cache"), None).unwrap());
    for (package, source) in packages {
        let path = root.join(package).join(VIEW);
        write(&path, source);
        twig.index(&parsed(&path, source)).unwrap();
    }
    let (package, source) = &packages[0];
    lenses_for(
        &TwigCodeLensProvider::new(Some(twig)),
        &root.join(package).join(VIEW),
        source,
    )
}

fn block_titles(lenses: &[swlsp_lsp_protocol::CodeLens]) -> Vec<String> {
    let mut lenses = lenses.to_vec();
    lenses.retain(|lens| lens.range.end.character > 0);
    titles(&lenses)
}

const PAGE: &str = "{% block buy %}core{% endblock %}\n{% block other %}{% endblock %}\n";

fn overriding(body: &str) -> String {
    format!("{EXTENDS}{{% block buy %}}{body}{{% endblock %}}\n")
}

#[test]
fn block_lens_names_the_other_extensions_overriding_it() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let lenses = page_lenses(
        root,
        &[
            ("custom/plugins/Mine/src", overriding("{{ parent() }}mine")),
            ("src/Storefront", PAGE.to_owned()),
            ("custom/plugins/Alpha/src", overriding("{{ parent() }}a")),
            ("custom/plugins/Beta/src", overriding("beta")),
        ],
    );
    assert_eq!(
        block_titles(&lenses),
        [
            "Also overridden by Beta (without parent()) and Alpha",
            "Open parent block",
        ]
    );
    let lens = by_title(
        &lenses,
        "Also overridden by Beta (without parent()) and Alpha",
    );
    assert_eq!(lens.range.start.line, 1);
    assert_eq!(
        targets(lens),
        [
            target(&root.join("custom/plugins/Alpha/src").join(VIEW), 2),
            target(&root.join("custom/plugins/Beta/src").join(VIEW), 2),
        ]
    );
}

#[test]
fn block_lens_names_every_override_of_the_original() {
    let root = tempfile::tempdir().unwrap();
    let parent = || overriding("{{ parent() }}");
    let lenses = page_lenses(
        root.path(),
        &[
            ("src/Storefront", PAGE.to_owned()),
            ("custom/plugins/Alpha/src", parent()),
            ("custom/plugins/Beta/src", parent()),
            ("custom/plugins/Gamma/src", parent()),
            ("custom/plugins/Omega/src", overriding("omega")),
        ],
    );
    assert_eq!(
        block_titles(&lenses),
        ["Overridden by Omega (without parent()), Alpha, Beta and 1 more"]
    );
}

#[test]
fn block_lens_tells_when_the_own_override_has_no_parent_call() {
    let root = tempfile::tempdir().unwrap();
    let lenses = page_lenses(
        root.path(),
        &[
            ("custom/plugins/Mine/src", overriding("mine")),
            ("custom/plugins/Alpha/src", overriding("{{ parent() }}")),
        ],
    );
    assert_eq!(
        block_titles(&lenses),
        ["Also overridden by Alpha, no parent() here"]
    );
}

#[test]
fn block_lens_needs_an_override_of_the_same_block() {
    let root = tempfile::tempdir().unwrap();
    let embed = format!(
        "{EXTENDS}{{% block other %}}{{% embed 'card.html.twig' %}}{{% block buy %}}{{% endblock %}}{{% endembed %}}{{% endblock %}}"
    );
    let lenses = page_lenses(
        root.path(),
        &[
            ("custom/plugins/Mine/src", overriding("mine")),
            // The original is no collision.
            ("src/Storefront", PAGE.to_owned()),
            // A block of an embedded template only shares the name.
            ("custom/plugins/Alpha/src", embed),
        ],
    );
    assert_eq!(block_titles(&lenses), ["Open parent block"]);
}
