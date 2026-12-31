use swlsp_parser_js::{query as jsquery, syntax as js};
use swlsp_parser_php::{query as phpquery, syntax as php};
use swlsp_parser_twig::{query as twigquery, syntax as twig};
use swlsp_store::{Indexer, ParsedFile, PreparingIndexer};
use swlsp_syntax::SyntaxNode;

use super::*;

fn find(
    root: &SyntaxNode,
    kind: swlsp_syntax::Kind,
    value: impl Fn(&SyntaxNode) -> bool,
) -> SyntaxNode {
    root.descendants()
        .filter(|node| node.kind() == kind)
        .find(value)
        .expect("literal")
}

#[test]
fn dal_reference_contexts() {
    let js_root = swlsp_parser_js::parse("Shopware.Service('repositoryFactory').create('product')")
        .tree
        .root();
    let entity = find(&js_root, js::JS_STRING, |node| {
        jsquery::string_value(node) == "product"
    });
    assert!(is_js_entity_reference(&entity));

    // Completion starts in the empty string, but it names no entity yet.
    let js_root = swlsp_parser_js::parse("this.repositoryFactory.create('')")
        .tree
        .root();
    let empty = find(&js_root, js::JS_STRING, |_| true);
    assert!(is_js_entity_reference(&empty));
    assert_eq!(js_entity_reference_at(&empty), None);

    for (source, kind) in [
        (
            "Shopware.EntityDefinition.get('product')",
            JsEntityReferenceKind::DefinitionGet,
        ),
        (
            "const { EntityDefinition } = Shopware; EntityDefinition.has('product')",
            JsEntityReferenceKind::DefinitionHas,
        ),
        (
            "this.EntityDefinition.get('product')",
            JsEntityReferenceKind::DefinitionGet,
        ),
    ] {
        let root = swlsp_parser_js::parse(source).tree.root();
        let literal = jsquery::nodes(&root, &[js::JS_STRING]).remove(0);
        let reference = js_entity_reference_at(&literal).expect(source);
        assert_eq!(reference.name, "product");
        assert_eq!(reference.kind, kind, "{source}");
    }

    let php_root = swlsp_parser_php::parse("<?php new EqualsFilter('manufacturerId', $id);")
        .tree
        .root();
    let php_string = find(&php_root, php::PHP_STRING, |node| {
        phpquery::string_value(node) == "manufacturerId"
    });
    assert!(is_php_field_reference(&php_string));

    let twig_root = swlsp_parser_twig::parse(
        "{% set products = services.repository.search('product', hook.request) %}",
    )
    .tree
    .root();
    let twig_entity = find(&twig_root, twig::TWIG_LITERAL_STRING, |node| {
        twigquery::string_value(node).as_deref() == Some("product")
    });
    assert!(is_twig_entity_reference(&twig_entity));
}

#[test]
fn javascript_criteria_field_reference_contexts() {
    for (source, key, kind) in [
        (
            "Criteria.equals('manufacturer.name', value)",
            "manufacturer.name",
            JsFieldReferenceKind::Field,
        ),
        (
            "Criteria.equalsAny('id', ids)",
            "id",
            JsFieldReferenceKind::Field,
        ),
        (
            "Criteria.sort('createdAt', 'DESC')",
            "createdAt",
            JsFieldReferenceKind::Field,
        ),
        (
            "Criteria.max('latest', 'createdAt')",
            "createdAt",
            JsFieldReferenceKind::Field,
        ),
        (
            "criteria.addAssociation('manufacturer.media')",
            "manufacturer.media",
            JsFieldReferenceKind::Association,
        ),
        (
            "criteria.getAssociation('prices')",
            "prices",
            JsFieldReferenceKind::Association,
        ),
        (
            "criteria.addFields('name', 'active')",
            "active",
            JsFieldReferenceKind::Field,
        ),
        ("Criteria.not('AND', [])", "AND", JsFieldReferenceKind::None),
        (
            "Criteria.max('aggregation-name', dynamicField)",
            "aggregation-name",
            JsFieldReferenceKind::None,
        ),
        (
            "other.sort('createdAt')",
            "createdAt",
            JsFieldReferenceKind::None,
        ),
    ] {
        let root = swlsp_parser_js::parse(source).tree.root();
        let literal = find(&root, js::JS_STRING, |node| {
            jsquery::string_value(node) == key
        });
        assert_eq!(js_field_reference_at(&literal), kind, "{source}");
    }
}

#[test]
fn javascript_criteria_field_reference_segment() {
    let source = "Criteria.equals('manufacturer.media.url', value)";
    let root = swlsp_parser_js::parse(source).tree.root();
    let literal = jsquery::nodes(&root, &[js::JS_STRING]).remove(0);
    for (needle, name, association) in [
        ("manufacturer", "manufacturer", true),
        ("media", "media", true),
        ("url", "url", false),
    ] {
        let offset = (source.find(needle).unwrap() + 1) as u32;
        assert_eq!(
            js_field_reference_segment(&literal, offset),
            (name.to_owned(), association)
        );
    }
}

fn index(source: &str, path: &str, idx: &Index) {
    idx.index(&ParsedFile::new(path, source.as_bytes().to_vec()))
        .expect("index");
}

#[test]
fn index_entity_definition_fields_and_associations() {
    let directory = tempfile::tempdir().unwrap();
    let idx = Index::new(directory.path(), None).unwrap();
    let source = "<?php
class ProductDefinition extends EntityDefinition
{
    public const ENTITY_NAME = 'product';

    public function getEntityName(): string
    {
        return self::ENTITY_NAME;
    }

    public function isInheritanceAware(): bool
    {
        return true;
    }

    protected function defineFields(): FieldCollection
    {
\t\treturn new FieldCollection([
\t\t\tnew IdField('id', 'id'),
\t\t\tnew VersionField(),
\t\t\tnew FkField('manufacturer_id', 'manufacturerId', ManufacturerDefinition::class),
\t\t\tnew ManyToOneAssociationField('manufacturer', 'manufacturer_id', ManufacturerDefinition::class),
\t\t\tnew TranslatedField('name'),
\t\t\t(new StringField('runtime_label', 'runtimeLabel'))->addFlags(new Runtime()),
\t\t]);
    }
}";
    index(
        source,
        "/project/src/Core/Content/Product/ProductDefinition.php",
        &idx,
    );

    let definitions = idx.definition("product").unwrap();
    assert_eq!(definitions.len(), 1);
    let product = &definitions[0];
    assert_eq!(product.class, "ProductDefinition");
    assert_eq!(product.kind, "entity");
    assert!(product.version_aware);
    assert!(product.inheritance_aware);
    // The declared fields, then the timestamps every entity has.
    assert_eq!(product.fields.len(), 8);
    assert_eq!(product.fields[6].name, "createdAt");
    assert_eq!(product.fields[6].storage_name, "created_at");
    assert_eq!(product.fields[7].name, "updatedAt");
    // They have no declaration, so they point at the entity name.
    assert_eq!(product.fields[6].range, product.name_range);
    assert!(product.fields[0].primary);
    assert!(product.fields[0].stored);
    assert_eq!(product.fields[1].name, "versionId");
    assert_eq!(product.fields[1].storage_name, "version_id");
    assert!(product.fields[1].primary);
    assert_eq!(product.fields[2].name, "manufacturerId");
    assert_eq!(product.fields[2].storage_name, "manufacturer_id");
    assert_eq!(product.fields[3].name, "manufacturer");
    assert!(product.fields[3].association);
    assert!(!product.fields[3].stored);
    assert!(!product.fields[4].stored);
    assert!(!product.fields[5].stored);
    let fields = idx.field_definitions("manufacturer", true).unwrap();
    assert_eq!(fields.len(), 1);
    assert_eq!(fields[0].entity, "product");
    assert_eq!(fields[0].field.type_, "ManyToOneAssociationField");

    idx.close().unwrap();
    let idx = Index::new(directory.path(), None).unwrap();
    let restarted = idx.definition("product").unwrap();
    assert_eq!(restarted.len(), 1);
    assert_eq!(restarted[0].kind, "entity");
    assert!(restarted[0].inheritance_aware);
    idx.close().unwrap();
}

#[test]
fn index_literal_entity_name() {
    let directory = tempfile::tempdir().unwrap();
    let idx = Index::new(directory.path(), None).unwrap();
    let source = "<?php
final class AcmeDefinition extends EntityDefinition {
    public function getEntityName(): string { return 'acme'; }
    protected function defineFields(): FieldCollection { return new FieldCollection([]); }
}";
    index(source, "/project/src/AcmeDefinition.php", &idx);
    assert_eq!(idx.definition("acme").unwrap().len(), 1);
    idx.close().unwrap();
}

#[test]
fn named_definition_skips_test_fakes_until_the_real_one_is_removed() {
    let directory = tempfile::tempdir().unwrap();
    let idx = Index::new(directory.path(), None).unwrap();
    let source = "<?php
class AcmeDefinition extends EntityDefinition {
    public const ENTITY_NAME = 'acme';
    protected function defineFields(): FieldCollection { return new FieldCollection([]); }
}";
    let real = "/project/src/AcmeDefinition.php";
    let fake = "/project/tests/unit/AcmeTest.php";
    index(source, fake, &idx);
    index(source, real, &idx);
    let files = || -> Vec<String> {
        let found = idx.definition("acme").unwrap();
        found
            .into_iter()
            .map(|definition| definition.file)
            .collect()
    };
    assert_eq!(files(), [real]);
    // The catalog still lists both, so tests can use their own definitions.
    assert_eq!(idx.definitions().unwrap().len(), 2);
    idx.removed_files(&[real.to_owned()]).unwrap();
    assert_eq!(files(), [fake]);
    idx.close().unwrap();
}

#[test]
fn index_explicit_version_awareness_overrides_field_inference() {
    let directory = tempfile::tempdir().unwrap();
    let idx = Index::new(directory.path(), None).unwrap();
    index(
        "<?php
class VersionDisabledDefinition extends EntityDefinition {
    public const ENTITY_NAME = 'version_disabled';
    public function isVersionAware(): bool { return false; }
    protected function defineFields(): FieldCollection { return new FieldCollection([new VersionField()]); }
}",
        "/project/src/VersionDisabledDefinition.php",
        &idx,
    );
    index(
        "<?php
class MappingDefinition extends MappingEntityDefinition {
    public const ENTITY_NAME = 'version_mapping';
    public function isVersionAware(): bool { return true; }
    protected function defineFields(): FieldCollection { return new FieldCollection([new ReferenceVersionField(ProductDefinition::class)]); }
}",
        "/project/src/MappingDefinition.php",
        &idx,
    );
    let disabled = idx.definition("version_disabled").unwrap();
    assert_eq!(disabled.len(), 1);
    assert!(!disabled[0].version_aware);
    let mapping = idx.definition("version_mapping").unwrap();
    assert_eq!(mapping.len(), 1);
    assert!(mapping[0].version_aware);
    idx.close().unwrap();
}

#[test]
fn index_keeps_custom_base_candidate_out_of_ordinary_definitions() {
    let directory = tempfile::tempdir().unwrap();
    let idx = Index::new(directory.path(), None).unwrap();
    index(
        "<?php
namespace Acme;
class CatalogModel extends AbstractRecord {
    public const ENTITY_NAME = 'acme_catalog';
    protected function defineFields(): FieldCollection { return new FieldCollection([new IdField('id', 'id')]); }
}",
        "/project/src/CatalogModel.php",
        &idx,
    );
    assert!(idx.definitions().unwrap().is_empty());
    let candidates = idx.unresolved_definitions().unwrap();
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].kind, DEFINITION_KIND_UNRESOLVED);
    assert_eq!(candidates[0].fully_qualified_class, "Acme\\CatalogModel");
    idx.close().unwrap();
}

#[test]
fn index_entity_hierarchy_fields() {
    let directory = tempfile::tempdir().unwrap();
    let idx = Index::new(directory.path(), None).unwrap();
    index(
        "<?php
namespace Acme\\Content\\Node;
class NodeDefinition extends EntityDefinition {
    public const ENTITY_NAME = 'acme_node';
    protected function defineFields(): FieldCollection { return new FieldCollection([
        new IdField('id', 'id'),
        new ParentFkField(self::class),
        new ParentAssociationField(self::class, 'id'),
        new ChildrenAssociationField(self::class, 'queries'),
    ]); }
}",
        "/project/src/NodeDefinition.php",
        &idx,
    );
    let definitions = idx.definition("acme_node").unwrap();
    assert_eq!(definitions.len(), 1);
    let fields = &definitions[0].fields;
    assert_eq!(fields.len(), 6);
    assert_eq!(fields[1].name, "parentId");
    assert_eq!(fields[1].storage_name, "parent_id");
    assert_eq!(
        fields[1].target_class,
        "Acme\\Content\\Node\\NodeDefinition"
    );
    assert_eq!(fields[2].name, "parent");
    assert!(fields[2].association);
    assert_eq!(fields[3].name, "queries");
    assert!(fields[3].association);
    idx.close().unwrap();
}

#[test]
fn reindexing_a_file_that_stops_defining_entities_clears_it() {
    let directory = tempfile::tempdir().unwrap();
    let idx = Index::new(directory.path(), None).unwrap();
    let path = "/project/src/AcmeDefinition.php";
    index(
        "<?php
final class AcmeDefinition extends EntityDefinition {
    public function getEntityName(): string { return 'acme'; }
    protected function defineFields(): FieldCollection { return new FieldCollection([]); }
}",
        path,
        &idx,
    );
    assert_eq!(idx.definition("acme").unwrap().len(), 1);
    index("<?php final class AcmeDefinition {}", path, &idx);
    assert!(idx.definition("acme").unwrap().is_empty());
    index(
        "<?php class AcmeDefinition extends EntityDefinition { const ENTITY_NAME = 'acme'; function defineFields() {} }",
        path,
        &idx,
    );
    idx.removed_files(&[path.to_owned()]).unwrap();
    assert!(idx.definition("acme").unwrap().is_empty());
    idx.close().unwrap();
}

#[test]
fn prepared_indexing_matches_direct_indexing() {
    let directory = tempfile::tempdir().unwrap();
    let path = "/project/src/AcmeDefinition.php";
    let source = "<?php
final class AcmeDefinition extends EntityDefinition {
    public function getEntityName(): string { return 'acme'; }
    protected function defineFields(): FieldCollection {
        return new FieldCollection([new IdField('id', 'id'), new StringField('name', 'name')]);
    }
}";
    let direct = Index::new(directory.path().join("direct"), None).unwrap();
    index(source, path, &direct);
    let prepared = Index::new(directory.path().join("prepared"), None).unwrap();
    let file = ParsedFile::new(path, source.as_bytes().to_vec());
    let data = prepared.prepare(&file).unwrap();
    prepared.index_prepared(&file, data.as_ref()).unwrap();

    let definitions = direct.definitions().unwrap();
    assert_eq!(definitions.len(), 1);
    assert_eq!(prepared.definitions().unwrap(), definitions);

    let cleared = ParsedFile::new(path, b"<?php final class AcmeDefinition {}".to_vec());
    let data = prepared.prepare(&cleared).unwrap();
    prepared.index_prepared(&cleared, data.as_ref()).unwrap();
    assert!(prepared.definition("acme").unwrap().is_empty());
    direct.close().unwrap();
    prepared.close().unwrap();
}

#[test]
fn index_entity_declared_by_attribute() {
    let dir = tempfile::tempdir().unwrap();
    let idx = Index::new(dir.path(), None).unwrap();
    index(
        r"<?php
namespace Swag\Entity;

use Shopware\Core\Framework\DataAbstractionLayer\Attribute\Entity;

#[Package('inventory')]
#[Entity('swag_measurement', since: '6.7.1.0')]
class MeasurementEntity extends EntityStruct
{
    #[PrimaryKey]
    #[Field(type: FieldType::UUID, api: true)]
    public string $id;

    #[Field(type: FieldType::STRING, api: true)]
    public string $technicalName;

    #[Field(type: FieldType::STRING, translated: true, api: true)]
    public ?string $name = null;

    #[OneToMany(entity: 'swag_unit', ref: 'measurement_id')]
    public ?array $units = null;

    #[Translations]
    public ?array $translations = null;

    public string $notAField = '';
}

#[Entity(name: 'swag_unit')]
class UnitEntity extends EntityStruct
{
    #[ForeignKey(entity: 'swag_measurement')]
    public string $measurementId;
}

#[Entity]
class Nameless {}
",
        "/project/src/Entity/MeasurementEntity.php",
        &idx,
    );
    let names: Vec<String> = idx
        .definitions()
        .unwrap()
        .into_iter()
        .map(|definition| definition.name)
        .collect();
    assert_eq!(
        names,
        [
            "swag_measurement",
            "swag_measurement_translation",
            "swag_unit"
        ]
    );
    let entity = idx.definition("swag_measurement").unwrap().remove(0);
    assert_eq!(entity.kind, "entity");
    assert_eq!(
        entity.fully_qualified_class,
        "Swag\\Entity\\MeasurementEntity"
    );
    let fields: Vec<(&str, &str, bool, bool)> = entity
        .fields
        .iter()
        .map(|field| {
            (
                field.name.as_str(),
                field.storage_name.as_str(),
                field.association,
                field.primary,
            )
        })
        .collect();
    assert_eq!(
        fields,
        [
            ("id", "id", false, true),
            ("technicalName", "technical_name", false, false),
            ("name", "name", false, false),
            ("units", "units", true, false),
            ("translations", "translations", true, false),
            ("createdAt", "created_at", false, false),
            ("updatedAt", "updated_at", false, false),
        ]
    );
    // Associations name their target entity, so a path can be followed.
    let targets: Vec<(&str, &str)> = entity
        .fields
        .iter()
        .filter(|field| field.association)
        .map(|field| (field.name.as_str(), field.target_entity.as_str()))
        .collect();
    assert_eq!(
        targets,
        [
            ("units", "swag_unit"),
            ("translations", "swag_measurement_translation"),
        ]
    );
    let definitions = idx.definitions().unwrap();
    let reached =
        resolve_association_path(&definitions, "swag_measurement", &["units".to_owned()]).unwrap();
    assert_eq!(reached.name, "swag_unit");
    assert!(
        resolve_association_path(&definitions, "swag_measurement", &["name".to_owned()]).is_none()
    );
    // The generated translation entity holds the translated fields.
    let translation = idx
        .definition("swag_measurement_translation")
        .unwrap()
        .remove(0);
    assert_eq!(translation.kind, "translation");
    assert_eq!(
        translation
            .fields
            .iter()
            .map(|field| field.name.as_str())
            .collect::<Vec<_>>(),
        ["name", "createdAt", "updatedAt"]
    );
    assert_eq!(
        idx.definition("swag_unit").unwrap()[0].fields[0].name,
        "measurementId"
    );
}

fn criteria_root(source: &str, literal: &str) -> Option<JsCriteriaRoot> {
    let root = swlsp_parser_js::parse(source).tree.root();
    let string = find(&root, js::JS_STRING, |node| {
        jsquery::string_value(node) == literal
    });
    js_criteria_root(&string)
}

fn root(entity: &str, associations: &[&str]) -> Option<JsCriteriaRoot> {
    Some(JsCriteriaRoot {
        entity: entity.to_owned(),
        associations: associations.iter().map(|name| (*name).to_owned()).collect(),
    })
}

#[test]
fn criteria_root_follows_the_repository_that_receives_the_criteria() {
    let component = r"export default {
    computed: {
        productRepository() { return this.repositoryFactory.create('product'); },
        orderRepository() { return this.repositoryFactory.create('order'); },
        productCriteria() {
            const criteria = new Criteria(1, 25);
            criteria.addAssociation('manufacturer.media');
            criteria.getAssociation('prices').addSorting(Criteria.sort('quantityStart'));
            const options = criteria.getAssociation('options');
            options.addFilter(Criteria.multi('OR', [Criteria.equals('group.name', 1)]));
            return criteria;
        },
    },
    methods: {
        async load() {
            const criteria = new Criteria();
            criteria.addFilter(Criteria.equals('orderNumber', 1));
            const other = new Criteria();
            other.addFilter(Criteria.equals('productNumber', 1));
            await this.orderRepository.search(criteria, Shopware.Context.api);
            await this.productRepository.search(other);
            return this.productRepository.search(this.productCriteria);
        },
        unrelated() {
            const criteria = new Criteria();
            criteria.addFilter(Criteria.equals('neverSearched', 1));
        },
    },
};";
    // A computed criteria is resolved through the search that takes it.
    assert_eq!(
        criteria_root(component, "manufacturer.media"),
        root("product", &[])
    );
    assert_eq!(
        criteria_root(component, "quantityStart"),
        root("product", &["prices"])
    );
    assert_eq!(
        criteria_root(component, "group.name"),
        root("product", &["options"])
    );
    // Two searches in one method are told apart by the variable they take.
    assert_eq!(criteria_root(component, "orderNumber"), root("order", &[]));
    assert_eq!(
        criteria_root(component, "productNumber"),
        root("product", &[])
    );
    // Never handed to a repository: the entity stays unknown.
    assert_eq!(criteria_root(component, "neverSearched"), None);
}

#[test]
fn criteria_root_reads_inline_and_assigned_repositories() {
    assert_eq!(
        criteria_root(
            "function load() { const criteria = new Criteria(); criteria.addAssociation('media'); \
             return this.repositoryFactory.create('product').search(criteria); }",
            "media"
        ),
        root("product", &[])
    );
    assert_eq!(
        criteria_root(
            "export default { created() { this.taxRepository = Shopware.Service('repositoryFactory').create('tax'); }, \
             methods: { taxCriteria() { return new Criteria().addSorting(Criteria.sort('taxRate')); } } };",
            "taxRate"
        ),
        root("tax", &[])
    );
    assert_eq!(criteria_root("Criteria.equals('name', 1)", "name"), None);
}

#[test]
fn field_reference_prefix_lists_the_segments_before_the_cursor() {
    let source = "criteria.addAssociation('manufacturer.media.thumbnails')";
    let root = swlsp_parser_js::parse(source).tree.root();
    let string = find(&root, js::JS_STRING, |_| true);
    let at = |needle: &str| source.find(needle).unwrap() as u32 + 1;
    assert!(js_field_reference_prefix(&string, at("manufacturer")).is_empty());
    assert_eq!(
        js_field_reference_prefix(&string, at("media")),
        ["manufacturer"]
    );
    assert_eq!(
        js_field_reference_prefix(&string, at("thumbnails")),
        ["manufacturer", "media"]
    );
}

fn field_names(idx: &Index, entity: &str) -> Vec<String> {
    idx.definition(entity)
        .unwrap()
        .remove(0)
        .fields
        .into_iter()
        .map(|field| field.name)
        .collect()
}

#[test]
fn index_fields_named_by_their_type() {
    let directory = tempfile::tempdir().unwrap();
    let idx = Index::new(directory.path(), None).unwrap();
    index(
        "<?php
class CategoryDefinition extends EntityDefinition {
    public const ENTITY_NAME = 'category';
    protected function defineFields(): FieldCollection { return new FieldCollection([
        new IdField('id', 'id'),
        new ChildCountField(),
        (new TranslationsAssociationField(CategoryTranslationDefinition::class, 'category_id'))->addFlags(new Required()),
        new UpdatedAtField(),
    ]); }
}
class NamedDefinition extends EntityDefinition {
    public const ENTITY_NAME = 'named';
    protected function defineFields(): FieldCollection { return new FieldCollection([
        new TranslationsAssociationField(NamedTranslationDefinition::class, 'named_id', 'texts'),
    ]); }
    protected function defaultFields(): array { return []; }
}
class LinkDefinition extends MappingEntityDefinition {
    public const ENTITY_NAME = 'link';
    protected function defineFields(): FieldCollection { return new FieldCollection([
        new FkField('category_id', 'categoryId', CategoryDefinition::class),
    ]); }
}",
        "/project/src/CategoryDefinition.php",
        &idx,
    );
    // A declared timestamp keeps its place and is not added twice.
    assert_eq!(
        field_names(&idx, "category"),
        ["id", "childCount", "translations", "updatedAt", "createdAt"]
    );
    let category = idx.definition("category").unwrap().remove(0);
    let child_count = &category.fields[1];
    assert_eq!(child_count.storage_name, "child_count");
    assert!(child_count.computed && child_count.stored);
    let translations = &category.fields[2];
    assert!(translations.association && !translations.stored);
    assert_eq!(translations.target_class, "CategoryTranslationDefinition");
    // An overridden `defaultFields()` replaces the timestamps, and a mapping
    // definition has none.
    assert_eq!(field_names(&idx, "named"), ["texts"]);
    assert_eq!(field_names(&idx, "link"), ["categoryId"]);
}

#[test]
fn sales_channel_fields_survive_restart_and_stay_separate_from_admin_fields() {
    let directory = tempfile::tempdir().unwrap();
    let idx = Index::new(directory.path(), None).unwrap();
    let path = "/project/SalesChannelProductDefinition.php";
    index(
        r"<?php namespace Core;
class ProductDefinition extends EntityDefinition {
    const ENTITY_NAME = 'product';
    protected function defineFields() { return new FieldCollection([new IdField('id', 'id')]); }
}",
        "/project/ProductDefinition.php",
        &idx,
    );
    let channel = r"<?php namespace Store;
use Core\ProductDefinition;
use Shopware\Core\System\SalesChannel\Entity\SalesChannelDefinitionInterface;
class SalesChannelProductDefinition extends ProductDefinition implements SalesChannelDefinitionInterface {
    protected function defineFields() {
        $fields = parent::defineFields();
        $fields->add(new CheapestPriceField('cheapest_price_blob', 'cheapestPrice'));
        return $fields;
    }
}";
    index(channel, path, &idx);
    idx.close().unwrap();
    let idx = Index::new(directory.path(), None).unwrap();
    let product = || {
        let definitions = idx.extended_definitions().unwrap();
        assert_eq!(definitions.len(), 1);
        definitions.into_iter().next().unwrap()
    };
    assert_eq!(product().sales_channel_fields, ["cheapestPrice"]);
    assert!(
        idx.field_definitions("cheapestPrice", false)
            .unwrap()
            .is_empty()
    );
    index(&channel.replace("cheapestPrice", "otherPrice"), path, &idx);
    assert_eq!(product().sales_channel_fields, ["otherPrice"]);
    idx.removed_files(&[path.to_owned()]).unwrap();
    assert!(product().sales_channel_fields.is_empty());
    idx.close().unwrap();
}

#[test]
fn index_entity_extension_associations() {
    let directory = tempfile::tempdir().unwrap();
    let idx = Index::new(directory.path(), None).unwrap();
    index(
        "<?php
namespace Core;
class ProductDefinition extends EntityDefinition {
    public const ENTITY_NAME = 'product';
    protected function defineFields(): FieldCollection { return new FieldCollection([
        new IdField('id', 'id'),
    ]); }
}
class OrderDefinition extends EntityDefinition {
    public function getEntityName(): string { return 'order'; }
    protected function defineFields(): FieldCollection { return new FieldCollection([
        new IdField('id', 'id'),
    ]); }
}",
        "/project/src/Core/Definitions.php",
        &idx,
    );
    index(
        "<?php
namespace Swag;
use Core\\ProductDefinition;
use Core\\OrderDefinition;
class GalleryDefinition extends EntityDefinition {
    public const ENTITY_NAME = 'swag_gallery';
    public const EXTENSION_NAME = 'galleries';
    protected function defineFields(): FieldCollection { return new FieldCollection([
        new StringField('title', 'title'),
    ]); }
}
class ProductGalleryExtension extends EntityExtension {
    private const OWN = 'cover';
    public function extendFields(FieldCollection $collection): void {
        $collection->add(
            (new OneToManyAssociationField(GalleryDefinition::EXTENSION_NAME, GalleryDefinition::class, 'product_id'))
                ->addFlags(new CascadeDelete()),
        );
        $collection->add(new OneToOneAssociationField(self::OWN, 'id', 'product_id', GalleryDefinition::class));
        $collection->add(new OneToOneAssociationField('id', 'id', 'product_id', GalleryDefinition::class));
        $collection->add((new StringField('swag_label', 'swagLabel'))->addFlags(new Runtime()));
    }
    public function getEntityName(): string { return ProductDefinition::ENTITY_NAME; }
}
class LegacyExtension extends EntityExtension {
    public function extendFields(FieldCollection $collection): void {
        $collection->add(new OneToManyAssociationField('galleries', GalleryDefinition::class, 'order_id'));
    }
    public function getDefinitionClass(): string { return OrderDefinition::class; }
}
class Bulk extends BulkEntityExtension {
    public function collect(): \\Generator {
        yield OrderDefinition::ENTITY_NAME => [
            new OneToManyAssociationField('notes', GalleryDefinition::class, 'order_id'),
        ];
        yield 'swag_gallery' => [
            new ManyToOneAssociationField('product', 'product_id', ProductDefinition::class),
        ];
        yield 'unknown_entity' => [
            new OneToManyAssociationField('lost', GalleryDefinition::class, 'x_id'),
        ];
    }
}",
        "/project/src/Swag/Extensions.php",
        &idx,
    );

    // The definitions themselves stay as their own file declares them.
    assert_eq!(
        field_names(&idx, "product"),
        ["id", "createdAt", "updatedAt"]
    );
    let names: Vec<String> = idx
        .definitions()
        .unwrap()
        .into_iter()
        .map(|definition| definition.name)
        .collect();
    assert_eq!(names, ["product", "order", "swag_gallery"]);
    assert!(idx.definition("unknown_entity").unwrap().is_empty());

    let extended = idx.extended_definitions().unwrap();
    let fields = |entity: &str| -> Vec<&str> {
        entity_definition(&extended, entity)
            .unwrap()
            .fields
            .iter()
            .map(|field| field.name.as_str())
            .collect()
    };
    // Named by a constant of another class, by an own constant; a name the
    // entity already has and a field that is no association are left out.
    assert_eq!(
        fields("product"),
        ["id", "createdAt", "updatedAt", "galleries", "cover"]
    );
    // `getDefinitionClass()` and a bulk extension keyed by a constant.
    assert_eq!(
        fields("order"),
        ["id", "createdAt", "updatedAt", "galleries", "notes"]
    );
    assert_eq!(
        fields("swag_gallery"),
        ["title", "createdAt", "updatedAt", "product"]
    );

    // An added association leads on, and knows the file that declares it.
    let product = entity_definition(&extended, "product").unwrap();
    let galleries = &product.fields[3];
    assert_eq!(
        product.field_file(galleries),
        "/project/src/Swag/Extensions.php"
    );
    assert_eq!(
        product.field_file(&product.fields[0]),
        "/project/src/Core/Definitions.php"
    );
    let reached =
        resolve_association_path(&extended, "product", &["galleries".to_owned()]).unwrap();
    assert_eq!(reached.name, "swag_gallery");
    let found = idx.field_definitions("galleries", true).unwrap();
    assert_eq!(found.len(), 2);
    assert!(
        found
            .iter()
            .all(|field| field.file == "/project/src/Swag/Extensions.php")
    );

    // Removing the extension file removes its associations.
    idx.removed_files(&["/project/src/Swag/Extensions.php".to_owned()])
        .unwrap();
    let extended = idx.extended_definitions().unwrap();
    assert_eq!(
        entity_definition(&extended, "product")
            .unwrap()
            .fields
            .len(),
        3
    );
}

const CUSTOMER_DETAIL: &str = r"Component.register('sw-customer-detail', {
    computed: {
        customerRepository() { return this.repositoryFactory.create('customer'); },
        orderRepository() { return this.repositoryFactory.create('order'); },
        defaultCriteria() { return new Criteria(); },
        orderCriteria() { return new Criteria(); },
        unusedCriteria() { return new Criteria(); },
    },
    methods: {
        load() { return this.customerRepository.get(this.id, Shopware.Context.api, this.defaultCriteria); },
    },
});";

#[test]
fn criteria_members_map_a_component_member_to_its_entity() {
    let root = swlsp_parser_js::parse(CUSTOMER_DETAIL).tree.root();
    let members: Vec<(String, String)> = js_criteria_members(&root).into_iter().collect();
    // Searched with a repository, or paired with one by name; a member no
    // repository receives is left out.
    assert_eq!(
        members,
        [
            ("defaultCriteria".to_owned(), "customer".to_owned()),
            ("orderCriteria".to_owned(), "order".to_owned()),
        ]
    );
}

#[test]
fn criteria_root_asks_the_overridden_component() {
    let base = |component: &str, member: &str| -> Option<String> {
        (component == "sw-customer-detail").then(|| format!("entity-of-{member}"))
    };
    let resolve = |source: &str, literal: &str| {
        let root = swlsp_parser_js::parse(source).tree.root();
        let string = find(&root, js::JS_STRING, |node| {
            jsquery::string_value(node) == literal
        });
        js_criteria_root_with(&string, &base)
    };
    let overriding = r"Shopware.Component.override('sw-customer-detail', {
    computed: {
        defaultCriteria() {
            const criteria = this.$super('defaultCriteria');
            criteria.addAssociation('details');
            criteria.getAssociation('addresses').addSorting(Criteria.sort('city'));
            return criteria;
        },
        replaced() {
            const criteria = new Criteria();
            criteria.addAssociation('group');
            return criteria;
        },
        ownRepository() { return this.repositoryFactory.create('tax'); },
        own() {
            const criteria = new Criteria();
            criteria.addAssociation('rules');
            return this.ownRepository.search(criteria);
        },
    },
});";
    // Taken from `$super`, the member named there decides.
    assert_eq!(
        resolve(overriding, "details"),
        root("entity-of-defaultCriteria", &[])
    );
    assert_eq!(
        resolve(overriding, "city"),
        root("entity-of-defaultCriteria", &["addresses"])
    );
    // A member the override replaces is still searched by the base component.
    assert_eq!(
        resolve(overriding, "group"),
        root("entity-of-replaced", &[])
    );
    // What the file itself shows wins.
    assert_eq!(resolve(overriding, "rules"), root("tax", &[]));

    // `extend` builds on its second argument.
    assert_eq!(
        resolve(
            "Component.extend('swag-detail', 'sw-customer-detail', { computed: { \
             defaultCriteria() { const criteria = this.$super('defaultCriteria'); \
             criteria.addAssociation('extra'); return criteria; } } });",
            "extra"
        ),
        root("entity-of-defaultCriteria", &[])
    );
    // Outside an override nothing is asked.
    assert_eq!(
        resolve(
            "Component.register('swag-own', { computed: { defaultCriteria() { \
             const criteria = new Criteria(); criteria.addAssociation('lonely'); return criteria; } } });",
            "lonely"
        ),
        None
    );
}

#[test]
fn index_criteria_members_of_administration_scripts() {
    let directory = tempfile::tempdir().unwrap();
    let idx = Index::new(directory.path(), None).unwrap();
    let path = "/project/src/Administration/Resources/app/administration/src/page/index.js";
    index(CUSTOMER_DETAIL, path, &idx);
    assert_eq!(
        idx.criteria_member_entity(path, "defaultCriteria").unwrap(),
        Some("customer".to_owned())
    );
    assert_eq!(
        idx.criteria_member_entity(path, "unusedCriteria").unwrap(),
        None
    );
    assert_eq!(
        idx.criteria_member_entity("/other.js", "defaultCriteria")
            .unwrap(),
        None
    );

    // Overrides inherit the Criteria argument, never the ID or context.
    let fluent = CUSTOMER_DETAIL.replace(
        "this.id, Shopware.Context.api, this.defaultCriteria",
        "this.id, this.unusedCriteria, this.defaultCriteria.addAssociation('addresses')",
    );
    index(&fluent, path, &idx);
    idx.close().unwrap();
    let idx = Index::new(directory.path(), None).unwrap();
    assert_eq!(
        idx.criteria_member_entity(path, "defaultCriteria")
            .unwrap()
            .as_deref(),
        Some("customer")
    );
    assert_eq!(
        idx.criteria_member_entity(path, "unusedCriteria").unwrap(),
        None
    );

    // A literal fragment of a computed name cannot establish a repository.
    let dynamic = CUSTOMER_DETAIL.replace("create('customer')", "create('customer' + suffix)");
    index(&dynamic, path, &idx);
    assert_eq!(
        idx.criteria_member_entity(path, "defaultCriteria").unwrap(),
        None
    );
    index(CUSTOMER_DETAIL, path, &idx);
    // A file that stops creating repositories loses its record.
    index("export default {};", path, &idx);
    assert_eq!(
        idx.criteria_member_entity(path, "defaultCriteria").unwrap(),
        None
    );
    index(CUSTOMER_DETAIL, path, &idx);
    idx.removed_files(&[path.to_owned()]).unwrap();
    assert_eq!(
        idx.criteria_member_entity(path, "defaultCriteria").unwrap(),
        None
    );
}

#[test]
fn twig_named_criteria_do_not_turn_field_names_into_entity_references() {
    for facade in ["repository", "store"] {
        let source = format!(
            "{{% do services.{facade}.search(criteria: {{fields: ['name']}}, entityName: 'product') %}}"
        );
        let root = swlsp_parser_twig::parse(&source).root();
        let entities: Vec<_> = twigquery::iterate_nodes(&root, &[twig::TWIG_LITERAL_STRING])
            .filter(is_twig_entity_reference)
            .filter_map(|node| twigquery::string_value(&node))
            .collect();
        assert_eq!(entities, ["product"]);
    }
}

#[test]
fn php_criteria_paths_are_direct_arguments_or_array_values() {
    use PhpFieldReference::{Association, Field};
    let source = r#"<?php
        // 🛒
        $c->addAssociation(path: 'cover')->addFields(fields: ['id', 'key' => 'cover.url']);
        $c->addAssociations(paths: array('translations', 'cover.parent'));
        $c->getAssociation('parent')->addFields(['name']);
        $c->addAssociation('cover.' . $dynamic);
        $c->addAssociation(other: 'wrong');
        $c->addAssociation($path, 'second');
        $c->addAssociation(['array']);
        $c->addFields('scalar');
        $c->addFields(...['unpacked']);
        $c->addFields([['nested'], ...'spread', 'prefix.' . $field, "cover.$field", foo('arg')]);
        $c->addFields(['cover."#;
    let root = swlsp_parser_php::parse(source).tree.root();
    assert_eq!(root.text().to_string(), source);
    let paths: Vec<_> = root
        .descendants()
        .filter(|node| node.kind() == php::PHP_STRING)
        .filter_map(|node| php_field_reference(source, &node))
        .map(|(path, kind)| {
            assert!(source[usize::from(path.start)..].starts_with(path.value));
            (path.value, kind)
        })
        .collect();
    assert_eq!(
        paths,
        [
            ("cover", Association),
            ("id", Field),
            ("cover.url", Field),
            ("translations", Association),
            ("cover.parent", Association),
            ("parent", Association),
            ("name", Field),
            ("cover.", Field),
        ]
    );
}

#[test]
fn field_paths_accept_only_literal_field_arguments() {
    for (source, expected) in [
        (
            "<?php new EqualsFilter('cover.url', $value);",
            Some("cover.url"),
        ),
        (
            "<?php new EqualsFilter(value: $value, field: 'cover.url');",
            Some("cover.url"),
        ),
        ("<?php new EqualsFilter('cover.", Some("cover.")),
        (
            "<?php new EqualsFilter(value: 'cover.url', field: $field);",
            None,
        ),
        ("<?php new EqualsFilter('cover.' . $field, $value);", None),
        (r#"<?php new EqualsFilter("cover.$field", $value);"#, None),
        (r#"<?php new EqualsFilter("cover.\x75rl", $value);"#, None),
    ] {
        let root = swlsp_parser_php::parse(source).tree.root();
        assert_eq!(root.text().to_string(), source);
        let literal = find(&root, php::PHP_STRING, |_| true);
        assert_eq!(
            php_field_path(source, &literal).map(|path| path.value),
            expected,
            "{source}"
        );
    }
    for (source, expected) in [
        ("criteria.addFields(['cover.url'])", Some("cover.url")),
        ("Criteria.equals('cover.", Some("cover.")),
        ("Criteria.equals('cover.' + field, 1)", None),
        ("criteria.addFields(['cover.' + field])", None),
        ("criteria.addFields([prefix + 'url'])", None),
        ("Criteria.equals(field, 'cover.url')", None),
        (r"Criteria.sort('cover.\x75rl')", None),
    ] {
        let root = swlsp_parser_js::parse(source).tree.root();
        assert_eq!(root.text().to_string(), source);
        let literal = find(&root, js::JS_STRING, |_| true);
        assert_eq!(
            js_field_path(source, &literal).map(|(path, _)| path.value),
            expected,
            "{source}"
        );
    }
}

#[test]
fn field_paths_follow_the_declaring_class_after_reopening_the_index() {
    let directory = tempfile::tempdir().unwrap();
    let path = "/project/src/Definitions.php";
    let source = r"<?php namespace App;
class Unrelated {}
class TreeDefinition extends EntityDefinition {
    public const ENTITY_NAME = 'tree';
    protected function defineFields(): FieldCollection { return new FieldCollection([
        new ManyToOneAssociationField('parent', 'parent_id', self::class),
        new StringField('label', 'label'),
    ]); }
}";
    let idx = Index::new(directory.path(), None).unwrap();
    index(source, path, &idx);
    idx.close().unwrap();

    let idx = Index::new(directory.path(), None).unwrap();
    let definitions = idx.extended_definitions().unwrap();
    let tree = unique_entity_definition(&definitions, "tree").unwrap();
    let field = FieldPath {
        value: "parent.parent.label",
        start: 0.into(),
    };
    let step = field.resolve_at(&definitions, tree, false, 15).unwrap();
    assert_eq!(step.definition.fully_qualified_class, r"App\TreeDefinition");
    assert_eq!(step.field.unwrap().name, "label");
    idx.close().unwrap();
}

#[test]
fn criteria_aliases_and_returns_stay_in_their_own_method() {
    let tree = swlsp_parser_js::parse(
        r"export default {
        first() {
            const base = new Criteria();
            const nested = base.getAssociation('manufacturer');
            nested.addFields(['firstField']);
            return base;
        },
        second() {
            const base = new Criteria();
            const nested = base.getAssociation('cover');
            nested.addFields(['secondField', 'thirdField']);
            return base;
        },
        unrelated() {
            const base = new Criteria();
            base.addFields(['unrelatedField']);
            return new Criteria();
        },
        load() {
            const repo = this.repositoryFactory.create('product');
            repo.search(this.first);
            repo.search(this.second);
            repo.search(this.unrelated);
        },
    };",
    )
    .tree
    .root();
    let scopes = JsCriteriaScopes::new(&tree);
    let resolve = |name: &str| {
        scopes.confirmed_root(&find(&tree, js::JS_STRING, |node| {
            jsquery::string_value(node) == name
        }))
    };
    assert_eq!(resolve("firstField"), root("product", &["manufacturer"]));
    assert_eq!(resolve("secondField"), root("product", &["cover"]));
    assert_eq!(resolve("thirdField"), root("product", &["cover"]));
    assert_eq!(resolve("unrelatedField"), None);
}

#[test]
fn standard_dal_fields_and_attribute_translations_are_extracted() {
    let directory = tempfile::tempdir().unwrap();
    let idx = Index::new(directory.path(), None).unwrap();
    let source = r"<?php namespace App;
class TargetDefinition extends EntityDefinition {
    public const ENTITY_NAME = 'custom_target';
    protected function defineFields(): FieldCollection {
        return new FieldCollection([
            new IdField('id', 'id'),
            new VersionField(),
        ]);
    }
}
class ItemDefinition extends EntityDefinition {
    public const ENTITY_NAME = 'custom_item';
    protected function defineFields(): FieldCollection {
        return new FieldCollection([
            new IdField('id', 'id'),
            new LockedField(),
            new BreadcrumbField(),
            new CustomFields(),
            new CreatedByField(),
            new UpdatedByField(),
            new WasModifiedByUserField(),
            new ReferenceVersionField(TargetDefinition::class),
            new ReferenceVersionField(self::class, 'parent_version_id'),
        ]);
    }
}
#[Entity('attr_item')]
class AttrItem {
    #[PrimaryKey]
    #[Field(type: FieldType::UUID)]
    public string $id;
    #[Version]
    public string $versionId;
    #[Field(type: FieldType::STRING, translated: true)]
    public ?string $label = null;
    #[Translations]
    public ?array $translations = null;
}";
    index(source, "/project/src/Definitions.php", &idx);
    let definitions = idx.extended_definitions().unwrap();
    let item = unique_entity_definition(&definitions, "custom_item").unwrap();
    for expected in [
        "locked",
        "breadcrumb",
        "customFields",
        "createdById",
        "updatedById",
        "wasModifiedByUser",
        "customTargetVersionId",
        "parentVersionId",
    ] {
        assert!(
            item.fields.iter().any(|f| f.name == expected),
            "missing field {expected} in {:?}",
            item.fields.iter().map(|f| &f.name).collect::<Vec<_>>()
        );
    }
    let translation = unique_entity_definition(&definitions, "attr_item_translation").unwrap();
    for expected in [
        "label",
        "languageId",
        "language",
        "attrItemId",
        "attrItem",
        "attrItemVersionId",
    ] {
        assert!(
            translation.fields.iter().any(|f| f.name == expected),
            "missing attribute translation field {expected}"
        );
    }
    idx.close().unwrap();
}

#[test]
fn js_criteria_scopes_isolate_local_and_dynamic_repositories_and_inline_args() {
    let tree = swlsp_parser_js::parse(
        r"export default {
        methodA() {
            const repo = this.repositoryFactory.create('product');
            const c = new Criteria();
            c.addFilter(Criteria.equals('fromA', 1));
            repo.search(c);
        },
        methodB(repo) {
            const c = new Criteria();
            c.addFilter(Criteria.equals('fromParam', 1));
            repo.search(c);
        },
        methodDynamic(entityName) {
            const repo = this.repositoryFactory.create(entityName);
            const c = new Criteria();
            c.addFilter(Criteria.equals('fromDynamic', 1));
            repo.search(c);
        },
        methodGet() {
            const repo = this.repositoryFactory.create('product');
            const other = new Criteria();
            other.addFilter(Criteria.equals('fromIdArg', 1));
            repo.get(this.resolveId(other), Shopware.Context.api, new Criteria().addFilter(Criteria.equals('fromGetCriteria', 1)));
        },
    };",
    )
    .tree
    .root();
    let scopes = JsCriteriaScopes::new(&tree);
    let resolve = |name: &str| {
        scopes.confirmed_root(&find(&tree, js::JS_STRING, |node| {
            jsquery::string_value(node) == name
        }))
    };
    assert_eq!(resolve("fromA"), root("product", &[]));
    assert_eq!(resolve("fromParam"), None);
    assert_eq!(resolve("fromDynamic"), None);
    assert_eq!(resolve("fromIdArg"), None);
    assert_eq!(resolve("fromGetCriteria"), root("product", &[]));
}

#[test]
fn delete_keys_distinguish_uuid_values_and_context_versions_after_restart() {
    let directory = tempfile::tempdir().unwrap();
    let idx = Index::new(directory.path(), None).unwrap();
    let path = "/project/Definitions.php";
    let source = r"<?php
class ProductDefinition extends EntityDefinition {
    const ENTITY_NAME = 'product';
    protected function defineFields() {return new FieldCollection([
        new IdField('id', 'id'), new VersionField(),
    ]);}
}
class LinkDefinition extends MappingEntityDefinition {
    const ENTITY_NAME = 'link';
    protected function defineFields() {return new FieldCollection([
        (new IdField('record_id', 'recordId'))->addFlags(new PrimaryKey()),
        (new IdField('foreign_key', 'foreignKey'))->addFlags(new Required()),
        (new FkField('product_id', 'productId', ProductDefinition::class))->addFlags(new PrimaryKey()),
        (new ReferenceVersionField(ProductDefinition::class))->addFlags(new PrimaryKey()),
    ]);}
}";
    index(source, path, &idx);
    idx.close().unwrap();
    let idx = Index::new(directory.path(), None).unwrap();
    let definitions = idx.extended_definitions().unwrap();
    let link = unique_entity_definition(&definitions, "link").unwrap();
    assert_eq!(
        link.required_delete_keys().collect::<Vec<_>>(),
        ["recordId", "productId"]
    );
    let primary: Vec<_> = link
        .fields
        .iter()
        .filter(|f| f.primary)
        .map(|f| f.name.as_str())
        .collect();
    assert_eq!(primary, ["recordId", "productId", "productVersionId"]);
    let product = unique_entity_definition(&definitions, "product").unwrap();
    assert_eq!(product.required_delete_keys().collect::<Vec<_>>(), ["id"]);
    index(
        &source.replace("new Required()", "new PrimaryKey()"),
        path,
        &idx,
    );
    let definitions = idx.extended_definitions().unwrap();
    let link = unique_entity_definition(&definitions, "link").unwrap();
    assert_eq!(
        link.required_delete_keys().collect::<Vec<_>>(),
        ["recordId", "foreignKey", "productId"]
    );
    idx.close().unwrap();
}

#[test]
fn write_types_depend_on_the_serializer_and_association_cardinality() {
    for (kind, association, expected) in [
        ("IntField", false, Some(WriteType::Integer)),
        ("float", false, Some(WriteType::Numeric)),
        ("LongTextField", false, Some(WriteType::String)),
        ("OneToOne", true, Some(WriteType::ToOne)),
        ("OneToOne", false, None),
        (
            "TranslationsAssociationField",
            true,
            Some(WriteType::ToMany),
        ),
        ("TranslatedField", false, None),
        ("CustomBoolField", false, None),
        ("Field", false, None),
    ] {
        let field = Field {
            type_: kind.into(),
            association,
            ..Default::default()
        };
        assert_eq!(field.write_type(), expected, "{kind}");
    }
}

#[test]
fn required_inputs_survive_restart_and_follow_defaults_and_reindexing() {
    let directory = tempfile::tempdir().unwrap();
    let idx = Index::new(directory.path(), None).unwrap();
    let path = "/project/Definitions.php";
    let source = r"<?php
class TestDefinition extends EntityDefinition {
    const ENTITY_NAME = 'test';
    public function getDefaults(): array {return ['state' => self::INITIAL];}
    public function getChildDefaults(): array {return ['label' => 'abc'];}
    protected function defineFields() {
        $fields = new FieldCollection([
            (new IdField('id', 'id'))->addFlags(new PrimaryKey(), new Required()),
            new VersionField(),
            (new StringField('label', 'label'))->addFlags(new Required()),
            (new StringField('state', 'state'))->addFlags(new Required()),
            (new IntField('price', 'price'))->addFlags(new Required(), new Inherited()),
            (new IntField('managed', 'managed'))->addFlags(new Required(), new WriteProtected()),
            (new IntField('counter', 'counter'))->addFlags(new Required(), new Computed()),
            (new StringField('source', 'source'))->addFlags(new Required(), new Runtime()),
            (new IdField('foreign_key', 'foreignKey'))->addFlags(new Required()),
            (new JsonField('json', 'json', [], []))->addFlags(new Required()),
            new JsonField('data', 'data', [(new StringField('key', 'key'))->addFlags(new Required())]),
            (new StringField('dynamic', $name))->addFlags(new Required()),
            (new ReferenceVersionField(ProductDefinition::class))->addFlags(new Required()),
        ]);
        $fields->add((new NumberRangeField('code', 'code'))->addFlags(new Required()));
        if (Feature::isActive('v6.8.0.0')) {
            $fields->add((new StringField('gated', 'gated'))->addFlags(new Required()));
        }
        $fields->add(Feature::isActive('v6.8.0.0')
            ? (new StringField('variant', 'variant'))->addFlags(new Required())
            : new StringField('variant', 'variant'));
        return $fields;
    }
}";
    index(source, path, &idx);
    idx.close().unwrap();
    let idx = Index::new(directory.path(), None).unwrap();
    let definitions = idx.extended_definitions().unwrap();
    let test = unique_entity_definition(&definitions, "test").unwrap();
    assert_eq!(test.generated_create_key(), Some("id"));
    let missing = |child| test.missing_create_fields(child, |_| false, |_| None);
    assert_eq!(missing(false), ["code", "label", "price"]);
    assert_eq!(missing(true), ["code", "state"]);
    for dynamic in [
        "$this->defaults()",
        "[$key => 1]",
        "[...$extra]",
        "['foo' => 1] + $more",
    ] {
        index(
            &source.replace("['state' => self::INITIAL]", dynamic),
            path,
            &idx,
        );
        let definitions = idx.extended_definitions().unwrap();
        let test = unique_entity_definition(&definitions, "test").unwrap();
        assert!(
            test.missing_create_fields(false, |_| false, |_| None)
                .is_empty(),
            "{dynamic}"
        );
    }
    index(
        &source.replace(
            "new VersionField()",
            "(new FkField('ref_id', 'refId', OtherDefinition::class))->addFlags(new PrimaryKey())",
        ),
        path,
        &idx,
    );
    let definitions = idx.extended_definitions().unwrap();
    let test = unique_entity_definition(&definitions, "test").unwrap();
    assert_eq!(test.generated_create_key(), None);
    idx.close().unwrap();
}

#[test]
fn the_write_context_supplies_foreign_keys() {
    let directory = tempfile::tempdir().unwrap();
    let idx = Index::new(directory.path(), None).unwrap();
    let source = r"<?php
class CustomerDefinition extends EntityDefinition {
    const ENTITY_NAME = 'customer';
    protected function defineFields() {return new FieldCollection([
        (new IdField('id', 'id'))->addFlags(new PrimaryKey(), new Required()),
        (new FkField('language_id', 'languageId', LanguageDefinition::class))->addFlags(new Required()),
        (new FkField('origin_id', 'originId', self::class))->addFlags(new Required()),
        (new FkField('billing_id', 'billingId', AddressDefinition::class))->addFlags(new Required()),
        (new FkField('shipping_id', 'shippingId', AddressDefinition::class))->addFlags(new Required()),
        (new FkField('group_id', 'groupId', GroupDefinition::class))->addFlags(new Required()),
        new ManyToOneAssociationField('billing', 'billing_id', AddressDefinition::class),
        new ManyToOneAssociationField('shipping', 'shipping_id', AddressDefinition::class),
    ]);}
}";
    index(source, "/project/CustomerDefinition.php", &idx);
    let definitions = idx.extended_definitions().unwrap();
    let customer = unique_entity_definition(&definitions, "customer").unwrap();
    let missing = |given| customer.missing_create_fields(false, |name| name == given, |_| None);
    assert_eq!(missing(""), ["billingId", "groupId", "shippingId"]);
    assert_eq!(missing("billingId"), ["groupId", "shippingId"]);
    // The address written for one association is the default of the other.
    assert_eq!(missing("billing"), ["groupId"]);
    idx.close().unwrap();
}

#[test]
fn writer_options_keep_php_references_across_restart_and_reindexing() {
    let dir = tempfile::tempdir().unwrap();
    let path = "/project/SampleDefinition.php";
    let source = r"<?php
namespace Project;
use Domain\State as Status;
class SampleDefinition extends EntityDefinition {
    const ENTITY_NAME = 'sample';
    const DEFAULT_TYPE = 'small';
    protected function defineFields() { return new FieldCollection([
        new EnumField('status', 'status', Status::Pending),
        new EnumField('code', 'code', \Domain\Code::Initial),
        new EnumField('unknown', 'unknown', getCase(Status::Pending)),
        (new EnumField('hidden', 'hidden', Status::Pending))->addFlags(new Runtime()),
        (new StringField('type', 'type'))->addFlags(new Choice([self::DEFAULT_TYPE, 'large', Status::TYPE, 7, dynamic()], true)),
        (new StringField('other', 'other'))->addFlags(new Choice(['a']))->setFlags(new Required()),
        (new StringField('skip', 'skip'))->addFlags(new Choice(getValues())),
        (new StringField('state', 'state'))->addFlags(new Choice(choices: ['A'], strict: true)),
        (new IntField('level', 'level'))->addFlags(new Choice([1, 2], true)),
        (new StringField('loose','loose'))->addFlags(new Choice(['bar'])),
        (new StringField('unset','unset'))->addFlags(new Choice(['bar'], strict: $strict)),
        (new StringField('partial','partial'))->addFlags(new Choice(['bar', ...$values], true)),
        (new EnumField('subset','subset', Status::Pending))->addFlags(new Choice(['open'], true)),
    ]);}
}";
    let idx = Index::new(dir.path(), None).unwrap();
    idx.index(&ParsedFile::from_source(path, source)).unwrap();
    idx.close().unwrap();
    let idx = Index::new(dir.path(), None).unwrap();
    let def = idx.definition("sample").unwrap().pop().unwrap();
    let options = |name| {
        def.fields
            .iter()
            .find(|f| f.name == name)
            .unwrap()
            .write_options
            .as_deref()
            .cloned()
    };
    for (name, class, case) in [
        ("status", r"Domain\State", "Pending"),
        ("code", r"Domain\Code", "Initial"),
    ] {
        assert_eq!(
            options(name),
            Some(WriteOptions::Enum {
                class: class.into(),
                case: case.into(),
                restriction: vec![],
            })
        );
    }
    assert_eq!(
        options("type"),
        Some(WriteOptions::Choices {
            strict: false,
            values: vec![
                WriteChoice::Constant {
                    class: r"Project\SampleDefinition".into(),
                    name: "DEFAULT_TYPE".into()
                },
                WriteChoice::String("large".into()),
                WriteChoice::Constant {
                    class: r"Domain\State".into(),
                    name: "TYPE".into()
                },
                WriteChoice::Integer(7),
            ]
        })
    );
    for name in ["state", "level"] {
        assert!(
            matches!(
                options(name),
                Some(WriteOptions::Choices { strict: true, .. })
            ),
            "{name}"
        );
    }
    for name in ["loose", "unset", "partial"] {
        assert!(
            matches!(
                options(name),
                Some(WriteOptions::Choices { strict: false, .. })
            ),
            "{name}"
        );
    }
    assert!(
        matches!(options("subset"), Some(WriteOptions::Enum{restriction,..}) if restriction==[WriteChoice::String("open".into())])
    );
    for name in ["unknown", "hidden", "other", "skip"] {
        assert_eq!(options(name), None, "{name}");
    }
    idx.index(&ParsedFile::from_source(
        path,
        source.replace("Status::Pending", "dynamic()"),
    ))
    .unwrap();
    assert!(
        idx.definition("sample").unwrap()[0]
            .fields
            .iter()
            .find(|f| f.name == "status")
            .unwrap()
            .write_options
            .is_none()
    );
    idx.removed_files(&[path.to_owned()]).unwrap();
    assert!(idx.definition("sample").unwrap().is_empty());
    idx.close().unwrap();
}

#[test]
fn deprecated_flag_survives_storage_with_versions_and_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let idx = Index::new(dir.path(), None).unwrap();
    index(
        r"<?php
class SampleDefinition extends EntityDefinition {
    const ENTITY_NAME = 'sample';
    protected function defineFields() {
        $fields = new FieldCollection([
            (new ListField('old', 'old'))->addFlags(new ApiAware(), new Deprecated('v6.7.13.0', 'v6.8.0.0', 'new'))->setDescription('Old'),
            new ListField('new', 'new'),
            (new StringField('kind', 'kind'))->addFlags(new Deprecated(willBeRemovedIn: 'v6.9.0.0', deprecatedSince: 'v6.7.14.0')),
            (new StringField('dynamic', 'dynamic'))->addFlags(new Deprecated(self::SINCE, 'v6.9.0.0')),
        ]);
        if (!Feature::isActive('v6.8.0.0')) {
            $fields->add((new ListField('states', 'states'))->addFlags(new Deprecated('v6.7.6.0', 'v6.8.0.0', 'kind')));
        }
        return $fields;
    }
}",
        "/project/SampleDefinition.php",
        &idx,
    );
    idx.close().unwrap();
    let idx = Index::new(dir.path(), None).unwrap();
    let def = idx.definition("sample").unwrap().pop().unwrap();
    let field = |name: &str| def.fields.iter().find(|f| f.name == name).unwrap();
    let old = field("old").deprecated.as_deref().unwrap();
    assert_eq!(
        (old.since_label(), old.removed_in_label()),
        ("6.7.13", "6.8")
    );
    assert_eq!(old.since_version(), Some((6, 7, 13)));
    assert_eq!(old.replaced_by, "new");
    assert_eq!(
        field("kind").deprecated.as_deref().unwrap().removed_in,
        "v6.9.0.0"
    );
    assert!(field("new").deprecated.is_none());
    assert!(field("dynamic").deprecated.is_none());
    let replacement = |name| {
        def.equivalent_replacement(field(name))
            .map(|f| f.name.as_str())
    };
    assert_eq!(replacement("old"), Some("new"));
    // A list cannot be renamed to a string.
    assert_eq!(
        field("states").deprecated.as_deref().unwrap().replaced_by,
        "kind"
    );
    assert_eq!(replacement("states"), None);
    idx.close().unwrap();
}
