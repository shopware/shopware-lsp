//! Cursor positions in a direct include/embedding map. While typing, the
//! closing delimiter, value and even the enclosing tag can still be absent.

use swlsp_parser_twig::{query as twigquery, syntax::*};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange, TextSize};

use crate::IncludeParameterKind;
use crate::context::call_argument;
use crate::macros::direct_child;
use crate::template_variable::static_hash_key;

pub struct IncludeCompletion {
    pub literal: SyntaxNode,
    pub kind: IncludeParameterKind,
    pub hash: SyntaxNode,
    pub position: IncludePosition,
}

pub enum IncludePosition {
    Key {
        current: Option<(String, TextRange)>,
    },
    Value {
        name: String,
        range: TextRange,
    },
}

/// Only a direct variables argument supplies parameters. Highlight these
/// even for dynamic targets, which have no known completion candidates.
pub(crate) fn include_target(hash: &SyntaxNode) -> Option<(SyntaxNode, IncludeParameterKind)> {
    let expression = hash
        .parent()
        .filter(|expr| expr.kind() == TWIG_EXPRESSION)?;
    let parent = expression.parent()?;
    match parent.kind() {
        TWIG_INCLUDE_WITH => {
            let header = parent.parent()?;
            let kind = match header.kind() {
                TWIG_INCLUDE | SHOPWARE_TWIG_SW_INCLUDE => IncludeParameterKind::Tag,
                TWIG_EMBED_STARTING_BLOCK => IncludeParameterKind::Embed,
                _ => return None,
            };
            Some((direct_child(&header, TWIG_EXPRESSION)?, kind))
        }
        TWIG_ARGUMENTS | TWIG_NAMED_ARGUMENT => {
            let call = twigquery::function_call_at(&parent)?;
            if !twigquery::function_name(&call)?.eq_ignore_ascii_case("include")
                || call_argument(&call, 1, "variables")? != expression
            {
                return None;
            }
            Some((
                call_argument(&call, 0, "template")?,
                IncludeParameterKind::Function,
            ))
        }
        _ => None,
    }
}

pub fn include_completion_at(root: &SyntaxNode, offset: u32) -> Option<IncludeCompletion> {
    let cursor = TextSize::from(offset);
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
    let node = token.parent()?;
    let hash = twigquery::hash_at(&node)?;
    let (target, kind) = include_target(&hash)?;
    let literal = direct_child(&target, TWIG_LITERAL_STRING)?;
    if !twigquery::string_is_static(&literal) {
        return None;
    }
    let position = match (token.kind(), node.kind()) {
        (TK_OPEN_CURLY, TWIG_LITERAL_HASH) | (TK_COMMA, TWIG_LITERAL_HASH_ITEMS) => {
            IncludePosition::Key { current: None }
        }
        (TK_COLON, TWIG_LITERAL_HASH_PAIR) => {
            let (name, _) = static_hash_key(&direct_child(&node, TWIG_LITERAL_HASH_KEY)?)?;
            if direct_child(&node, TWIG_EXPRESSION).is_some() {
                return None;
            }
            IncludePosition::Value {
                name,
                range: TextRange::empty(cursor),
            }
        }
        (_, TWIG_LITERAL_NAME) => {
            let expr = node
                .parent()
                .filter(|expr| expr.kind() == TWIG_EXPRESSION)?;
            let pair = expr
                .parent()
                .filter(|pair| pair.kind() == TWIG_LITERAL_HASH_PAIR)?;
            let (name, _) = static_hash_key(&direct_child(&pair, TWIG_LITERAL_HASH_KEY)?)?;
            let range = node.range_trimmed_trivia();
            if !range.contains_inclusive(cursor) {
                return None;
            }
            IncludePosition::Value { name, range }
        }
        _ => {
            let key = node.ancestor_or_self_of_kind(TWIG_LITERAL_HASH_KEY)?;
            let current = static_hash_key(&key)?;
            if !current.1.contains_inclusive(cursor) {
                return None;
            }
            IncludePosition::Key {
                current: Some(current),
            }
        }
    };
    Some(IncludeCompletion {
        literal,
        kind,
        hash,
        position,
    })
}

impl IncludeCompletion {
    /// Direct siblings only. A key being edited remains a candidate unless
    /// another pair already supplies it.
    pub fn supplied_keys(&self) -> std::collections::HashSet<String> {
        let edited = match &self.position {
            IncludePosition::Key {
                current: Some((_, range)),
            } => Some(*range),
            _ => None,
        };
        let Some(items) = direct_child(&self.hash, TWIG_LITERAL_HASH_ITEMS) else {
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
}
