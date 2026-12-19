//! Compact comparison data for inherited methods. The parent may only be
//! available as an indexed declaration, without source or a syntax tree.

use std::hash::{Hash, Hasher};

use rustc_hash::FxHasher;
use swlsp_parser_php::syntax::*;
use swlsp_syntax::rowan::{GreenNodeData, NodeOrToken};
use swlsp_syntax::{Kind, SyntaxNode};

pub(crate) fn fingerprint(body: &SyntaxNode) -> u64 {
    let mut hash = FxHasher::default();
    if hash_node(&body.green(), &mut hash, 0) {
        hash.finish()
    } else {
        0
    }
}

// Hash token boundaries and syntax kinds, ignoring formatting only. Reject
// names whose meaning could depend on imports, class scope or source location.
// Direct member names are checked against visibility at comparison time.
fn hash_node(node: &GreenNodeData, hash: &mut FxHasher, depth: usize) -> bool {
    let kind = Kind(node.kind().0);
    if depth > 64
        || matches!(
            kind,
            ERROR
                | PHP_STATIC_STATEMENT
                | PHP_CLOSURE
                | PHP_ARROW_FUNCTION
                | PHP_FUNCTION_DECLARATION
                | PHP_CLASS_DECLARATION
                | PHP_ANONYMOUS_CLASS
                | PHP_SCOPED_CALL
                | PHP_SCOPED_ACCESS
                | PHP_FUNCTION_CALL
                | PHP_OBJECT_CREATION
                | PHP_YIELD_EXPRESSION
                | PHP_ARGUMENT_PLACEHOLDER
        )
    {
        return false;
    }
    kind.0.hash(hash);
    for child in node.children() {
        match child {
            NodeOrToken::Node(n) => {
                if Kind(n.kind().0) == PHP_NAME
                    && !matches!(kind, PHP_MEMBER_ACCESS | PHP_MEMBER_CALL)
                {
                    return false;
                }
                if !hash_node(n, hash, depth + 1) {
                    return false;
                }
            }
            NodeOrToken::Token(token) => {
                let kind = Kind(token.kind().0);
                match kind {
                    TK_WHITESPACE | TK_LINE_BREAK => continue,
                    TK_LINE_COMMENT | TK_BLOCK_COMMENT | TK_UNKNOWN | TK_INLINE_HTML => {
                        return false;
                    }
                    TK_STRING if !token.text().starts_with('\'') && token.text().contains('$') => {
                        return false;
                    }
                    _ => {}
                }
                kind.0.hash(hash);
                token.text().hash(hash);
            }
        }
    }
    true
}
