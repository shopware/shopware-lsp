//! Lossless syntax tree on top of rowan's green/red trees.
//!
//! Green nodes are immutable, `Send + Sync`, and deduplicate identical tokens
//! (whitespace, punctuation, keywords) within one parse. Red nodes
//! ([`SyntaxNode`]) add parent pointers and absolute offsets on demand and are
//! cheap, thread-local views.

use std::sync::Arc;

use rowan::{GreenNode, NodeOrToken};

use crate::Kind;

pub use rowan::{TextRange, TextSize};

/// The single rowan language shared by every grammar. Kinds are globally
/// unique, so trees of different languages can coexist without separate
/// `Language` types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Lang {}

impl rowan::Language for Lang {
    type Kind = Kind;

    #[inline]
    fn kind_from_raw(raw: rowan::SyntaxKind) -> Kind {
        Kind(raw.0)
    }

    #[inline]
    fn kind_to_raw(kind: Kind) -> rowan::SyntaxKind {
        rowan::SyntaxKind(kind.0)
    }
}

pub type SyntaxNode = rowan::SyntaxNode<Lang>;
pub type SyntaxToken = rowan::SyntaxToken<Lang>;
pub type SyntaxElement = rowan::SyntaxElement<Lang>;

/// A parsed source snapshot: the exact source text plus its green tree.
#[derive(Clone)]
pub struct Tree {
    source: Arc<str>,
    green: GreenNode,
}

impl std::fmt::Debug for Tree {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&crate::debug_tree(&self.root()))
    }
}

impl Tree {
    pub fn new(source: Arc<str>, green: GreenNode) -> Self {
        Self { source, green }
    }

    #[inline]
    pub fn source(&self) -> &str {
        &self.source
    }

    #[inline]
    pub fn source_arc(&self) -> &Arc<str> {
        &self.source
    }

    #[inline]
    pub fn green(&self) -> &GreenNode {
        &self.green
    }

    /// A fresh red root for traversal.
    #[inline]
    pub fn root(&self) -> SyntaxNode {
        SyntaxNode::new_root(self.green.clone())
    }

    /// The exact source slice covered by `range`.
    #[inline]
    pub fn text(&self, range: TextRange) -> &str {
        &self.source[range]
    }

    /// The exact source slice covered by a node of this tree.
    #[inline]
    pub fn node_text(&self, node: &SyntaxNode) -> &str {
        self.text(node.text_range())
    }
}

/// Convenience queries over syntax nodes.
pub trait SyntaxNodeExt {
    /// First direct child element of the given kind.
    fn child_of_kind(&self, kind: Kind) -> Option<SyntaxElement>;
    /// First direct child node of the given kind.
    fn child_node_of_kind(&self, kind: Kind) -> Option<SyntaxNode>;
    /// First direct child token of the given kind.
    fn child_token_of_kind(&self, kind: Kind) -> Option<SyntaxToken>;
    /// Nearest strict ancestor of the given kind.
    fn ancestor_of_kind(&self, kind: Kind) -> Option<SyntaxNode>;
    /// This node if it has the given kind, otherwise its nearest ancestor of
    /// that kind.
    fn ancestor_or_self_of_kind(&self, kind: Kind) -> Option<SyntaxNode>;
    /// First direct child token whose kind is in `kinds`.
    fn child_token_of_kinds(&self, kinds: &[Kind]) -> Option<SyntaxToken>;
    /// All nodes in the subtree (preorder, including `self`) whose kind is in
    /// `kinds`.
    fn descendants_of_kinds(&self, kinds: &[Kind]) -> Vec<SyntaxNode>;
    /// The node range with leading trivia tokens removed.
    fn range_trimmed_trivia(&self) -> TextRange;
    /// Token at `offset`, preferring the right token on a boundary. `None`
    /// when `offset` lies outside `[start, end)`.
    fn token_at(&self, offset: TextSize) -> Option<SyntaxToken>;
    /// Smallest element whose range fully contains `range` (right-biased for
    /// empty ranges on boundaries; zero-width children are skipped).
    fn descendant_for_range(&self, range: TextRange) -> Option<SyntaxElement>;
    /// Smallest node containing `offset`.
    fn node_at(&self, offset: TextSize) -> Option<SyntaxNode>;
    /// The node's source text as an owned string. Reads the green tree
    /// directly, which is several times faster than `text().to_string()`:
    /// that walks red nodes and allocates one per visited element.
    fn text_string(&self) -> String;
}

impl SyntaxNodeExt for SyntaxNode {
    fn child_of_kind(&self, kind: Kind) -> Option<SyntaxElement> {
        self.children_with_tokens()
            .find(|child| child.kind() == kind)
    }

    fn child_node_of_kind(&self, kind: Kind) -> Option<SyntaxNode> {
        self.children().find(|child| child.kind() == kind)
    }

    fn child_token_of_kind(&self, kind: Kind) -> Option<SyntaxToken> {
        self.children_with_tokens()
            .filter_map(NodeOrToken::into_token)
            .find(|child| child.kind() == kind)
    }

    fn ancestor_of_kind(&self, kind: Kind) -> Option<SyntaxNode> {
        self.ancestors().skip(1).find(|node| node.kind() == kind)
    }

    fn ancestor_or_self_of_kind(&self, kind: Kind) -> Option<SyntaxNode> {
        self.ancestors().find(|node| node.kind() == kind)
    }

    fn child_token_of_kinds(&self, kinds: &[Kind]) -> Option<SyntaxToken> {
        self.children_with_tokens()
            .filter_map(NodeOrToken::into_token)
            .find(|child| kinds.contains(&child.kind()))
    }

    fn descendants_of_kinds(&self, kinds: &[Kind]) -> Vec<SyntaxNode> {
        self.descendants()
            .filter(|node| kinds.contains(&node.kind()))
            .collect()
    }

    fn range_trimmed_trivia(&self) -> TextRange {
        let range = self.text_range();
        let trivia = crate::kind::trivia_table();
        let mut start = range.start();
        let mut offset = start;
        let green = self.green();
        let mut root_children = green.children();
        while let Some(child) = root_children.next() {
            match child {
                NodeOrToken::Token(token) => {
                    if !trivia
                        .get(token.kind().0 as usize)
                        .copied()
                        .unwrap_or(false)
                    {
                        return TextRange::new(start, range.end());
                    }
                    offset += token.text_len();
                    if offset < range.end() {
                        start = offset;
                    }
                }
                NodeOrToken::Node(node) => {
                    if node.text_len() == TextSize::from(0) {
                        continue;
                    }
                    let trimmed = trim_leading_trivia_nested(
                        node.children(),
                        root_children,
                        start,
                        offset,
                        range.end(),
                        trivia,
                    );
                    return TextRange::new(trimmed, range.end());
                }
            }
        }
        TextRange::new(start, range.end())
    }

    fn token_at(&self, offset: TextSize) -> Option<SyntaxToken> {
        let range = self.text_range();
        if offset < range.start() || offset >= range.end() {
            return None;
        }
        let mut current = self.clone();
        loop {
            let child = current.children_with_tokens().find(|child| {
                let r = child.text_range();
                offset >= r.start() && offset < r.end()
            })?;
            match child {
                NodeOrToken::Token(token) => return Some(token),
                NodeOrToken::Node(node) => current = node,
            }
        }
    }

    fn descendant_for_range(&self, range: TextRange) -> Option<SyntaxElement> {
        let node_range = self.text_range();
        if range.start() < node_range.start() || range.end() > node_range.end() {
            return None;
        }
        let mut result = NodeOrToken::Node(self.clone());
        let mut current = self.clone();
        'descend: loop {
            for child in current.children_with_tokens() {
                let r = child.text_range();
                if r.start() <= range.start() && range.start() < r.end() && range.end() <= r.end() {
                    match child {
                        NodeOrToken::Node(node) => {
                            result = NodeOrToken::Node(node.clone());
                            current = node;
                            continue 'descend;
                        }
                        token => return Some(token),
                    }
                }
            }
            return Some(result);
        }
    }

    fn text_string(&self) -> String {
        let green = self.green();
        let mut text = String::with_capacity(u32::from(green.text_len()) as usize);
        // An explicit stack: expression chains nest thousands of levels deep.
        let mut pending = vec![green.children()];
        while let Some(children) = pending.last_mut() {
            match children.next() {
                Some(NodeOrToken::Node(node)) => pending.push(node.children()),
                Some(NodeOrToken::Token(token)) => text.push_str(token.text()),
                None => {
                    pending.pop();
                }
            }
        }
        text
    }

    fn node_at(&self, offset: TextSize) -> Option<SyntaxNode> {
        match self.descendant_for_range(TextRange::empty(offset))? {
            NodeOrToken::Node(node) => Some(node),
            NodeOrToken::Token(token) => token.parent(),
        }
    }
}

/// Convenience queries on tokens.
pub trait SyntaxTokenExt {
    fn ancestor_of_kind(&self, kind: Kind) -> Option<SyntaxNode>;
}

impl SyntaxTokenExt for SyntaxToken {
    fn ancestor_of_kind(&self, kind: Kind) -> Option<SyntaxNode> {
        self.parent_ancestors().find(|node| node.kind() == kind)
    }
}

fn trim_leading_trivia_nested<'a>(
    mut current: rowan::Children<'a>,
    parent: rowan::Children<'a>,
    mut start: TextSize,
    mut offset: TextSize,
    end: TextSize,
    trivia: &[bool],
) -> TextSize {
    let mut stack: [Option<rowan::Children<'a>>; 16] = [const { None }; 16];
    stack[0] = Some(parent);
    let mut depth = 1usize;
    let mut overflow: Vec<rowan::Children<'a>> = Vec::new();
    loop {
        match current.next() {
            Some(NodeOrToken::Token(token)) => {
                if !trivia
                    .get(token.kind().0 as usize)
                    .copied()
                    .unwrap_or(false)
                {
                    return start;
                }
                offset += token.text_len();
                if offset < end {
                    start = offset;
                }
            }
            Some(NodeOrToken::Node(node)) => {
                if node.text_len() == TextSize::from(0) {
                    continue;
                }
                let next = node.children();
                if depth < stack.len() {
                    stack[depth] = Some(current);
                    depth += 1;
                } else {
                    overflow.push(current);
                }
                current = next;
            }
            None => {
                if let Some(parent) = overflow.pop() {
                    current = parent;
                } else if depth > 0 {
                    depth -= 1;
                    current = stack[depth].take().expect("stack slot occupied");
                } else {
                    return start;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use rowan::{GreenNodeBuilder, SyntaxKind, WalkEvent};

    use super::*;
    use crate::parse::tests::{CALL, ROOT, SPACE, WORD};

    fn reference_trimmed(node: &SyntaxNode) -> TextRange {
        let range = node.text_range();
        let mut start = range.start();
        for event in node.preorder_with_tokens() {
            let WalkEvent::Enter(NodeOrToken::Token(token)) = event else {
                continue;
            };
            if !token.kind().is_trivia() {
                break;
            }
            let end = token.text_range().end();
            if end < range.end() {
                start = end;
            }
        }
        TextRange::new(start, range.end())
    }

    fn check_all_nodes(green: GreenNode) {
        let root = SyntaxNode::new_root(green);
        for node in root.descendants() {
            assert_eq!(node.range_trimmed_trivia(), reference_trimmed(&node));
        }
    }

    #[test]
    fn range_trimmed_trivia_matches_preorder_across_shapes() {
        let mut builder = GreenNodeBuilder::new();
        builder.start_node(SyntaxKind(ROOT.0));
        // Empty node before trivia
        builder.start_node(SyntaxKind(CALL.0));
        builder.finish_node();
        builder.token(SyntaxKind(SPACE.0), "  ");
        // Trivia-only child node
        builder.start_node(SyntaxKind(CALL.0));
        builder.token(SyntaxKind(SPACE.0), " ");
        builder.token(SyntaxKind(SPACE.0), "\n");
        builder.finish_node();
        // Deeply nested left spine (> 16 levels) ending in trivia + word
        for _ in 0..24 {
            builder.start_node(SyntaxKind(CALL.0));
        }
        builder.token(SyntaxKind(SPACE.0), "\t");
        builder.token(SyntaxKind(WORD.0), "foo");
        for _ in 0..24 {
            builder.finish_node();
        }
        builder.finish_node();
        check_all_nodes(builder.finish());
    }

    #[test]
    fn range_trimmed_trivia_handles_all_trivia_and_empty_nodes() {
        let mut builder = GreenNodeBuilder::new();
        builder.start_node(SyntaxKind(ROOT.0));
        builder.token(SyntaxKind(SPACE.0), "  ");
        builder.token(SyntaxKind(SPACE.0), "\n");
        builder.finish_node();
        check_all_nodes(builder.finish());

        let mut empty = GreenNodeBuilder::new();
        empty.start_node(SyntaxKind(ROOT.0));
        empty.finish_node();
        check_all_nodes(empty.finish());
    }
}
