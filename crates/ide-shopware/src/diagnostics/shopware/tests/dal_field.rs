use std::sync::Arc;

use swlsp_ide::inspections::test_support::{
    check_diagnostics, check_fix, fix_context, quick_fix_with_id,
};
use swlsp_ide::inspections::{SUGGESTION_FIX_ID, analyzer_inspection};
use swlsp_lsp::{Context, Inspection, TextDocument};
use swlsp_lsp_protocol::{DiagnosticSeverity, DiagnosticTag};
use swlsp_store::{Indexer, ParsedFile};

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

#[test]
fn filter_choices_use_the_resolved_terminal_field_across_php_and_administration() {
    use crate::inspections::{CHANGE_FILTER_CHOICE, filter_inspection};
    let cache = tempfile::tempdir().unwrap();
    let dal = Arc::new(swlsp_shopware_dal::Index::new(cache.path(), None).unwrap());
    let php = swlsp_php::PhpIndex::open(cache.path().join("php"), None).unwrap();
    super::app_script_writer::choice::index(&dal, &php);
    let mut entities = CriteriaEntities::new(dal.clone());
    entities.catalog = Arc::new(crate::dal_criteria::Catalog::with_php(
        dal.clone(),
        None,
        Some(php.clone()),
    ));
    let inspection = filter_inspection(DalFieldAnalyzer(entities));
    let inspection = inspection.as_ref();
    for (uri, source) in [
        (
            PHP,
            r"<?php /* 🔎 */
use Shopware\Core\Framework\DataAbstractionLayer\Search\Filter\EqualsFilter as Eq;
new Eq(value: {|shopware.dal.invalid-filter-choice:'dratf'|},field:'listing.children.state');
new Eq('listing.state','draft');",
        ),
        (
            JS,
            "/* 🔎 */ const c = new Criteria(); c.addFilter(Criteria.equalsAny('children.state', [dynamic, 'draft', {|shopware.dal.invalid-filter-choice:'dratf'|}])); this.repositoryFactory.create('listing').search(c);",
        ),
        (
            "file:///project/View.vue",
            "<script>const c = new Criteria(); c.addFilter(Criteria.equals('state', {|shopware.dal.invalid-filter-choice:'dratf'|})); this.repositoryFactory.create('listing').search(c);</script>",
        ),
    ] {
        let (doc, problems) = check_diagnostics(inspection, uri, source);
        let problem = &problems[0];
        assert_eq!(
            problem.message,
            "Field 'listing.state' expects one of 'archived', 'draft', 'live'."
        );
        let after = doc.source().replace("'dratf'", "'draft'");
        let presentation = check_fix(inspection, uri, source, CHANGE_FILTER_CHOICE, &after);
        assert_eq!(presentation.title, "Use 'draft'");
        assert!(!presentation.preferred);
        check_diagnostics(inspection, uri, &after);
        let mut fix = fix_context(&doc, problem, &problem.fixes[0], None);
        fix.document = Arc::new(TextDocument::new(uri, &after, 2));
        let action = quick_fix_with_id(inspection, CHANGE_FILTER_CHOICE);
        let rewrite = action.as_rewrite().unwrap();
        assert!(!rewrite.supports_fix_all());
        assert!(rewrite.build(&Context::background(), &fix).is_err());
    }
    check_diagnostics(
        inspection,
        PHP,
        r"<?php
new EqualsAnyFilter('listing.level', [10, '20', {|shopware.dal.invalid-filter-choice:15|}, {|shopware.dal.invalid-filter-choice:'many'|}, null, $x]);
new NotEqualsFilter('listing.basis', {|shopware.dal.invalid-filter-choice:'gorss'|});
new NotEqualsAnyFilter('listing.state', ['live', {|shopware.dal.invalid-filter-choice:'unknown'|}]);
new ContainsFilter('listing.state', 'dra');
new RangeFilter('listing.level', ['gt'=>12]);
new EqualsFilter('listing.hint','future');
new EqualsFilter('listing.unresolved','future');
new EqualsFilter('listing.uncertain','future');
new EqualsFilter('listing.state', null);
new EqualsFilter('listing.state', 'a'.$suffix);
new EqualsFilter('listing.state', $value);
new EqualsFilter('listing.state', State::Live->value);
new EqualsFilter('state', 'dratf');
new \Other\EqualsFilter('listing.state','dratf');",
    );
    check_diagnostics(
        inspection,
        JS,
        r#"const c = new Criteria();
c.addFilter(Criteria.equals('state', "dra" + suffix));
c.addFilter(Criteria.equalsAny('state', [prefix + "a", "b" + suffix, maybe(), null]));
c.addFilter(Criteria.contains('state','dra'));
c.addFilter(Criteria.equals('hint','unknown'));
c.addFilter(Criteria.equalsAny('level', ["10", 20, {|shopware.dal.invalid-filter-choice:12|}]));
this.repositoryFactory.create('listing').search(c);"#,
    );
    php.close().unwrap();
    dal.close().unwrap();
}

#[allow(clippy::field_reassign_with_default)]
fn with_deprecated_fields(minimum: Option<(i64, i64, i64)>, test: impl FnOnce(&dyn Inspection)) {
    let cache = tempfile::tempdir().unwrap();
    let dal = Arc::new(swlsp_shopware_dal::Index::new(cache.path(), None).unwrap());
    super::index_deprecated_fields(&dal);
    let mut criteria = CriteriaEntities::new(dal.clone());
    if let Some((major, minor, patch)) = minimum {
        let mut version = swlsp_shopware::ResolvedVersion::default();
        version.known = true;
        version.version.major = major;
        version.version.minor = minor;
        version.version.patch = patch;
        criteria.versions = version.into();
    }
    let inspection = crate::inspections::filter_inspection(DalFieldAnalyzer(criteria));
    test(inspection.as_ref());
    dal.close().unwrap();
}

#[test]
fn deprecated_fields_name_the_replacement_and_rename_only_equal_types() {
    with_deprecated_fields(Some((6, 7, 14)), |inspection| {
        const BEFORE: &str = r"<?php
new EqualsFilter('channel.{|shopware.dal.deprecated-field:ipWhitelist|}', null);
new EqualsFilter('channel.ipAllowlist', null);";
        let (doc, problems) = check_diagnostics(inspection, PHP, BEFORE);
        assert_eq!(
            problems[0].message,
            "DAL field 'ipWhitelist' on entity 'channel' is deprecated since 6.7.13 and will be removed in 6.8. Use 'ipAllowlist' instead."
        );
        assert_eq!(problems[0].severity, Some(DiagnosticSeverity::WARNING));
        assert_eq!(problems[0].tags, [DiagnosticTag::DEPRECATED]);
        let after = doc.source().replace("ipWhitelist", "ipAllowlist");
        check_fix(inspection, PHP, BEFORE, SUGGESTION_FIX_ID, &after);

        let (_, problems) = check_diagnostics(
            inspection,
            PHP,
            r"<?php
new EqualsAnyFilter('channel.{|shopware.dal.deprecated-field:states|}', []);
new EqualsFilter('channel.{|shopware.dal.deprecated-field:vat|}', '');
new EqualsFilter('channel.{|shopware.dal.deprecated-field:kind|}.name', '');
new EqualsFilter('channel.{|shopware.dal.deprecated-field:kind|}.{|shopware.dal.unknown-field:nme|}', '');
new EqualsFilter('vat', '');",
        );
        assert!(problems[1].message.ends_with("will be removed in 6.8."));
        assert!(problems[2].message.starts_with("DAL association 'kind'"));
        assert!(problems[..4].iter().all(|problem| problem.fixes.is_empty()));
    });
}

#[test]
fn deprecated_fields_in_administration_criteria() {
    with_deprecated_fields(None, |inspection| {
        let (_, problems) = check_diagnostics(
            inspection,
            JS,
            "const criteria = new Criteria();
criteria.addAssociation('{|shopware.dal.deprecated-field:kind|}');
criteria.addFilter(Criteria.equals('{|shopware.dal.deprecated-field:ipWhitelist|}', null));
criteria.addFields('type', '{|shopware.dal.deprecated-field:ipWhitelist|}');
this.repositoryFactory.create('channel').search(criteria);",
        );
        assert!(problems[0].fixes.is_empty());
        assert_eq!(problems[1].fixes.len(), 1);
        // The caller reads the selected field by its name.
        assert!(problems[2].fixes.is_empty());
    });
}

#[test]
fn deprecated_fields_are_hints_while_older_versions_need_them() {
    with_deprecated_fields(Some((6, 7, 12)), |inspection| {
        let (_, problems) = check_diagnostics(
            inspection,
            PHP,
            r"<?php
new EqualsFilter('channel.{|shopware.dal.deprecated-field:ipWhitelist|}', null);
new EqualsFilter('channel.{|shopware.dal.deprecated-field:states|}', null);",
        );
        assert_eq!(problems[0].severity, Some(DiagnosticSeverity::HINT));
        assert!(problems[0].fixes.is_empty());
        assert_eq!(problems[1].severity, Some(DiagnosticSeverity::WARNING));
    });
}
