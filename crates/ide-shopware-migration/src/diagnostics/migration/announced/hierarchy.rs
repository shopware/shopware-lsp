//! Values whose class is announced to lose one of its ancestors
//! (`ClassHierarchyChange`): where a native parameter, return or property
//! type names that ancestor, PHP throws a `TypeError` after the change.

use std::collections::{HashMap, HashSet, VecDeque};

use swlsp_lsp::Context;
use swlsp_parser_php::query as phpquery;
use swlsp_parser_php::syntax::{
    PHP_ARGUMENT, PHP_ASSIGNMENT_EXPRESSION, PHP_FUNCTION_CALL, PHP_MEMBER_ACCESS,
    PHP_NAMED_ARGUMENT, PHP_RETURN_STATEMENT, PHP_SCOPED_ACCESS, TK_ELLIPSIS,
};
use swlsp_php::DocumentTypeExt as _;
use swlsp_php_semantic::{Attribute, Symbol, SymbolKind};
use swlsp_php_types::{Kind as TypeKind, Type};
use swlsp_shopware::search_result::ENTITY_SEARCH_RESULT;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};
use swlsp_textutil::{eq_ignore_case, lowercase};

use super::super::bc_changes::{bc_changes, type_source, version_label};
use super::super::{
    ENTITY_SEARCH_RESULT_DELEGATED_FUNCTIONS, ShopwareMigrationPayload, can_append_php_member_call,
    migration_problem,
};
use super::{HIERARCHY_CODE, Run, assigned_value, is_nullable};
use crate::diagnostics::common::{direct_return_expression, local_argument_expression};

/// A class announced to get another parent class.
#[derive(Clone)]
struct Change {
    class: Symbol,
    attribute: Attribute,
    label: String,
    new_parent: String,
}

/// The announced change of each class name seen in the document.
type Changes = HashMap<String, Option<Change>>;

impl Run<'_> {
    pub(super) fn check_hierarchy_changes(&mut self, ctx: &Context) {
        let mut changes = Changes::new();
        for node in phpquery::nodes(
            self.root,
            &[
                PHP_ARGUMENT,
                PHP_NAMED_ARGUMENT,
                PHP_RETURN_STATEMENT,
                PHP_ASSIGNMENT_EXPRESSION,
            ],
        ) {
            if ctx.is_cancelled() {
                return;
            }
            self.check_hierarchy_value(&node, &mut changes);
        }
    }

    fn check_hierarchy_value(&mut self, node: &SyntaxNode, changes: &mut Changes) {
        let value = match node.kind() {
            PHP_RETURN_STATEMENT => direct_return_expression(node),
            PHP_ASSIGNMENT_EXPRESSION => node
                .children()
                .next()
                .filter(|target| matches!(target.kind(), PHP_MEMBER_ACCESS | PHP_SCOPED_ACCESS))
                .and_then(|target| assigned_value(&target)),
            _ if node.child_token_of_kind(TK_ELLIPSIS).is_some() => None,
            _ => local_argument_expression(node),
        };
        let Some(value) = value else {
            return;
        };
        let actual = self.semantic.type_of(&value).ty;
        let Some((name, change)) = alternatives(&actual)
            .iter()
            .filter(|alternative| alternative.kind() == TypeKind::Object)
            .find_map(|alternative| {
                let name = alternative.name().trim_matches('\\').to_owned();
                let change = self.hierarchy_change(&name, changes)?;
                Some((name, change))
            })
        else {
            return;
        };
        let is_search_result = self.snapshot.is_subtype_of(&name, ENTITY_SEARCH_RESULT);
        // count() and iterator_to_array() are reported with the collection
        // methods the search result loses.
        if is_search_result && delegated_function_argument(node) {
            return;
        }
        let Some(expected) = self.native_type_at(node) else {
            return;
        };
        if self.staged(node, &change.attribute)
            || !self.accepts(&expected, &name, None)
            || self.accepts(&expected, &name, Some(&change))
        {
            return;
        }
        let mut message = format!(
            "Shopware {}: {} changes its parent class to {}; {expected} is expected here",
            change.label,
            change.class.fully_qualified.trim_matches('\\'),
            change.new_parent,
        );
        let mut payload = ShopwareMigrationPayload {
            rule: "announced-change".into(),
            kind: "hierarchy".into(),
            ..ShopwareMigrationPayload::default()
        };
        if is_search_result {
            message.push_str(", use getEntities()");
            payload.rule = "entity-search-result-get-entities".into();
            payload.kind = "value".into();
            payload.safe = can_append_php_member_call(Some(&value))
                && alternatives(&actual).iter().all(|alternative| {
                    alternative.kind() == TypeKind::Null
                        || alternative.kind() == TypeKind::Object
                            && self
                                .snapshot
                                .is_subtype_of(alternative.name(), ENTITY_SEARCH_RESULT)
                });
            payload.replacement = if is_nullable(&actual) {
                "?->getEntities()".into()
            } else {
                "->getEntities()".into()
            };
        }
        self.problems.push(migration_problem(
            HIERARCHY_CODE,
            value.range_trimmed_trivia(),
            &value,
            message,
            &payload,
        ));
    }

    /// The native type PHP checks the value in `node` against. PHPDoc types
    /// are not enforced.
    fn native_type_at(&self, node: &SyntaxNode) -> Option<Type> {
        let ty = match node.kind() {
            PHP_RETURN_STATEMENT => self.declared_return_type(node)?,
            PHP_ASSIGNMENT_EXPRESSION => {
                let target = node.children().next()?.children().last()?;
                self.referenced(target.range_trimmed_trivia(), SymbolKind::Property)
                    .into_iter()
                    .next()?
                    .native_type
            }
            _ => self.parameter(node)?.native_type,
        };
        (!ty.is_unknown()).then_some(ty)
    }

    /// The announced change of the class `name` or its nearest ancestor
    /// with one.
    fn hierarchy_change(&self, name: &str, changes: &mut Changes) -> Option<Change> {
        let key = lowercase(name);
        if let Some(known) = changes.get(&key) {
            return known.clone();
        }
        let change = self.class(name).and_then(|class| {
            std::iter::once(class.clone())
                .chain(self.parents(&class))
                .find_map(|class| {
                    let (label, new_parent, attribute) =
                        bc_changes(&class).find_map(|(kind, attribute)| {
                            if kind != "classhierarchychange" {
                                return None;
                            }
                            // Without a new parent class only the prose
                            // description says what goes away.
                            let parent = type_source(attribute.argument("newParentClass", 2)?)?;
                            Some((
                                version_label(attribute)?,
                                parent.trim_matches('\\').to_owned(),
                                attribute.clone(),
                            ))
                        })?;
                    // An unknown parent class may well provide the type.
                    self.class(&new_parent)?;
                    Some(Change {
                        class,
                        attribute,
                        label,
                        new_parent,
                    })
                })
        });
        changes.insert(key, change.clone());
        change
    }

    /// Whether an object of the class `name` fits `expected`, today or once
    /// `change` is made. What cannot be decided counts as fitting.
    fn accepts(&self, expected: &Type, name: &str, change: Option<&Change>) -> bool {
        match expected.kind() {
            TypeKind::Union => expected
                .arguments()
                .iter()
                .any(|alternative| self.accepts(alternative, name, change)),
            TypeKind::Intersection => expected
                .arguments()
                .iter()
                .all(|part| self.accepts(part, name, change)),
            TypeKind::Object if !expected.name().is_empty() => {
                self.is_a(name, expected.name(), change)
            }
            TypeKind::Iterable => self.is_a(name, "Traversable", change),
            TypeKind::Null
            | TypeKind::Bool
            | TypeKind::True
            | TypeKind::False
            | TypeKind::Int
            | TypeKind::Float
            | TypeKind::String
            | TypeKind::Array => false,
            _ => true,
        }
    }

    /// Whether the class `name` has the ancestor `target`, with the parent
    /// class of the changed class replaced when `change` is given.
    fn is_a(&self, name: &str, target: &str, change: Option<&Change>) -> bool {
        let target = target.trim_matches('\\');
        let mut seen = HashSet::new();
        let mut queue = VecDeque::from([name.trim_matches('\\').to_owned()]);
        while let Some(current) = queue.pop_front() {
            if eq_ignore_case(&current, target) {
                return true;
            }
            if !seen.insert(lowercase(&current)) {
                continue;
            }
            let Some(class) = self.class(&current) else {
                continue;
            };
            let ancestor = |name: &str| name.trim_matches('\\').to_owned();
            match change {
                Some(change) if change.class.id == class.id => {
                    queue.push_back(change.new_parent.clone());
                }
                _ => queue.extend(class.extends().iter().map(|name| ancestor(name))),
            }
            queue.extend(class.implements().iter().map(|name| ancestor(name)));
        }
        false
    }
}

/// The alternatives of a union, or the type itself.
fn alternatives(ty: &Type) -> &[Type] {
    if ty.kind() == TypeKind::Union {
        ty.arguments()
    } else {
        std::slice::from_ref(ty)
    }
}

fn delegated_function_argument(argument: &SyntaxNode) -> bool {
    argument
        .parent()
        .and_then(|list| list.parent())
        .filter(|call| call.kind() == PHP_FUNCTION_CALL)
        .is_some_and(|call| {
            let name = lowercase(phpquery::call_name(&call).trim_start_matches('\\'));
            ENTITY_SEARCH_RESULT_DELEGATED_FUNCTIONS.contains(&name.as_str())
        })
}
