//! A write to a shared variable, or one still visible in finally, must survive.

use std::collections::{HashMap, HashSet, hash_map::Entry};

use swlsp_lsp::{BoxError, Context};
use swlsp_parser_php::{query, syntax::*};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange, TextSize, rowan::WalkEvent};

use super::Pair;

#[derive(Default)]
pub(super) struct Scopes(HashMap<TextRange, Scope>);

impl Scopes {
    pub(super) fn can_inline(
        &mut self,
        ctx: &Context,
        stmt: &SyntaxNode,
        pair: &Pair<'_>,
    ) -> Result<bool, BoxError> {
        // File-level assignments can be observed by a script including this file.
        let Some(function) = query::function_like_at(stmt) else {
            return Ok(false);
        };
        if stmt
            .ancestors()
            .take_while(|node| *node != function)
            .any(|node| matches!(node.kind(), PHP_CLASS_BODY | PHP_PROPERTY_HOOK))
        {
            return Ok(false);
        }
        if function
            .children_with_tokens()
            .take_while(|child| child.kind() != PHP_PARAMETER_LIST)
            .any(|child| child.kind() == TK_AMPERSAND)
        {
            return Ok(false);
        }
        let name = pair.name.as_str();
        if matches!(
            name,
            "$this"
                | "$GLOBALS"
                | "$_SERVER"
                | "$_GET"
                | "$_POST"
                | "$_FILES"
                | "$_COOKIE"
                | "$_SESSION"
                | "$_REQUEST"
                | "$_ENV"
        ) {
            return Ok(false);
        }

        // Several branches may return temporaries in the same function.
        let scope = match self.0.entry(function.text_range()) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(Scope::collect(ctx, &function)?),
        };
        // A bare sigil is the variable token of a dynamic name, e.g. global $$key.
        if scope.extracts_variables
            || scope.shared.contains("$")
            || scope.shared.contains(name)
            || scope
                .constructed
                .get(name)
                .is_some_and(|end| *end < pair.variable.start())
        {
            return Ok(false);
        }

        for parent in stmt.ancestors().take_while(|node| *node != function) {
            if parent.kind() == PHP_TRY_STATEMENT
                && let Some(finally) = query::direct_child(&parent, PHP_FINALLY_CLAUSE)
                && !finally.text_range().contains_range(stmt.text_range())
                && reads_local(&finally, name)
            {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

#[derive(Default)]
struct Scope {
    shared: HashSet<String>,
    extracts_variables: bool,
    // Keep reassignments of an existing object, e.g. an immutable date update.
    constructed: HashMap<String, TextSize>,
}

impl Scope {
    fn collect(ctx: &Context, function: &SyntaxNode) -> Result<Self, BoxError> {
        let mut scope = Self::default();
        let mut walk = function.preorder();
        while let Some(event) = walk.next() {
            let WalkEvent::Enter(node) = event else {
                continue;
            };
            ctx.check()?;
            match node.kind() {
                // extract() can bind names from an array by reference.
                PHP_FUNCTION_CALL
                    if query::direct_child(&node, PHP_NAME)
                        .and_then(|name| name.last_token())
                        .is_some_and(|token| token.text().eq_ignore_ascii_case("extract")) =>
                {
                    scope.extracts_variables = true;
                    break;
                }
                PHP_CLOSURE | PHP_FOREACH_STATEMENT => {
                    // A closure capture by reference shares the name on both sides.
                    for var in node.children().filter(|n| n.kind() == PHP_VARIABLE) {
                        if var
                            .prev_sibling_or_token()
                            .is_some_and(|t| t.kind() == TK_AMPERSAND)
                        {
                            scope.shared.insert(query::variable_key(&var));
                        }
                    }
                    if node.kind() == PHP_CLOSURE && node != *function {
                        walk.skip_subtree();
                    }
                }
                PHP_FUNCTION_DECLARATION
                | PHP_METHOD_DECLARATION
                | PHP_ARROW_FUNCTION
                | PHP_CLASS_BODY
                    if node != *function =>
                {
                    walk.skip_subtree()
                }
                PHP_PARAMETER if node.child_token_of_kind(TK_AMPERSAND).is_some() => {
                    scope.shared.insert(query::parameter_name(&node));
                }
                PHP_ARGUMENT if node.child_token_of_kind(TK_AMPERSAND).is_some() => {
                    scope.record_shared(&node);
                }
                PHP_STATIC_STATEMENT | PHP_GLOBAL_STATEMENT => {
                    scope.record_shared(&node);
                }
                PHP_UNARY_EXPRESSION if node.child_token_of_kind(TK_AMPERSAND).is_some() => {
                    // Both sides of $alias = &$local, and references in arrays.
                    if let Some(parent) = node
                        .parent()
                        .filter(|n| n.kind() == PHP_ASSIGNMENT_EXPRESSION)
                        && let Some(target) = parent.first_child()
                    {
                        scope.shared.insert(query::variable_key(&target));
                    }
                    scope.record_shared(&node);
                }
                PHP_ASSIGNMENT_EXPRESSION
                    if query::direct_child(&node, PHP_OBJECT_CREATION).is_some() =>
                {
                    scope.record_construction(&node);
                }
                _ => {}
            }
        }
        Ok(scope)
    }

    fn record_shared(&mut self, node: &SyntaxNode) {
        self.shared.extend(
            node.descendants()
                .filter(|n| n.kind() == PHP_VARIABLE)
                .map(|var| query::variable_key(&var)),
        );
    }

    fn record_construction(&mut self, assignment: &SyntaxNode) {
        // An immediately returning branch cannot supply the object in another branch.
        if assignment
            .parent()
            .and_then(|stmt| stmt.next_sibling())
            .is_some_and(|next| next.kind() == PHP_RETURN_STATEMENT)
        {
            return;
        }
        if let Some(target) = assignment
            .first_child()
            .filter(|n| n.kind() == PHP_VARIABLE)
        {
            self.constructed
                .entry(query::variable_key(&target))
                .or_insert(assignment.text_range().end());
        }
    }
}

fn reads_local(finally: &SyntaxNode, name: &str) -> bool {
    finally
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .any(|token| match token.kind() {
            TK_VARIABLE => token.text() == name || token.text() == "$",
            TK_STRING => {
                query::string_variables(&token).is_none_or(|names| names.iter().any(|n| n == name))
            }
            TK_IDENTIFIER | TK_KEYWORD => [
                "compact",
                "get_defined_vars",
                "func_get_args",
                "func_get_arg",
                "debug_backtrace",
                "eval",
                "include",
                "include_once",
                "require",
                "require_once",
            ]
            .iter()
            .any(|s| token.text().eq_ignore_ascii_case(s)),
            _ => false,
        })
}
