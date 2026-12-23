//! CMS definitions cross the Administration, Twig and document lifecycle boundaries.
use super::support::{TestClient, file_uri, write_file};
use crate::workspace_factory_in;
use serde_json::json;
use swlsp_lsp::Server;

#[test]
fn twig_cms_config_uses_plugin_defaults_and_unsaved_js_ranges() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    let js = r#"Shopware.Service('cmsService').registerCmsElement({
        name: 'promo', defaultConfig: { 'boxLayout': { source: 'static', value: 'standard' } }
    });"#;
    let registration = file_uri(&write_file(
        root,
        "custom/plugins/Promo/src/Resources/app/administration/src/cms.js",
        js,
    ));
    let template = file_uri(&write_file(
        root,
        "templates/storefront/element/cms-element-promo.html.twig",
        "",
    ));
    write_file(
        root,
        "templates/card.html.twig",
        "{{ product.name }} {{ layout }}",
    );
    write_file(
        root,
        "templates/caller.html.twig",
        "{% include 'storefront/element/cms-element-promo.html.twig' with { sliderConfig: { boxLayout: { value: 'other' }, extra: true } } %}",
    );
    let server = Server::new(None, "", "test");
    server.configure_project_detection(true, false);
    server.set_workspace_factory(workspace_factory_in(cache.path().to_path_buf()));
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    client.open(&template, 1, "");
    let mut version = 1;
    let mut edit_template = |text: &str| {
        version += 1;
        client.change(&template, version, text);
    };
    let at = |character: usize| json!({"textDocument":{"uri":template},"position":{"line":0,"character":character}});
    let completion = |offset| {
        let result = client.call("textDocument/completion", at(offset));
        result
            .get("items")
            .unwrap_or(&result)
            .as_array()
            .cloned()
            .unwrap_or_default()
    };
    for text in [
        "{{ element.config.boxLayout.value }}",
        "{% sw_include 'card.html.twig' with { layout: element.translated.config.boxLayout.value } %}",
        "{% if not sliderConfig %}{% set sliderConfig = element.fieldConfig.elements %}{% endif %}{{ sliderConfig.boxLayout.value }}",
        "{{ element.translated.config.boxLayout.value }}",
        "{% set config = element.fieldConfig.elements %}{{ config.boxLayout.value }}",
        "{% if not config %}{% set config = element.fieldConfig.elements %}{% endif %}{{ config.boxLayout.value }}",
        "{% set fieldConfig = cond ? element.fieldConfig : null %}{{ fieldConfig.elements.boxLayout.value }}",
    ] {
        edit_template(text);
        let offset = text.find("boxLayout").unwrap();
        let items = completion(offset);
        assert!(
            items.iter().any(|item| item["label"] == "boxLayout"
                && item["detail"].as_str().unwrap().contains("standard")),
            "{text}: {items:?}"
        );
        assert!(
            !items.iter().any(|item| item["label"] == "product"),
            "{text}: {items:?}"
        );
        let definition = client.call("textDocument/definition", at(offset + 1));
        assert_eq!(definition[0]["uri"], registration, "{text}: {definition}");
        assert_eq!(definition[0]["range"]["start"]["line"], 1);
        let value = text.find(".value").unwrap() + 2;
        let hover = client.call("textDocument/hover", at(value));
        let info = hover["contents"]["value"].as_str().unwrap();
        assert!(
            info.contains("string") && info.contains("standard"),
            "{text}: {info}"
        );
        let definition = client.call("textDocument/definition", at(value));
        assert_eq!(definition[0]["uri"], registration);
        assert_eq!(
            definition[0]["range"]["start"]["character"],
            js.lines().nth(1).unwrap().find("value").unwrap()
        );
    }

    let edited = js
        .replace("'boxLayout'", "/* 🎨 */ 'accent'")
        .replace("'standard'", "true");
    client.open(&registration, 1, js);
    client.change(&registration, 2, &edited);
    let text = "{{ element.config.accent.value }}";
    edit_template(text);
    let offset = text.find("accent").unwrap();
    let items = completion(offset);
    assert!(
        items
            .iter()
            .any(|item| item["label"] == "accent"
                && item["detail"].as_str().unwrap().contains("bool")),
        "{items:?}"
    );
    assert!(!items.iter().any(|item| item["label"] == "boxLayout"));
    let definition = client.call("textDocument/definition", at(offset + 1));
    let line = edited.lines().nth(1).unwrap();
    let column = line[..line.find("accent").unwrap()].encode_utf16().count();
    assert_eq!(
        definition[0]["range"],
        json!({"start":{"line":1,"character":column},"end":{"line":1,"character":column+6}})
    );
    client.close_document(&registration);
    assert!(
        completion(offset)
            .iter()
            .any(|item| item["label"] == "boxLayout")
    );

    for text in [
        "{% set element = other %}{{ element.config.boxLayout }}",
        "{% for element in other %}{{ element.config.boxLayout }}{% endfor %}",
        "{% macro show(element) %}{{ element.config.boxLayout }}{% endmacro %}",
        "{% set config = element.config %}{% set config = other %}{{ config.boxLayout }}",
    ] {
        edit_template(text);
        let offset = text.find("boxLayout").unwrap();
        assert!(
            !completion(offset)
                .iter()
                .any(|item| item["label"] == "boxLayout"),
            "{text}"
        );
    }
    edit_template("{{ element.config. }}");
    assert!(
        completion("{{ element.config.".len())
            .iter()
            .any(|item| item["label"] == "boxLayout")
    );
    for text in [
        "{{ element.config[dynamic].value }}",
        "{% for setting in element.config %}{{ setting.value }}{% endfor %}",
    ] {
        edit_template(text);
        let offset = text.find(".value").unwrap() + 1;
        let definition = client.call("textDocument/definition", at(offset));
        assert!(definition.is_null(), "{text}: {definition}");
        let hover = client.call("textDocument/hover", at(offset));
        assert!(!hover.to_string().contains("boxLayout"), "{text}: {hover}");
    }
    client.shutdown().unwrap();
}

#[test]
fn twig_semantic_tokens_follow_cms_registrations_and_php_getters() {
    use swlsp_lsp_protocol::{
        SEMANTIC_MODIFIER_CMS_CONFIG as CMS, SEMANTIC_MODIFIER_PHP_MEMBER as PHP,
        SEMANTIC_TOKEN_PARAMETER as PARAMETER, SEMANTIC_TOKEN_PROPERTY as PROPERTY,
        SEMANTIC_TOKEN_VARIABLE as VARIABLE,
    };
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    let js = "Shopware.Service('cmsService').registerCmsElement({ name: 'promo', defaultConfig: { layout: { value: 'plain' } } });";
    let registration = file_uri(&write_file(
        root,
        "custom/plugins/Promo/src/Resources/app/administration/src/cms.js",
        js,
    ));
    write_file(
        root,
        "src/FieldConfig.php",
        r"<?php
        namespace Shopware\Core\Content\Cms\DataResolver;
        class FieldConfig { public function getValue(): mixed {} }",
    );
    let text = "🎨 {{ element.config.layout.value }}";
    let template = file_uri(&write_file(
        root,
        "templates/storefront/element/cms-element-promo.html.twig",
        text,
    ));
    let server = Server::new(None, "", "test");
    server.configure_project_detection(true, false);
    server.set_workspace_factory(workspace_factory_in(cache.path().to_path_buf()));
    let client = TestClient::start(&server);
    let init = client.initialize(root, json!({}));
    let modifiers = &init["capabilities"]["semanticTokensProvider"]["legend"]["tokenModifiers"];
    assert_eq!(modifiers[CMS.trailing_zeros() as usize], "cmsConfig");
    assert_eq!(modifiers[PHP.trailing_zeros() as usize], "phpMember");
    client.wait_notification("shopware/indexingCompleted");
    client.open(&template, 1, text);
    let tokens = || {
        client.call(
            "textDocument/semanticTokens/full",
            json!({"textDocument":{"uri":template}}),
        )["data"]
            .clone()
    };
    let original = tokens();
    assert_eq!(
        original,
        json!([
            0, 6, 7, PARAMETER, 0, 0, 8, 6, PROPERTY, 0, 0, 7, 6, PROPERTY, CMS, 0, 7, 5, PROPERTY,
            CMS
        ])
    );
    client.open(&registration, 1, js);
    client.change(&registration, 2, &js.replace("layout", "style"));
    let edited = tokens();
    assert_eq!(edited[14], 0);
    assert_eq!(edited[19], 0);
    client.close_document(&registration);
    assert_eq!(tokens(), original);

    // PHP metadata can be shared across FieldConfig instances. Registration
    // metadata is specific to the field, even within the same expression.
    client.change(&template, 2,
        "{% set config = element.fieldConfig.elements %}{{ config.layout.value }}{{ config.unknown.value }}");
    let data: Vec<u32> = serde_json::from_value(tokens()).unwrap();
    let (tokens, remainder) = data.as_chunks::<5>();
    assert!(remainder.is_empty());
    let fields: Vec<_> = tokens.iter().map(|t| (t[3], t[4])).collect();
    assert!(
        fields.ends_with(&[
            (VARIABLE, 0),
            (PROPERTY, CMS),
            (PROPERTY, CMS | PHP),
            (VARIABLE, 0),
            (PROPERTY, 0),
            (PROPERTY, PHP)
        ]),
        "{fields:?}"
    );
    client.shutdown().unwrap();
}

#[test]
fn twig_origin_php_references_use_live_open_php_ranges() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    let php_disk = "<?php\nnamespace App;\nclass Product {\n    public function getNumber(): string { return ''; }\n    public function read(): string { return $this->getNumber(); }\n}\n";
    let php_uri = file_uri(&write_file(root, "src/Product.php", php_disk));
    let twig_source = "{# @var product \\App\\Product #}\n{{ product.number }}\n";
    let twig_uri = file_uri(&write_file(root, "templates/page.html.twig", twig_source));
    let server = Server::new(None, "", "test");
    server.configure_project_detection(true, false);
    server.set_workspace_factory(workspace_factory_in(cache.path().to_path_buf()));
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    client.open(&twig_uri, 1, twig_source);
    let shifted_php = format!("<?php\n\n\n\n{}", &php_disk["<?php\n".len()..]);
    client.open(&php_uri, 1, &shifted_php);
    let locations = client.call(
        "textDocument/references",
        json!({
            "textDocument": { "uri": twig_uri },
            "position": { "line": 1, "character": 12 },
            "context": { "includeDeclaration": true }
        }),
    );
    let items = locations.as_array().unwrap();
    let php_lines: Vec<u64> = items
        .iter()
        .filter(|loc| loc["uri"] == php_uri)
        .map(|loc| loc["range"]["start"]["line"].as_u64().unwrap())
        .collect();
    assert_eq!(php_lines, vec![6, 7], "{locations}");
    assert!(
        items.iter().any(|loc| loc["uri"] == twig_uri),
        "{locations}"
    );
    client.shutdown().unwrap();
}

#[test]
fn twig_hover_origin_links_use_live_php_getter_and_render_call() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    let php = r"<?php
namespace App;
class Product {
    public function getNumber(): string { return ''; }
}
class Controller {
    public function page(Product $product) {
        return $this->render('page.html.twig', ['product' => $product]);
    }
}";
    let php_uri = file_uri(&write_file(root, "src/Product.php", php));
    let twig = "{{ product.number }}";
    let twig_uri = file_uri(&write_file(root, "templates/page.html.twig", twig));
    let server = Server::new(None, "", "test");
    server.configure_project_detection(true, false);
    server.set_workspace_factory(workspace_factory_in(cache.path().to_path_buf()));
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    client.open(&twig_uri, 1, twig);
    let hover = || {
        let result = client.call(
            "textDocument/hover",
            json!({
                "textDocument": {"uri": twig_uri},
                "position": {"line": 0, "character": 13},
            }),
        );
        result["contents"]["value"]
            .as_str()
            .expect("hover")
            .to_owned()
    };
    let disk = hover();
    assert!(
        disk.contains("Product.php#L4,") && disk.contains("Product.php#L8,"),
        "{disk}"
    );
    let shifted = php.replace("<?php", "<?php\n\n");
    client.open(&php_uri, 1, &shifted);
    let live = hover();
    assert!(
        live.contains("Product.php#L6,") && live.contains("Product.php#L10,"),
        "{live}"
    );
    client.change(
        &php_uri,
        2,
        &shifted
            .replace("getNumber", "getOther")
            .replace("page.html.twig", "other.html.twig"),
    );
    let removed = hover();
    assert!(!removed.contains("Product.php#L"), "{removed}");
    client.close_document(&php_uri);
    assert_eq!(disk, hover());
    client.shutdown().unwrap();
}

#[test]
fn twig_cms_block_slots_use_the_current_assignment_and_live_registration() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    let js = r#"Shopware.Service('cmsService').registerCmsBlock({
        name: 'image-text', slots: { left: { type: 'image' }, 'right': 'text' }
    });
    Shopware.Service('cmsService').registerCmsElement({
        name: 'image', defaultConfig: { displayMode: { source: 'static', value: 'cover' } }
    });
    Shopware.Service('cmsService').registerCmsElement({
        name: 'text', defaultConfig: { content: { source: 'static', value: 'Hello' } }
    });"#;
    let registration = file_uri(&write_file(
        root,
        "custom/plugins/Promo/src/Resources/app/administration/src/cms.js",
        js,
    ));
    let template = file_uri(&write_file(
        root,
        "templates/storefront/block/cms-block-image-text.html.twig",
        "",
    ));
    let image = file_uri(&write_file(
        root,
        "templates/storefront/element/cms-element-image.html.twig",
        "",
    ));
    let text = file_uri(&write_file(
        root,
        "templates/storefront/element/cms-element-text.html.twig",
        "",
    ));
    let server = Server::new(None, "", "test");
    server.configure_project_detection(true, false);
    server.set_workspace_factory(workspace_factory_in(cache.path().to_path_buf()));
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let source = "{% set element = block.slots.getSlot('left') %}{{ element.config.displayMode.value }}\n\
        {% set element = block.slots.getSlot('right') %}{{ element.translated.config.content.value }}\n\
        {% sw_include 'storefront/element/cms-element-' ~ element.type ~ '.html.twig' ignore missing %}";
    client.open(&template, 1, source);
    let at = |line: usize, character: usize| json!({"textDocument":{"uri": template}, "position":{"line":line,"character":character}});
    let complete = |line, offset| {
        let result = client.call("textDocument/completion", at(line, offset));
        result
            .get("items")
            .unwrap_or(&result)
            .as_array()
            .cloned()
            .unwrap_or_default()
    };
    let slot = source.find("left").unwrap();
    let items = complete(0, slot + 1);
    let left = items.iter().find(|i| i["label"] == "left").unwrap();
    assert!(left["detail"].as_str().unwrap().contains("image"));
    assert_eq!(
        left["textEdit"],
        json!({"range":{"start":{"line":0,"character":slot},"end":{"line":0,"character":slot+4}},"newText":"left"})
    );
    assert!(items.iter().any(|i| i["label"] == "right"));
    let hover = client.call("textDocument/hover", at(1, slot + 2));
    assert!(
        hover["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("Default element `text`"),
        "{hover}"
    );
    for (line, field, other) in [(0, "displayMode", "content"), (1, "content", "displayMode")] {
        let line_text = source.lines().nth(line).unwrap();
        let offset = line_text.find(field).unwrap();
        let items = complete(line, offset);
        assert!(
            items.iter().any(|i| i["label"] == field),
            "{field}: {items:?}"
        );
        assert!(!items.iter().any(|i| i["label"] == other));
        let def = client.call("textDocument/definition", at(line, offset + 1));
        assert_eq!(def[0]["uri"], registration, "{field}: {def}");
    }
    let target = at(
        2,
        source.lines().nth(2).unwrap().find("cms-element-").unwrap(),
    );
    let hover = client.call("textDocument/hover", target.clone());
    assert!(
        hover["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("cms-element-text.html.twig` (registered default)"),
        "{hover}"
    );
    let def = client.call("textDocument/definition", target);
    assert_eq!(def[0]["uri"], text, "{def}");
    assert_eq!(def[1]["uri"], image);

    let edited = js.replace("'right'", "/* 🎨 */ 'right'");
    client.open(&registration, 1, js);
    client.change(&registration, 2, &edited);
    let def = client.call("textDocument/definition", at(1, slot + 1));
    assert_eq!(def[0]["uri"], registration, "{def}");
    let column = edited
        .lines()
        .nth(1)
        .unwrap()
        .split_once("right")
        .unwrap()
        .0
        .encode_utf16()
        .count();
    assert_eq!(
        def[0]["range"],
        json!({"start":{"line":1,"character":column},"end":{"line":1,"character":column+5}})
    );
    let hover = client.call(
        "textDocument/hover",
        at(
            1,
            source
                .lines()
                .nth(1)
                .unwrap()
                .find("element.translated")
                .unwrap()
                + 1,
        ),
    );
    let info = hover["contents"]["value"].as_str().unwrap();
    assert!(
        info.contains("right → text") && info.contains(&format!("cms.js#L2,{}", column + 1)),
        "{info}"
    );
    client.change(&registration, 3, "");
    assert!(!complete(0, slot).iter().any(|i| i["label"] == "left"));
    client.close_document(&registration);
    for (version, partial) in [
        (2, "{{ block.slots.getSlot('') }}"),
        (3, "{{ block.slots.getSlot('le"),
    ] {
        client.change(&template, version, partial);
        let offset = partial.find('\'').unwrap() + 1;
        let items = complete(0, if version == 2 { offset } else { partial.len() });
        assert!(
            items.iter().any(|i| i["label"] == "left"),
            "{partial}: {items:?}"
        );
    }
    // The product listing block computes the name in a separate set tag.
    let assigned = source
        .replace("sw_include 'storefront/", "set template = 'storefront/")
        .replace(
            "ignore missing",
            "%}\n{% sw_include template ignore missing",
        );
    client.change(&template, 4, &assigned);
    let at_path = at(
        2,
        assigned
            .lines()
            .nth(2)
            .unwrap()
            .find("cms-element-")
            .unwrap(),
    );
    let def = client.call("textDocument/definition", at_path.clone());
    assert_eq!(def[0]["uri"], text, "{def}");
    assert_eq!(def[1]["uri"], image);
    let replaced = assigned.replace("{% sw_include", "{% set template = other %}{% sw_include");
    client.change(&template, 5, &replaced);
    let def = client.call("textDocument/definition", at_path);
    assert!(def.is_null() || def == json!([]), "{def}");
    client.shutdown().unwrap();
}

#[test]
fn twig_cms_guards_override_slot_defaults_for_completion_and_navigation() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    let registration = file_uri(&write_file(root,
        "custom/plugins/Promo/src/Resources/app/administration/src/cms.js",
        "Shopware.Service('cmsService').registerCmsBlock({ name: 'promo', slots: { content: 'image' } });
         Shopware.Service('cmsService').registerCmsElement({name: 'image', defaultConfig: { displayMode: { value: 'cover' } }});
         Shopware.Service('cmsService').registerCmsElement({name: 'text', defaultConfig: { content: { value: 'Hello' } }});"));
    let uri = file_uri(&write_file(
        root,
        "templates/storefront/block/cms-block-promo.html.twig",
        "",
    ));
    let image = file_uri(&write_file(
        root,
        "templates/storefront/element/cms-element-image.html.twig",
        "",
    ));
    let text = file_uri(&write_file(
        root,
        "templates/storefront/element/cms-element-text.html.twig",
        "",
    ));
    let server = Server::new(None, "", "test");
    server.configure_project_detection(true, false);
    server.set_workspace_factory(workspace_factory_in(cache.path().to_path_buf()));
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let source = "{% set element = block.slots.getSlot('content') %}
{% if element.type == 'text' %}
{{ element.config.content.value }}
{% sw_include 'storefront/element/cms-element-' ~ element.type ~ '.html.twig' %}
{% elseif element.type != 'image' %}
{{ element.config.displayMode }}
{% endif %}
{{ element.config.displayMode }}";
    client.open(&uri, 1, source);
    let request = |method: &str, line: usize, needle: &str| {
        let character = source.lines().nth(line).unwrap().find(needle).unwrap();
        client.call(
            method,
            json!({"textDocument":{"uri":uri},"position":{"line":line, "character":character}}),
        )
    };
    let fields = |line, key| {
        let items = request("textDocument/completion", line, key);
        items
            .get("items")
            .unwrap_or(&items)
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| item["label"].as_str().map(str::to_owned))
            .collect::<Vec<_>>()
    };
    assert_eq!(fields(2, "content"), ["content"]);
    assert!(
        !fields(5, "displayMode")
            .iter()
            .any(|name| name == "displayMode")
    );
    assert_eq!(fields(7, "displayMode"), ["displayMode"]);
    let definition = request("textDocument/definition", 2, "ontent");
    assert_eq!(definition[0]["uri"], registration);
    assert_eq!(definition[0]["range"]["start"]["line"], 2);
    let targets = request("textDocument/definition", 3, "cms-element-");
    assert_eq!(targets[0]["uri"], text);
    assert_eq!(targets[1]["uri"], image);
    client.change(&uri, 2, &source.replace("== 'text'", "== 'image'"));
    assert_eq!(fields(2, "content"), ["displayMode"]);
    assert_eq!(
        request("textDocument/definition", 3, "cms-element-")[0]["uri"],
        image
    );
    client.shutdown().unwrap();
}
