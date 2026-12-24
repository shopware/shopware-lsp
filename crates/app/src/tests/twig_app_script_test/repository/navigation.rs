//! Criteria paths should select the same field for hover and navigation.
use super::{
    SCRIPT, TestClient, Value, file_uri, fixture, has_label, json, live_requests, workspace_server,
    write_file,
};

const DEFINITION: &str = "textDocument/definition";
const HOVER: &str = "textDocument/hover";

fn range(source: &str, name: &str) -> Value {
    let prefix = if source.starts_with("<?php") {
        // A field can use the same name for its column and DAL property.
        &source[..source.rfind(&format!("'{name}'")).unwrap() + 1]
    } else {
        source.split_once(name).unwrap().0
    };
    span(prefix, name)
}

fn span(prefix: &str, name: &str) -> Value {
    let line = prefix.matches('\n').count();
    let start = prefix.rsplit('\n').next().unwrap().encode_utf16().count();
    json!({
        "start": {"line":line,"character":start},
        "end": {"line":line,"character":start+name.encode_utf16().count()}
    })
}

#[test]
fn criteria_select_each_field_and_its_declaration() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    fixture(root);
    write_file(
        root,
        "src/GalleryExtension.php",
        r"<?php namespace App;
class GalleryExtension extends EntityExtension {
    public function getEntityName(): string {return 'product';}
    public function extendFields(FieldCollection $collection): void {
        $collection->add(new ManyToOneAssociationField('gallery', 'gallery_id', MediaDefinition::class));
    }
}",
    );
    let script = file_uri(&root.join(SCRIPT));
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let mut request = live_requests(&client, &script);

    for (marked, name, file, text) in [
        (
            "{% do services.repository.aggregate('product', {aggregations: [{type: 'entity', definition: 'me<caret>dia'}]}) %}",
            "media",
            "MediaDefinition",
            "DAL entity",
        ),
        (
            "{% do services.store.aggregate('product', {aggregations: [{type: 'terms', aggregation: {type: 'avg', field: 'cover.u<caret>rl'}}]}) %}",
            "url",
            "MediaDefinition",
            "media.url",
        ),
        (
            "{% do services.repository.search('product', {filter: [{field: 'co<caret>ver.url'}]}) %}",
            "cover",
            "ProductDefinition",
            "product.cover` → `media",
        ),
        (
            "{% set criteria = {term: '🔎', sort: 'productNumber,-cover.u<caret>rl,cover'} %}\n{% do services.store.search('product', criteria) %}",
            "url",
            "MediaDefinition",
            "media.url",
        ),
        (
            "{% set repo = services.repository %}{% do repo.ids('product', {associations: {cover: {associations: {pa<caret>rent: {}}}}}) %}",
            "parent",
            "MediaDefinition",
            "ManyToOneAssociationField",
        ),
        (
            "{% do services.store.search(criteria: {filter: [{type:'multi', queries: [{field:'pro<caret>ductNumber'}]}]}, entityName:'product') %}",
            "productNumber",
            "ProductDefinition",
            "product_number",
        ),
        (
            "{% do services.repository.search('product', {associations: {'gal<caret>lery': {}}}) %}",
            "gallery",
            "GalleryExtension",
            "product.gallery",
        ),
        (
            "{% do services.repository.search('product', {fields: ['gallery.u<caret>rl']}) %}",
            "url",
            "MediaDefinition",
            "StringField",
        ),
        (
            "{% do services.store.aggregate('product', {includes: {media: ['u<caret>rl']}}) %}",
            "url",
            "MediaDefinition",
            "media.url",
        ),
        (
            "{% do services.repository.search('product', {'post-filter': {'cover.u<caret>rl': 1}}) %}",
            "url",
            "MediaDefinition",
            "media.url",
        ),
    ] {
        let path = root.join(format!("src/{file}.php"));
        let php = std::fs::read_to_string(&path).unwrap();
        let location = request(DEFINITION, marked);
        assert_eq!(
            location,
            json!([{"uri":file_uri(&path), "range":range(&php, name)}]),
            "{marked}"
        );
        let hover = request(HOVER, marked);
        assert_eq!(
            hover["range"],
            range(&marked.replace("<caret>", ""), name),
            "{marked}: {hover}"
        );
        let markdown = hover["contents"]["value"].as_str().unwrap();
        assert!(
            markdown.contains(text) && markdown.contains(&format!("{file}.php#L")),
            "{marked}: {markdown}"
        );
    }
    let entity_call = "{% do services.repository.search('pro<caret>duct', {}) %}";
    let entity_location = request(DEFINITION, entity_call);
    assert_eq!(
        entity_location[0]["uri"],
        file_uri(&root.join("src/ProductDefinition.php")),
        "{entity_location}"
    );
    let entity_hover = request(HOVER, entity_call);
    let entity_markdown = entity_hover["contents"]["value"].as_str().unwrap();
    assert!(
        entity_markdown.contains("Shopware DAL entity")
            && entity_markdown.contains("ProductDefinition"),
        "{entity_hover}"
    );
    for marked in [
        "{% do services.repository.search('product', {filter: [{value: 'prod<caret>uctNumber'}]}) %}",
        "{% do services.repository.search('product', {fields: ['missing.u<caret>rl']}) %}",
        "{% do services.repository.search('product', {fields: ['u<caret>rl']}) %}",
        "{% do services.repository.search('product', {fields: ['co<caret>ver' ~ suffix]}) %}",
        "{% do services.repository.search('product', {associations: {'prod<caret>uctNumber': {}}}) %}",
        "{% do services.repository.search(entity, {fields: ['prod<caret>uctNumber']}) %}",
        "{% set services = {} %}{% do services.repository.search('product', {fields: ['prod<caret>uctNumber']}) %}",
        "{% set c = {sort: [{field: 'co<caret>ver'}]} %}{% do services.store.search('product', c) %}{% do services.store.search('media', c) %}",
    ] {
        let locations = request(DEFINITION, marked);
        assert!(
            locations.is_null() || locations == json!([]),
            "{marked}: {locations}"
        );
        assert_eq!(request(HOVER, marked), Value::Null, "{marked}");
    }
    drop(request);
    client.shutdown().unwrap();
}

#[test]
fn criteria_follow_unsaved_php_fields_and_revert_on_close() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    fixture(root);
    let script = file_uri(&root.join(SCRIPT));
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let mut request = live_requests(&client, &script);
    let path = root.join("src/MediaDefinition.php");
    let uri = file_uri(&path);
    let php = std::fs::read_to_string(&path).unwrap();
    let marked = "{% do services.store.search('product', {fields: ['cover.u<caret>rl']}) %}";
    let disk = request(DEFINITION, marked);
    assert_eq!(disk[0]["uri"], uri);
    let changed = php.replace(
        "new StringField('url', 'url')",
        "\n/* 🔎 */ new StringField('url', 'publicUrl')",
    );
    client.open(&uri, 1, &changed);
    assert!(request(DEFINITION, marked).get(0).is_none());
    let renamed = marked.replace("u<caret>rl", "pub<caret>licUrl");
    let location = request(DEFINITION, &renamed);
    assert_eq!(
        location[0]["range"],
        range(&changed, "publicUrl"),
        "{location}"
    );
    assert!(has_label(
        &request("textDocument/completion", &renamed),
        "publicUrl"
    ));
    assert!(
        request(HOVER, &renamed)["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("media.publicUrl")
    );
    client.change(&uri, 2, "<?php // removed");
    assert!(request(DEFINITION, &renamed).get(0).is_none());
    assert!(request(HOVER, marked).is_null());
    client.close_document(&uri);
    assert_eq!(request(DEFINITION, marked), disk);
    drop(request);
    client.shutdown().unwrap();
}

#[test]
fn dal_field_paths_share_live_targets_across_filters_and_scripts() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    fixture(root);
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let path = root.join("src/MediaDefinition.php");
    let uri = file_uri(&path);
    let php = std::fs::read_to_string(&path).unwrap();
    let changed = php.replace(
        "new StringField('url', 'url')",
        "\n/* 🔎 */ new StringField('url', 'publicUrl')",
    );
    client.open(&uri, 1, &changed);
    for (file, marked) in [
        (
            "src/Filter.php",
            "<?php /* 🔎 */ new EqualsFilter(value: $value, field: 'product.cover.pub<caret>licUrl');",
        ),
        (
            "Resources/app/administration/index.js",
            "/* 🔎 */ Criteria.equals('cover.pub<caret>licUrl', 1)",
        ),
        (
            "Resources/app/administration/index.ts",
            "/* 🔎 */ criteria.addFields(['product.cover.pub<caret>licUrl'])",
        ),
        (
            "Resources/app/administration/detail.vue",
            r#"<script setup lang="ts">
const q: Criteria = new Criteria().addAssociation('cover').addFields('productNumber', 'cover.pub<caret>licUrl');
this.repositoryFactory.create('product').search(q.setLimit(1));
</script>"#,
        ),
        (
            SCRIPT,
            "{% do services.store.search('product', {term: '🔎', sort: 'productNumber,-cover.pub<caret>licUrl'}) %}",
        ),
    ] {
        let document = file_uri(&root.join(file));
        let mut request = live_requests(&client, &document);
        let definition = request(DEFINITION, marked);
        assert_eq!(
            definition,
            json!([{"uri":uri, "range":range(&changed, "publicUrl")}]),
            "{file}"
        );
        let hover = request(HOVER, marked);
        let source = marked.replace("<caret>", "");
        let expected = span(source.split_once("publicUrl").unwrap().0, "publicUrl");
        assert_eq!(hover["range"], expected, "{file}: {hover}");
        let items = request("textDocument/completion", marked);
        let edit = &super::suggestion(&items, "publicUrl")["textEdit"];
        assert_eq!(edit["range"], expected, "{file}: {edit}");
        assert_eq!(edit["newText"], "publicUrl");
        assert!(!has_label(&items, "productNumber"));
        assert!(!has_label(&items, "url"));
        let invalid = marked.replace("cover.", "productNumber.");
        assert!(request(DEFINITION, &invalid).get(0).is_none(), "{file}");
        let hover = request(HOVER, &invalid);
        assert!(
            !hover["contents"]["value"]
                .as_str()
                .unwrap_or_default()
                .contains("Shopware DAL"),
            "{file}: {hover}"
        );
        drop(request);
        client.close_document(&document);
    }
    client.close_document(&uri);
    let document = file_uri(&root.join("src/Query.php"));
    let mut request = live_requests(&client, &document);
    let ordinary = request(HOVER, "<?php $value = 'product.cover.u<caret>rl';");
    assert!(
        ordinary["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("product.cover.url")
    );
    let field = "<?php new EqualsFilter('product.cover.u<caret>rl', $value);";
    assert_eq!(request(DEFINITION, field)[0]["range"], range(&php, "url"));
    let items = request(
        "textDocument/completion",
        "<?php new EqualsFilter('product.co<caret>ver.url', $value);",
    );
    assert!(has_label(&items, "cover"));
    assert!(!has_label(&items, "productNumber"));
    let items = request(
        "textDocument/completion",
        "<?php new EqualsFilter('product.cover.<caret>', $value);",
    );
    assert!(has_label(&items, "url"));
    assert!(!has_label(&items, "publicUrl"));
    drop(request);
    client.shutdown().unwrap();
}
