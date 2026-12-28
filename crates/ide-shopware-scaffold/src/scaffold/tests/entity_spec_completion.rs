//! Short entity specs: what the server fills in.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};
use swlsp_shopware_entityschema as es;
use tempfile::TempDir;

use super::entity_schema::{
    apply, composer, dal_index, file_after, index_dal_definition, load_path, migration_after,
    preview, uri,
};
use super::{index_source, path_string};
use crate::scaffold::{EntitySchemaPreviewRequest, Provider};

const PRODUCT: &str = r"<?php declare(strict_types=1);
namespace Shopware\Core\Content\Product;
use Shopware\Core\Framework\DataAbstractionLayer\EntityDefinition;
use Shopware\Core\Framework\DataAbstractionLayer\Field\IdField;
use Shopware\Core\Framework\DataAbstractionLayer\Field\VersionField;
use Shopware\Core\Framework\DataAbstractionLayer\FieldCollection;
class ProductDefinition extends EntityDefinition {
    public const ENTITY_NAME = 'product';
    protected function defineFields(): FieldCollection {
        return new FieldCollection([new IdField('id', 'id'), new VersionField()]);
    }
}";

struct Shop {
    root: TempDir,
    dal: Arc<swlsp_shopware_dal::Index>,
    _cache: TempDir,
    provider: Provider,
}

fn shop() -> Shop {
    let root = TempDir::new().unwrap();
    let cache = TempDir::new().unwrap();
    composer(root.path(), "acme/blog", "Acme\\Blog", Some("~6.7"));
    fs::create_dir_all(root.path().join("src")).unwrap();
    let dal = dal_index(cache.path());
    index_source(
        &*dal,
        root.path()
            .join("vendor/shopware/core/Content/Product/ProductDefinition.php"),
        PRODUCT,
    );
    index_dal_definition(
        &dal,
        root.path()
            .join("vendor/shopware/core/Content/Media/MediaDefinition.php"),
        "Shopware\\Core\\Content\\Media",
        "MediaDefinition",
        "media",
    );
    // A fixture named like a real entity, and one that only contains it.
    index_dal_definition(
        &dal,
        root.path()
            .join("vendor/shopware/core/Framework/Test/MediaDefinition.php"),
        "Shopware\\Core\\Framework\\Test",
        "MediaDefinition",
        "media",
    );
    index_dal_definition(
        &dal,
        root.path()
            .join("vendor/shopware/core/Content/Media/FolderDefinition.php"),
        "Shopware\\Core\\Content\\Media",
        "FolderDefinition",
        "a_media_folder",
    );
    let provider = Provider::new(&path_string(root.path()), None, None, Some(dal.clone()));
    Shop {
        root,
        dal,
        _cache: cache,
        provider,
    }
}

fn short(root: &Path, mut spec: Value) -> EntitySchemaPreviewRequest {
    spec["pluginRootUri"] = json!(uri(root));
    spec["createMigration"] = json!(true);
    EntitySchemaPreviewRequest {
        spec: serde_json::from_value(spec).unwrap(),
        ..EntitySchemaPreviewRequest::default()
    }
}

#[test]
fn a_field_needs_only_its_kind_and_property_and_a_relation_its_target() {
    let shop = shop();
    let root = shop.root.path();
    let request = short(
        root,
        json!({
            "className": "BlogPost",
            "entityName": "acme_blog_post",
            "fields": [
                {"kind": "string", "propertyName": "metaTitle", "required": true, "translated": true},
                {"kind": "bool", "propertyName": "active"},
                {"kind": "many-to-one", "propertyName": "cover", "targetEntityName": "media"},
                {"kind": "many-to-one", "propertyName": "product", "targetEntityName": "product",
                 "required": true, "deleteBehavior": "cascade"},
                {"kind": "many-to-many", "propertyName": "gallery", "targetEntityName": "media"},
            ],
        }),
    );
    let response = preview(&shop.provider, &request);
    assert!(response.issues.is_empty(), "{:?}", response.issues);

    let definition = file_after(&response.files, |uri| {
        uri.ends_with("/src/Content/BlogPost/BlogPostDefinition.php")
    });
    for expected in [
        "namespace Acme\\Blog\\Content\\BlogPost;",
        "use Shopware\\Core\\Content\\Media\\MediaDefinition;",
        "new IdField('id', 'id')",
        "new FkField('cover_id', 'coverId', MediaDefinition::class)",
        "new FkField('product_id', 'productId', ProductDefinition::class)",
        "new ReferenceVersionField(ProductDefinition::class",
        "BlogPostMediaDefinition::class, 'acme_blog_post_id', 'media_id'",
    ] {
        assert!(definition.contains(expected), "{expected} in {definition}");
    }
    // `dal:validate` rejects the flag on this side of the relation.
    assert!(!definition.contains("CascadeDelete"), "{definition}");

    let entity = file_after(&response.files, |uri| uri.ends_with("/BlogPostEntity.php"));
    assert!(
        entity.contains("getGallery(): ?MediaCollection"),
        "{entity}"
    );
    assert!(
        entity.contains("setGallery(MediaCollection $gallery)"),
        "{entity}"
    );

    let migration = migration_after(&response.files);
    for expected in [
        "CreateBlogPost",
        "`meta_title` VARCHAR(255) NULL",
        "`cover_id` BINARY(16) NULL",
        "FOREIGN KEY (`product_id`, `product_version_id`) REFERENCES `product` (`id`, `version_id`) ON DELETE CASCADE",
    ] {
        assert!(migration.contains(expected), "{expected} in {migration}");
    }

    // The mapping of the many-to-many field is ready to preview next.
    assert_eq!(response.next_specs.len(), 1);
    let mapping = &response.next_specs[0];
    assert_eq!(mapping.definition_kind, es::DEFINITION_MAPPING);
    assert_eq!(mapping.entity_name, "acme_blog_post_media");
    apply(&shop.provider, &request, &response.revision, false);
    let written = root.join("src/Content/BlogPost/BlogPostDefinition.php");
    index_source(&*shop.dal, &written, &fs::read_to_string(&written).unwrap());
    let request = EntitySchemaPreviewRequest {
        spec: mapping.clone(),
        ..EntitySchemaPreviewRequest::default()
    };
    let response = preview(&shop.provider, &request);
    assert!(response.issues.is_empty(), "{:?}", response.issues);
    assert!(response.next_specs.is_empty());
    let definition = file_after(&response.files, |uri| {
        uri.ends_with("/Aggregate/BlogPostMedia/BlogPostMediaDefinition.php")
    });
    assert!(definition.contains("extends MappingEntityDefinition"));
    apply(&shop.provider, &request, &response.revision, false);
}

#[test]
fn a_cascade_of_the_table_survives_an_edit() {
    let shop = shop();
    let root = shop.root.path();
    let request = short(
        root,
        json!({
            "className": "Comment",
            "entityName": "acme_comment",
            "fields": [{"kind": "many-to-one", "propertyName": "cover", "targetEntityName": "media",
                        "required": true, "deleteBehavior": "cascade"}],
        }),
    );
    let response = preview(&shop.provider, &request);
    assert!(response.issues.is_empty(), "{:?}", response.issues);
    apply(&shop.provider, &request, &response.revision, false);

    let mut loaded = load_path(
        &shop.provider,
        &root.join("src/Content/Comment/CommentDefinition.php"),
    );
    let cover = loaded
        .fields
        .iter()
        .position(|field| field.property_name == "cover")
        .unwrap();
    assert_eq!(loaded.fields[cover].delete_behavior, es::DELETE_CASCADE);
    let unchanged = preview(
        &shop.provider,
        &EntitySchemaPreviewRequest {
            spec: loaded.clone(),
            ..EntitySchemaPreviewRequest::default()
        },
    );
    assert!(!unchanged.drift, "{}", unchanged.drift_message);
    assert!(unchanged.issues.is_empty(), "{:?}", unchanged.issues);
    assert!(
        !unchanged
            .files
            .iter()
            .any(|file| file.uri.contains("/Migration/"))
    );

    loaded.fields[cover].delete_behavior = es::DELETE_RESTRICT.to_owned();
    let changed = preview(
        &shop.provider,
        &EntitySchemaPreviewRequest {
            spec: loaded,
            ..EntitySchemaPreviewRequest::default()
        },
    );
    assert!(migration_after(&changed.files).contains("ON DELETE RESTRICT"));
}

#[test]
fn a_directory_that_does_not_exist_is_created_only_below_the_sources() {
    let shop = shop();
    let root = shop.root.path();
    let spec = json!({"className": "Tag", "entityName": "acme_tag", "fields": []});
    let mut below = spec.clone();
    below["directoryUri"] = json!(uri(root.join("src/Entity/Tag")));
    let response = preview(&shop.provider, &short(root, below));
    assert!(response.issues.is_empty(), "{:?}", response.issues);
    file_after(&response.files, |uri| {
        uri.ends_with("/src/Entity/Tag/TagDefinition.php")
    });

    let mut beside = spec;
    beside["directoryUri"] = json!(uri(root.join("lib/Tag")));
    let error = shop
        .provider
        .entity_schema_preview(&super::ctx(), Some(&super::raw(&short(root, beside))))
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains("does not exist"), "{error}");
}

#[test]
fn a_wrong_target_and_a_taken_name_are_named() {
    let shop = shop();
    let root = shop.root.path();
    let messages = |spec: Value| -> Vec<String> {
        preview(&shop.provider, &short(root, spec))
            .issues
            .into_iter()
            .map(|issue| issue.message)
            .collect()
    };
    let related = |target: &str| {
        json!({"className": "Tag", "entityName": "acme_tag", "fields": [
            {"kind": "many-to-one", "propertyName": "owner", "targetEntityName": target},
        ]})
    };
    assert_eq!(
        messages(related("prodcut")),
        ["The entity prodcut does not exist; did you mean product?"]
    );
    assert_eq!(
        messages(related("acme_other")),
        ["The entity acme_other does not exist"]
    );
    assert_eq!(
        messages(json!({"className": "Product", "entityName": "product", "fields": []})),
        [
            "product is already defined by Shopware\\Core\\Content\\Product\\ProductDefinition; load that definition to edit it, or choose another name"
        ]
    );
}

#[test]
fn search_lists_the_named_entity_first_and_fixtures_last() {
    let shop = shop();
    let found: Vec<String> = shop
        .provider
        .entity_schema_search(&super::ctx(), Some(&json!({"query": "media"})))
        .unwrap()
        .unwrap_or_default()
        .into_iter()
        .map(|target| target.definition_class)
        .collect();
    assert_eq!(
        found,
        [
            "Shopware\\Core\\Content\\Media\\MediaDefinition",
            "Shopware\\Core\\Content\\Media\\FolderDefinition",
            "Shopware\\Core\\Framework\\Test\\MediaDefinition",
        ]
    );
}

#[test]
fn a_one_to_many_finds_the_column_that_points_back() {
    let shop = shop();
    let root = shop.root.path();
    index_source(
        &*shop.dal,
        root.join("src/Content/Comment/CommentDefinition.php"),
        r"<?php declare(strict_types=1);
namespace Acme\Blog\Content\Comment;
use Shopware\Core\Framework\DataAbstractionLayer\EntityDefinition;
use Shopware\Core\Framework\DataAbstractionLayer\Field\FkField;
use Shopware\Core\Framework\DataAbstractionLayer\Field\IdField;
use Shopware\Core\Framework\DataAbstractionLayer\FieldCollection;
class CommentDefinition extends EntityDefinition {
    public const ENTITY_NAME = 'acme_comment';
    protected function defineFields(): FieldCollection {
        return new FieldCollection([new IdField('id', 'id'), new FkField('post_id', 'postId', PostDefinition::class)]);
    }
}",
    );
    let response = preview(
        &shop.provider,
        &short(
            root,
            json!({
                "className": "BlogPost",
                "entityName": "acme_blog_post",
                "fields": [{"kind": "one-to-many", "propertyName": "comments", "targetEntityName": "acme_comment"}],
            }),
        ),
    );
    assert!(response.issues.is_empty(), "{:?}", response.issues);
    let definition = file_after(&response.files, |uri| {
        uri.ends_with("/BlogPostDefinition.php")
    });
    assert!(
        definition.contains("CommentDefinition::class, 'post_id'"),
        "{definition}"
    );
}
