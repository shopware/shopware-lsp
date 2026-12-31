//! Catch blocks around a call whose exceptions are announced to change
//! (`ExceptionChange`).

use swlsp_parser_php::query as phpquery;
use swlsp_parser_php::syntax::{PHP_BLOCK, PHP_CATCH_CLAUSE, PHP_NAME, PHP_TRY_STATEMENT};
use swlsp_php_semantic::{Attribute, Symbol};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange};
use swlsp_textutil::eq_ignore_case;

use super::super::bc_changes::{string_argument, type_source};
use super::super::{node_text, scan};
use super::{EXCEPTION_CODE, Run};

/// An exception named by a catch clause.
struct Caught {
    range: TextRange,
    node: SyntaxNode,
    class: String,
}

impl Run<'_> {
    /// Reports the catch of an exception `method` stops throwing, unless the
    /// same `try` also catches everything it throws instead.
    pub(super) fn check_exception_change(
        &mut self,
        call: &SyntaxNode,
        method: &Symbol,
        attribute: &Attribute,
        subject: &str,
    ) {
        let Some(announced) = attribute.argument("newExceptions", 1) else {
            return;
        };
        let announced: Vec<String> = announced
            .items
            .iter()
            .filter_map(|item| type_source(&item.value))
            .map(|class| class.trim_matches('\\').to_owned())
            .collect();
        let description = string_argument(attribute, "description", 2).unwrap_or_default();
        let function = phpquery::function_like_at(call);
        for body in call
            .ancestors()
            .filter(|node| node.kind() == PHP_BLOCK)
            .take_while(|node| phpquery::function_like_at(node) == function)
        {
            // Not the block of a catch or finally clause.
            let Some(statement) = body
                .parent()
                .filter(|parent| parent.kind() == PHP_TRY_STATEMENT)
            else {
                continue;
            };
            let caught = self.caught(&statement);
            let Some(old) = caught.iter().find(|caught| {
                self.throws_today(method, &description, &caught.class)
                    && !announced.iter().any(|new| self.covers(new, &caught.class))
            }) else {
                continue;
            };
            let missing: Vec<&str> = announced
                .iter()
                .filter(|new| !caught.iter().any(|caught| self.covers(new, &caught.class)))
                .map(String::as_str)
                .collect();
            let old_name = short(&old.class);
            let mut message = if announced.is_empty() {
                format!("{subject} no longer throws {old_name}")
            } else if missing.is_empty() {
                return;
            } else {
                format!(
                    "{subject} throws {} instead of {old_name}; catch it as well",
                    missing.join(" or ")
                )
            };
            if !description.is_empty() {
                message = format!("{message}. {description}");
            }
            let (range, node) = (old.range, old.node.clone());
            // One call is enough to name.
            if !self
                .problems
                .iter()
                .any(|problem| problem.id.as_str() == EXCEPTION_CODE && problem.range == range)
            {
                self.add(EXCEPTION_CODE, range, &node, message);
            }
            return;
        }
    }

    fn caught(&self, statement: &SyntaxNode) -> Vec<Caught> {
        let resolver = scan::resolver(self.root);
        statement
            .children()
            .filter(|node| node.kind() == PHP_CATCH_CLAUSE)
            .flat_map(|clause| {
                clause
                    .children()
                    .take_while(|node| node.kind() != PHP_BLOCK)
                    .flat_map(|node| phpquery::nodes(&node, &[PHP_NAME]))
                    .collect::<Vec<_>>()
            })
            .map(|node| Caught {
                range: node.range_trimmed_trivia(),
                class: resolver
                    .resolve(node_text(&node).trim())
                    .trim_matches('\\')
                    .to_owned(),
                node,
            })
            .collect()
    }

    /// Shopware names the exception in `@throws`, or only in the description
    /// of the change.
    fn throws_today(&self, method: &Symbol, description: &str, class: &str) -> bool {
        method
            .throws()
            .iter()
            .any(|ty| eq_ignore_case(ty.name().trim_matches('\\'), class))
            || description
                .split(|character: char| !character.is_alphanumeric() && character != '_')
                .any(|word| word == short(class))
    }

    fn covers(&self, class: &str, ancestor: &str) -> bool {
        eq_ignore_case(class, ancestor)
            || eq_ignore_case(ancestor, "Throwable")
            || self.snapshot.is_subtype_of(class, ancestor)
    }
}

pub(super) fn short(class: &str) -> &str {
    class.rsplit('\\').next().unwrap_or(class)
}
