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

#[test]
fn extend_definition_finds_declared_and_generated_classes() {
    let root = tempfile::tempdir().unwrap();
    let storefront = root.path().join("src/Resources/app/storefront/src/scss");
    let styles = p(&storefront.join("_a.scss"));
    let administration = p(&root
        .path()
        .join("src/Resources/app/administration/src/a.scss"));
    let index = Arc::new(swlsp_style::Index::new(cache(root.path()), None).unwrap());
    index_file(
        &*index,
        &styles,
        "%card { }
.btn { }
.btn-#{$color} { }
.col#{$infix} { }
.col#{$infix}-#{$i} { }
.x .col-12 { }
@mixin m { &-12 { } }
.x .row { }",
    );
    index_file(&*index, &administration, ".btn { }");
    let provider = StyleClassDefinitionProvider::new(Some(index));
    let path = file_uri(&p(&storefront.join("base.scss")));
    for (target, expected) in [
        ("%card", vec![0]),
        (".btn", vec![1]),
        (".btn-primary", vec![2]),
        (".col-12", vec![4]),
        (".row", vec![7]),
        (".gap-12", vec![6]),
        (".none", vec![]),
    ] {
        let source = format!(".a {{ @extend {target}; }}");
        let document = document(&path, &source);
        let locations = definitions(
            &provider,
            &request_at(&document, index_of(&source, target) + 2),
        );
        let lines: Vec<u32> = locations
            .iter()
            .map(|location| location.range.start.line)
            .collect();
        assert_eq!(lines, expected, "{target}");
        assert!(
            locations
                .iter()
                .all(|location| location.uri == file_uri(&styles))
        );
    }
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
    let provider = CallableDefinitionProvider::new(Some(index));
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

#[test]
fn function_definition_is_not_a_mixin_of_the_same_name() {
    let root = tempfile::tempdir().unwrap();
    let storefront = root.path().join("src/Resources/app/storefront/src/scss");
    let functions = p(&storefront.join("_functions.scss"));
    let index = Arc::new(swlsp_style::Index::new(cache(root.path()), None).unwrap());
    index_file(
        &*index,
        &functions,
        "@mixin size() {}\n@function size($a) { @return $a; }",
    );
    let source = ".a { b: calc(1px + #{size(1)}); c: size(feature(\"X\")); d: \"x #{size(\"2\")}\"; @include size; }";
    let document = document(&file_uri(&p(&storefront.join("base.scss"))), source);
    let provider = CallableDefinitionProvider::new(Some(index));
    for (offset, line) in [
        (index_of(source, "size(1)"), 1),
        (index_of(source, "size(feature"), 1),
        (index_of(source, "size(\"2"), 1),
        (index_of(source, "size; }"), 0),
    ] {
        let locations = definitions(&provider, &request_at(&document, offset));
        assert_eq!(locations.len(), 1);
        assert_eq!(locations[0].uri, file_uri(&functions));
        assert_eq!(locations[0].range.start.line, line);
    }
    let argument = request_at(&document, index_of(source, "X"));
    assert!(definitions(&provider, &argument).is_empty());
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

// -- imports ------------------------------------------------------------------

/// Creates `files` and returns where the import at `|` leads, relative to the
/// project.
fn imported(files: &[&str], file: &str, source: &str) -> Option<String> {
    let root = tempfile::tempdir().unwrap();
    for file in files {
        let path = root.path().join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let theme = r#"{"style": [{"base.scss": {"resolve": {"lib": "app/lib"}}}]}"#;
        std::fs::write(path, theme).unwrap();
    }
    let offset = index_of(source, "|");
    let document = document(
        &file_uri(&p(&root.path().join(file))),
        &source.replacen('|', "", 1),
    );
    let provider = ImportDefinitionProvider::new(p(root.path()));
    let locations = definitions(&provider, &request_at(&document, offset));
    assert!(locations.len() <= 1);
    let path = swlsp_uriutil::path(&locations.first()?.uri).unwrap();
    let relative = swlsp_uriutil::filepath::rel(&p(root.path()), &path).unwrap();
    Some(swlsp_uriutil::filepath::to_slash(&relative))
}

#[test]
fn import_definition_follows_sass_file_names() {
    let files = [
        "a/_x.scss",
        "a/x/_index.scss",
        "a/dir/_index.scss",
        "a/y.scss",
        "a/z.min.css",
    ];
    for (source, expected) in [
        ("@import '|x';", Some("a/_x.scss")),
        ("@import 'y', 'x|';", Some("a/_x.scss")),
        ("@use \"./di|r\" as d;", Some("a/dir/_index.scss")),
        ("@forward '../a/y|.scss';", Some("a/y.scss")),
        ("@import 'z.m|in';", Some("a/z.min.css")),
        ("@include meta.load-css('|y');", Some("a/y.scss")),
        ("@import 'missing|';", None),
        ("@import| 'y';", None),
        ("@import 'https://example.com/|y';", None),
        ("@use 'sass:|y';", None),
        (".a { content: '|y'; }", None),
        ("@use 'x' with ($a: '|y');", None),
    ] {
        assert_eq!(
            imported(&files, "a/b.scss", source).as_deref(),
            expected,
            "{source}"
        );
    }
}

#[test]
fn import_definition_knows_the_aliases_of_shopware() {
    const ADMIN: &str = "Resources/app/administration/src";
    const STOREFRONT: &str = "Resources/app/storefront";
    for core in ["src", "vendor/shopware/platform/src", "vendor/shopware"] {
        let (administration, storefront) = if core == "vendor/shopware" {
            (
                format!("{core}/administration"),
                format!("{core}/storefront"),
            )
        } else {
            (
                format!("{core}/Administration"),
                format!("{core}/Storefront"),
            )
        };
        let variables = format!("{administration}/{ADMIN}/app/assets/scss/variables.scss");
        let bootstrap = format!("{storefront}/{STOREFRONT}/vendor/bootstrap/scss/_mixins.scss");
        let shared = format!("{storefront}/Resources/app/lib/_shared.scss");
        let files = [
            variables.as_str(),
            bootstrap.as_str(),
            shared.as_str(),
            &format!("{storefront}/Resources/theme.json"),
            "custom/plugins/A/src/Resources/theme.json",
            "custom/plugins/A/src/Resources/app/lib/own.scss",
            "custom/plugins/A/node_modules/pkg/dist/pkg.css",
        ];
        let plugin = "custom/plugins/A/src";
        let admin_file = format!("{plugin}/{ADMIN}/a.scss");
        let storefront_file = format!("{plugin}/{STOREFRONT}/src/scss/a.scss");
        for (file, source, expected) in [
            (
                &admin_file,
                "@import '~scss/|variables';",
                Some(variables.as_str()),
            ),
            (&admin_file, "@import '~pkg/dist/|pkg';", Some(files[6])),
            (&storefront_file, "@import '~lib/|own';", Some(files[5])),
            (&storefront_file, "@import '~lib/|shared';", Some(&shared)),
            (
                &storefront_file,
                "@use 'bootstrap/scss/|mixins';",
                Some(&bootstrap),
            ),
            (&storefront_file, "@import '~scss/|variables';", None),
            (&storefront_file, "@import '~library/|own';", None),
        ] {
            assert_eq!(
                imported(&files, file, source).as_deref(),
                expected,
                "{core}: {source}"
            );
        }
    }
}
