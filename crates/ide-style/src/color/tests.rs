use std::collections::HashMap;
use std::sync::Arc;

use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_lsp::{
    ColorPresentationRequest, Context, DocumentColorProvider, DocumentColorRequest, TextDocument,
};
use swlsp_lsp_protocol as protocol;
use swlsp_style::Index;

use super::{AdminScssColorProvider, parse_color_function, parse_hex_color};

fn document_colors(
    uri: &str,
    source: &str,
) -> (Arc<TextDocument>, Vec<protocol::ColorInformation>) {
    let document = Arc::new(TextDocument::new(uri, source, 1));
    let request = DocumentColorRequest {
        params: protocol::DocumentColorParams {
            text_document: protocol::TextDocumentIdentifier {
                uri: uri.to_owned(),
            },
            ..Default::default()
        },
        document: document.clone(),
    };
    let colors = AdminScssColorProvider::new(None)
        .get_document_colors(&Context::background(), &request)
        .expect("document colors");
    (document, colors)
}

fn text_at(document: &TextDocument, range: protocol::Range) -> &str {
    let lines = document.line_index();
    let start = lines.offset_utf16(range.start.line, range.start.character) as usize;
    let end = lines.offset_utf16(range.end.line, range.end.character) as usize;
    &document.source()[start..end]
}

fn color(red: f64, green: f64, blue: f64, alpha: f64) -> protocol::Color {
    protocol::Color {
        red,
        green,
        blue,
        alpha,
    }
}

#[track_caller]
fn assert_color_near(expected: protocol::Color, actual: protocol::Color, delta: f64, label: &str) {
    for (want, got) in [
        (expected.red, actual.red),
        (expected.green, actual.green),
        (expected.blue, actual.blue),
        (expected.alpha, actual.alpha),
    ] {
        assert!(
            (want - got).abs() <= delta,
            "{label}: {expected:?} != {actual:?}"
        );
    }
}

#[test]
fn admin_scss_document_colors() {
    let source = r##"// #badbad
$short: #0f8;
$short-alpha: #0f8c;
$long: #112233;
$long-alpha: #11223380;
$quoted: "#abcdef";

#fff {
    color: rgb(255, 0, 128);
    border-color: rgb(100% 0% 50% / 25%);
    background: hsl(120deg, 100%, 25%);
    box-shadow: 0 0 rgba(0, 0, 0, 8%);
    outline-color: hsla(-120, 100%, 50%, .5);
    dynamic: rgb(from var(--color) r g b / 10%);
    invalid: #12;
}
"##;
    let (document, colors) = document_colors("file:///workspace/component.scss", source);
    assert_eq!(colors.len(), 9, "{colors:#?}");

    let mut want: HashMap<&str, protocol::Color> = HashMap::from([
        ("#0f8", color(0.0, 1.0, 136.0 / 255.0, 1.0)),
        ("#0f8c", color(0.0, 1.0, 136.0 / 255.0, 204.0 / 255.0)),
        (
            "#112233",
            color(17.0 / 255.0, 34.0 / 255.0, 51.0 / 255.0, 1.0),
        ),
        (
            "#11223380",
            color(17.0 / 255.0, 34.0 / 255.0, 51.0 / 255.0, 128.0 / 255.0),
        ),
        ("rgb(255, 0, 128)", color(1.0, 0.0, 128.0 / 255.0, 1.0)),
        ("rgb(100% 0% 50% / 25%)", color(1.0, 0.0, 0.5, 0.25)),
        ("hsl(120deg, 100%, 25%)", color(0.0, 0.5, 0.0, 1.0)),
        ("rgba(0, 0, 0, 8%)", color(0.0, 0.0, 0.0, 0.08)),
        ("hsla(-120, 100%, 50%, .5)", color(0.0, 0.0, 1.0, 0.5)),
    ]);
    for information in &colors {
        let text = text_at(&document, information.range);
        let expected = want
            .remove(text)
            .unwrap_or_else(|| panic!("unexpected color range {text:?}"));
        assert_color_near(expected, information.color, 0.00001, text);
    }
    assert!(want.is_empty(), "{want:?}");
}

#[test]
fn admin_scss_color_ranges_use_utf16_positions() {
    let source = ".😀 { color: #abcdef; }";
    let (document, colors) = document_colors("file:///workspace/unicode.scss", source);
    assert_eq!(colors.len(), 1);
    assert_eq!(
        colors[0].range.start,
        protocol::Position {
            line: 0,
            character: 13
        }
    );
    assert_eq!(text_at(&document, colors[0].range), "#abcdef");
}

#[test]
fn admin_scss_color_presentations_preserve_alpha() {
    let uri = "file:///workspace/component.scss";
    let replacement = protocol::Range {
        start: protocol::Position {
            line: 0,
            character: 12,
        },
        end: protocol::Position {
            line: 0,
            character: 16,
        },
    };
    let request = ColorPresentationRequest {
        params: protocol::ColorPresentationParams {
            color: color(1.0, 0.0, 0.5, 0.25),
            range: replacement,
            ..Default::default()
        },
        document: Arc::new(TextDocument::new(uri, ".x { color: #000; }", 1)),
    };
    let presentations = AdminScssColorProvider::new(None)
        .get_color_presentations(&Context::background(), &request)
        .expect("presentations");
    let labels: Vec<&str> = presentations
        .iter()
        .map(|value| value.label.as_str())
        .collect();
    assert_eq!(
        labels,
        [
            "#ff008040",
            "rgba(255, 0, 128, 25%)",
            "hsla(330, 100%, 50%, 25%)"
        ]
    );
    for presentation in &presentations {
        let edit = presentation.text_edit.as_ref().expect("text edit");
        assert_eq!(edit.range, replacement);
        assert_eq!(edit.new_text, presentation.label);

        let parsed = match presentation.label.strip_prefix('#') {
            Some(hex) => parse_hex_color(hex),
            None => parse_color_function(&presentation.label),
        }
        .unwrap_or_else(|| panic!("unparsable {}", presentation.label));
        assert_color_near(
            color(1.0, 0.0, 0.5, 0.25),
            parsed,
            0.002,
            &presentation.label,
        );
    }
}

#[test]
fn admin_scss_color_presentations_for_opaque_colors() {
    let request = ColorPresentationRequest {
        params: protocol::ColorPresentationParams {
            color: color(0.0, 0.5, 0.0, 1.0),
            ..Default::default()
        },
        document: Arc::new(TextDocument::new("file:///workspace/a.scss", "", 1)),
    };
    let labels: Vec<String> = AdminScssColorProvider::new(None)
        .get_color_presentations(&Context::background(), &request)
        .expect("presentations")
        .into_iter()
        .map(|value| value.label)
        .collect();
    assert_eq!(labels, ["#008000", "rgb(0, 128, 0)", "hsl(120, 100%, 25%)"]);
}

#[test]
fn admin_scss_colors_ignore_other_languages_and_report_cancellation() {
    let (_, colors) = document_colors("file:///workspace/a.php", "<?php $a = '#fff';");
    assert!(colors.is_empty());

    let ctx = Context::background();
    ctx.token().cancel();
    let request = DocumentColorRequest {
        params: protocol::DocumentColorParams::default(),
        document: Arc::new(TextDocument::new("file:///a.scss", "a { color: #fff; }", 1)),
    };
    let error = AdminScssColorProvider::new(None)
        .get_document_colors(&ctx, &request)
        .expect_err("cancelled");
    assert!(swlsp_lsp::is_cancellation(error.as_ref()));
}

const STOREFRONT: &str = "/project/src/Storefront/Resources/app/storefront";
const THEME: &str = "/project/custom/plugins/Plant/src/Resources/app/storefront";

/// The variables with a swatch in the stylesheet at `path`, as `$name=#rrggbb`.
fn variable_swatches(path: &str, source: &str) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    let index = Arc::new(Index::new(dir.path(), None).unwrap());
    for (path, source) in [
        (
            format!("{STOREFRONT}/src/scss/_variables.scss"),
            "$primary: $brand !default;\n$text: $primary;\n$size: 1rem;\n$loop: $loop;\n$shade: scale-color($brand, $lightness: 5%);",
        ),
        (
            format!("{STOREFRONT}/vendor/bootstrap/scss/_variables.scss"),
            "$white: #fff !default;\n$primary: #0d6efd !default;\n$light: #eee !default;",
        ),
        (
            "/project/src/Storefront/Resources/theme.json".to_owned(),
            r##"{"config":{"fields":{"brand":{"value":"#0042a0"},"info":{"value":"#111111"}}}}"##,
        ),
        (
            "/project/custom/plugins/Plant/src/Resources/theme.json".to_owned(),
            r##"{"config":{"fields":{"info":{"value":"#222222"},"light":{"value":"#333333"}}}}"##,
        ),
        (
            "/project/src/Administration/Resources/app/administration/src/a.scss".to_owned(),
            "$white: #eee; $admin: #123456;",
        ),
    ] {
        index
            .index(&ParsedFile::new(path, source.as_bytes().to_vec()))
            .unwrap();
    }
    let document = Arc::new(TextDocument::new(format!("file://{path}"), source, 1));
    let mut params = protocol::DocumentColorParams::default();
    params.text_document.uri = document.uri.clone();
    AdminScssColorProvider::new(Some(index))
        .get_document_colors(
            &Context::background(),
            &DocumentColorRequest {
                params,
                document: document.clone(),
            },
        )
        .unwrap()
        .into_iter()
        .filter_map(|information| {
            let name = text_at(&document, information.range);
            name.starts_with('$').then(|| {
                format!(
                    "{name}={}",
                    super::presentation_labels(information.color)[0]
                )
            })
        })
        .collect()
}

#[test]
fn variables_show_the_color_they_hold() {
    let path = format!("{THEME}/src/scss/base.scss");
    let swatches = |source: &str| variable_swatches(&path, source);
    // Through other variables, past Bootstrap's default, in any place.
    assert_eq!(
        swatches("a { color: $text; border: 1px solid $primary; background: rgba($white, .5); }"),
        ["$text=#0042a0", "$primary=#0042a0", "$white=#ffffff"]
    );
    assert_eq!(
        swatches("a { @include tone($brand, $c: $brand); }"),
        ["$brand=#0042a0"; 2]
    );
    // Bootstrap itself uses the value Shopware sets.
    assert_eq!(
        variable_swatches(
            &format!("{STOREFRONT}/vendor/bootstrap/scss/_variables.scss"),
            "$primary: #0d6efd !default; $link: $primary; $x: #111; $y: $x;"
        ),
        ["$primary=#0042a0", "$x=#111111"]
    );
    // No color, one that takes more of Sass, none of these stylesheets.
    assert_eq!(
        swatches("a { a: $size; b: $loop; c: $shade; d: $admin; e: $unknown; }"),
        [""; 0]
    );
}

#[test]
fn the_closest_declaration_of_a_variable_gives_its_color() {
    let theme = format!("{THEME}/src/scss/base.scss");
    // The field of the theme, not the one of the Storefront.
    assert_eq!(
        variable_swatches(&theme, "a { color: $info; }"),
        ["$info=#222222"]
    );
    assert_eq!(
        variable_swatches(&theme, "$info: Red;\na { color: $info; }"),
        ["$info=#ff0000"]
    );
    // A theme overrides Bootstrap for itself, not in the Storefront.
    assert_eq!(
        variable_swatches(&theme, "a { color: $light; }"),
        ["$light=#333333"]
    );
    assert_eq!(
        variable_swatches(
            &format!("{STOREFRONT}/src/scss/base.scss"),
            "a { color: $light; }"
        ),
        ["$light=#eeeeee"]
    );
    // Neither of two themes is closer to another plugin.
    let other = THEME.replace("Plant", "Other");
    assert_eq!(
        variable_swatches(
            &format!("{other}/src/scss/base.scss"),
            "a { color: $info; }"
        ),
        [""; 0]
    );
    assert_eq!(
        variable_swatches(&theme, "$x: #111;\n$x: #222;\na { color: $x; }"),
        [""; 0]
    );
}

#[test]
fn local_variables_show_their_own_color() {
    let path = format!("{THEME}/src/scss/base.scss");
    let swatches = |source: &str| variable_swatches(&path, source);
    assert_eq!(
        swatches("a { $brand: #abc; $b: $brand; color: $b; } b { color: $brand; }"),
        ["$brand=#aabbcc", "$b=#aabbcc", "$brand=#0042a0"]
    );
    // The caller decides a parameter, and @each its items.
    assert_eq!(
        swatches("@mixin m($brand: #abc) { color: $brand; } @each $c in #fff, #000 { a: $c; }"),
        [""; 0]
    );
}

#[test]
fn picking_a_color_keeps_the_variable() {
    let request = ColorPresentationRequest {
        params: protocol::ColorPresentationParams {
            color: color(1.0, 0.0, 0.0, 1.0),
            range: protocol::Range {
                start: protocol::Position {
                    line: 0,
                    character: 11,
                },
                end: protocol::Position {
                    line: 0,
                    character: 17,
                },
            },
            ..Default::default()
        },
        document: Arc::new(TextDocument::new(
            "file:///workspace/a.scss",
            "a { color: $brand; }",
            1,
        )),
    };
    let presentations = AdminScssColorProvider::new(None)
        .get_color_presentations(&Context::background(), &request)
        .unwrap();
    assert_eq!(presentations.len(), 1);
    assert_eq!(presentations[0].label, "$brand");
    assert_eq!(
        presentations[0].text_edit.as_ref().unwrap().new_text,
        "$brand"
    );
}

#[test]
fn color_names_are_sorted_for_the_search() {
    for name in ["aliceblue", "rebeccapurple", "white", "yellowgreen"] {
        assert!(super::named_color(name).is_some(), "{name}");
    }
    assert_eq!(super::named_color("transparent"), None);
}

#[test]
fn a_theme_ignores_the_themes_it_does_not_build_on() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path().display().to_string().replace('\\', "/");
    let index = Arc::new(Index::new(project.path().join("index"), None).unwrap());
    let theme_file = |bundle: &str| format!("{root}/{bundle}/Resources/theme.json");
    let write = |bundle: &str, source: &str| {
        let path = theme_file(bundle);
        std::fs::create_dir_all(std::path::Path::new(&path).parent().unwrap()).unwrap();
        std::fs::write(&path, source).unwrap();
        index
            .index(&ParsedFile::new(path, source.as_bytes().to_vec()))
            .unwrap();
    };
    write(
        "src/Storefront",
        r##"{"config":{"fields":{"brand":{"value":"#0042a0"}}}}"##,
    );
    write(
        "custom/Other",
        r##"{"config":{"fields":{"brand":{"value":"#222222"}}}}"##,
    );
    let swatches = |bundle: &str| {
        let document = Arc::new(TextDocument::new(
            swlsp_uriutil::file_uri(&format!(
                "{root}/{bundle}/Resources/app/storefront/src/scss/base.scss"
            )),
            "a { color: $brand; }",
            1,
        ));
        let mut params = protocol::DocumentColorParams::default();
        params.text_document.uri = document.uri.clone();
        AdminScssColorProvider::new(Some(index.clone()))
            .get_document_colors(
                &Context::background(),
                &DocumentColorRequest { params, document },
            )
            .unwrap()
            .into_iter()
            .map(|information| super::presentation_labels(information.color)[0].clone())
            .collect::<Vec<_>>()
    };
    write("custom/Alone", r##"{"style":["@Storefront","base.scss"]}"##);
    write(
        "custom/Child",
        r##"{"configInheritance":["@Storefront","@Other"]}"##,
    );
    assert_eq!(swatches("custom/Alone"), ["#0042a0"]);
    assert_eq!(swatches("src/Storefront"), ["#0042a0"]);
    // Which one a child theme uses is up to the inheritance, and a plugin
    // that is no theme is compiled into all of them.
    assert_eq!(swatches("custom/Child"), [""; 0]);
    assert_eq!(swatches("custom/Plugin"), [""; 0]);
}

#[test]
fn computed_colors_are_calculated() {
    let color = |value: &str| {
        let source = format!("$amount: 20%;\n$x: {value};\na {{ b: $x; }}");
        variable_swatches(&format!("{THEME}/src/scss/base.scss"), &source)
            .pop()
            .filter(|swatch| swatch.starts_with("$x="))
            .map(|swatch| swatch["$x=".len()..].to_owned())
    };
    // The values of Dart Sass.
    for (value, expected) in [
        ("tint-color(#198754, 80%)", "#d1e7dd"),
        ("shade-color(#198754, $amount)", "#146c43"),
        ("shift-color(#198754, 20%)", "#146c43"),
        ("shift-color(#198754, -80%)", "#d1e7dd"),
        ("tint-color(shade-color($brand, 20%), 50%)", "#809ac0"),
        ("mix(#f00, #00f)", "#800080"),
        ("mix(#f00, #00f, 25%)", "#4000bf"),
        ("mix(rgba(#f00, .5), #00f)", "#4000bfbf"),
        ("color.mix(#f00, #00f, 25%)", "#4000bf"),
        ("lighten(#0042a0, 10%)", "#0057d3"),
        ("darken(#0042a0, 10%)", "#002d6d"),
        ("desaturate(#0042a0, 50%)", "#284978"),
        ("saturate(#284878, 50%)", "#0040a0"),
        ("grayscale(#0042a0)", "#505050"),
        ("complement(#0042a0)", "#a05e00"),
        ("invert(#0042a0)", "#ffbd5f"),
        ("rgba($brand, .5)", "#0042a080"),
        ("rgba(rgb(0, 66, 160), 50%)", "#0042a080"),
        ("transparentize(#0042a0, .5)", "#0042a080"),
    ] {
        assert_eq!(color(value).as_deref(), Some(expected), "{value}");
    }
    for value in [
        "",
        "20%",
        "var(--x)",
        "mix(#f00, 20%)",
        "mix(#f00, #00f, $weight: 20%)",
        "lighten(#f00, 200%)",
        "tint-color(#f00, 20px)",
        "tint-color(#f00, 20%",
        "tint-color(#f00, $unknown)",
        "1px solid #f00",
        "(a: #f00)",
        "#f00 + #0f0",
    ] {
        assert_eq!(color(value), None, "{value}");
    }
}

#[test]
fn computed_colors_use_local_variables_in_order() {
    let path = format!("{THEME}/src/scss/base.scss");
    assert_eq!(
        variable_swatches(
            &path,
            "a { $x: #f00; $y: #00f; $m: mix($x, $y, 25%); b: $m; }"
        ),
        ["$x=#ff0000", "$y=#0000ff", "$m=#4000bf"]
    );
}

#[test]
fn functions_of_the_project_are_not_calculated() {
    let path = format!("{THEME}/src/scss/base.scss");
    let source = "$x: tint-color(#198754, 80%); a { b: $x; }";
    let swatches = |function_file: &str| {
        let dir = tempfile::tempdir().unwrap();
        let index = Arc::new(Index::new(dir.path(), None).unwrap());
        index
            .index(&ParsedFile::new(
                function_file.to_owned(),
                b"@function tint-color($color, $weight) { @return $color; }".to_vec(),
            ))
            .unwrap();
        let document = Arc::new(TextDocument::new(format!("file://{path}"), source, 1));
        let mut params = protocol::DocumentColorParams::default();
        params.text_document.uri = document.uri.clone();
        let request = DocumentColorRequest { params, document };
        AdminScssColorProvider::new(Some(index))
            .get_document_colors(&Context::background(), &request)
            .unwrap()
            .iter()
            .filter(|information| text_at(&request.document, information.range) == "$x")
            .count()
    };
    assert_eq!(
        swatches(&format!(
            "{STOREFRONT}/vendor/bootstrap/scss/_functions.scss"
        )),
        1
    );
    assert_eq!(swatches(&format!("{THEME}/src/scss/_functions.scss")), 0);
}
