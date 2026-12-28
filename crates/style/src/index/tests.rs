use super::*;
use crate::callables::CallableKind;

fn file(path: &str, source: &str) -> ParsedFile {
    ParsedFile::new(path, source.as_bytes().to_vec())
}

#[test]
fn index_connects_scss_declarations_and_twig_usages() {
    let cache = tempfile::tempdir().unwrap();
    let index = Index::new(cache.path(), None).unwrap();
    index
        .index(&file(
            "/project/component.scss",
            ".sw-card { &__title { color: red; } }",
        ))
        .unwrap();
    index
        .index(&file(
            "/project/page.html.twig",
            r#"<div class="sw-card sw-card__title"></div>"#,
        ))
        .unwrap();

    let declarations = index.declarations("sw-card__title").unwrap();
    assert_eq!(declarations.len(), 1);
    assert_eq!(declarations[0].file, "/project/component.scss");
    assert_eq!(declarations[0].start.line, 0);
    assert!(declarations[0].start.character > 0);

    let usages = index.usages("sw-card__title").unwrap();
    assert_eq!(usages.len(), 1);
    assert_eq!(usages[0].file, "/project/page.html.twig");
    assert!(usages[0].start.character > 0);

    index
        .index(&file(
            "/project/page.html.twig",
            r#"<div class="other"></div>"#,
        ))
        .unwrap();
    assert!(index.usages("sw-card__title").unwrap().is_empty());
    index.close().unwrap();
}

#[test]
fn index_supports_vue_template_and_style_sections() {
    std::hint::black_box(swlsp_parser_vue::parse as fn(&str) -> _);
    let cache = tempfile::tempdir().unwrap();
    let index = Index::new(cache.path(), None).unwrap();
    let source = "<template><div class=\"sw-panel\"></div></template>\n<style lang=\"scss\">.sw-panel { color: red; }</style>";
    index
        .index(&file("/project/component.vue", source))
        .unwrap();

    let declarations = index.declarations("sw-panel").unwrap();
    assert_eq!(declarations.len(), 1);
    let usages = index.usages("sw-panel").unwrap();
    assert_eq!(usages.len(), 1);
    assert_eq!(declarations[0].start.line, 1);
    assert_eq!(usages[0].start.line, 0);
    index.close().unwrap();
}

#[test]
fn index_tracks_global_and_theme_scss_variables() {
    let cache = tempfile::tempdir().unwrap();
    let index = Index::new(cache.path(), None).unwrap();
    let variables_path = "/project/_variables.scss";
    index
        .index(&file(
            variables_path,
            "$brand-primary: #0042a0;\n.scope { $local-only: red; }",
        ))
        .unwrap();
    index
        .index(&file(
            "/project/theme.json",
            r#"{"config":{"fields":{
            "theme-color":{"type":"color"},
            "not-in-scss":{"type":"text","scss":false}
        }}}"#,
        ))
        .unwrap();

    assert!(index.has_variable_declaration("brand_primary", "").unwrap());
    assert!(index.has_variable_declaration("theme-color", "").unwrap());
    assert!(!index.has_variable_declaration("local-only", "").unwrap());
    assert!(!index.has_variable_declaration("not-in-scss", "").unwrap());

    let declarations = index.variable_declarations("brand-primary").unwrap();
    assert_eq!(declarations.len(), 1);
    assert_eq!(declarations[0].file, variables_path);
    assert!(!declarations[0].value.is_empty());
    assert_eq!(
        declarations[0].start,
        SourcePosition {
            line: 0,
            character: 0
        }
    );

    assert!(
        !index
            .has_variable_declaration("brand-primary", variables_path)
            .unwrap(),
        "the open document must not resolve against its stale disk entry"
    );
    index
        .index(&file(variables_path, "$replacement: blue;"))
        .unwrap();
    assert!(!index.has_variable_declaration("brand-primary", "").unwrap());
    assert!(index.has_variable_declaration("replacement", "").unwrap());

    index
        .removed_files(&["/project/theme.json".to_owned()])
        .unwrap();
    assert!(!index.has_variable_declaration("theme-color", "").unwrap());
    index.close().unwrap();
}

#[test]
fn index_restores_scss_variables() {
    let cache = tempfile::tempdir().unwrap();
    let index = Index::new(cache.path(), None).unwrap();
    index
        .index(&file("/project/_variables.scss", "$persisted: red;"))
        .unwrap();
    index.close().unwrap();

    let restored = Index::new(cache.path(), None).unwrap();
    assert!(restored.has_variable_declaration("persisted", "").unwrap());
    restored.close().unwrap();
}

#[test]
fn index_tracks_mixin_definitions_and_usages() {
    let cache = tempfile::tempdir().unwrap();
    let index = Index::new(cache.path(), None).unwrap();
    index
        .index(&file(
            "/project/_mixins.scss",
            "@mixin sw_button($color, $size: 1rem) {}",
        ))
        .unwrap();
    index
        .index(&file(
            "/project/base.scss",
            ".a {\n  @include sw-button(red);\n}",
        ))
        .unwrap();

    let definitions = index
        .callable_definitions(CallableKind::Mixin, "sw-button")
        .unwrap();
    assert_eq!(definitions.len(), 1);
    assert_eq!(definitions[0].file, "/project/_mixins.scss");
    assert_eq!(definitions[0].start.character, 7);
    assert_eq!(definitions[0].parameters.len(), 2);
    let usages = index
        .callable_usages(CallableKind::Mixin, "sw_button")
        .unwrap();
    assert_eq!(usages.len(), 1);
    assert_eq!((usages[0].start.line, usages[0].start.character), (1, 11));

    index
        .removed_files(&["/project/base.scss".to_owned()])
        .unwrap();
    assert!(
        index
            .callable_usages(CallableKind::Mixin, "sw-button")
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        index
            .callable_definitions(CallableKind::Mixin, "sw-button")
            .unwrap()
            .len(),
        1
    );
    index.close().unwrap();
}

#[test]
fn index_keeps_functions_and_mixins_apart() {
    let cache = tempfile::tempdir().unwrap();
    let index = Index::new(cache.path(), None).unwrap();
    let source = "@function sw_size($a) { @return $a; }\n@mixin sw-size {}\n.a { @include sw-size; b: sw-size(1); c: sw_size(2) var(--d); }";
    index.index(&file("/project/a.scss", source)).unwrap();

    let functions = index
        .callable_definitions(CallableKind::Function, "sw-size")
        .unwrap();
    assert_eq!(functions.len(), 1);
    assert_eq!(functions[0].start.character, 10);
    assert_eq!(
        index
            .all_callable_definitions(CallableKind::Mixin)
            .unwrap()
            .len(),
        1
    );
    let usages = |kind| index.callable_usages(kind, "sw-size").unwrap().len();
    assert_eq!(usages(CallableKind::Function), 2);
    assert_eq!(usages(CallableKind::Mixin), 1);
    let css = index
        .callable_usages(CallableKind::Function, "var")
        .unwrap();
    assert!(css.is_empty());
    index.close().unwrap();
}

#[test]
fn index_tracks_usages_of_shared_variables() {
    let cache = tempfile::tempdir().unwrap();
    let index = Index::new(cache.path(), None).unwrap();
    for (path, source) in [
        ("/project/_variables.scss", "$gap_size: 1px; $pi: 3;"),
        (
            "/project/base.scss",
            "@use \"sass:math\";\n.a { b: $gap-size; $c: 1; d: $c math.$pi; }",
        ),
        (
            "/project/a.vue",
            "<style lang=\"scss\">$own: 1; .a { b: $own $gap-size; }</style>",
        ),
    ] {
        index.index(&file(path, source)).unwrap();
    }

    let usages = index.variable_usages("gap_size").unwrap();
    let places: Vec<_> = usages
        .iter()
        .map(|usage| (usage.file.as_str(), usage.start.line, usage.start.character))
        .collect();
    assert_eq!(
        places,
        [("/project/a.vue", 0, 41), ("/project/base.scss", 1, 8)]
    );
    for name in ["c", "pi", "own"] {
        assert!(index.variable_usages(name).unwrap().is_empty(), "{name}");
    }
    assert!(index.variable_declarations("own").unwrap().is_empty());
    assert_eq!(index.all_variable_declarations().unwrap().len(), 2);

    index
        .removed_files(&["/project/base.scss".to_owned()])
        .unwrap();
    assert_eq!(index.variable_usages("gap-size").unwrap().len(), 1);
    index.close().unwrap();
}
