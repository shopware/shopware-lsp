//! Completion inside a literal hash, including arrays and nested hashes.
use std::collections::{BTreeMap, HashSet};

use swlsp_parser_twig::ast::{AstNode, TwigLiteralString};
use swlsp_parser_twig::{query, syntax::*};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, SyntaxToken, TextRange, TextSize};

use crate::literal_value::value_node;
use crate::macros::direct_child;
use crate::template_variable::static_hash_key;

pub(crate) fn completion_token(root: &SyntaxNode, cursor: TextSize) -> Option<SyntaxToken> {
    if !root.text_range().contains_inclusive(cursor) {
        return None;
    }
    // At EOF recovery leaves trailing whitespace outside the hash. Use
    // the token to the left of it, retaining the actual insertion point.
    let at = root.token_at_offset(cursor);
    // At the start of a word replace it in full, just as in its middle.
    let mut token = at
        .clone()
        .right_biased()
        .filter(|token| token.kind() == TK_WORD)
        .or_else(|| at.left_biased())?;
    while token.kind().is_trivia() {
        // An empty HASH_ITEMS node can make prev_token() stop at the
        // opening brace. A boundary lookup skips zero-width children.
        let start = token.text_range().start();
        if start == root.text_range().start() {
            return None;
        }
        token = root.token_at_offset(start).left_biased()?;
    }
    Some(token)
}

/// The literal, or the place to insert one, in a call's first argument.
pub(crate) fn argument_range(
    call: &SyntaxNode,
    parameter: &str,
    cursor: TextSize,
) -> Option<(TextRange, bool)> {
    let arguments = direct_child(call, TWIG_ARGUMENTS)?;
    if let Some(argument) = query::call_argument(call, 0, parameter) {
        let literal = value_node(&argument).filter(|node| node.kind() == TWIG_LITERAL_STRING)?;
        let range = direct_child(&literal, TWIG_LITERAL_STRING_INNER)?.text_range();
        return (range.contains_inclusive(cursor) && query::string_is_static(&literal))
            .then_some((range, true));
    }
    let open_end = arguments
        .child_token_of_kind(TK_OPEN_PARENTHESIS)?
        .text_range()
        .end();
    let close_start = arguments
        .child_token_of_kind(TK_CLOSE_PARENTHESIS)
        .map(|close| close.text_range().start());
    if cursor < open_end || close_start.is_some_and(|close| cursor > close) {
        return None;
    }
    let mut items = query::list_items(&arguments);
    match (items.next(), items.next()) {
        (None, _) => Some((TextRange::empty(cursor), false)),
        (Some(named), None)
            if named.kind() == TWIG_NAMED_ARGUMENT
                && named
                    .child_token_of_kind(TK_WORD)
                    .is_some_and(|token| token.text() == parameter)
                && direct_child(&named, TWIG_EXPRESSION).is_none()
                && named
                    .child_token_of_kinds(&[TK_COLON, TK_EQUAL])
                    .is_some_and(|sep| cursor >= sep.text_range().end()) =>
        {
            Some((TextRange::empty(cursor), false))
        }
        _ => None,
    }
}

pub(crate) fn supplied_keys(hash: &SyntaxNode, edited: Option<TextRange>) -> HashSet<String> {
    let Some(items) = direct_child(hash, TWIG_LITERAL_HASH_ITEMS) else {
        return Default::default();
    };
    items
        .children()
        .filter_map(|pair| direct_child(&pair, TWIG_LITERAL_HASH_KEY))
        .filter_map(|key| static_hash_key(&key))
        .filter(|(_, range)| Some(*range) != edited)
        .map(|(name, _)| name)
        .collect()
}

/// A direct key under the cursor, including an empty slot after '{' or ','.
/// The caller decides which expression or tag owns the map.
pub struct HashKeyCompletion {
    pub hash: SyntaxNode,
    pub range: TextRange,
    pub insert_value: bool,
}

impl HashKeyCompletion {
    pub fn known_properties(&self) -> Option<BTreeMap<String, crate::LiteralProperty>> {
        crate::literal_value::hash_properties(&self.hash, Some(self.range))
    }

    pub fn supplied_keys(&self) -> HashSet<String> {
        supplied_keys(&self.hash, Some(self.range))
    }
}

pub fn hash_key_completion_at(root: &SyntaxNode, offset: u32) -> Option<HashKeyCompletion> {
    let cursor = TextSize::from(offset);
    let token = completion_token(root, cursor)?;
    let node = token.parent()?;
    let hash = query::hash_at(&node)?;
    let (range, insert_value) = match (token.kind(), node.kind()) {
        (TK_OPEN_CURLY, TWIG_LITERAL_HASH) | (TK_COMMA, TWIG_LITERAL_HASH_ITEMS) => {
            (TextRange::empty(cursor), true)
        }
        _ => {
            let key = query::hash_key_at(&node)?;
            let (_, range) = static_hash_key(&key)?;
            if !range.contains_inclusive(cursor) {
                return None;
            }
            // Preserve quotes and any existing ':' expression.
            let insert_value = key.child_token_of_kind(TK_WORD).is_some()
                && key.parent()?.child_token_of_kind(TK_COLON).is_none();
            (range, insert_value)
        }
    };
    Some(HashKeyCompletion {
        hash,
        range,
        insert_value,
    })
}

/// A direct hash value, or a vacant list entry in that value. For a string
/// the edit stays inside the original delimiters.
pub struct HashValueCompletion {
    pub hash: SyntaxNode,
    pub name: String,
    pub range: TextRange,
    pub kind: HashValueKind,
    pub array_item: bool,
    pub key_range: TextRange,
}

impl HashValueCompletion {
    /// The outer expression and path down to the owning hash.
    pub fn hash_path(&self) -> Option<(SyntaxNode, Vec<LiteralStep>)> {
        literal_path(self.hash.clone(), Vec::new())
    }

    /// The edited value can still be missing after its colon.
    pub fn known_properties(&self) -> Option<BTreeMap<String, crate::LiteralProperty>> {
        let properties = crate::literal_value::hash_properties(&self.hash, Some(self.key_range))?;
        // An omitted unfinished value may have the same name as a sibling.
        if properties
            .get(&self.name)
            .is_some_and(|p| p.key_range != self.key_range)
        {
            return None;
        }
        Some(properties)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HashValueKind {
    Empty,
    Bare,
    Quoted { quote: char, closed: bool },
    ArrayElement,
}

pub fn hash_value_completion_at(root: &SyntaxNode, offset: u32) -> Option<HashValueCompletion> {
    hash_value_or_item_at(root, offset)
        .filter(|pos| !pos.array_item || pos.kind == HashValueKind::ArrayElement)
}

/// Like a direct hash value, also accepting a scalar in a direct array.
/// Keep nested calls, computed values and nested arrays opaque.
pub fn hash_value_or_item_at(root: &SyntaxNode, offset: u32) -> Option<HashValueCompletion> {
    let cursor = TextSize::from(offset);
    let token = completion_token(root, cursor)?;
    let node = token.parent()?;
    let empty = TextRange::empty(cursor);
    let mut array_item = false;
    let (pair, range, kind) = match (token.kind(), node.kind()) {
        (TK_COLON, TWIG_LITERAL_HASH_PAIR) if direct_child(&node, TWIG_EXPRESSION).is_none() => {
            (node, empty, HashValueKind::Empty)
        }
        (TK_OPEN_SQUARE, TWIG_LITERAL_ARRAY) | (TK_COMMA, TWIG_LITERAL_ARRAY_INNER) => {
            let array = node.ancestor_or_self_of_kind(TWIG_LITERAL_ARRAY)?;
            let inner = direct_child(&array, TWIG_LITERAL_ARRAY_INNER)?;
            if query::list_items(&inner)
                .last()
                .is_some_and(|item| item.text_range().end() > cursor)
            {
                return None;
            }
            array_item = true;
            (value_pair(&array)?, empty, HashValueKind::ArrayElement)
        }
        (_, TWIG_LITERAL_NAME | TWIG_LITERAL_BOOLEAN | TWIG_LITERAL_NUMBER | TWIG_LITERAL_NULL) => {
            (
                scalar_pair(&node, &mut array_item)?,
                node.range_trimmed_trivia(),
                HashValueKind::Bare,
            )
        }
        _ => {
            let literal = query::literal_string_at(&node)?;
            if !query::string_is_static(&literal) {
                return None;
            }
            let string = TwigLiteralString::cast(literal.clone())?;
            let opening = string.opening_quote()?;
            let closed = string
                .closing_quote()
                .is_some_and(|token| token.kind() == opening.kind());
            let quote = match opening.kind() {
                TK_SINGLE_QUOTES => '\'',
                TK_DOUBLE_QUOTES => '"',
                _ => return None,
            };
            let mut range = direct_child(&literal, TWIG_LITERAL_STRING_INNER)?.text_range();
            // An unmatched quote can swallow the rest of the script. Never
            // replace anything past the cursor when closing that string.
            if !closed && range.contains_inclusive(cursor) {
                range = TextRange::new(range.start(), cursor);
            }
            (
                scalar_pair(&literal, &mut array_item)?,
                range,
                HashValueKind::Quoted { quote, closed },
            )
        }
    };
    if !range.contains_inclusive(cursor) {
        return None;
    }
    let key = direct_child(&pair, TWIG_LITERAL_HASH_KEY)?;
    let (name, key_range) = static_hash_key(&key)?;
    Some(HashValueCompletion {
        key_range,
        array_item,
        hash: query::hash_at(&pair)?,
        name,
        range,
        kind,
    })
}

fn scalar_pair(value: &SyntaxNode, array_item: &mut bool) -> Option<SyntaxNode> {
    if let Some(pair) = value_pair(value) {
        return Some(pair);
    }
    let inner = value
        .parent()
        .filter(|node| node.kind() == TWIG_EXPRESSION)?
        .parent()
        .filter(|node| node.kind() == TWIG_LITERAL_ARRAY_INNER)?;
    *array_item = true;
    value_pair(&inner.parent()?)
}

fn value_pair(value: &SyntaxNode) -> Option<SyntaxNode> {
    let expression = value
        .parent()
        .filter(|parent| parent.kind() == TWIG_EXPRESSION)?;
    expression
        .parent()
        .filter(|parent| parent.kind() == TWIG_LITERAL_HASH_PAIR)
}

#[derive(Clone, PartialEq, Eq)]
pub enum LiteralStep {
    Key(String),
    Element,
}

pub struct LiteralCompletion {
    /// The outer expression, for resolving a call argument or assignment.
    pub expression: SyntaxNode,
    /// Steps from the outer literal to the value or hash being edited.
    pub path: Vec<LiteralStep>,
    /// Present when completing a key, absent when completing a value.
    pub key_hash: Option<SyntaxNode>,
    pub range: TextRange,
    pub quoted: bool,
}

impl LiteralCompletion {
    pub fn supplied_keys(&self) -> HashSet<String> {
        self.key_hash
            .as_ref()
            .map(|hash| supplied_keys(hash, Some(self.range)))
            .unwrap_or_default()
    }
}

/// Follow only direct values. Stop at calls, interpolations, concatenations
/// and any other expression that could change what the literal means.
pub fn literal_completion_at(root: &SyntaxNode, offset: u32) -> Option<LiteralCompletion> {
    let cursor = TextSize::from(offset);
    let token = completion_token(root, cursor)?;
    let node = token.parent()?;
    let hash = query::hash_at(&node)?;
    let mut path = Vec::new();
    let empty = TextRange::empty(cursor);
    let (container, key_hash, range, quoted) = match (token.kind(), node.kind()) {
        (TK_OPEN_CURLY, TWIG_LITERAL_HASH) | (TK_COMMA, TWIG_LITERAL_HASH_ITEMS) => {
            (hash.clone(), Some(hash), empty, false)
        }
        (TK_OPEN_SQUARE, TWIG_LITERAL_ARRAY) | (TK_COMMA, TWIG_LITERAL_ARRAY_INNER) => {
            path.push(LiteralStep::Element);
            (
                node.ancestor_or_self_of_kind(TWIG_LITERAL_ARRAY)?,
                None,
                empty,
                false,
            )
        }
        (TK_COLON, TWIG_LITERAL_HASH_PAIR) if direct_child(&node, TWIG_EXPRESSION).is_none() => {
            path.push(pair_step(&node)?);
            (hash, None, empty, false)
        }
        (_, TWIG_LITERAL_HASH_KEY) => {
            return key_position(&node).filter(|item| item.range.contains_inclusive(cursor));
        }
        _ => {
            return string_position(&query::literal_string_at(&node)?)
                .filter(|item| item.range.contains_inclusive(cursor));
        }
    };
    position(container, path, key_hash, range, quoted)
}

/// Complete static keys and string values belonging to this hash expression.
/// A nested call owns its arguments, even when it appears inside another hash.
pub fn literal_hash_entries(
    expression: &SyntaxNode,
) -> impl Iterator<Item = LiteralCompletion> + '_ {
    query::iterate_nodes(expression, &[TWIG_LITERAL_HASH_KEY, TWIG_LITERAL_STRING])
        .filter_map(|node| {
            if node.kind() == TWIG_LITERAL_HASH_KEY {
                // Quoted keys are visited as strings. A shorthand key also
                // supplies its variable's value and cannot be safely renamed.
                node.child_token_of_kind(TK_WORD)?;
                direct_child(&node.parent()?, TWIG_EXPRESSION)?;
                return key_position(&node);
            }
            let literal = TwigLiteralString::cast(node.clone())?;
            if literal.closing_quote()?.kind() != literal.opening_quote()?.kind() {
                return None;
            }
            if let Some(key) = node.parent().filter(|p| p.kind() == TWIG_LITERAL_HASH_KEY) {
                direct_child(&key.parent()?, TWIG_EXPRESSION)?;
            }
            string_position(&node)
        })
        .filter(|item| item.expression == *expression && !item.range.is_empty())
}

fn key_position(key: &SyntaxNode) -> Option<LiteralCompletion> {
    let (_, range) = static_hash_key(key)?;
    let hash = query::hash_at(key)?;
    position(hash.clone(), Vec::new(), Some(hash), range, false)
}

fn string_position(literal: &SyntaxNode) -> Option<LiteralCompletion> {
    if !query::string_is_static(literal) {
        return None;
    }
    let range = direct_child(literal, TWIG_LITERAL_STRING_INNER)?.text_range();
    match literal.parent()?.kind() {
        TWIG_LITERAL_HASH_KEY => {
            let hash = query::hash_at(literal)?;
            position(hash.clone(), Vec::new(), Some(hash), range, true)
        }
        TWIG_EXPRESSION => position(literal.clone(), Vec::new(), None, range, true),
        _ => None,
    }
}

fn position(
    container: SyntaxNode,
    path: Vec<LiteralStep>,
    key_hash: Option<SyntaxNode>,
    range: TextRange,
    quoted: bool,
) -> Option<LiteralCompletion> {
    let (expression, path) = literal_path(container, path)?;
    Some(LiteralCompletion {
        expression,
        path,
        key_hash,
        range,
        quoted,
    })
}

fn literal_path(
    mut container: SyntaxNode,
    mut path: Vec<LiteralStep>,
) -> Option<(SyntaxNode, Vec<LiteralStep>)> {
    let mut is_hash = container.kind() == TWIG_LITERAL_HASH;
    let expression = loop {
        let expression = container.parent().filter(|p| p.kind() == TWIG_EXPRESSION)?;
        let parent = expression.parent()?;
        match parent.kind() {
            TWIG_LITERAL_HASH_PAIR => {
                path.push(pair_step(&parent)?);
                container = query::hash_at(&parent)?;
                is_hash = true;
            }
            TWIG_LITERAL_ARRAY_INNER => {
                path.push(LiteralStep::Element);
                container = parent.parent()?;
                is_hash = false;
            }
            TWIG_PARENTHESES_EXPRESSION => {
                parent.child_token_of_kind(TK_CLOSE_PARENTHESIS)?;
                container = parent;
            }
            TWIG_ASSIGNMENT | TWIG_ARGUMENTS | TWIG_NAMED_ARGUMENT if is_hash => {
                break expression;
            }
            _ => return None,
        }
    };
    path.reverse();
    Some((expression, path))
}

/// Only hashes reached through direct key values and array elements.
/// Skip arguments of nested calls and expressions that transform a hash.
pub fn nested_literal_hashes(
    expression: &SyntaxNode,
) -> impl Iterator<Item = (Vec<LiteralStep>, SyntaxNode)> + '_ {
    query::iterate_nodes(expression, &[TWIG_LITERAL_HASH]).filter_map(|hash| {
        let (owner, path) = literal_path(hash.clone(), Vec::new())?;
        (owner == *expression && !path.is_empty()).then_some((path, hash))
    })
}

fn pair_step(pair: &SyntaxNode) -> Option<LiteralStep> {
    let key = direct_child(pair, TWIG_LITERAL_HASH_KEY)?;
    Some(LiteralStep::Key(static_hash_key(&key)?.0))
}
