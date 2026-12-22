//! Derives PHP literal types directly from lossless syntax.

use swlsp_parser_php::query;
use swlsp_parser_php::syntax::{PHP_BOOLEAN, PHP_NULL, PHP_NUMBER, PHP_STRING};
use swlsp_php_types::Type;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};
use swlsp_textutil::eq_ignore_case;

/// Returns the intrinsic type of a scalar literal node. These types do not
/// depend on flow state and therefore need no semantic side-table entry.
pub fn type_of(node: &SyntaxNode) -> Option<Type> {
    match node.kind() {
        PHP_STRING => Some(Type::literal_string(&query::string_value(node))),
        PHP_NUMBER => Some(number_type(&trimmed_node_text(node))),
        PHP_BOOLEAN => {
            if eq_ignore_case(node.text().to_string().trim(), "true") {
                Some(Type::true_type())
            } else {
                Some(Type::false_type())
            }
        }
        PHP_NULL => Some(Type::null()),
        _ => None,
    }
}

fn trimmed_node_text(node: &SyntaxNode) -> String {
    let full = node.text_range();
    let trimmed = node.range_trimmed_trivia();
    let text = node.text().to_string();
    let start = usize::from(trimmed.start() - full.start());
    let end = usize::from(trimmed.end()).saturating_sub(usize::from(full.start()));
    if start > end
        || end > text.len()
        || !text.is_char_boundary(start)
        || !text.is_char_boundary(end)
    {
        return text;
    }
    text[start..end].to_owned()
}

fn number_type(text: &str) -> Type {
    let text = text.trim().replace('_', "");
    let unsigned = text.trim_start_matches(['+', '-']);
    let lower = unsigned.to_ascii_lowercase();
    if lower.starts_with("0x") || lower.starts_with("0b") || lower.starts_with("0o") {
        return Type::literal_int(&text);
    }
    if lower.contains(['.', 'e']) {
        if text.parse::<f64>().is_ok() {
            return Type::literal_float(&text);
        }
        return Type::float();
    }
    Type::literal_int(&text)
}

/// Only values whose runtime representation is certain. PHP escape sequences,
/// interpolation and non-decimal integers require more than stripping quotes.
pub fn backing_literal(node: &SyntaxNode) -> Option<Type> {
    use swlsp_parser_php::syntax::PHP_UNARY_EXPRESSION;
    match node.kind() {
        PHP_STRING => {
            let raw = trimmed_node_text(node);
            let inner = raw
                .strip_prefix('\'')
                .and_then(|v| v.strip_suffix('\''))
                .or_else(|| {
                    raw.strip_prefix('"')?
                        .strip_suffix('"')
                        .filter(|s| !s.contains('$'))
                })?;
            (!inner.contains('\\')).then(|| Type::literal_string(inner))
        }
        PHP_NUMBER | PHP_UNARY_EXPRESSION => {
            let value = decimal_int_literal(node)?;
            Some(Type::literal_int(&value.to_string()))
        }
        _ => None,
    }
}

fn decimal_int_literal(node: &SyntaxNode) -> Option<i64> {
    use swlsp_parser_php::syntax::PHP_UNARY_EXPRESSION;
    if node.kind() == PHP_UNARY_EXPRESSION {
        let mut children = node.children();
        let child = children.next()?;
        if child.kind() != PHP_NUMBER || children.next().is_some() {
            return None;
        }
    }
    let raw = trimmed_node_text(node);
    let (negative, rest) = if let Some(rest) = raw.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = raw.strip_prefix('+') {
        (false, rest)
    } else {
        (false, raw.as_str())
    };
    if !is_valid_decimal_digits(rest) {
        return None;
    }
    let clean = if rest.contains('_') {
        std::borrow::Cow::Owned(rest.replace('_', ""))
    } else {
        std::borrow::Cow::Borrowed(rest)
    };
    if clean.len() > 1 && clean.starts_with('0') {
        return None;
    }
    // Parse the unsigned magnitude first: in 64-bit PHP, `9223372036854775808`
    // overflows `PHP_INT_MAX` to `float` before unary `-` is applied.
    let magnitude = clean.parse::<i64>().ok()?;
    Some(if negative { -magnitude } else { magnitude })
}

fn is_valid_decimal_digits(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.is_empty() || !bytes[0].is_ascii_digit() || !bytes[bytes.len() - 1].is_ascii_digit() {
        return false;
    }
    let mut prev_underscore = false;
    for &byte in bytes {
        if byte == b'_' {
            if prev_underscore {
                return false;
            }
            prev_underscore = true;
        } else if byte.is_ascii_digit() {
            prev_underscore = false;
        } else {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use swlsp_parser_php::syntax::PHP_VARIABLE;

    #[test]
    fn type_of_scalar_literals() {
        let root = swlsp_parser_php::root(
            "<?php\n// leading trivia\n\t1_024;\n\t1.5e2;\n\t0xDEAD;\n\t\"value\";\ntrue;\nnull;\n",
        );
        let numbers = query::nodes(&root, &[PHP_NUMBER]);
        assert_eq!(numbers.len(), 3);
        assert_eq!(type_of(&numbers[0]).unwrap().to_string(), "1024");
        assert_eq!(type_of(&numbers[1]).unwrap().to_string(), "1.5e2");
        assert_eq!(type_of(&numbers[2]).unwrap().to_string(), "0xDEAD");

        let strings = query::nodes(&root, &[PHP_STRING]);
        assert_eq!(strings.len(), 1);
        assert_eq!(type_of(&strings[0]).unwrap().to_string(), "\"value\"");
        let boolean = &query::nodes(&root, &[PHP_BOOLEAN])[0];
        assert_eq!(type_of(boolean).unwrap().to_string(), "true");
        let null = &query::nodes(&root, &[PHP_NULL])[0];
        assert_eq!(type_of(null).unwrap().to_string(), "null");
    }

    #[test]
    fn type_of_rejects_non_literal_syntax() {
        let root = swlsp_parser_php::root("<?php $value;");
        let variable = &query::nodes(&root, &[PHP_VARIABLE])[0];
        assert!(type_of(variable).is_none());
    }

    #[test]
    fn backing_literal_handles_exact_strings_and_decimal_ints() {
        use swlsp_parser_php::syntax::PHP_UNARY_EXPRESSION;
        let root = swlsp_parser_php::root(
            r#"<?php
'plain';
"plain";
'esc\'ape';
"$var";
0;
1_000;
010;
0x10;
-42;
+0;
-9223372036854775807;
-9223372036854775808;
-1.5;
!1;
"#,
        );
        let strings: Vec<_> = query::nodes(&root, &[PHP_STRING])
            .into_iter()
            .map(|n| backing_literal(&n).map(|t| t.to_string()))
            .collect();
        assert_eq!(
            strings,
            vec![
                Some("\"plain\"".into()),
                Some("\"plain\"".into()),
                None,
                None
            ]
        );

        let numbers: Vec<_> = query::nodes(&root, &[PHP_NUMBER])
            .into_iter()
            .filter(|n| n.parent().is_none_or(|p| p.kind() != PHP_UNARY_EXPRESSION))
            .map(|n| backing_literal(&n).map(|t| t.to_string()))
            .collect();
        assert_eq!(
            numbers,
            vec![Some("0".into()), Some("1000".into()), None, None]
        );

        let unaries: Vec<_> = query::nodes(&root, &[PHP_UNARY_EXPRESSION])
            .into_iter()
            .map(|n| backing_literal(&n).map(|t| t.to_string()))
            .collect();
        assert_eq!(
            unaries,
            vec![
                Some("-42".into()),
                Some("0".into()),
                Some("-9223372036854775807".into()),
                None,
                None,
                None,
            ]
        );
    }
}
