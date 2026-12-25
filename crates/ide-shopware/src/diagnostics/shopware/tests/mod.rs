//! Tests of the Shopware analyzer group.

mod admin_api_contract;
mod app_script;
mod app_script_criteria;
mod app_script_writer;
mod asset_dependency;
mod dal_definition;
mod dal_entity;
mod dal_field;
mod decoration;
mod entity_snapshot;
mod php_api_contract;
mod php_listeners;
mod php_local;
mod php_preflight;
mod php_review;
mod php_semantic;
mod services_xml;
mod snippet_files;
mod store_composer;
mod store_files;
mod theme;

fn index_product_fields(dal: &swlsp_shopware_dal::Index) {
    use swlsp_indexer::{Indexer, ParsedFile};
    dal.index(&ParsedFile::from_source("/project/Definitions.php", r"<?php
class ProductDefinition extends EntityDefinition {
    const ENTITY_NAME = 'product';
    protected function defineFields() {return new FieldCollection([
        new StringField('product_number', 'productNumber'),
        new ManyToOneAssociationField('manufacturer', 'manufacturer_id', ManufacturerDefinition::class),
        new ManyToOneAssociationField('other', 'other_id', AbsentDefinition::class),
    ]);}
}
class ManufacturerDefinition extends EntityDefinition {
    const ENTITY_NAME = 'product_manufacturer';
    protected function defineFields() {return new FieldCollection([
        new TranslatedField('name'),
        new StringField('link', 'link'),
        new StringField('line', 'line'),
        new StringField('lint', 'lint'),
    ]);}
}")).unwrap();
}
