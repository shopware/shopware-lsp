use std::{collections::HashMap, sync::Arc};

use swlsp_extension::ExtensionIndexer;
use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_lsp::{Context, DocumentSnapshot, Inspection};
use swlsp_lsp_protocol::DiagnosticSeverity;
use swlsp_shopware_dal as dal;
use swlsp_uriutil::file_uri;

use crate::diagnostics::AdminDataset;
use crate::inspections::test_support::{
    StaticDocumentResolver, check_diagnostics, document, fix_context, quick_fix_with_id,
};
use crate::inspections::{ADD_APP_READ_PERMISSION_FIX_ID, new_admin_dataset};

const MANIFEST: &str = "<manifest><meta><name>Acme</name></meta><permissions><read>category</read></permissions></manifest>";

fn fixture(manifest: &str, with_dal: bool) -> (tempfile::TempDir, Arc<dyn Inspection>) {
    let dir = tempfile::tempdir().unwrap();
    let dal = dal::Index::new(dir.path(), None).unwrap();
    if with_dal {
        for (class, parent, name, fields) in [
            (
                "Product",
                "EntityDefinition",
                "product",
                "new IdField('id','id'), \
                 new ManyToOneAssociationField('manufacturer','manufacturer_id', ManufacturerDefinition::class), \
                 new OneToManyAssociationField('categories', CategoryDefinition::class, 'product_id'), \
                 new ChildrenAssociationField(self::class), \
                 new TranslationsAssociationField(ProductTranslationDefinition::class, 'product_id')",
            ),
            (
                "ProductTranslation",
                "EntityTranslationDefinition",
                "product_translation",
                "new StringField('name', 'name')",
            ),
            (
                "Manufacturer",
                "EntityDefinition",
                "product_manufacturer",
                "new TranslatedField('name')",
            ),
            (
                "Category",
                "EntityDefinition",
                "category",
                "new TranslatedField('name')",
            ),
        ] {
            let source = format!(
                "<?php class {class}Definition extends {parent} {{
                public function getEntityName(): string {{ return '{name}'; }}
                protected function defineFields(): FieldCollection {{ return new FieldCollection([{fields}]); }}
            }}"
            );
            dal.index(&ParsedFile::new(
                format!("/project/{class}Definition.php"),
                source.into_bytes(),
            ))
            .unwrap();
        }
    }
    let extensions = ExtensionIndexer::new(dir.path(), None).unwrap();
    extensions
        .index(&ParsedFile::new(
            "/project/Acme/manifest.xml",
            manifest.as_bytes().to_vec(),
        ))
        .unwrap();
    (
        dir,
        new_admin_dataset(AdminDataset {
            dal: Arc::new(dal),
            extensions: Arc::new(extensions),
        }),
    )
}

#[test]
fn admin_dataset_selectors_check_only_the_selected_entities() {
    let (_dir, inspection) = fixture(MANIFEST, true);
    let (doc, problems) = check_diagnostics(
        inspection.as_ref(),
        "file:///project/Acme/main.ts",
        r#"
import { data } from '@shopware-ag/meteor-admin-sdk';
data.get({ id: 'sw-product-detail__product', selectors: ['{|shopware.admin.dataset.permission-missing:manufacturer.name|}', 'categories.*.name', 'manufacturer.name'] });
data.subscribe('sw-product-detail__product', handler, { selectors: ['{|shopware.admin.dataset.permission-missing:id|}', 'categories.[0].name'] });
sw.data.subscribe('{|shopware.admin.dataset.unfiltered:sw-product-detail__product|}', handler);
data.get({ id: 'sw-product-detail__product', selectors: ['unknown.name', dynamic] });
data.subscribe('sw-product-detail__product', handler, options);
data.subscribe('sw-product-detail__product', handler, { ...options });
data.subscribe('sw-product-detail__product', handler, { selectors });
data.get({id: 'sw-product-detail__product', selectors: ['manufacturer.*.name', 'categories.name']});
data.subscribe('sw-unknown', handler);
data.subscribe('sw-product-detail__product' + suffix, handler);
data.get({id: 'sw-product-detail__product', selectors: ['id' + suffix]});
data.get({id: 'sw-product-detail__product' + suffix, selectors: ['id']});
data.subscribe('sw-order-detail-base__order', handler);
"#,
    );
    assert_eq!(problems[2].severity, Some(DiagnosticSeverity::HINT));
    assert!(problems[2].fixes.is_empty());
    assert!(problems[1].message.contains("'product'"));
    let fix = quick_fix_with_id(inspection.as_ref(), ADD_APP_READ_PERMISSION_FIX_ID);
    let ctx = Context::background();
    let problem = &problems[0];
    let build = |source: &str| {
        let uri = file_uri("/project/Acme/manifest.xml");
        let resolver = StaticDocumentResolver(HashMap::from([(
            uri.clone(),
            DocumentSnapshot {
                document: document(&uri, source),
                version: Some(1),
            },
        )]));
        let context = fix_context(&doc, problem, &problem.fixes[0], Some(Arc::new(resolver)));
        assert_eq!(
            fix.present(&ctx, &context).unwrap().unwrap().title,
            "Add read permission for 'product_manufacturer'"
        );
        fix.as_rewrite().unwrap().build(&ctx, &context)
    };
    let updated = build(MANIFEST).unwrap().documents[0].apply().unwrap();
    assert!(updated.contains("<read>product_manufacturer</read>"));
    assert!(build(&updated).is_err());
}

#[test]
fn admin_dataset_skips_apps_without_dal_and_non_app_files() {
    let (_dir, without_dal) = fixture(MANIFEST, false);
    check_diagnostics(
        without_dal.as_ref(),
        "file:///project/Acme/main.js",
        "data.subscribe('sw-product-detail__product', handler);",
    );
    let (_dir, with_dal) = fixture(MANIFEST, true);
    check_diagnostics(
        with_dal.as_ref(),
        "file:///project/Other/main.js",
        "data.subscribe('sw-product-detail__product', handler);",
    );
}

#[test]
fn admin_dataset_collection_and_association_permissions() {
    let (_dir, inspection) = fixture(MANIFEST, true);
    let uri = "file:///project/Acme/main.js";
    let (_, problems) = check_diagnostics(
        inspection.as_ref(),
        uri,
        r#"
data.get({id: 'sw-product-detail__product', selectors: ['{|shopware.admin.dataset.permission-missing:categories.*|}']});
"#,
    );
    assert!(problems[0].message.contains("'product'"));
    let doc = document(
        uri,
        "data.get({id:'sw-product-detail__product', selectors:['manufacturer']});",
    );
    let problems = crate::inspections::test_support::inspect(inspection.as_ref(), &doc);
    assert_eq!(problems.len(), 2);
    assert!(problems[0].message.contains("'product'"));
    assert!(problems[1].message.contains("'product_manufacturer'"));
    check_diagnostics(
        inspection.as_ref(),
        uri,
        "import { data } from 'unrelated'; data.subscribe('sw-product-detail__product', handler);",
    );
}

#[test]
fn admin_dataset_supports_children_and_translations_collections() {
    let (_dir, inspection) = fixture(MANIFEST, true);
    let (_, problems) = check_diagnostics(
        inspection.as_ref(),
        "file:///project/Acme/main.ts",
        r#"
import { data } from '@shopware-ag/meteor-admin-sdk';
data.get({ id: 'sw-product-detail__product', selectors: ['{|shopware.admin.dataset.permission-missing:children.*.id|}', 'children.id'] });
data.get({ id: 'sw-product-detail__product', selectors: ['{|shopware.admin.dataset.permission-missing:translations.*.name|}', 'translations.name'] });
"#,
    );
    assert!(problems[0].message.contains("'product'"));
    assert!(problems[1].message.contains("'product_translation'"));
}

#[test]
fn admin_dataset_handles_mixed_selectors_operators_imports_templates_and_vue() {
    let (_dir, inspection) = fixture(MANIFEST, true);
    check_diagnostics(
        inspection.as_ref(),
        "file:///project/Acme/main.ts",
        r#"
import { data as mockData } from './fixtures';
import type { data } from './types';
import { data } from '@shopware-ag/meteor-admin-sdk';
data.get({
    id: 'sw-product-detail__product',
    timeout: 5 * 1000,
    selectors: ['{|shopware.admin.dataset.permission-missing:manufacturer.name|}', 'id' + suffix, ...extra, `manufacturer.${field}`, `{|shopware.admin.dataset.permission-missing:id|}`],
});
"#,
    );
    check_diagnostics(
        inspection.as_ref(),
        "file:///project/Acme/unrelated.ts",
        "import { other as data } from './api'; data.subscribe('sw-product-detail__product', handler);",
    );
    check_diagnostics(
        inspection.as_ref(),
        "file:///project/Acme/Component.vue",
        r#"
<template>
    <div>{{ data.subscribe('sw-product-detail__product', handler) }}</div>
</template>
<script setup lang="ts">
import { data } from '@shopware-ag/meteor-admin-sdk';
data.get({ id: 'sw-product-detail__product', selectors: ['{|shopware.admin.dataset.permission-missing:manufacturer.name|}'] });
data.subscribe('{|shopware.admin.dataset.unfiltered:sw-product-detail__product|}', handler);
</script>
"#,
    );
}

#[test]
fn admin_dataset_wildcard_read_skips_permission_warnings_but_keeps_unfiltered_hint() {
    let manifest = "<manifest><meta><name>Acme</name></meta><permissions><read>*</read></permissions></manifest>";
    let (_dir, inspection) = fixture(manifest, true);
    check_diagnostics(
        inspection.as_ref(),
        "file:///project/Acme/main.ts",
        r#"
import { data } from '@shopware-ag/meteor-admin-sdk';
data.get({ id: 'sw-product-detail__product', selectors: ['manufacturer.name', 'id'] });
data.subscribe('{|shopware.admin.dataset.unfiltered:sw-product-detail__product|}', handler);
"#,
    );
}
