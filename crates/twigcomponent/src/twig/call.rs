//! Complete component calls whose set of supplied props is statically known.

use super::*;
use crate::providers::ExpressionTypeResolver;
use swlsp_parser_twig::query::{closed_tag, hash_arguments, hash_insertion};
use swlsp_php_types::Type;

pub struct PropCall {
    pub name: String,
    pub range: TextRange,
    pub header: SyntaxNode,
    pub arguments: Vec<PropArgument>,
    pub embedded: bool,
    hash: Option<SyntaxNode>,
}

pub struct PropArgument {
    pub name: String,
    pub range: TextRange,
    pub value_range: TextRange,
    value: Value,
    shorthand: bool,
}

enum Value {
    Expression(SyntaxNode),
    Variable(String),
    Literal(Type),
}

pub fn prop_calls(root: &SyntaxNode) -> impl Iterator<Item = PropCall> + '_ {
    twigquery::iterate_nodes(
        root,
        &[
            HTML_STARTING_TAG,
            TWIG_COMPONENT_STARTING_BLOCK,
            TWIG_FUNCTION_CALL,
        ],
    )
    .filter_map(PropCall::parse)
}

impl PropCall {
    fn parse(header: SyntaxNode) -> Option<Self> {
        let (name, range, hash, embedded) = match header.kind() {
            HTML_STARTING_TAG => {
                let tag = HtmlStartingTag::cast(header.clone())?;
                let (name, range) = html_component_name(&tag)?;
                let end = header.last_token()?.kind();
                if !matches!(end, TK_GREATER_THAN | TK_SLASH_GREATER_THAN) {
                    return None;
                }
                (name, range, None, end == TK_GREATER_THAN)
            }
            TWIG_FUNCTION_CALL => {
                let literal = component_name_literal(&header)?;
                let args = header.child_node_of_kind(TWIG_ARGUMENTS)?;
                args.child_token_of_kind(TK_CLOSE_PARENTHESIS)?;
                let props = twigquery::call_argument(&header, 1, "props");
                if twigquery::list_items(&args).count() != 1 + usize::from(props.is_some()) {
                    return None;
                }
                let hash = match props {
                    Some(value) => Some(value.child_node_of_kind(TWIG_LITERAL_HASH)?),
                    None => None,
                };
                (
                    normalize_component_name(&twigquery::string_value(&literal)?),
                    twig_string_value_range(&literal),
                    hash,
                    false,
                )
            }
            TWIG_COMPONENT_STARTING_BLOCK if closed_tag(&header) => {
                let (name, range) = block_component_name(&header);
                let hash = header.child_node_of_kind(TWIG_LITERAL_HASH);
                if hash.is_none() && header.child_token_of_kind(TK_WITH).is_some() {
                    return None;
                }
                (
                    name,
                    range,
                    hash,
                    header.child_token_of_kind(TK_ONLY).is_none(),
                )
            }
            _ => return None,
        };
        if name.is_empty() || header.descendants().any(|node| node.kind() == ERROR) {
            return None;
        }
        let arguments = if let Some(hash) = &hash {
            hash_arguments(hash)?
                .into_iter()
                .map(|arg| {
                    let value_range = arg
                        .value
                        .as_ref()
                        .map_or(arg.range, SyntaxNodeExt::range_trimmed_trivia);
                    let shorthand = arg.value.is_none();
                    let value = arg
                        .value
                        .map_or_else(|| Value::Variable(arg.name.clone()), Value::Expression);
                    PropArgument {
                        name: arg.name,
                        range: arg.range,
                        value_range,
                        value,
                        shorthand,
                    }
                })
                .collect()
        } else if header.kind() == HTML_STARTING_TAG {
            let mut names = HashSet::new();
            let mut arguments = Vec::new();
            for node in header.child_node_of_kind(HTML_ATTRIBUTE_LIST)?.children() {
                // A conditional or a spread can supply any of the missing inputs.
                let arg = PropArgument::attribute(HtmlAttribute::cast(node)?)?;
                if !names.insert(arg.name.clone()) {
                    return None;
                }
                arguments.push(arg);
            }
            arguments
        } else {
            Vec::new()
        };
        Some(Self {
            name,
            range,
            header,
            arguments,
            embedded,
            hash,
        })
    }

    pub fn html(&self) -> bool {
        self.header.kind() == HTML_STARTING_TAG
    }

    pub fn insertion(&self, source: &str, name: &str) -> Option<(TextSize, String)> {
        if let Some(hash) = &self.hash {
            return hash_insertion(hash, source, name);
        }
        if self.html() {
            return Some((self.range.end(), format!(" :{name}=\"{name}\"")));
        }
        let pair = format!("{{{name}: {name}}}");
        if self.header.kind() == TWIG_FUNCTION_CALL {
            let arg = twigquery::function_argument(&self.header, 0)?;
            let prefix = if arg.kind() == TWIG_NAMED_ARGUMENT {
                if arg.child_token_of_kind(TK_EQUAL).is_some() {
                    "props="
                } else {
                    "props: "
                }
            } else {
                ""
            };
            return Some((
                arg.range_trimmed_trivia().end(),
                format!(", {prefix}{pair}"),
            ));
        }
        let target = self
            .header
            .child_node_of_kind(TWIG_LITERAL_STRING)
            .or_else(|| self.header.child_node_of_kind(TWIG_LITERAL_NAME))?;
        Some((target.range_trimmed_trivia().end(), format!(" with {pair}")))
    }
}

impl PropArgument {
    fn attribute(attribute: HtmlAttribute) -> Option<Self> {
        let token = attribute.name()?;
        let dynamic = token.text().starts_with(':');
        let name = token.text().strip_prefix(':').unwrap_or(token.text());
        if name.is_empty() || name.starts_with("...") {
            return None;
        }
        let range = TextRange::new(
            token.text_range().end() - TextSize::of(name),
            token.text_range().end(),
        );
        let (value_range, value) = if let Some(string) = attribute.value() {
            let value = if dynamic {
                bound_value(&string)
            } else {
                attribute_value(&string)
            };
            (
                string.syntax().range_trimmed_trivia(),
                value.unwrap_or_else(|| Value::Literal(Type::unknown())),
            )
        } else {
            if dynamic || attribute.syntax().child_token_of_kind(TK_EQUAL).is_some() {
                // Symfony requires an explicit expression for :name.
                return None;
            }
            (range, Value::Literal(Type::true_type()))
        };
        Some(Self {
            name: name.to_owned(),
            range,
            value_range,
            value,
            shorthand: false,
        })
    }

    pub fn rename(&self, name: &str) -> String {
        if !self.shorthand {
            name.to_owned()
        } else {
            format!("{name}: {}", self.name)
        }
    }

    pub fn ty(
        &self,
        resolver: &dyn ExpressionTypeResolver,
        path: &str,
        root: &SyntaxNode,
        anchor: &SyntaxNode,
    ) -> Type {
        match &self.value {
            Value::Expression(expr) => {
                if let Some(literal) = expr.child_node_of_kind(TWIG_LITERAL_STRING)
                    && twigquery::string_is_static(&literal)
                    && let Some(text) = twigquery::string_value(&literal)
                {
                    return Type::literal_string(&text);
                }
                resolver.expression_type(path, root, Some(expr))
            }
            Value::Variable(name) => resolver.name_type_at(path, root, anchor, name),
            Value::Literal(ty) => ty.clone(),
        }
    }
}

/// Symfony keeps the type of a sole {{ expression }}. Concatenation with
/// surrounding text always produces a string.
fn attribute_value(value: &HtmlString) -> Option<Value> {
    if let Some((_, text)) = html_string_static_value(value) {
        return Some(Value::Literal(Type::literal_string(&text)));
    }
    let inner = value.syntax().child_node_of_kind(HTML_STRING_INNER)?;
    let var = inner.child_node_of_kind(TWIG_VAR)?;
    if var.text_range() != inner.text_range() {
        return Some(Value::Literal(Type::string()));
    }
    var.child_node_of_kind(TWIG_EXPRESSION)
        .map(Value::Expression)
}

/// A bound HTML attribute contains Twig tokens, not a parsed expression.
/// Only infer single tokens here. Compound expressions stay unknown.
fn bound_value(value: &HtmlString) -> Option<Value> {
    let inner = value.syntax().child_node_of_kind(HTML_STRING_INNER)?;
    let token = inner.first_token()?;
    if token != inner.last_token()? {
        return None;
    }
    Some(match token.kind() {
        TK_TRUE => Value::Literal(Type::true_type()),
        TK_FALSE => Value::Literal(Type::false_type()),
        TK_NULL => Value::Literal(Type::null()),
        TK_NUMBER if token.text().contains('.') => Value::Literal(Type::float()),
        TK_NUMBER => Value::Literal(Type::int()),
        TK_WORD => Value::Variable(token.text().to_owned()),
        _ => return None,
    })
}
