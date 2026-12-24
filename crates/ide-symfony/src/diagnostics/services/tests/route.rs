use swlsp_lsp_protocol::{DiagnosticSeverity, DiagnosticTag};
use swlsp_symfony::RouteIndexer;

use super::*;
use crate::diagnostics::services::RouteAnalyzer;
use crate::diagnostics::test_support::check_problems;

struct Fixture {
    _dir: tempfile::TempDir,
    analyzer: RouteAnalyzer,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let routes = RouteIndexer::new(dir.path().join("routes"), None).unwrap();
    routes
        .index(&ParsedFile::new(
            "/project/config/routes.yaml",
            br"product.show:
  path: /products/{id}
  controller: App\Controller\ProductController::show
product.legacy_method:
  path: /products/legacy-method
  controller: App\Controller\ProductController::legacy
product.legacy_class:
  path: /products/legacy-class
  controller: App\Controller\LegacyController::show
product.legacy_service:
  path: /products/legacy-service
  controller: app.legacy_controller:show
"
            .to_vec(),
        ))
        .unwrap();
    let class_path = dir.path().join("Controllers.php");
    let class_source = r"<?php
namespace App\Controller;
class ProductController {
    public function show(): void {}
    /** @deprecated Use show instead. */
    public function legacy(): void {}
}
/** @deprecated Use ProductController instead. */
class LegacyController {
    public function show(): void {}
}
interface RouteAware {
    /** @param string $route #Route */
    public function open(string $route): void;
}
class RouteConsumer implements RouteAware {
    public function open(string $route): void {}
}
";
    std::fs::write(&class_path, class_source).unwrap();
    let php = php_index(&dir.path().join("php"), &[(&p(&class_path), class_source)]);
    let services = service_index(
        &dir.path().join("services"),
        Some(&php),
        &[(
            "/project/config/services.yaml",
            "services:\n  app.legacy_controller:\n    class: App\\Controller\\LegacyController\n",
        )],
    );
    Fixture {
        _dir: dir,
        analyzer: RouteAnalyzer::new(Some(Arc::new(routes)), Some(services), Some(php)),
    }
}

#[test]
fn route_diagnostics_for_php_and_twig() {
    let fixture = fixture();
    let tests = [
        (
            "file:///project/Controller.php",
            "<?php $this->redirectToRoute('product.show', ['id' => $id]);",
        ),
        (
            "file:///project/Controller.php",
            "<?php $this->generateUrl('{|symfony.route.missing:product.missing|}');",
        ),
        (
            "file:///project/view.twig",
            "{{ path('product.show', {id: id}) }}",
        ),
        (
            "file:///project/view.twig",
            "{{ url('{|symfony.route.missing:product.missing|}') }}",
        ),
        (
            "file:///project/view.twig",
            "{% if app.request.attributes.get('_route') == 'product.show' %}{% endif %}",
        ),
        (
            "file:///project/view.twig",
            "{% if app.request.attributes.get('_route') in ['{|symfony.route.missing:product.missing|}'] %}{% endif %}",
        ),
        (
            "file:///project/view.twig",
            "{% if app.request.attributes.get('_route') starts with 'product.missing' %}{% endif %}",
        ),
        (
            "file:///project/view.twig",
            "{{ path(\"product.#{kind}\") }}",
        ),
        (
            "file:///project/view.twig",
            r"{{ path('App\\Controller\\ProductController::show') }}",
        ),
    ];
    for (uri, source) in tests {
        let (_, problems) = check_problems(&fixture.analyzer, uri, source);
        for problem in &problems {
            assert_eq!(problem.message, "Route 'product.missing' not found");
            assert_eq!(problem.source, "symfony");
        }
    }
}

#[test]
fn route_diagnostics_include_typo_suggestions_and_precise_range() {
    let fixture = fixture();
    let (_, problems) = check_problems(
        &fixture.analyzer,
        "file:///project/Controller.php",
        "<?php $this->generateUrl('{|symfony.route.missing:product.sho|}');",
    );
    assert!(suggestions(&problems[0]).contains(&"product.show".to_owned()));
}

#[test]
fn route_diagnostics_validate_inherited_phpdoc_assistant_references() {
    let fixture = fixture();
    let (_, problems) = check_problems(
        &fixture.analyzer,
        "file:///project/src/Usage.php",
        r"<?php
namespace App\Controller;
function open(RouteConsumer $consumer): void {
    $consumer->open('{|symfony.route.missing:product.sho|}');
}",
    );
    assert!(suggestions(&problems[0]).contains(&"product.show".to_owned()));
}

#[test]
fn twig_route_comparison_diagnostics_include_typo_suggestion() {
    let fixture = fixture();
    let (_, problems) = check_problems(
        &fixture.analyzer,
        "file:///project/view.twig",
        "{% if app.request.attributes.get('_route') is same as('{|symfony.route.missing:product.sho|}') %}{% endif %}",
    );
    assert!(suggestions(&problems[0]).contains(&"product.show".to_owned()));
}

#[test]
fn route_diagnostics_mark_deprecated_controller_actions() {
    let fixture = fixture();
    let tests = [
        (
            "file:///project/Consumer.php",
            "<?php $this->generateUrl('{|symfony.controller.deprecated:product.legacy_method|}');",
        ),
        (
            "file:///project/view.twig",
            "{{ path('{|symfony.controller.deprecated:product.legacy_class|}') }}",
        ),
        (
            "file:///project/view.twig",
            "{{ path('{|symfony.controller.deprecated:product.legacy_service|}') }}",
        ),
    ];
    for (uri, source) in tests {
        let (_, problems) = check_problems(&fixture.analyzer, uri, source);
        assert_eq!(problems[0].severity, Some(DiagnosticSeverity::HINT));
        assert_eq!(problems[0].tags, vec![DiagnosticTag::DEPRECATED]);
    }
}

#[test]
fn route_parameter_diagnostics_and_fixes_share_php_twig_and_app_script_rules() {
    use swlsp_ide::inspections::{
        REWRITE_NODE_FIX_ID,
        test_support::{check_diagnostics, check_fix},
    };
    let dir = tempfile::tempdir().unwrap();
    let mut routes = RouteIndexer::new(dir.path(), None).unwrap();
    routes.twig_calls.additional = Some(swlsp_twig::script_route_parameter);
    routes
        .index(&ParsedFile::new(
            "/project/config/routes.yaml",
            br"detail:
  path: /detail/{productId}/{page}/{mode?full}
  defaults: { page: 1 }
two:
  path: /{categoryId}/{productId}
"
            .to_vec(),
        ))
        .unwrap();
    let routes = Arc::new(routes);
    let inspection = crate::inspections::new_controller(Some(routes.clone()), None, None);
    let php = "file:///project/Controller.php";
    let twig = "file:///project/view.twig";
    let script = "file:///project/Resources/scripts/storefront-test/test.twig";
    for (uri, before, after) in [
        (
            twig,
            "{{ path(name={|symfony.route.parameter-missing:'detail'|}) }}",
            "{{ path(name='detail', parameters={'productId': productId}) }}",
        ),
        (
            php,
            "<?php $this->generateUrl(route: {|symfony.route.parameter-missing:'detail'|});",
            "<?php $this->generateUrl(route: 'detail', parameters: ['productId' => $productId]);",
        ),
        (
            script,
            "{% set r = services.response.redirect('detail', {|symfony.route.parameter-missing:{}|}) %}",
            "{% set r = services.response.redirect('detail', {'productId': productId}) %}",
        ),
        (
            script,
            "{% do services.response.redirect(parameters: {'{|symfony.route.parameter-typo:prodcutId|}': id}, route: 'detail') %}",
            "{% do services.response.redirect(parameters: {'productId': id}, route: 'detail') %}",
        ),
        (
            twig,
            "{{ path({|symfony.route.parameter-missing:'detail'|}) }}",
            "{{ path('detail', {'productId': productId}) }}",
        ),
        (
            twig,
            "{{ url('detail', {{|symfony.route.parameter-typo:productID|}: x, page: p}) }}",
            "{{ url('detail', {productId: x, page: p}) }}",
        ),
        (
            twig,
            "{{ seoUrl('detail', {{|symfony.route.parameter-typo:prodctId|}}) }}",
            "{{ seoUrl('detail', {productId: prodctId}) }}",
        ),
        (
            twig,
            "{{ path('two', {|symfony.route.parameter-missing:{\n  q: 1,\n}|}) }}",
            "{{ path('two', {\n  'categoryId': categoryId, 'productId': productId,\n  q: 1,\n}) }}",
        ),
        (
            php,
            "<?php $this->redirectToRoute({|symfony.route.parameter-missing:'detail'|});",
            "<?php $this->redirectToRoute('detail', ['productId' => $productId]);",
        ),
        (
            php,
            "<?php $router->generate(parameters: ['{|symfony.route.parameter-typo:prodcutId|}' => $id], name: 'detail');",
            "<?php $router->generate(parameters: ['productId' => $id], name: 'detail');",
        ),
        (
            php,
            "<?php $this->generateUrl('detail', {|symfony.route.parameter-missing:['q' => $q]|});",
            "<?php $this->generateUrl('detail', ['productId' => $productId, 'q' => $q]);",
        ),
    ] {
        check_diagnostics(inspection.as_ref(), uri, before);
        let fix = check_fix(inspection.as_ref(), uri, before, REWRITE_NODE_FIX_ID, after);
        assert!(!fix.preferred);
        assert!(fix.title.contains("productId"));
        check_diagnostics(inspection.as_ref(), uri, after);
    }
    for (uri, source) in [
        (
            php,
            "<?php $this->generateUrl(route: 'detail', parameters: PARAMS);",
        ),
        (
            php,
            "<?php $router->generate('detail', $params); $this->generateUrl('detail', [...$query]);",
        ),
        (php, "<?php $router->generate('detail', [$key => 1]);"),
        (
            twig,
            "{{ path('detail', {productId, random: 1, prodcutId: 2}) }}",
        ),
        (
            twig,
            "{{ url('detail', {(key): 4}) }} {{ seoUrl('detail', params) }}",
        ),
        (twig, "{{ path('detail', {q: 3}|merge(other)) }}"),
        (
            twig,
            "{{ app.request.attributes.get('_route') == 'detail' }}",
        ),
        (
            twig,
            "{{ path('detail', {productId: value, page: 2, _fragment: 'x'}) }}",
        ),
        (twig, "{% do services.response.redirect('detail', {}) %}"),
        (
            script,
            "{% do services.response.redirect('detail', params) %}",
        ),
        (
            twig,
            "{{ url('detail', {|symfony.route.parameter-missing:{prodcutId: 1, productID: 2}|}) }}",
        ),
    ] {
        check_diagnostics(inspection.as_ref(), uri, source);
    }
    // The same action must not apply to a newer document, even when the
    // empty map still occupies the same byte range.
    use swlsp_ide::inspections::test_support::{document, fix_context, inspect, quick_fix_with_id};
    let doc = document(script, "{% do services.response.redirect('detail', {}) %}");
    let issues = inspect(inspection.as_ref(), &doc);
    let mut fix = fix_context(&doc, &issues[0], &issues[0].fixes[0], None);
    fix.document = Arc::new(swlsp_lsp::TextDocument::new(script, doc.source(), 2));
    let action = quick_fix_with_id(inspection.as_ref(), REWRITE_NODE_FIX_ID);
    assert!(
        action
            .as_rewrite()
            .unwrap()
            .build(&swlsp_lsp::Context::background(), &fix)
            .is_err()
    );
    routes.close().unwrap();
}
