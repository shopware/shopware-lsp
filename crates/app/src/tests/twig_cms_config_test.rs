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
