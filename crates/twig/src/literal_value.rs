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
    Number { integer: bool },
    String(String),
    Array { empty: bool },
    Hash { empty: bool },
}

impl LiteralValue {
    pub fn description(&self) -> &'static str {
        match self {
            LiteralValue::Null => "null",
            LiteralValue::Boolean => "a boolean",
            LiteralValue::Number { integer: true } => "a number",
            LiteralValue::Number { integer: false } => "a floating-point number",
            LiteralValue::String(text) if text.is_empty() => "an empty string",
            LiteralValue::String(_) => "a string",
            LiteralValue::Array { empty: true } => "an empty array",
            LiteralValue::Array { .. } => "an array",
            LiteralValue::Hash { empty: true } => "an empty hash",
            LiteralValue::Hash { .. } => "a hash",
        }
    }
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
        let kind = literal_kind(&node)?;
        Some((kind, node.range_trimmed_trivia()))
    }

    pub fn hash(&self) -> Option<SyntaxNode> {
        value_node(self.value.as_ref()?).filter(|node| node.kind() == TWIG_LITERAL_HASH)
    }

    /// Visit direct literal members only. Opaque expressions do not hide
    /// known siblings. Keyed collections must have unique, static keys.
    pub fn visit_literal_items(
        &self,
        mut cancelled: impl FnMut() -> bool,
        mut visit: impl FnMut(LiteralValue, TextRange),
    ) {
        let Some(node) = self.value.as_ref().and_then(value_node) else {
            return;
        };
        if node.kind() == TWIG_LITERAL_HASH {
            if let Some(properties) = literal_properties(&node) {
                for property in properties.into_values().take_while(|_| !cancelled()) {
                    if let Some((kind, range)) = property.literal() {
                        visit(kind, range);
                    }
                }
            }
        } else if let Some(items) = collection_items(&node) {
            for expression in query::list_items(&items)
                .take_while(|_| !cancelled())
                .filter(|item| item.kind() == TWIG_EXPRESSION)
            {
                if let Some(item) = value_node(&expression)
                    && let Some(kind) = literal_kind(&item)
                {
                    visit(kind, item.range_trimmed_trivia());
                }
            }
        }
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

/// Reuse the bindings already gathered for the current document. A value
/// can be known even when changing its declaration would affect other uses.
#[derive(Default)]
pub struct LiteralResolver(pub(crate) crate::inference::SetIndex);

pub struct ResolvedLiteral {
    pub value: LiteralValue,
    /// The literal itself or the variable reference at this use.
    pub range: TextRange,
    node: SyntaxNode,
}

impl ResolvedLiteral {
    pub fn source_range(&self) -> TextRange {
        self.node.range_trimmed_trivia()
    }
}

impl LiteralResolver {
    pub fn resolve(&self, property: &LiteralProperty) -> Option<ResolvedLiteral> {
        self.expression(property.value.as_ref()?)
    }

    fn expression(&self, expression: &SyntaxNode) -> Option<ResolvedLiteral> {
        let (origin, node) = assigned_value(&self.0, expression.clone())?;
        let value = literal_kind(&node)?;
        let range = if origin == *expression {
            node.range_trimmed_trivia()
        } else {
            expression.range_trimmed_trivia()
        };
        Some(ResolvedLiteral { value, range, node })
    }

    /// Inspect direct entries only. Keyed collections must have unique keys,
    /// since a later value can overwrite an earlier one. For a shared
    /// collection keep the diagnostic at the reference to the collection.
    pub fn first_matching_item(
        &self,
        literal: &ResolvedLiteral,
        matches: impl Fn(&LiteralValue) -> bool,
        cancelled: impl Fn() -> bool,
    ) -> Option<ResolvedLiteral> {
        let find = |expression: SyntaxNode| {
            let item = self.expression(&expression)?;
            matches(&item.value).then_some(item)
        };
        let mut item = if literal.node.kind() == TWIG_LITERAL_HASH {
            literal_properties(&literal.node)?
                .into_values()
                .take_while(|_| !cancelled())
                .filter_map(|property| find(property.value?))
                .min_by_key(|item| item.range.start())?
        } else {
            let items = collection_items(&literal.node)?;
            query::list_items(&items)
                .take_while(|_| !cancelled())
                .filter(|item| item.kind() == TWIG_EXPRESSION)
                .find_map(find)?
        };
        if literal.range != literal.source_range() {
            item.range = literal.range;
        }
        Some(item)
    }
}

pub(crate) fn literal_kind(node: &SyntaxNode) -> Option<LiteralValue> {
    Some(match node.kind() {
        TWIG_LITERAL_NULL => LiteralValue::Null,
        TWIG_LITERAL_BOOLEAN => LiteralValue::Boolean,
        TWIG_LITERAL_NUMBER => literal_number(node)?,
        TWIG_UNARY_EXPRESSION => {
            node.child_token_of_kinds(&[TK_MINUS, TK_PLUS])?;
            let operand = value_node(&direct_child(node, TWIG_EXPRESSION)?)?;
            if operand.kind() != TWIG_LITERAL_NUMBER {
                return None;
            }
            literal_number(&operand)?
        }
        TWIG_LITERAL_STRING => LiteralValue::String(literal_string(node)?.0),
        TWIG_LITERAL_ARRAY => LiteralValue::Array {
            empty: collection_empty(node)?,
        },
        TWIG_LITERAL_HASH => LiteralValue::Hash {
            empty: collection_empty(node)?,
        },
        _ => return None,
    })
}

// Twig converts the unsigned numeric token in PHP before applying any
// unary sign. Fractions, exponents and integers outside i64 become floats.
fn literal_number(node: &SyntaxNode) -> Option<LiteralValue> {
    let token = node.child_token_of_kind(TK_NUMBER)?;
    Some(LiteralValue::Number {
        integer: token.text().parse::<i64>().is_ok(),
    })
}

/// Follow a single unconditional binding at each step. Retain the outer
/// expression for helpers that track paths relative to the original literal.
pub(crate) fn assigned_value(
    sets: &crate::inference::SetIndex,
    mut expression: SyntaxNode,
) -> Option<(SyntaxNode, SyntaxNode)> {
    for _ in 0..8 {
        let inner = value_node(&expression)?;
        if inner.kind() != TWIG_LITERAL_NAME {
            return Some((expression, inner));
        }
        expression = crate::locals::unique_assignment(sets, &inner)?;
    }
    None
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

pub(crate) fn collection_empty(node: &SyntaxNode) -> Option<bool> {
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
    hash_properties(hash, None)
}

/// Allow an unfinished key at the completion position. Keep existing
/// entries, including their values, so editing an ID still denotes an update.
pub(crate) fn hash_properties(
    hash: &SyntaxNode,
    edited: Option<TextRange>,
) -> Option<BTreeMap<String, LiteralProperty>> {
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
            if Some(key_range) == edited {
                continue;
            }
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
