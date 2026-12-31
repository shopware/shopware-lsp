use std::sync::Arc;

use swlsp_ide::inspections::test_support::{check_diagnostics, check_fix};
use swlsp_ide::inspections::{REWRITE_NODE_FIX_ID, analyzer_inspection};
use swlsp_lsp::Inspection;
use swlsp_lsp_protocol::DiagnosticSeverity;
use swlsp_store::{Indexer, ParsedFile};

use crate::dal_criteria::CriteriaEntities;
use crate::diagnostics::PrimaryOrderAnalyzer;

const PHP: &str = "file:///project/src/Reader.php";
const TWIG: &str = "file:///project/src/Resources/views/storefront/finish.html.twig";
const ADMIN: &str = "file:///project/src/Resources/app/administration/src/order.html.twig";
const JS: &str = "file:///project/src/Resources/app/administration/src/order.js";
const VUE: &str = "file:///project/src/Resources/app/administration/src/order.vue";

#[allow(clippy::field_reassign_with_default)]
fn with_inspection(field: &str, minimum: Option<i64>, test: impl FnOnce(&dyn Inspection)) {
    let cache = tempfile::tempdir().unwrap();
    let dal = Arc::new(swlsp_shopware_dal::Index::new(cache.path(), None).unwrap());
    dal.index(&ParsedFile::from_source(
        "/project/OrderDefinition.php",
        format!(
            "<?php
class OrderDefinition extends EntityDefinition {{
    const ENTITY_NAME = 'order';
    protected function defineFields() {{ return new FieldCollection([new StringField('x', '{field}')]); }}
}}"
        )
        .as_str(),
    ))
    .unwrap();
    let php = swlsp_php::PhpIndex::open(cache.path().join("php"), None).unwrap();
    php.index(&ParsedFile::from_source(
        "/project/Entities.php",
        r"<?php
namespace Shopware\Core\Checkout\Order {
    class OrderEntity {
        public function getDeliveries(): ?\Items {}
        public function getTransactions(): ?\Items {}
    }
}
namespace Shopware\Core\Checkout\Cart {
    class Cart {
        public function getDeliveries(): \Items {}
        public function getTransactions(): \Items {}
    }
}",
    ))
    .unwrap();
    let mut criteria = CriteriaEntities::new(dal.clone());
    if let Some(patch) = minimum {
        let mut version = swlsp_shopware::ResolvedVersion::default();
        version.known = true;
        version.version.major = 6;
        version.version.minor = 7;
        version.version.patch = patch;
        criteria.versions = version.into();
    }
    let inspection = analyzer_inspection(PrimaryOrderAnalyzer {
        criteria,
        php: Some(php.clone()),
    });
    test(inspection.as_ref());
    dal.close().unwrap();
    php.close().unwrap();
}

fn mark(source: &str) -> String {
    source.replace("{|", "{|shopware.order.primary-reference:")
}

#[test]
fn replaces_the_first_delivery_and_the_last_transaction() {
    with_inspection("primaryOrderTransaction", Some(1), |inspection| {
        for (uri, before, after) in [
            (
                PHP,
                r"<?php use Shopware\Core\Checkout\Order\OrderEntity;
function read(?OrderEntity $order) { return $order?->{|getTransactions()?->last()|}?->getId(); }",
                "$order?->getPrimaryOrderTransaction()?->getId()",
            ),
            (
                PHP,
                r"<?php use Shopware\Core\Checkout\Order\OrderEntity;
function read(OrderEntity $order) { return $order->{|getDeliveries()->first()|}; }",
                "$order->getPrimaryOrderDelivery();",
            ),
            (
                TWIG,
                "{% set transaction = page.order.{|transactions.last|} %}",
                "= page.order.primaryOrderTransaction %}",
            ),
            (
                TWIG,
                "{{ order.{|transactions|last|}.customFields.a }}",
                "{{ order.primaryOrderTransaction.customFields.a }}",
            ),
            (
                TWIG,
                "{{ order.{|deliveries.first()|}.id }}",
                "{{ order.primaryOrderDelivery.id }}",
            ),
            (
                ADMIN,
                r#"<sw-x :delivery="order.{|deliveries.first()|}" />"#,
                r#":delivery="order.primaryOrderDelivery""#,
            ),
            (
                JS,
                "const a = this.order?.{|deliveries?.[0]|} ?? null;",
                "this.order?.primaryOrderDelivery ?? null;",
            ),
            (
                JS,
                "const a = this.order.{|transactions[this.order.transactions.length - 1]|};",
                "= this.order.primaryOrderTransaction;",
            ),
            (
                VUE,
                "<script>const a = order.{|transactions.at(-1)|};</script>",
                "= order.primaryOrderTransaction;",
            ),
        ] {
            let before = mark(before);
            let (document, problems) = check_diagnostics(inspection, uri, &before);
            assert_eq!(problems[0].severity, Some(DiagnosticSeverity::INFORMATION));
            let range = problems[0].range;
            let replacement = if uri == PHP { "()" } else { "" };
            let source = document.source();
            let name = if source[range].to_lowercase().contains("deliver") {
                "rimaryOrderDelivery"
            } else {
                "rimaryOrderTransaction"
            };
            let prefix = if uri == PHP { "getP" } else { "p" };
            let fixed = format!(
                "{}{prefix}{name}{replacement}{}",
                &source[..usize::from(range.start())],
                &source[usize::from(range.end())..]
            );
            assert!(fixed.contains(after), "{fixed}");
            let fix = check_fix(inspection, uri, &before, REWRITE_NODE_FIX_ID, &fixed);
            assert!(!fix.preferred);
            check_diagnostics(inspection, uri, &fixed);
        }
    });
}

#[test]
fn the_first_transaction_has_no_fix() {
    with_inspection("primaryOrderTransaction", None, |inspection| {
        for (uri, source) in [
            (
                PHP,
                r"<?php function read(\Shopware\Core\Checkout\Order\OrderEntity $order) { return $order->{|getTransactions()?->first()|}; }",
            ),
            (TWIG, "{{ order.{|transactions.first|}.id }}"),
            (JS, "order.{|transactions[0]|}.id;"),
        ] {
            let (_, problems) = check_diagnostics(inspection, uri, &mark(source));
            assert!(problems[0].fixes.is_empty());
            assert!(problems[0].message.contains("oldest payment attempt"));
        }
    });
}

#[test]
fn ignores_other_values_and_handled_versions() {
    with_inspection("primaryOrderTransaction", None, |inspection| {
        for (uri, source) in [
            (
                PHP,
                r"<?php use Shopware\Core\Checkout\{Cart\Cart, Order\OrderEntity};
function read(Cart $cart, Cart|OrderEntity $both, $unknown, OrderEntity $order) {
    $cart->getDeliveries()->first();
    $both->getDeliveries()->first();
    $unknown->getDeliveries()->first();
    $order->getDeliveries()->last();
    $order->getPrimaryOrderDelivery() ?? $order->getDeliveries()->first();
    if (Feature::isActive('v6.8.0.0')) { return $order; } else { return $order->getTransactions()->last(); }
}",
            ),
            (
                TWIG,
                "{% if feature('v6.8.0.0') %}{{ order.primaryOrderTransaction.id }}{% else %}{{ order.transactions|last.id }}{% endif %}
{# order.transactions.last #}{{ cart.deliveries.first.id }}{{ order.transactions.lastName }}<p>order.deliveries.first</p>
{{ order.primaryOrderDelivery ?? order.deliveries.first }}",
            ),
            (
                JS,
                "// order.deliveries[0]\norder.deliveries[0] = a; order.transactions[1]; order.transactions[index]; order.deliveries.first(4); order.transactions.length; orders.deliveries[0]; x = order.primaryOrderDelivery || order.deliveries[0];",
            ),
        ] {
            check_diagnostics(inspection, uri, source);
        }
        check_diagnostics(
            inspection,
            JS,
            &mark(
                "class A { a() { if (!Shopware.Feature.isActive('v6.8.0.0')) { for (const x of y) { z(); } return this.order.transactions.last(); } return this.order.primaryOrderTransaction; }
b() { if (Shopware.Feature.isActive('v6.8.0.0')) { return a; } else { return this.order.deliveries[0]; } }
c() { return this.order.{|deliveries[0]|}; } }",
            ),
        );
    });
    // The installed Shopware does not have the reference.
    with_inspection("other", None, |inspection| {
        check_diagnostics(inspection, JS, "order.deliveries[0].id;");
    });
}

#[test]
fn is_a_hint_while_the_extension_supports_versions_without_the_reference() {
    with_inspection("primaryOrderTransaction", Some(0), |inspection| {
        let source = mark("order.{|deliveries[0]|}.id;");
        let (_, problems) = check_diagnostics(inspection, JS, &source);
        assert_eq!(problems[0].severity, Some(DiagnosticSeverity::HINT));
        assert!(problems[0].fixes.is_empty());
    });
}
