//! Lossless, error-tolerant SCSS parser.

pub mod lexer;
pub mod query;
pub mod syntax;

use std::sync::Arc;

use swlsp_syntax::rowan::GreenNode;
use swlsp_syntax::{
    Config, ErrorBuilder, Kind, Parse, ParseError, Parser, Tree, parse_green_cached,
};

use syntax::*;

const CLOSE_RECOVERY: &[Kind] = &[TK_SEMICOLON, TK_CLOSE_BRACE];

pub fn parse(source: &str) -> Parse {
    parse_shared(Arc::from(source))
}

/// Like [`parse`], but the tree shares `shared` instead of copying it.
pub fn parse_shared(shared: Arc<str>) -> Parse {
    let (green, errors) = parse_green(&shared);
    Parse {
        tree: Tree::new(shared, green),
        errors,
    }
}

/// Parses an embedded section whose source is owned by the outer tree.
pub fn parse_green(source: &str) -> (GreenNode, Vec<ParseError>) {
    parse_green_cached(
        source,
        Config {
            root_kind: SCSS_STYLESHEET,
            general_recovery_set: CLOSE_RECOVERY,
            error_kind: ERROR,
        },
        lexer::lex_into,
        |p| {
            while !p.at_end() {
                if p.at(TK_CLOSE_BRACE) {
                    p.add_error(ErrorBuilder::new("SCSS statement"));
                    p.bump();
                    continue;
                }
                parse_statement(p);
            }
        },
    )
}

fn parse_statement(p: &mut Parser<'_>) {
    let marker = p.start();
    let kind = classify_statement(p);
    while !p.at_end() && !p.at(TK_CLOSE_BRACE) {
        if p.at(TK_OPEN_BRACE) {
            parse_block(p);
            if p.at(TK_SEMICOLON) {
                p.bump();
            }
            break;
        }
        if p.at(TK_SEMICOLON) {
            p.bump();
            break;
        }
        if !parse_component(p, &[]) {
            p.add_error(ErrorBuilder::new("SCSS expression"));
            p.bump();
        }
    }
    p.complete(marker, kind);
}

fn classify_statement(p: &Parser<'_>) -> Kind {
    let (first, has_colon, has_block) = statement_shape(p);
    match first {
        Some(TK_VARIABLE) if has_colon => SCSS_VARIABLE_DECLARATION,
        Some(TK_AT_KEYWORD) => SCSS_AT_RULE,
        _ if has_block => SCSS_RULE,
        _ if has_colon => SCSS_DECLARATION,
        _ => SCSS_RULE,
    }
}

/// Scans ahead to the end of the current statement: its first significant
/// token kind, whether it has a top-level colon, and whether it opens a block.
fn statement_shape(p: &Parser<'_>) -> (Option<Kind>, bool, bool) {
    let mut first = None;
    let (mut paren, mut bracket, mut interpolation) = (0usize, 0usize, 0usize);
    let mut has_colon = false;
    for kind in p.remaining_kinds() {
        if kind.is_trivia() {
            continue;
        }
        first.get_or_insert(kind);
        let top_level = paren == 0 && bracket == 0 && interpolation == 0;
        match kind {
            TK_OPEN_PAREN => paren += 1,
            TK_CLOSE_PAREN => paren = paren.saturating_sub(1),
            TK_OPEN_BRACKET => bracket += 1,
            TK_CLOSE_BRACKET => bracket = bracket.saturating_sub(1),
            TK_INTERPOLATION_OPEN => interpolation += 1,
            TK_CLOSE_BRACE if interpolation > 0 => interpolation -= 1,
            TK_CLOSE_BRACE if paren == 0 && bracket == 0 => return (first, has_colon, false),
            TK_COLON if top_level => has_colon = true,
            TK_OPEN_BRACE if top_level => return (first, has_colon, true),
            TK_SEMICOLON if top_level => return (first, has_colon, false),
            _ => {}
        }
    }
    (first, has_colon, false)
}

fn parse_block(p: &mut Parser<'_>) {
    let marker = p.start();
    p.bump();
    while !p.at_end() && !p.at(TK_CLOSE_BRACE) {
        parse_statement(p);
    }
    p.expect(TK_CLOSE_BRACE, &[TK_SEMICOLON]);
    p.complete(marker, SCSS_BLOCK);
}

fn parse_component(p: &mut Parser<'_>, stop: &[Kind]) -> bool {
    let Some(kind) = p.peek() else {
        return false;
    };
    if stop.contains(&kind) {
        return false;
    }
    match kind {
        TK_VARIABLE => {
            let marker = p.start();
            p.bump();
            p.complete(marker, SCSS_VARIABLE);
        }
        TK_SINGLE_QUOTED_STRING | TK_DOUBLE_QUOTED_STRING => parse_string(p),
        TK_IDENTIFIER if p.peek_next_non_trivia_kind() == Some(TK_OPEN_PAREN) => {
            parse_function_call(p)
        }
        TK_OPEN_PAREN => parse_delimited(p, TK_CLOSE_PAREN, SCSS_PARENTHESIZED),
        TK_OPEN_BRACKET => parse_delimited(p, TK_CLOSE_BRACKET, SCSS_BRACKET_LIST),
        TK_INTERPOLATION_OPEN => parse_interpolation(p),
        TK_CLOSE_BRACE if at_missing_brace(p) => return false,
        TK_CLOSE_PAREN | TK_CLOSE_BRACKET => {
            p.add_error(ErrorBuilder::new("SCSS expression"));
            p.bump();
        }
        _ => {
            p.bump();
        }
    }
    true
}

/// A string: one token, or its texts with the interpolations between them.
fn parse_string(p: &mut Parser<'_>) {
    let marker = p.start();
    let token = p.bump();
    let quote = &token.text[..1];
    let mut is_closed = is_end_of_string(token.text, quote, 1);
    if !is_closed && !p.at(TK_INTERPOLATION_OPEN) {
        p.add_error(ErrorBuilder::new("closing quote").at_token(&token));
        is_closed = true;
    }
    while !is_closed && p.at(TK_INTERPOLATION_OPEN) {
        parse_interpolation(p);
        if p.at(token.kind) {
            is_closed = is_end_of_string(p.bump().text, quote, 0);
        }
    }
    p.complete(marker, SCSS_STRING);
}

/// Whether the text of a string, which starts at byte `start` of its token,
/// ends with the closing quote and not with an escaped one.
fn is_end_of_string(text: &str, quote: &str, start: usize) -> bool {
    text.get(start..)
        .and_then(|text| text.strip_suffix(quote))
        .is_some_and(|text| {
            let escapes = text.bytes().rev().take_while(|byte| *byte == b'\\');
            escapes.count() % 2 == 0
        })
}

fn parse_function_call(p: &mut Parser<'_>) {
    let marker = p.start();
    p.bump();
    let arguments = p.start();
    p.expect(TK_OPEN_PAREN, &[TK_CLOSE_PAREN, TK_SEMICOLON]);
    while !p.at_end() && !p.at(TK_CLOSE_PAREN) && !at_missing_brace(p) {
        let position = p.get_pos();
        let argument = p.start();
        while !p.at_end() && !p.at(TK_COMMA) && !p.at(TK_CLOSE_PAREN) {
            if !parse_component(p, &[TK_COMMA, TK_CLOSE_PAREN]) {
                break;
            }
        }
        p.complete(argument, SCSS_ARGUMENT);
        if p.at(TK_COMMA) {
            p.bump();
        } else if !p.at(TK_CLOSE_PAREN) {
            p.add_error(ErrorBuilder::new("\",\" or \")\""));
            p.recover(&[TK_COMMA, TK_CLOSE_PAREN]);
            if p.at(TK_COMMA) {
                p.bump();
            }
        }
        if p.get_pos() == position {
            break;
        }
    }
    p.expect(TK_CLOSE_PAREN, CLOSE_RECOVERY);
    p.complete(arguments, SCSS_ARGUMENT_LIST);
    p.complete(marker, SCSS_FUNCTION_CALL);
}

fn parse_delimited(p: &mut Parser<'_>, closing: Kind, kind: Kind) {
    let marker = p.start();
    p.bump();
    while !p.at_end() && !p.at(closing) {
        if !parse_component(p, &[closing]) {
            break;
        }
    }
    p.expect(closing, CLOSE_RECOVERY);
    p.complete(marker, kind);
}

/// Whether the interpolation of a string ends here for lack of its brace, and
/// with it every unfinished call in it.
fn at_missing_brace(p: &Parser<'_>) -> bool {
    p.at(TK_CLOSE_BRACE) && p.peek_token().is_some_and(|token| token.text.is_empty())
}

fn parse_interpolation(p: &mut Parser<'_>) {
    let marker = p.start();
    p.bump();
    while !p.at_end() && !p.at(TK_CLOSE_BRACE) {
        if !parse_component(p, &[TK_CLOSE_BRACE]) {
            break;
        }
    }
    let closing = p.expect(
        TK_CLOSE_BRACE,
        &[TK_SEMICOLON, TK_CLOSE_PAREN, TK_CLOSE_BRACKET],
    );
    if closing.is_some_and(|closing| closing.text.is_empty()) {
        p.add_error(ErrorBuilder::new("}"));
    }
    p.complete(marker, SCSS_INTERPOLATION);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_scss_losslessly() {
        let source = "@use \"sass:map\";\n\n$sw-color-brand-primary: #0042a0 !default;\n$variants: (primary: blue, danger: red);\n\n@mixin button($variant) {\n  .button-#{$variant}:hover {\n    color: map.get($variants, $variant);\n    content: feature(\"ACCESSIBILITY_TWEAKS\");\n  }\n}";
        let parse = parse(source);
        assert_eq!(parse.root().text().to_string(), source);
        assert!(parse.errors.is_empty(), "{}", parse.debug_dump());
    }

    #[test]
    fn reports_malformed_scss_and_keeps_tree() {
        for source in [
            "}",
            ".button { color: red;",
            "color: feature('flag';",
            "content: \"unterminated;",
            "width: calc(100% - (2rem);",
        ] {
            let parse = parse(source);
            assert_eq!(parse.root().text().to_string(), source);
            assert!(
                !parse.errors.is_empty(),
                "no errors for {source:?}:\n{}",
                parse.debug_dump()
            );
            for error in &parse.errors {
                assert!(u32::from(error.range.end()) as usize <= source.len());
            }
        }
    }

    #[test]
    fn interpolations_in_strings_are_parsed() {
        let shape = |source: &str| {
            let parse = parse(source);
            assert_eq!(parse.root().text().to_string(), source);
            let nodes: Vec<String> = parse
                .root()
                .descendants()
                .filter(|node| {
                    matches!(
                        node.kind(),
                        SCSS_DECLARATION | SCSS_STRING | SCSS_INTERPOLATION | SCSS_FUNCTION_CALL
                    )
                })
                .map(|node| node.text().to_string().trim().to_owned())
                .collect();
            (nodes, parse.errors.len())
        };
        assert_eq!(
            shape(r##"a: "x #{f("y")} \" #{$b}"; c: d;"##),
            (
                [
                    r##"a: "x #{f("y")} \" #{$b}";"##,
                    r##""x #{f("y")} \" #{$b}""##,
                    r##"#{f("y")}"##,
                    r##"f("y")"##,
                    r##""y""##,
                    "#{$b}",
                    "c: d;",
                ]
                .map(str::to_owned)
                .to_vec(),
                0
            )
        );
        // Unfinished ones leave the code behind them alone.
        for (unfinished, errors) in [("$b", 1), ("", 1), ("f($b", 3)] {
            let (nodes, found) = shape(&format!("a: \"x #{{{unfinished}\"; c: d;"));
            assert_eq!(nodes[1], format!("\"x #{{{unfinished}\""));
            assert_eq!(nodes.last().unwrap(), "c: d;");
            assert_eq!(found, errors, "{unfinished}");
        }
    }

    #[test]
    fn fuzz_seeds_are_lossless() {
        for source in [
            "",
            "$value: red;",
            ".button { color: $value; }",
            "feature(\"FLAG\")",
            "@media (width > 10px) { .a { display: block; } }",
            ".button-#{$variant} {}",
            "calc(100% - var(--gap))",
            "/* unterminated",
            "\u{fffd}é{}\\",
            "a(#{",
            "a: (b, [c)];",
            "#{ } } ;",
        ] {
            let parse = parse(source);
            assert_eq!(parse.root().text().to_string(), source);
            for error in &parse.errors {
                assert!(u32::from(error.range.end()) as usize <= source.len());
            }
            let _ = parse.debug_dump();
        }
    }

    #[test]
    fn classifies_statements() {
        let parse = parse("$a: 1; @include x; a { b: c; } d;");
        let kinds: Vec<_> = parse.root().children().map(|node| node.kind()).collect();
        assert_eq!(
            kinds,
            [
                SCSS_VARIABLE_DECLARATION,
                SCSS_AT_RULE,
                SCSS_RULE,
                SCSS_RULE
            ]
        );
        let block = parse
            .root()
            .descendants()
            .find(|node| node.kind() == SCSS_BLOCK)
            .unwrap();
        assert_eq!(block.children().next().unwrap().kind(), SCSS_DECLARATION);
    }

    #[test]
    fn debug_dump_prints_tree_and_errors() {
        let parse = parse("a: f('x)");
        assert_eq!(
            parse.debug_dump(),
            "SCSS_STYLESHEET@0..8\n  SCSS_DECLARATION@0..8\n    SCSS_IDENTIFIER@0..1 \"a\"\n    SCSS_COLON@1..2 \":\"\n    SCSS_FUNCTION_CALL@2..8\n      SCSS_WHITESPACE@2..3 \" \"\n      SCSS_IDENTIFIER@3..4 \"f\"\n      SCSS_ARGUMENT_LIST@4..8\n        SCSS_OPEN_PAREN@4..5 \"(\"\n        SCSS_ARGUMENT@5..8\n          SCSS_STRING@5..8\n            SCSS_SINGLE_QUOTED_STRING@5..8 \"'x)\"\nerror at 5..8: expected closing quote but found single-quoted string\nerror at 5..8: expected \",\" or \")\" but reached end of file\nerror at 5..8: expected ) but reached end of file"
        );
    }
}

swlsp_syntax::inventory::submit! {
    swlsp_language::ParserSpec {
        language: swlsp_language::LanguageId::Scss,
        parse,
        parse_shared,
    }
}
