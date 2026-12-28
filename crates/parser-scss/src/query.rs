//! Tree queries over SCSS syntax.
//!
//! The `*_at` functions accept any node inside the construct (including the
//! construct itself) and walk up to the nearest enclosing one. Start from a
//! token with `token.parent()`.

use swlsp_syntax::{Kind, SyntaxNode, SyntaxToken, TextRange, TextSize};

use crate::lexer;
use crate::syntax::*;

/// All nodes of `kinds` in the subtree of `root` (including `root`), in
/// preorder.
pub fn nodes(root: &SyntaxNode, kinds: &[Kind]) -> Vec<SyntaxNode> {
    root.descendants()
        .filter(|node| kinds.contains(&node.kind()))
        .collect()
}

/// The nearest `SCSS_VARIABLE` at or above `node`.
pub fn variable_at(node: &SyntaxNode) -> Option<SyntaxNode> {
    ancestor_or_self(node, SCSS_VARIABLE)
}

/// The `$`-prefixed variable token of the variable at `node`.
pub fn variable_token(node: &SyntaxNode) -> Option<SyntaxToken> {
    child_token(&variable_at(node)?, |kind| kind == TK_VARIABLE)
}

/// The variable name at `node` without the leading `$`.
pub fn variable_name(node: &SyntaxNode) -> Option<String> {
    let token = variable_token(node)?;
    let text = token.text();
    Some(text.strip_prefix('$').unwrap_or(text).to_owned())
}

/// The nearest `SCSS_STRING` at or above `node`.
pub fn string_at(node: &SyntaxNode) -> Option<SyntaxNode> {
    ancestor_or_self(node, SCSS_STRING)
}

/// The quoted string token of the string at `node`, `None` for one with
/// interpolations.
pub fn string_token(node: &SyntaxNode) -> Option<SyntaxToken> {
    let string = string_at(node)?;
    if string
        .children()
        .any(|child| child.kind() == SCSS_INTERPOLATION)
    {
        return None;
    }
    child_token(&string, |kind| {
        kind == TK_SINGLE_QUOTED_STRING || kind == TK_DOUBLE_QUOTED_STRING
    })
}

/// The unquoted value of the string at `node`; escapes and interpolations are
/// kept verbatim.
pub fn string_value(node: &SyntaxNode) -> Option<String> {
    let text = string_at(node)?.text().to_string();
    // The space in front of a string belongs to its node.
    let start = text.find(['"', '\''])?;
    let quote = if text[start..].starts_with('"') {
        '"'
    } else {
        '\''
    };
    Some(trim_quoted(&text[start..], quote).to_owned())
}

/// The variables interpolated into a block comment (`/* #{$name} */`), as
/// ranges of the document including the `$`. The tree keeps it as one token.
pub fn interpolated_variables(token: &SyntaxToken) -> Vec<TextRange> {
    interpolated_tokens(token)
        .into_iter()
        .filter(|(kind, _)| *kind == TK_VARIABLE)
        .map(|(_, range)| range)
        .collect()
}

/// The names of the functions called in interpolations of a block comment
/// (`/* #{name(1)} */`), as ranges of the document.
pub fn interpolated_function_names(token: &SyntaxToken) -> Vec<TextRange> {
    interpolated_tokens(token)
        .windows(2)
        .filter(|pair| pair[0].0 == TK_IDENTIFIER && pair[1].0 == TK_OPEN_PAREN)
        .map(|pair| pair[0].1)
        .collect()
}

/// The tokens of every interpolation in a block comment.
fn interpolated_tokens(comment: &SyntaxToken) -> Vec<(Kind, TextRange)> {
    let text = comment.text();
    let start = comment.text_range().start();
    let mut result = Vec::new();
    let mut position = 0;
    while let Some(open) = text[position..].find("#{").map(|index| position + index) {
        position = open + 2;
        if text[..open].ends_with('\\') {
            continue;
        }
        let mut depth = 0usize;
        for token in lexer::lex(&text[open + 2..]).iter() {
            let token_start = position;
            position += token.text.len();
            match token.kind {
                TK_INTERPOLATION_OPEN => depth += 1,
                TK_CLOSE_BRACE if depth == 0 => break,
                TK_CLOSE_BRACE => depth -= 1,
                _ => {}
            }
            result.push((
                token.kind,
                TextRange::new(
                    start + TextSize::of(&text[..token_start]),
                    start + TextSize::of(&text[..position]),
                ),
            ));
        }
    }
    result
}

/// The variable being typed at `offset`, from its `$` on; just the `$` when
/// no name follows yet.
pub fn typed_variable(root: &SyntaxNode, offset: TextSize) -> Option<SyntaxToken> {
    root.token_at_offset(offset)
        .left_biased()
        .filter(|token| token.text_range().start() < offset)
        .filter(|token| {
            token.kind() == TK_VARIABLE || (token.kind() == TK_OPERATOR && token.text() == "$")
        })
}

/// The nearest `SCSS_FUNCTION_CALL` at or above `node`.
pub fn function_call_at(node: &SyntaxNode) -> Option<SyntaxNode> {
    ancestor_or_self(node, SCSS_FUNCTION_CALL)
}

/// The name identifier token of the function call at `node`.
pub fn function_name_token(node: &SyntaxNode) -> Option<SyntaxToken> {
    child_token(&function_call_at(node)?, |kind| kind == TK_IDENTIFIER)
}

/// The name of the function call at `node`.
pub fn function_name(node: &SyntaxNode) -> Option<String> {
    function_name_token(node).map(|token| token.text().to_owned())
}

/// Whether the string at `node` is (part of) an argument of the nearest
/// enclosing function call and that call is named one of `names`.
pub fn string_in_function(node: &SyntaxNode, names: &[&str]) -> bool {
    let Some(string) = string_at(node) else {
        return false;
    };
    let Some(call) = string.parent().and_then(|parent| function_call_at(&parent)) else {
        return false;
    };
    function_name_token(&call).is_some_and(|token| names.contains(&token.text()))
}

/// The string at `node` when [`string_in_function`] holds.
pub fn string_argument_in_function(node: &SyntaxNode, names: &[&str]) -> Option<SyntaxNode> {
    if !string_in_function(node, names) {
        return None;
    }
    string_at(node)
}

/// The keyword of the `@import`, `@use` or `@forward` that loads the URL in
/// the string at `node`.
pub fn import_keyword(node: &SyntaxNode) -> Option<SyntaxToken> {
    let rule = string_at(node)?.parent()?;
    if rule.kind() != SCSS_AT_RULE {
        return None;
    }
    child_token(&rule, |kind| kind == TK_AT_KEYWORD).filter(|keyword| {
        ["@import", "@use", "@forward"]
            .iter()
            .any(|name| keyword.text().eq_ignore_ascii_case(name))
    })
}

/// Whether the string at `node` is the URL of a stylesheet to load, in one of
/// those rules or in `meta.load-css`.
pub fn is_import_url(node: &SyntaxNode) -> bool {
    import_keyword(node).is_some() || string_in_function(node, &["load-css"])
}

/// Whether what is typed at `offset` is the name behind an `@extend` or
/// `@include`, where no value can stand.
pub fn is_rule_target(root: &SyntaxNode, offset: TextSize) -> bool {
    let Some(typed) = root.token_at_offset(offset).left_biased() else {
        return false;
    };
    std::iter::successors(Some(typed), SyntaxToken::prev_token)
        .find(|token| {
            !(token.kind().is_trivia()
                || token.kind() == TK_IDENTIFIER
                || matches!(token.text(), "." | "%"))
        })
        .is_some_and(|token| {
            token.kind() == TK_AT_KEYWORD
                && ["@extend", "@include"]
                    .iter()
                    .any(|name| token.text().eq_ignore_ascii_case(name))
        })
}

fn ancestor_or_self(node: &SyntaxNode, kind: Kind) -> Option<SyntaxNode> {
    node.ancestors().find(|current| current.kind() == kind)
}

fn child_token(node: &SyntaxNode, accept: impl Fn(Kind) -> bool) -> Option<SyntaxToken> {
    node.children_with_tokens()
        .filter_map(|element| element.into_token())
        .find(|token| accept(token.kind()))
}

fn trim_quoted(text: &str, quote: char) -> &str {
    let text = text.strip_prefix(quote).unwrap_or(text);
    text.strip_suffix(quote).unwrap_or(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    #[test]
    fn variable_and_function_queries() {
        let parse = parse(
            "\n$sw-color-brand-primary: #0042a0;\n.button {\n  color: $sw-color-brand-primary;\n  display: feature(\"ACCESSIBILITY_TWEAKS\");\n}",
        );
        assert!(parse.errors.is_empty(), "{}", parse.debug_dump());
        let root = parse.root();

        let variables = nodes(&root, &[SCSS_VARIABLE]);
        assert_eq!(variables.len(), 2);
        assert_eq!(
            variable_name(&variables[1]).as_deref(),
            Some("sw-color-brand-primary")
        );

        let strings = nodes(&root, &[SCSS_STRING]);
        assert_eq!(strings.len(), 1);
        assert!(string_in_function(&strings[0], &["feature"]));
        assert_eq!(
            string_value(&strings[0]).as_deref(),
            Some("ACCESSIBILITY_TWEAKS")
        );
        assert_eq!(
            string_argument_in_function(&strings[0], &["feature"]),
            Some(strings[0].clone())
        );
        assert_eq!(function_name(&strings[0]).as_deref(), Some("feature"));

        // Queries from a token's parent and from unrelated nodes.
        let token = strings[0].first_token().unwrap();
        assert_eq!(
            string_value(&token.parent().unwrap()).as_deref(),
            Some("ACCESSIBILITY_TWEAKS")
        );
        assert_eq!(variable_name(&root), None);
        assert_eq!(string_value(&root), None);
        assert!(!string_in_function(&root, &["feature"]));
    }

    #[test]
    fn nested_function_uses_nearest_call() {
        let parse = parse("feature(unquote('FLAG'))");
        let string = &nodes(&parse.root(), &[SCSS_STRING])[0];
        assert!(!string_in_function(string, &["feature"]));
        assert!(string_in_function(string, &["unquote"]));
        assert_eq!(string_argument_in_function(string, &["feature"]), None);
        assert_eq!(string_value(string).as_deref(), Some("FLAG"));
    }

    #[test]
    fn unterminated_string_value() {
        let parse = parse("a: f(\"FLAG");
        let string = &nodes(&parse.root(), &[SCSS_STRING])[0];
        assert_eq!(string_value(string).as_deref(), Some("FLAG"));
    }

    #[test]
    fn urls_of_stylesheets_to_load() {
        let parse = parse(
            "@import 'a', 'b'; @USE \"c\" with ($x: 'no'); @include meta.load-css('d'); .e { f: 'no'; }",
        );
        let urls: Vec<_> = nodes(&parse.root(), &[SCSS_STRING])
            .iter()
            .filter(|string| is_import_url(string))
            .filter_map(string_value)
            .collect();
        assert_eq!(urls, ["a", "b", "c", "d"]);
    }

    #[test]
    fn strings_with_interpolations() {
        let parse = parse(r##"@import  "a/#{$b}/c"; d: 'e';"##);
        let strings = nodes(&parse.root(), &[SCSS_STRING]);
        assert_eq!(string_value(&strings[0]).as_deref(), Some("a/#{$b}/c"));
        assert_eq!(string_token(&strings[0]), None);
        assert_eq!(string_value(&strings[1]).as_deref(), Some("e"));
        assert_eq!(string_token(&strings[1]).unwrap().text(), "'e'");
    }

    #[test]
    fn names_interpolated_into_a_comment() {
        let source = r##"/* '#{$one}' #{f($two, {$three})} $no \#{$no} é#{$four}#{ */"##;
        let comment = parse(source).root().first_token().unwrap();
        let names = |ranges: Vec<TextRange>| -> Vec<&str> {
            ranges.into_iter().map(|range| &source[range]).collect()
        };
        assert_eq!(
            names(interpolated_variables(&comment)),
            ["$one", "$two", "$three", "$four"]
        );
        assert_eq!(names(interpolated_function_names(&comment)), ["f"]);
    }

    #[test]
    fn typed_variable_ends_at_the_cursor() {
        let source = "a: $; b: $na; /* $c */";
        let root = parse(source).root();
        let typed = |offset: u32| {
            typed_variable(&root, TextSize::from(offset)).map(|token| token.text().to_owned())
        };
        assert_eq!(typed(3), None);
        assert_eq!(typed(4).as_deref(), Some("$"));
        assert_eq!(typed(10).as_deref(), Some("$na"));
        assert_eq!(typed(12).as_deref(), Some("$na"));
        assert_eq!(typed(18), None);
    }
}
