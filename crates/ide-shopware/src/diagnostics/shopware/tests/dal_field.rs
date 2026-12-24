use std::sync::Arc;

use swlsp_ide::inspections::test_support::{
    check_diagnostics, check_fix, fix_context, quick_fix_with_id,
};
use swlsp_ide::inspections::{SUGGESTION_FIX_ID, analyzer_inspection};
use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_lsp::{Context, Inspection, TextDocument};

use crate::dal_criteria::CriteriaEntities;
use crate::diagnostics::DalFieldAnalyzer;

const PHP: &str = "file:///project/src/Query.php";
const JS: &str = "file:///project/Resources/app/administration/src/example.js";

fn with_inspection(test: impl FnOnce(&dyn Inspection)) {
    let cache = tempfile::tempdir().unwrap();
    let dal = Arc::new(swlsp_shopware_dal::Index::new(cache.path(), None).unwrap());
    super::index_product_fields(&dal);
    dal.index(&ParsedFile::from_source("/project/SalesChannelProductDefinition.php", r"<?php
class SalesChannelProductDefinition extends ProductDefinition implements SalesChannelDefinitionInterface {
    protected function defineFields() {
        $fields = parent::defineFields();
        $fields->add(new CheapestPriceField('cheapest_price_blob', 'cheapestPrice'));
        return $fields;
    }
}")).unwrap();
    let inspection = analyzer_inspection(DalFieldAnalyzer(CriteriaEntities::new(dal.clone())));
    test(inspection.as_ref());
    dal.close().unwrap();
}

#[test]
fn paths_fix_only_the_typo_and_reject_stale_text() {
    with_inspection(|inspection| {
        for (uri, before) in [
            (
                PHP,
                r"<?php /* 🔎 */ new EqualsFilter('product.manufacturer.{|shopware.dal.unknown-field:nmae|}', 'nmae');",
            ),
            (
                PHP,
                r"<?php namespace Shop;
use Shopware\Core\Framework\DataAbstractionLayer\Search\Filter\EqualsFilter as Eq;
new Eq(value: 'nmae', field: 'manufacturer.{|shopware.dal.unknown-field:nmae|}');",
            ),
            (
                JS,
                "const criteria = new Criteria(); /* 🔎 */ criteria.addFilter(Criteria.equals('manufacturer.{|shopware.dal.unknown-field:nmae|}', 'nmae')); this.repositoryFactory.create('product').search(criteria);",
            ),
            (
                "file:///project/Listing.ts",
                "const c: Criteria = new Criteria().addAssociation('manufacturer').addFields('productNumber', 'manufacturer.{|shopware.dal.unknown-field:nmae|}'); this.repositoryFactory.create('product').search(c.setLimit(5));",
            ),
            (
                "file:///project/Component.vue",
                "<script>const c = new Criteria(); c.addFields(['manufacturer.{|shopware.dal.unknown-field:nmae|}']); this.repositoryFactory.create('product').search(c);</script>",
            ),
        ] {
            let (doc, problems) = check_diagnostics(inspection, uri, before);
            let problem = &problems[0];
            assert_eq!(
                problem.message,
                "Unknown DAL field 'nmae' on entity 'product_manufacturer'. Did you mean 'name'?"
            );
            let after = doc
                .source()
                .replace("manufacturer.nmae", "manufacturer.name");
            let fix = check_fix(inspection, uri, before, SUGGESTION_FIX_ID, &after);
            assert_eq!(fix.title, "Replace with 'name'");
            check_diagnostics(inspection, uri, &after);
            let mut context = fix_context(&doc, problem, &problem.fixes[0], None);
            context.document = Arc::new(TextDocument::new(uri, &after, 2));
            assert!(
                quick_fix_with_id(inspection, SUGGESTION_FIX_ID)
                    .as_rewrite()
                    .unwrap()
                    .build(&Context::background(), &context)
                    .is_err()
            );
        }
    });
}

#[test]
fn checks_each_criteria_scope_and_only_the_first_missing_segment() {
    with_inspection(|inspection| {
        let (_, problems) = check_diagnostics(
            inspection,
            "file:///project/Example.ts",
            r"
function load() {
    const criteria = new Criteria();
    criteria.addAssociation('{|shopware.dal.unknown-field:productNumber|}');
    criteria.addFields(['product.{|shopware.dal.unknown-field:manufcturer|}.bad', 'manufacturer.name']);
    criteria.addAggregation(Criteria.avg('name', 'manufacturer.{|shopware.dal.unknown-field:productNumber|}'));
    const child = criteria.getAssociation('manufacturer');
    child.addSorting(Criteria.sort('{|shopware.dal.unknown-field:linz|}', 'DESC'));
    return this.repositoryFactory.create('product').search(criteria);
}
function other() {
    const criteria = new Criteria();
    criteria.addGroupField('name');
    return this.repositoryFactory.create('product_manufacturer').search(criteria);
}",
        );
        assert!(problems[0].message.contains("association"));
        assert!(problems[1].message.contains("Did you mean 'manufacturer'?"));
        assert!(problems[3].fixes.is_empty(), "tied candidates");
        check_diagnostics(
            inspection,
            PHP,
            r"<?php
new \Shopware\Core\Framework\DataAbstractionLayer\Search\Filter\RangeFilter('product.{|shopware.dal.unknown-field:manufcturer|}.other', []);
new EqualsAnyFilter('product.{|shopware.dal.unknown-field:productNuber|}', []);
new EqualsAllFilter('product.{|shopware.dal.unknown-field:productNuber|}', []);",
        );
    });
}

#[test]
fn js_criteria_check_each_field_and_only_associations_on_child_criteria() {
    with_inspection(|inspection| {
        check_diagnostics(
            inspection,
            "file:///project/Component.vue",
            r#"
<script setup lang="ts">
const repo = this.repositoryFactory.create('product');
const c = new Shopware.Data.Criteria()
    .addAssociation('{|shopware.dal.unknown-field:productNumber|}')
    .addFields('productNumber', '{|shopware.dal.unknown-field:productNuber|}', 'manufacturer.name');
const child = c.getAssociation('manufacturer').setLimit(5);
child.addFields('name', '{|shopware.dal.unknown-field:productNumber|}');
c.getAssociationCriteria('manufacturer')?.addAssociation('{|shopware.dal.unknown-field:link|}');
repo.get(id, context, c.addAssociation('{|shopware.dal.unknown-field:manufcturer|}'));
</script>"#,
        );
    });
}

#[test]
fn only_php_filters_can_refer_to_sales_channel_fields() {
    with_inspection(|inspection| {
        check_diagnostics(
            inspection,
            PHP,
            r"<?php
new RangeFilter('product.cheapestPrice', []);
new RangeFilter('product.{|shopware.dal.unknown-field:unknownPrice|}', []);",
        );
        check_diagnostics(
            inspection,
            JS,
            r"
const criteria = new Criteria();
criteria.addGroupField('{|shopware.dal.unknown-field:cheapestPrice|}');
this.repositoryFactory.create('product').search(criteria);",
        );
    });
}

#[test]
fn computed_criteria_do_not_own_standalone_sorts_in_the_same_method() {
    with_inspection(|inspection| {
        check_diagnostics(
            inspection,
            JS,
            r"
const component = {
    loadCriteria() {
        const criteria = new Criteria();
        const childSort = Criteria.sort('name', 'ASC');
        criteria.getAssociation('manufacturer').addSorting(childSort);
        criteria.addGroupField('{|shopware.dal.unknown-field:productNuber|}');
        return criteria;
    },
    load() {
        return this.repositoryFactory.create('product').search(this.loadCriteria);
    }
};",
        );
    });
}

#[test]
fn skips_unproven_dynamic_incomplete_and_runtime_paths() {
    with_inspection(|inspection| {
        check_diagnostics(
            inspection,
            PHP,
            r#"<?php
use Other\EqualsFilter;
new EqualsFilter('product.wrong', true);
new OtherFilter('product.wrong', true);
new ContainsFilter('wrong', true);
new ContainsFilter('unknown.wrong', true);
new ContainsFilter('product.customFields.unknown', true);
new ContainsFilter('product.productNumber.unknown', true);
new ContainsFilter('product.other.unknown', true);
new ContainsFilter('product.wrong.' . $property, true);
new ContainsFilter("product.$field", true);
new ContainsFilter('product.wrong.', true);
new ContainsFilter('product.wrong"#,
        );
        check_diagnostics(
            inspection,
            JS,
            r"
const c = new Criteria();
c.addFilter(Criteria.equals('productNumber', 'missing'));
c.addSorting(Criteria.sort('other.missing'));
c.addFields(['translated.whatever', 'extensions.anything', 'customFields.unknown', 'manufacturer.', 'foo' + bar]);
c.getAssociation(dynamic).addFilter(Criteria.equals('bad', true));
this.repositoryFactory.create('product').search(c);
const unknown = new Criteria();
unknown.addGroupField('typo');
this.repositoryFactory.create('product' + postfix).search(unknown);
const shared = new Criteria();
shared.addGroupField('typo');
this.repositoryFactory.create('product').search(shared);
this.repositoryFactory.create('product_manufacturer').search(shared);
Criteria.equals('unknown', 1);",
        );
    });
}

#[test]
fn unscoped_entity_prefix_stays_silent_when_another_entity_has_same_scalar_field() {
    let cache = tempfile::tempdir().unwrap();
    let dal = Arc::new(swlsp_shopware_dal::Index::new(cache.path(), None).unwrap());
    super::index_product_fields(&dal);
    dal.index(&ParsedFile::from_source(
        "/project/OrderLineItemDefinition.php",
        r"<?php
class OrderLineItemDefinition extends EntityDefinition {
    public function getEntityName(): string { return 'order_line_item'; }
    protected function defineFields() {
        return new FieldCollection([new JsonField('product', 'product')]);
    }
}",
    ))
    .unwrap();
    let inspection = analyzer_inspection(DalFieldAnalyzer(CriteriaEntities::new(dal.clone())));
    check_diagnostics(
        inspection.as_ref(),
        PHP,
        r"<?php
new EqualsFilter('product.unknownSubkey', 1);
new EqualsFilter('product_manufacturer.{|shopware.dal.unknown-field:unknownSubkey|}', 1);",
    );
    dal.close().unwrap();
}

#[test]
fn duplicate_js_roots_require_agreement_on_the_association_target() {
    let cache = tempfile::tempdir().unwrap();
    let dal = Arc::new(swlsp_shopware_dal::Index::new(cache.path(), None).unwrap());
    super::index_product_fields(&dal);
    let inspection = analyzer_inspection(DalFieldAnalyzer(CriteriaEntities::new(dal.clone())));
    let source = r"
const c = new Criteria().addFields('productNuber', 'manufacturer.{|shopware.dal.unknown-field:nmae|}');
c.getAssociation('manufacturer').addFields('{|shopware.dal.unknown-field:nmae|}');
c.addAssociation('product.manufacturer.{|shopware.dal.unknown-field:link|}');
this.repositoryFactory.create('product').search(c);";
    for (field, agrees) in [
        ("new StringField('example', 'example')", true),
        (
            "new ManyToOneAssociationField('manufacturer', 'id', ManufacturerDefinition::class)",
            true,
        ),
        ("new JsonField('manufacturer', 'manufacturer')", false),
        (
            "new ManyToOneAssociationField('manufacturer', 'id', MissingDefinition::class)",
            false,
        ),
        (
            "new ManyToOneAssociationField('manufacturer', 'id', ProductDefinition::class)",
            false,
        ),
    ] {
        let extra = format!(
            "<?php class FixtureDefinition extends EntityDefinition {{
            const ENTITY_NAME = 'product';
            protected function defineFields() {{ return new FieldCollection([{field}]); }}
        }}"
        );
        dal.index(&ParsedFile::from_source(
            "/project/FixtureDefinition.php",
            extra,
        ))
        .unwrap();
        if agrees {
            check_diagnostics(inspection.as_ref(), JS, source);
        } else {
            let plain = source
                .replace("{|shopware.dal.unknown-field:", "")
                .replace("|}", "");
            check_diagnostics(inspection.as_ref(), JS, &plain);
        }
    }
    dal.close().unwrap();
}
