//! Store checks for broad catch handlers and plugin lifecycle overrides.

use swlsp_parser_php::{query as php, syntax::*};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};

use super::php_local::php_boolean_literal;
use super::php_semantic::{Run, SHOPWARE_PHP_EMPTY_CATCH_CODE, SHOPWARE_PHP_SILENT_CATCH_CODE};
use super::util::equal_php_name;

impl Run<'_> {
    pub(super) fn check_catch(&mut self, clause: &SyntaxNode) {
        let Some(block) = php::direct_child(clause, PHP_BLOCK) else {
            return;
        };
        let mut statements = block.children();
        let first = statements.next();
        if statements.next().is_some()
            || first.as_ref().is_some_and(|s| !silent_return(s))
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
        if let Some(ret) = first {
            self.add(
                SHOPWARE_PHP_SILENT_CATCH_CODE,
                ret.range_trimmed_trivia(),
                "This broad catch silently returns a fallback. Handle the failure or document why it is safe to ignore".to_owned(),
            );
        } else {
            self.add(
                SHOPWARE_PHP_EMPTY_CATCH_CODE,
                block.range_trimmed_trivia(),
                "This empty catch block hides every failure; handle it, log it, or say in a comment why it can be ignored".to_owned(),
            );
        }
    }
}

fn has_comment(node: &SyntaxNode) -> bool {
    node.descendants_with_tokens()
        .any(|item| matches!(item.kind(), TK_LINE_COMMENT | TK_BLOCK_COMMENT))
}

fn silent_return(statement: &SyntaxNode) -> bool {
    if statement.kind() != PHP_RETURN_STATEMENT
        || statement.child_token_of_kind(TK_SEMICOLON).is_none()
    {
        return false;
    }
    let mut children = statement.children();
    let Some(value) = children.next() else {
        return false;
    };
    children.next().is_none()
        && match value.kind() {
            PHP_BOOLEAN | PHP_NULL => php_boolean_literal(Some(&value)) == Some(false),
            PHP_ARRAY => {
                value.children().next().is_none()
                    && value.child_token_of_kind(TK_OPEN_BRACKET).is_some()
                    && value.child_token_of_kind(TK_CLOSE_BRACKET).is_some()
            }
            _ => false,
        }
}
