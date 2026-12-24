//! Translate Twig hashes and PHP arrays to the same set of argument keys.
use swlsp_parser_php::{query as php, syntax as p};
use swlsp_parser_twig::{query as twig, syntax as t};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange, TextSize};

use super::Key;

pub(super) struct Arguments {
    pub keys: Vec<Key>,
    pub range: TextRange,
    php: bool,
    target: Target,
}

enum Target {
    AfterName(&'static str),
    Map(TextSize),
    EmptySequence,
}

impl Arguments {
    pub fn insert(&self, old: &str, missing: &[&str]) -> Option<String> {
        let mut entries = Vec::new();
        for &name in missing {
            if !name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            {
                return None;
            }
            entries.push(if self.php {
                format!("'{name}' => ${name}")
            } else {
                format!("'{name}': {name}")
            });
        }
        let entries = entries.join(", ");
        let start = match self.target {
            Target::AfterName(label) => {
                let map = if self.php {
                    format!("[{entries}]")
                } else {
                    format!("{{{entries}}}")
                };
                return Some(format!("{old}, {label}{map}"));
            }
            Target::EmptySequence => return Some(format!("{{{entries}}}")),
            Target::Map(offset) => usize::from(offset - self.range.start()),
        };
        let (open, rest) = old.split_at_checked(start)?;
        let separator = if self.keys.is_empty() {
            ""
        } else if rest.starts_with(char::is_whitespace) {
            ","
        } else {
            ", "
        };
        let whitespace = &rest[..rest.len() - rest.trim_start().len()];
        let indent = if self.keys.is_empty() { "" } else { whitespace };
        Some(format!("{open}{indent}{entries}{separator}{rest}"))
    }
}

pub(super) fn extract(literal: &SyntaxNode) -> Option<Arguments> {
    if literal.kind() == p::PHP_STRING {
        php_arguments(literal)
    } else {
        twig_arguments(literal)
    }
}

fn php_arguments(literal: &SyntaxNode) -> Option<Arguments> {
    let call = php::call_at(literal)?;
    let arguments = call.children().find(|n| n.kind() == p::PHP_ARGUMENT_LIST)?;
    arguments.child_token_of_kind(p::TK_CLOSE_PAREN)?;
    if php::arguments(&call).any(|arg| arg.child_token_of_kind(p::TK_ELLIPSIS).is_some()) {
        return None;
    }
    let map = swlsp_symfony::php_route_argument(&call, 1);
    let mut keys = Vec::new();
    let target = if let Some(array) = map.as_ref() {
        if array.kind() != p::PHP_ARRAY
            || !(array.child_token_of_kind(p::TK_CLOSE_BRACKET).is_some()
                || array.child_token_of_kind(p::TK_CLOSE_PAREN).is_some())
        {
            return None;
        }
        for item in php::array_items(array) {
            let key = php::array_item_key(&item)?;
            if key.kind() != p::PHP_STRING || php::array_item_value(&item)? == key {
                return None;
            }
            let name = php::string_value(&key);
            if name.contains(['$', '\\']) {
                return None;
            }
            keys.push(Key {
                name,
                range: php::string_content_range(&key),
                shorthand: false,
            });
        }
        let open = array
            .child_token_of_kind(p::TK_OPEN_BRACKET)
            .or_else(|| array.child_token_of_kind(p::TK_OPEN_PAREN))?;
        Target::Map(open.text_range().end())
    } else {
        Target::AfterName(if php::argument_name(literal).is_empty() {
            ""
        } else {
            "parameters: "
        })
    };
    Some(Arguments {
        keys,
        range: map.as_ref().unwrap_or(literal).range_trimmed_trivia(),
        php: true,
        target,
    })
}

fn twig_arguments(literal: &SyntaxNode) -> Option<Arguments> {
    let call = twig::function_call_at(literal)?;
    // A comparison with app.request.attributes.get('_route') is not a URL generation.
    if swlsp_symfony::twig_route_comparison_reference_at(literal).is_some() {
        return None;
    }
    let arguments = call.children().find(|n| n.kind() == t::TWIG_ARGUMENTS)?;
    arguments.child_token_of_kind(t::TK_CLOSE_PARENTHESIS)?;
    let mut label = "";
    for argument in arguments.children() {
        if argument.kind() == t::TWIG_NAMED_ARGUMENT {
            label = if argument.child_token_of_kind(t::TK_EQUAL).is_some() {
                "parameters="
            } else {
                "parameters: "
            };
        }
        if argument
            .first_child()
            .is_some_and(|n| n.child_token_of_kind(t::TK_TRIPLE_DOT).is_some())
        {
            return None;
        }
    }
    let map = twig::call_argument(&call, 1, "parameters");
    let mut keys = Vec::new();
    let target = if let Some(expression) = &map {
        let hash = expression.first_child()?;
        if hash.kind() == t::TWIG_LITERAL_HASH {
            for arg in swlsp_twig::hash_arguments(&hash)? {
                keys.push(Key {
                    name: arg.name,
                    range: arg.range,
                    shorthand: arg.value.is_none(),
                });
            }
            Target::Map(
                hash.child_token_of_kind(t::TK_OPEN_CURLY)?
                    .text_range()
                    .end(),
            )
        } else if hash.kind() == t::TWIG_LITERAL_ARRAY && hash.text_string().trim() == "[]" {
            Target::EmptySequence
        } else {
            return None;
        }
    } else {
        Target::AfterName(label)
    };
    // Insert after the whole name expression, including any parentheses.
    let name = literal.ancestors().find(|node| {
        node.kind() == t::TWIG_EXPRESSION
            && node
                .parent()
                .is_some_and(|p| matches!(p.kind(), t::TWIG_ARGUMENTS | t::TWIG_NAMED_ARGUMENT))
    })?;
    Some(Arguments {
        keys,
        range: map.as_ref().unwrap_or(&name).range_trimmed_trivia(),
        php: false,
        target,
    })
}
