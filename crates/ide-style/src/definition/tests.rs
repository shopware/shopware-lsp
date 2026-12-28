use super::*;
use crate::definition::php_common::test_support::*;
use std::path::Path;
use std::sync::Arc;
use swlsp_indexer::Indexer;
use swlsp_uriutil::file_uri;

fn cache(dir: &Path) -> std::path::PathBuf {
    dir.join("cache")
}

fn index_file(indexer: &dyn Indexer, path: &str, source: &str) {
    index(indexer, path, source);
}

// -- style classes ------------------------------------------------------------

#[test]
fn style_class_definition_navigates_from_twig_to_nested_scss() {
    let root = tempfile::tempdir().unwrap();
    let style_path = p(&root.path().join("component.scss"));
    let index = Arc::new(swlsp_style::Index::new(cache(root.path()), None).unwrap());
    index_file(
        &*index,
        &style_path,
        ".sw-card {\n  &__title { color: red; }\n}",
    );
    let source = r#"<div class="sw-card__title"></div>"#;
    let document = document(&file_uri(&p(&root.path().join("page.html.twig"))), source);
    let locations = definitions(
        &StyleClassDefinitionProvider::new(Some(index)),
        &request_at(&document, index_of(source, "sw-card__title") + 3),
    );
    assert_eq!(locations.len(), 1);
    assert_eq!(locations[0].uri, file_uri(&style_path));
    assert_eq!(locations[0].range.start.line, 1);
    assert_eq!(locations[0].range.start.character, 2);
}

#[test]
fn style_class_definition_uses_live_vue_template_and_style() {
    std::hint::black_box(swlsp_parser_vue::parse as fn(&str) -> _);
    let root = tempfile::tempdir().unwrap();
    let index = Arc::new(swlsp_style::Index::new(cache(root.path()), None).unwrap());
    let path = p(&root.path().join("component.vue"));
    let source = "<template><div class=\"sw-panel\"></div></template>
<style lang=\"scss\">.sw-panel { color: red; }</style>";
    let document = document(&file_uri(&path), source);
    let locations = definitions(
        &StyleClassDefinitionProvider::new(Some(index)),
        &request_at(&document, index_of(source, "sw-panel") + 3),
    );
    assert_eq!(locations.len(), 1);
    assert_eq!(locations[0].uri, file_uri(&path));
    assert_eq!(locations[0].range.start.line, 1);
}

// -- mixins -------------------------------------------------------------------

#[test]
fn mixin_definition_navigates_within_the_application() {
    let root = tempfile::tempdir().unwrap();
    let storefront = root.path().join("src/Resources/app/storefront/src/scss");
    let mixins = p(&storefront.join("_mixins.scss"));
    let administration = p(&root
        .path()
        .join("src/Resources/app/administration/src/mixins.scss"));
    let index = Arc::new(swlsp_style::Index::new(cache(root.path()), None).unwrap());
    index_file(&*index, &mixins, "\n@mixin badge($color) {}");
    index_file(&*index, &administration, "@mixin badge() {}");
    let source = "@use \"sass:meta\";\n@mixin own {}\n.a { @include badge(red); @include own; @include meta.badge; @include forwarded.badge(red); }";
    let document = document(&file_uri(&p(&storefront.join("base.scss"))), source);
    let provider = MixinDefinitionProvider::new(Some(index));
    let at = |offset| definitions(&provider, &request_at(&document, offset));

    for offset in [
        index_of(source, "badge"),
        index_of(source, "(red)"),
        index_of(source, "forwarded.") + 12,
    ] {
        let locations = at(offset);
        assert_eq!(locations.len(), 1);
        assert_eq!(locations[0].uri, file_uri(&mixins));
        assert_eq!(locations[0].range.start.line, 1);
        assert_eq!(locations[0].range.start.character, 7);
    }
    for offset in [
        index_of(source, "@include own") + 10,
        index_of(source, "own"),
    ] {
        let locations = at(offset);
        assert_eq!(locations.len(), 1);
        assert_eq!(locations[0].range.start.line, 1);
        assert_eq!(locations[0].range.start.character, 7);
    }
    assert!(at(index_of(source, "meta.badge") + 6).is_empty());
    assert!(at(index_of(source, "red")).is_empty());
}

// -- variables ----------------------------------------------------------------

#[test]
fn variable_definition_follows_scope_and_module() {
    let root = tempfile::tempdir().unwrap();
    let storefront = root.path().join("src/Resources/app/storefront/src/scss");
    let shared = p(&storefront.join("_variables.scss"));
    let theme = p(&storefront.join("_theme.scss"));
    let administration = p(&root
        .path()
        .join("src/Resources/app/administration/src/variables.scss"));
    let index = Arc::new(swlsp_style::Index::new(cache(root.path()), None).unwrap());
    index_file(&*index, &shared, "\n$my-gap: 1px;");
    index_file(&*index, &theme, "\n\n$my-gap: 2px;");
    index_file(&*index, &administration, "$my-gap: 3px;");
    index_file(
        &*index,
        &p(&root.path().join("src/Resources/theme.json")),
        r#"{"config":{"fields":{"my-gap":{}}}}"#,
    );
    let source = "@use \"theme\"; @use \"sass:math\";
.a { b: $my_gap; c: theme.$my-gap; d: math.$my-gap; }
.b { $my-gap: 0;
e: $my-gap; }";
    let document = document(&file_uri(&p(&storefront.join("base.scss"))), source);
    let provider = VariableDefinitionProvider::new(Some(index));
    let at = |needle: &str| -> Vec<(String, u32, u32)> {
        let offset = index_of(source, needle) + needle.len();
        definitions(&provider, &request_at(&document, offset))
            .into_iter()
            .map(|location| {
                let name = location.uri.rsplit('/').next().unwrap().to_owned();
                (
                    name,
                    location.range.start.line,
                    location.range.start.character,
                )
            })
            .collect()
    };
    let place = |file: &str, line, character| (file.to_owned(), line, character);

    assert_eq!(
        at("$my_g"),
        [place("_theme.scss", 2, 0), place("_variables.scss", 1, 0)]
    );
    assert_eq!(at("theme.$my"), [place("_theme.scss", 2, 0)]);
    assert!(at("math.$my").is_empty());
    assert_eq!(at("e: $my-gap"), [place("base.scss", 2, 5)]);
    assert_eq!(at("{ $my"), [place("base.scss", 2, 5)]);
}
