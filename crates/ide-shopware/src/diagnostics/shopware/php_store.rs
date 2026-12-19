//! Store checks for broad catch handlers and plugin lifecycle overrides.

use swlsp_parser_php::{query as php, syntax::*};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};

use super::php_semantic::{Run, SHOPWARE_PHP_EMPTY_CATCH_CODE};
use super::util::equal_php_name;

impl Run<'_> {
    pub(super) fn check_catch(&mut self, clause: &SyntaxNode) {
        let Some(block) = php::direct_child(clause, PHP_BLOCK) else {
            return;
        };
        if block.children().next().is_some()
            || block.child_token_of_kind(TK_CLOSE_BRACE).is_none()
            || has_comment(&block)
        {
            return;
        }
        let Some(ty) = php::direct_child(clause, PHP_TYPE) else {
            return;
        };
        let broad = php::nodes(&ty, &[PHP_NAME]).iter().any(|name| {
            self.references_in(name.range_trimmed_trivia())
                .flat_map(|r| r.qualified_names())
                .any(|n| equal_php_name(n, "Throwable") || equal_php_name(n, "Exception"))
        });
        if !broad {
            return;
        }
        self.add(
                SHOPWARE_PHP_EMPTY_CATCH_CODE,
                block.range_trimmed_trivia(),
                "This empty catch block hides every failure; handle it, log it, or say in a comment why it can be ignored".to_owned(),
            );
    }
}

fn has_comment(node: &SyntaxNode) -> bool {
    node.descendants_with_tokens()
        .any(|item| matches!(item.kind(), TK_LINE_COMMENT | TK_BLOCK_COMMENT))
}
