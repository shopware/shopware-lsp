use std::sync::Arc;

use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_lsp::{
    Context, SignatureHelpProvider, SignatureHelpRequest, SyntaxContext, TextDocument,
};
use swlsp_lsp_protocol as protocol;
use swlsp_style::Index;

use super::CallableSignatureProvider;

const STOREFRONT: &str = "/project/src/Resources/app/storefront/src/scss";

/// The signature help at `|` in the Storefront's `base.scss`.
fn help(source: &str) -> Option<protocol::SignatureHelp> {
    let dir = tempfile::tempdir().unwrap();
    let index = Arc::new(Index::new(dir.path(), None).unwrap());
    for (file, source) in [
        (
            "_a.scss",
            "// Draws a *badge*\n@mixin badge($color, $size: 1rem, $rest...) {}\n@function divide($a, $b, $precision: 10) {}\n@function pick($a) {}",
        ),
        (
            "_b.scss",
            "@function pick($a, $b) {}\n@function divide($a, $b, $precision: 10) {}",
        ),
    ] {
        index
            .index(&ParsedFile::new(
                format!("{STOREFRONT}/{file}"),
                source.as_bytes().to_vec(),
            ))
            .unwrap();
    }
    let offset = source.find('|').unwrap() as u32;
    let document = Arc::new(TextDocument::new(
        format!("file://{STOREFRONT}/base.scss"),
        &source.replacen('|', "", 1),
        1,
    ));
    let (line, character) = document.line_index().position_utf16(offset);
    let mut params = protocol::SignatureHelpParams::default();
    params.text_document.uri = document.uri.clone();
    params.position = protocol::Position { line, character };
    CallableSignatureProvider::new(Some(index))
        .get_signature_help(
            &Context::background(),
            &SignatureHelpRequest {
                params,
                syntax: SyntaxContext::new(document, line, character),
            },
        )
        .unwrap()
}

/// The name of the callable and the highlighted parameter.
fn active(source: &str) -> Option<(String, String)> {
    let help = help(source)?;
    let signature = &help.signatures[help.active_signature as usize];
    let parameter = signature
        .parameters
        .get(help.active_parameter as usize)
        .map_or("", |parameter| parameter.label.as_str());
    let name = signature.label.split('(').next().unwrap();
    Some((name.to_owned(), parameter.to_owned()))
}

#[test]
fn a_mixin_shows_its_signature_and_comment() {
    let help = help(".a { @include badge(|); }").unwrap();
    assert_eq!(help.signatures.len(), 1);
    let badge = &help.signatures[0];
    assert_eq!(badge.label, "badge($color, $size: 1rem, $rest...)");
    assert_eq!(
        badge.documentation.as_ref().unwrap().value,
        "Draws a \\*badge\\*"
    );
    let parameters: Vec<_> = badge
        .parameters
        .iter()
        .map(|parameter| parameter.label.as_str())
        .collect();
    assert_eq!(parameters, ["$color", "$size: 1rem", "$rest..."]);
}

#[test]
fn the_parameter_of_the_argument_is_active() {
    for (source, name, parameter) in [
        (".a { @include badge(|", "badge", "$color"),
        (".a { @include badge(re|d, 1px); }", "badge", "$color"),
        (".a { @include badge(red,|", "badge", "$size: 1rem"),
        (".a { @include badge(red, |); }", "badge", "$size: 1rem"),
        (
            ".a { @include badge(red, |\n  color: red;\n}",
            "badge",
            "$size: 1rem",
        ),
        (".a { @include badge(1, 2, 3, |); }", "badge", "$rest..."),
        (".a { @include badge($size: |); }", "badge", "$size: 1rem"),
        (
            ".a { @include badge(\"#{$a}, b\", |); }",
            "badge",
            "$size: 1rem",
        ),
        (".a { b: \"x #{divide(1, |\"; }", "divide", "$b"),
        (".a { b: \"x #{divide(1, |)}\"; }", "divide", "$b"),
        (
            ".a { @include badge($si|ze: 1px); }",
            "badge",
            "$size: 1rem",
        ),
        (
            ".a { @include badge((1, 2), [3, 4]|); }",
            "badge",
            "$size: 1rem",
        ),
        (".a { @include badge((1, |2)); }", "badge", "$color"),
        ("$x: divide(1, 2, 3, |);", "divide", ""),
        ("$x: divide($c: |);", "divide", ""),
        ("$x: divide(divide(1, 2), |);", "divide", "$b"),
        ("$x: divide(1, divide(|));", "divide", "$a"),
        ("$x: divide(1, calc(1px + |));", "divide", "$b"),
        ("$x: divide(1, unknown(1, 2, |));", "divide", "$b"),
        ("$x: calc(1px + #{divide(#{$a}, |)});", "divide", "$b"),
        ("$x: divide(\"(,\", |);", "divide", "$b"),
        ("@include badge(divide(1, |));", "divide", "$b"),
    ] {
        let expected = Some((name.to_owned(), parameter.to_owned()));
        assert_eq!(active(source), expected, "{source}");
    }
}

#[test]
fn nothing_is_shown_outside_of_arguments() {
    for source in [
        "$x: divide|(1, 2);",
        "$x: divide(1, 2)|;",
        "$x: unknown(|);",
        ".a { @include badge(1;\n b: |c; }",
        ".a { @include badge(1) { b: |c; } }",
        "@mixin own($a, |) {}",
        "@use \"sass:math\"; $x: math.divide(|);",
    ] {
        assert_eq!(active(source), None, "{source}");
    }
}

#[test]
fn of_several_definitions_one_that_takes_the_argument_is_shown() {
    let one = help("$x: pick(|);").unwrap();
    assert_eq!((one.signatures.len(), one.active_signature), (2, 0));
    let two = help("$x: pick(1, |);").unwrap();
    assert_eq!((two.active_signature, two.active_parameter), (1, 1));
    // Equal ones are shown once.
    assert_eq!(help("$x: divide(|);").unwrap().signatures.len(), 1);
}
