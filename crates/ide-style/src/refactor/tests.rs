use super::*;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_lsp::{Context, RenameProvider, RenameRequest, SyntaxContext, TextDocument};
use swlsp_lsp_protocol as protocol;
use swlsp_style::Index;
use swlsp_uriutil::file_uri;

const STOREFRONT: &str = "src/Resources/app/storefront/src/scss";
const VENDOR: &str = "vendor/shopware/storefront/Resources/app/storefront/src/scss";
const ADMIN: &str = "src/Resources/app/administration/src";

/// The files of a project that a rename changes, or why it is refused.
/// `|` in the first file is the cursor.
fn rename(files: &[(&str, &str)], new_name: &str) -> Result<BTreeMap<String, String>, String> {
    let root = tempfile::tempdir().unwrap();
    let index = Arc::new(Index::new(root.path().join("cache"), None).unwrap());
    let mut sources = BTreeMap::new();
    for (name, source) in files {
        let path = root.path().join(name);
        let source = source.replacen('|', "", 1);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &source).unwrap();
        index
            .index(&ParsedFile::new(text(&path), source.as_bytes().to_vec()))
            .unwrap();
        sources.insert(file_uri(&text(&path)), ((*name).to_owned(), source));
    }
    let (name, marked) = files[0];
    let offset = marked.find('|').unwrap();
    let uri = file_uri(&text(&root.path().join(name)));
    let document = Arc::new(TextDocument::new(&uri, &marked.replacen('|', "", 1), 1));
    let (line, character) = document.line_index().position_utf16(offset as u32);
    let mut params = protocol::RenameParams::default();
    params.text_document.uri = uri;
    params.position = protocol::Position { line, character };
    params.new_name = new_name.to_owned();
    let request = RenameRequest {
        params,
        syntax: SyntaxContext::new(document, line, character),
    };
    let edit = ScssRenameProvider::new(text(root.path()), Some(index), None)
        .rename(&Context::background(), &request)
        .map_err(|error| error.to_string())?
        .ok_or("nothing to rename")?;
    Ok(edit
        .changes
        .iter()
        .map(|(uri, edits)| {
            let (name, source) = &sources[uri];
            (name.clone(), apply(source, edits))
        })
        .collect())
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn apply(source: &str, edits: &[protocol::TextEdit]) -> String {
    let document = TextDocument::new("file:///a.scss", source, 0);
    let offset = |position: protocol::Position| {
        document
            .line_index()
            .offset_utf16(position.line, position.character) as usize
    };
    let mut result = source.to_owned();
    let mut edits: Vec<_> = edits.iter().collect();
    edits.sort_by_key(|edit| std::cmp::Reverse(offset(edit.range.start)));
    for edit in edits {
        result.replace_range(
            offset(edit.range.start)..offset(edit.range.end),
            &edit.new_text,
        );
    }
    result
}

#[track_caller]
fn assert_renamed(files: &[(&str, &str)], new_name: &str, expected: &[(&str, &str)]) {
    let expected: BTreeMap<String, String> = expected
        .iter()
        .map(|(name, source)| ((*name).to_owned(), (*source).to_owned()))
        .collect();
    assert_eq!(rename(files, new_name), Ok(expected));
}

#[track_caller]
fn assert_refused(files: &[(&str, &str)], new_name: &str, reason: &str) {
    let error = rename(files, new_name).unwrap_err();
    assert!(error.contains(reason), "{error}");
}

#[test]
fn renames_a_global_variable_in_every_stylesheet() {
    let a = format!("{STOREFRONT}/_a.scss");
    let b = format!("{STOREFRONT}/b.scss");
    let admin = format!("{ADMIN}/c.scss");
    assert_renamed(
        &[
            (&a, "$my-color: red !default;\n$other: $my_col|or;"),
            (
                &b,
                "// $my-color stays in comments
.ä { a: \"é #{$my-color}\"; b: -$my-color; @if variable-exists('my-color') { c: d; } }
@mixin m($my-color) { a: $my-color; }
.x { @include m($my-color: $my-color); }",
            ),
            (&admin, "$my-color: blue;"),
        ],
        "$brand",
        &[
            (&a, "$brand: red !default;\n$other: $brand;"),
            (
                &b,
                "// $my-color stays in comments
.ä { a: \"é #{$brand}\"; b: -$brand; @if variable-exists('brand') { c: d; } }
@mixin m($my-color) { a: $my-color; }
.x { @include m($my-color: $brand); }",
            ),
        ],
    );
}

#[test]
fn renames_a_local_variable_in_its_scope() {
    let a = format!("{STOREFRONT}/a.scss");
    assert_renamed(
        &[(&a, "$x: 1;\n.a { $|x: 2; b: $x; }\n.b { b: $x; }")],
        "size",
        &[(&a, "$x: 1;\n.a { $size: 2; b: $size; }\n.b { b: $x; }")],
    );
}

#[test]
fn renames_variables_of_a_module() {
    assert_renamed(
        &[
            (
                "a.scss",
                "@use \"theme\" with ($co|lor: red);\n.a { b: theme.$color; }",
            ),
            ("_theme.scss", "$color: blue !default;"),
        ],
        "tint",
        &[
            (
                "a.scss",
                "@use \"theme\" with ($tint: red);\n.a { b: theme.$tint; }",
            ),
            ("_theme.scss", "$tint: blue !default;"),
        ],
    );
}

#[test]
fn renames_mixins_and_functions_apart() {
    let files = [
        (
            "a.scss",
            "@mixin si|ze($a) { b: $a; }\n@function size($a) { @return $a; }",
        ),
        (
            "b.scss",
            ".a { @include size(size(1)); b: \"#{size(2)} size(3)\"; /* #{size(4)} */ @if mixin-exists(\"size\") { c: d; } }",
        ),
    ];
    assert_renamed(
        &files,
        "box",
        &[
            (
                "a.scss",
                "@mixin box($a) { b: $a; }\n@function size($a) { @return $a; }",
            ),
            (
                "b.scss",
                ".a { @include box(size(1)); b: \"#{size(2)} size(3)\"; /* #{size(4)} */ @if mixin-exists(\"box\") { c: d; } }",
            ),
        ],
    );
    assert_renamed(
        &[
            ("c.scss", ".a { b: si|ze(1); }"),
            (
                "a.scss",
                "@mixin size($a) { b: $a; }\n@function size($a) { @return $a; }",
            ),
            files[1],
        ],
        "box",
        &[
            ("c.scss", ".a { b: box(1); }"),
            (
                "a.scss",
                "@mixin size($a) { b: $a; }\n@function box($a) { @return $a; }",
            ),
            (
                "b.scss",
                ".a { @include size(box(1)); b: \"#{box(2)} size(3)\"; /* #{box(4)} */ @if mixin-exists(\"size\") { c: d; } }",
            ),
        ],
    );
}

#[test]
fn renames_a_parameter_with_its_named_arguments() {
    let mixin = "@mixin badge($size, $b: $size) { a: $size; .x { $size: 1; b: $size; } }";
    let renamed = "@mixin badge($w, $b: $w) { a: $w; .x { $w: 1; b: $w; } }";
    let calls = ".a { @include badge($size: $size); @include other($size: 1); }";
    let renamed_calls = ".a { @include badge($w: $size); @include other($size: 1); }";
    assert_renamed(
        &[
            ("a.scss", &mixin.replacen("$size", "$si|ze", 1)),
            ("b.scss", calls),
        ],
        "w",
        &[("a.scss", renamed), ("b.scss", renamed_calls)],
    );
    assert_renamed(
        &[
            ("b.scss", &calls.replacen("$size", "$si|ze", 1)),
            ("a.scss", mixin),
        ],
        "$w",
        &[("a.scss", renamed), ("b.scss", renamed_calls)],
    );
}

#[test]
fn a_parameter_of_one_of_several_definitions() {
    let own = "@mixin badge($si|ze) { a: $size; }";
    let other = "@mixin badge($size) { b: $size; }";
    assert_renamed(
        &[
            ("a.scss", own),
            ("b.scss", other),
            ("c.scss", ".a { @include badge(1); }"),
        ],
        "w",
        &[("a.scss", "@mixin badge($w) { a: $w; }")],
    );
    assert_refused(
        &[
            ("a.scss", own),
            ("b.scss", other),
            ("c.scss", ".a { @include badge($size: 1); }"),
        ],
        "w",
        "@mixin badge has several definitions (a.scss, b.scss)",
    );
}

#[test]
fn renames_in_vue_style_sections() {
    let vue = format!("{ADMIN}/a.vue");
    let base = format!("{ADMIN}/base.scss");
    assert_renamed(
        &[
            (
                &vue,
                "<template><p>$gap</p></template>\n<style lang=\"scss\">.a { b: $g|ap; }</style>",
            ),
            (&base, "$gap: 1px;"),
        ],
        "space",
        &[
            (
                &vue,
                "<template><p>$gap</p></template>\n<style lang=\"scss\">.a { b: $space; }</style>",
            ),
            (&base, "$space: 1px;"),
        ],
    );
}

#[test]
fn refuses_names_the_project_does_not_own() {
    let own = format!("{STOREFRONT}/a.scss");
    let vendor = format!("{VENDOR}/b.scss");
    let used = [
        (own.as_str(), "$pri|mary: red;"),
        (&vendor, ".a { b: $primary; }"),
    ];
    assert_refused(
        &used,
        "x",
        "b.scss, which belongs to an installed package, uses it",
    );
    let declared = [
        (own.as_str(), "$pri|mary: red;"),
        (&vendor, "$primary: blue !default;"),
    ];
    assert_refused(
        &declared,
        "x",
        "belongs to an installed package, declares it",
    );
    assert_refused(
        &[(&own, ".a { b: $from|-php; }")],
        "x",
        "no stylesheet of the project declares it",
    );
    assert_refused(
        &[(&vendor, ".a { $lo|cal: 1; }")],
        "x",
        "belongs to an installed package",
    );
}

#[test]
fn an_unrelated_name_in_shopwares_administration_is_no_obstacle() {
    let own = format!("{ADMIN}/a.scss");
    let core = "vendor/shopware/administration/Resources/app/administration/src/b.scss";
    assert_renamed(
        &[(&own, "$wi|dth: 1px;"), (core, ".a { b: $width; }")],
        "x",
        &[(&own, "$x: 1px;")],
    );
}

#[test]
fn refuses_theme_fields() {
    let own = format!("{STOREFRONT}/a.scss");
    let theme = r##"{"config": {"fields": {"my-color": {"type": "color", "value": "#fff"}}}}"##;
    let theme = ("src/Resources/theme.json", theme);
    let reason = "$my-color is a theme field in src/Resources/theme.json";
    assert_refused(&[(&own, "$my-co|lor: red;"), theme], "x", reason);
    assert_refused(&[(&own, "$o|ther: red;"), theme], "my-color", reason);
}

#[test]
fn refuses_a_name_that_is_taken() {
    let both = [("a.scss", "$|a: 1;"), ("b.scss", ".x { c: $b; }")];
    assert_refused(&both, "b", "b.scss already uses $b");
    let captured = [("a.scss", "$|a: 1;"), ("b.scss", ".x { $b: 2; c: $a; }")];
    assert_refused(&captured, "b", "$b would mean something else in b.scss");
    let harmless = [("a.scss", "$|a: 1;\n.x { $b: 2; c: $b; }")];
    assert_renamed(
        &harmless,
        "b",
        &[("a.scss", "$b: 1;\n.x { $b: 2; c: $b; }")],
    );
    let local = [("a.scss", "$b: 1;\n.x { $|a: 2; c: $a $b; }")];
    assert_refused(&local, "b", "$b would mean something else in a.scss");
    let parameter = [("a.scss", "@mixin m($|a, $b) { c: $a; }")];
    assert_refused(&parameter, "b", "@mixin m already has a parameter $b");
    let mixin = [("a.scss", "@mixin |m { c: d; }\n@mixin n { c: d; }")];
    assert_refused(&mixin, "n", "a.scss already uses @mixin n");
}

#[test]
fn refuses_functions_css_has_too_and_forwarded_names() {
    let own = [("a.scss", "@function sc|ale($a) { @return $a; }")];
    assert_refused(&own, "x", "a function scale()");
    let new = [("a.scss", "@function x|x($a) { @return $a; }")];
    assert_refused(&new, "scale", "a function scale()");
    for word in ["dou-ble", "\"dou-ble\""] {
        let looped = format!("$b: map-loop($a, {word});");
        let by_name = [
            ("a.scss", "@function dou|-ble($a) { @return $a; }"),
            ("b.scss", looped.as_str()),
        ];
        assert_refused(&by_name, "x", "b.scss passes the word dou-ble to a call");
    }
    let forwarded = [
        ("a.scss", "@mixin |m { c: d; }"),
        ("b.scss", "@forward \"a\" show m;\n.x { @include m; }"),
    ];
    assert_refused(&forwarded, "n", "a @forward in b.scss names it");
}

#[test]
fn another_spelling_of_the_same_name_and_invalid_names() {
    let files = [("a.scss", "$my_co|lor: 1;\n$b: $my-color;")];
    assert_renamed(
        &files,
        "my-color",
        &[("a.scss", "$my-color: 1;\n$b: $my-color;")],
    );
    for name in ["", "$", "1a", "a b", "a.b", "-", "-1"] {
        assert_refused(&files, name, "is not a valid name in Sass");
    }
    assert_eq!(rename(&files, "my_color"), Ok(BTreeMap::new()));
}
