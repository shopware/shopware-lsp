//! Where a new `use` declaration goes.

use swlsp_parser_php::query::{direct_child, nodes, use_declarations};
use swlsp_parser_php::syntax::{
    PHP_BLOCK, PHP_EXPRESSION_STATEMENT, PHP_NAMESPACE, TK_KEYWORD, TK_OPEN_BRACE, TK_OPEN_TAG,
    TK_SEMICOLON,
};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};

/// The place for a `use` declaration that applies to a given offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImportPosition {
    pub offset: u32,
    /// Whether the new declaration continues a list of imports.
    follows_import: bool,
}

impl ImportPosition {
    /// Imports only apply to the namespace they stand in, so the position is
    /// after the last import of the namespace around `at`, or else at the
    /// start of that namespace.
    pub fn new(root: &SyntaxNode, at: u32) -> Self {
        let namespaces = nodes(root, &[PHP_NAMESPACE]);
        let following = namespaces.partition_point(|node| start(node) <= at);
        let namespace = following.checked_sub(1).map(|index| &namespaces[index]);
        let from = namespace.map_or(0, start);
        let to = match namespace.filter(|node| direct_child(node, PHP_BLOCK).is_some()) {
            Some(braced) => braced.text_range().end().into(),
            None => namespaces.get(following).map_or(u32::MAX, start),
        };
        let last_import = use_declarations(root)
            .iter()
            .filter(|node| (from..to).contains(&start(node)) && start(node) <= at)
            .map(|node| u32::from(node.text_range().end()))
            .max();
        Self {
            offset: last_import
                .or_else(|| namespace.and_then(namespace_header_end))
                .unwrap_or_else(|| prologue_end(root)),
            follows_import: last_import.is_some(),
        }
    }

    /// The text that imports `class` when inserted at the offset.
    pub fn declaration(&self, class: &str) -> String {
        let separator = if self.follows_import { "\n" } else { "\n\n" };
        format!("{separator}use {};", class.trim_matches('\\'))
    }
}

fn start(node: &SyntaxNode) -> u32 {
    node.text_range().start().into()
}

/// The end of `namespace App;` or of `namespace App {`.
pub(crate) fn namespace_header_end(namespace: &SyntaxNode) -> Option<u32> {
    namespace
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .find(|token| matches!(token.kind(), TK_SEMICOLON | TK_OPEN_BRACE))
        .map(|token| token.text_range().end().into())
}

/// The end of the open tag and of the `declare` that must stay the first
/// statement of the file.
pub(crate) fn prologue_end(root: &SyntaxNode) -> u32 {
    if let Some(declare) = root.children().next().filter(|node| {
        node.kind() == PHP_EXPRESSION_STATEMENT
            && node
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .find(|token| !token.kind().is_trivia())
                .is_some_and(|token| {
                    token.kind() == TK_KEYWORD && token.text().eq_ignore_ascii_case("declare")
                })
    }) {
        return declare.range_trimmed_trivia().end().into();
    }
    root.first_token()
        .filter(|token| token.kind() == TK_OPEN_TAG)
        .map_or(0, |token| token.text_range().end().into())
}
