//! Closed hash properties and values that are directly visible in the Twig CST.
use std::collections::BTreeMap;

use swlsp_parser_twig::ast::{AstNode, TwigLiteralString};
use swlsp_parser_twig::{query, syntax::*};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange};

use crate::macros::direct_child;
use crate::template_variable::static_hash_key;

pub enum LiteralValue {
    Null,
    Boolean,
    Number,
    String(String),
    Array { empty: bool },
    Hash { empty: bool },
}

pub struct LiteralProperty {
    pub key_range: TextRange,
    pub(crate) value: Option<SyntaxNode>,
}

impl LiteralProperty {
    /// Renaming a shorthand key would also change the variable it reads.
    pub fn is_shorthand(&self) -> bool {
        self.value.is_none()
    }

    pub fn string(&self) -> Option<(String, TextRange)> {
        literal_string(&value_node(self.value.as_ref()?)?)
    }

    /// A complete literal, including its quotes or delimiters. Keep all
    /// computed values opaque, even if they contain an embedded literal.
    pub fn literal(&self) -> Option<(LiteralValue, TextRange)> {
        let node = value_node(self.value.as_ref()?)?;
        let kind = match node.kind() {
            TWIG_LITERAL_NULL => LiteralValue::Null,
            TWIG_LITERAL_BOOLEAN => LiteralValue::Boolean,
            TWIG_LITERAL_NUMBER => LiteralValue::Number,
            TWIG_UNARY_EXPRESSION => {
                node.child_token_of_kinds(&[TK_MINUS, TK_PLUS])?;
                let operand = value_node(&direct_child(&node, TWIG_EXPRESSION)?)?;
                if operand.kind() != TWIG_LITERAL_NUMBER {
                    return None;
                }
                LiteralValue::Number
            }
            TWIG_LITERAL_STRING => LiteralValue::String(literal_string(&node)?.0),
            TWIG_LITERAL_ARRAY => LiteralValue::Array {
                empty: collection_empty(&node)?,
            },
            TWIG_LITERAL_HASH => LiteralValue::Hash {
                empty: collection_empty(&node)?,
            },
            _ => return None,
        };
        Some((kind, node.range_trimmed_trivia()))
    }

    pub fn hash(&self) -> Option<SyntaxNode> {
        value_node(self.value.as_ref()?).filter(|node| node.kind() == TWIG_LITERAL_HASH)
    }

    /// Locate a non-scalar member of a collection without evaluating its
    /// other elements or following calls, filters or variable references.
    pub fn nested_collection_range(&self) -> Option<TextRange> {
        let node = value_node(self.value.as_ref()?)?;
        if node.kind() == TWIG_LITERAL_HASH {
            // A later key can overwrite a nested value. Only inspect
            // unambiguous keys, in source order.
            return literal_properties(&node)?
                .into_values()
                .filter_map(|property| collection_range(&property.value?))
                .min_by_key(|range| range.start());
        }
        let items = collection_items(&node)?;
        query::list_items(&items)
            .filter(|item| item.kind() == TWIG_EXPRESSION)
            .find_map(|item| collection_range(&item))
    }
}

pub(crate) fn value_node(expression: &SyntaxNode) -> Option<SyntaxNode> {
    let mut expression = expression.clone();
    loop {
        let mut children = query::list_items(&expression);
        let node = children.next()?;
        if children.next().is_some() {
            return None;
        }
        if node.kind() != TWIG_PARENTHESES_EXPRESSION {
            return Some(node);
        }
        node.child_token_of_kind(TK_CLOSE_PARENTHESIS)?;
        expression = direct_child(&node, TWIG_EXPRESSION)?;
    }
}

fn collection_range(expression: &SyntaxNode) -> Option<TextRange> {
    let child = value_node(expression)?;
    collection_items(&child)?;
    Some(child.range_trimmed_trivia())
}

fn collection_items(node: &SyntaxNode) -> Option<SyntaxNode> {
    let (close, items) = match node.kind() {
        TWIG_LITERAL_ARRAY => (TK_CLOSE_SQUARE, TWIG_LITERAL_ARRAY_INNER),
        TWIG_LITERAL_HASH => (TK_CLOSE_CURLY, TWIG_LITERAL_HASH_ITEMS),
        _ => return None,
    };
    node.child_token_of_kind(close)?;
    direct_child(node, items)
}

fn collection_empty(node: &SyntaxNode) -> Option<bool> {
    Some(query::list_items(&collection_items(node)?).next().is_none())
}

pub(crate) fn literal_string(literal: &SyntaxNode) -> Option<(String, TextRange)> {
    let string = TwigLiteralString::cast(literal.clone())?;
    if string.closing_quote()?.kind() != string.opening_quote()?.kind()
        || !query::string_is_static(literal)
    {
        return None;
    }
    let inner = string.inner()?;
    Some((inner.syntax().text_string(), inner.syntax().text_range()))
}

/// Property presence is knowable only for closed hashes with unambiguous
/// keys. A shorthand key supplies its variable as a dynamic value.
pub fn literal_properties(hash: &SyntaxNode) -> Option<BTreeMap<String, LiteralProperty>> {
    hash.child_token_of_kind(TK_CLOSE_CURLY)?;
    let items = direct_child(hash, TWIG_LITERAL_HASH_ITEMS)?;
    let mut properties = BTreeMap::new();
    for pair in query::list_items(&items) {
        let key = direct_child(&pair, TWIG_LITERAL_HASH_KEY)?;
        let (name, key_range) = static_hash_key(&key)?;
        let value = direct_child(&pair, TWIG_EXPRESSION);
        if value.is_none()
            && (pair.child_token_of_kind(TK_COLON).is_some()
                || key.child_token_of_kind(TK_WORD).is_none())
        {
            return None;
        }
        if properties
            .insert(name, LiteralProperty { key_range, value })
            .is_some()
        {
            return None;
        }
    }
    Some(properties)
}
