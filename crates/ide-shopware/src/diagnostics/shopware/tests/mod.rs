//! Tests of the Shopware DAL, App Script and snippet analyzer group.

mod app_script;
mod app_script_criteria;
mod app_script_writer;
mod dal_definition;
mod dal_entity;
mod dal_field;
mod primary_order;
mod snippet_files;

fn index_product_fields(dal: &swlsp_shopware_dal::Index) {
    use swlsp_store::{Indexer, ParsedFile};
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

/// A sales channel whose list was renamed, with a removed association.
fn index_deprecated_fields(dal: &swlsp_shopware_dal::Index) {
    use swlsp_store::{Indexer, ParsedFile};
    dal.index(&ParsedFile::from_source("/project/ChannelDefinition.php", r"<?php
class ChannelDefinition extends EntityDefinition {
    const ENTITY_NAME = 'channel';
    protected function defineFields() {return new FieldCollection([
        (new ListField('ip_whitelist', 'ipWhitelist'))->addFlags(new Deprecated('v6.7.13.0', 'v6.8.0.0', 'ipAllowlist')),
        new ListField('ip_allowlist', 'ipAllowlist'),
        (new ListField('states', 'states'))->addFlags(new Deprecated('v6.7.6.0', 'v6.8.0.0', 'type')),
        new StringField('type', 'type'),
        (new StringField('vat', 'vat'))->addFlags(new Deprecated('v6.7.6.0', 'v6.8.0.0')),
        (new ManyToOneAssociationField('kind', 'kind_id', KindDefinition::class))->addFlags(new Deprecated('v6.7.14.0', 'v6.9.0.0', 'type')),
    ]);}
}
class KindDefinition extends EntityDefinition {
    const ENTITY_NAME = 'channel_kind';
    protected function defineFields() {return new FieldCollection([new StringField('name', 'name')]);}
}")).unwrap();
}
