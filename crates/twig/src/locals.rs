//! Local variable navigation over the same bindings used by expression typing.
use crate::inference::{
    SetBinding, SetIndex, arrow_parameter_names, reaching_sets, scoped_hash_binding, set_index,
};
use crate::macros::literal_name;
use crate::template_variable::{is_descendant_node, is_variable_reference};
use crate::{LoopBinding, PhpAccessResolver};
use swlsp_parser_twig::{query as twigquery, syntax::*};
use swlsp_php_types::Type;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt as _, TextRange};

pub struct LocalAssignment {
    pub target: TextRange,
    pub expression: Option<TextRange>,
}

fn assignment(binding: &SetBinding) -> LocalAssignment {
    LocalAssignment {
        target: binding.target.range_trimmed_trivia(),
        expression: binding.value.as_ref().map(|v| v.range_trimmed_trivia()),
    }
}

pub(crate) fn visible_sets<'a>(
    bindings: &'a [SetBinding],
    node: &SyntaxNode,
    name: &str,
) -> (Vec<&'a SetBinding>, bool) {
    let (mut bindings, complete) = reaching_sets(bindings, node);
    let count = bindings.len();
    for scope in node.ancestors().skip(1) {
        if (scope.kind() == TWIG_ARROW_FUNCTION
            && arrow_parameter_names(&scope).iter().any(|s| s == name))
            || scoped_hash_binding(&scope, node, name).is_some()
        {
            bindings.retain(|b| is_descendant_node(&b.set, &scope));
            break;
        }
    }
    let exhaustive = complete && bindings.len() == count;
    (bindings, exhaustive)
}

fn copy_scope(node: &SyntaxNode) -> Option<SyntaxNode> {
    node.ancestors().skip(1).find(|ancestor| {
        matches!(
            ancestor.kind(),
            TWIG_BLOCK | TWIG_WITH | TWIG_EMBED | TWIG_MACRO
        )
    })
}

fn visible<'a>(sets: &'a SetIndex, node: &SyntaxNode, name: &str) -> Vec<&'a SetBinding> {
    let Some(bindings) = sets.get(name) else {
        return vec![];
    };
    if node.parent().is_some_and(|n| n.kind() == TWIG_ASSIGNMENT) {
        return bindings.iter().filter(|b| b.target == *node).collect();
    }
    if !is_variable_use(node) || LoopBinding::at(node).is_some() {
        return vec![];
    }
    visible_sets(bindings, node, name).0
}

/// A read in an expression, including tag headers and assignment values.
pub fn is_variable_use(node: &SyntaxNode) -> bool {
    node.kind() == TWIG_LITERAL_NAME
        && is_variable_reference(node)
        && crate::undefined::is_variable_read(node)
}

/// The single value assigned on every path to this variable read.
pub(crate) fn unique_assignment(sets: &SetIndex, node: &SyntaxNode) -> Option<SyntaxNode> {
    let name = literal_name(node).0;
    let bindings = sets.get(&name)?;
    if LoopBinding::enclosing(node, &name).is_some() {
        return None;
    }
    let (visible, true) = visible_sets(bindings, node, &name) else {
        return None;
    };
    let [binding] = visible.as_slice() else {
        return None;
    };
    binding.value.clone()
}

impl PhpAccessResolver<'_> {
    pub(crate) fn unique_assignment(
        &self,
        root: &SyntaxNode,
        node: &SyntaxNode,
    ) -> Option<SyntaxNode> {
        unique_assignment(self.sets_for(root).as_ref(), node)
    }

    /// Literal hash keys supplied by reaching assignments, including the
    /// fallback hash of an if/else whose other side is a PHP array.
    pub fn key_declarations(&self, root: &SyntaxNode, node: &SyntaxNode) -> Vec<TextRange> {
        use crate::macros::direct_child;
        let Some(accessor) = node.ancestors().find(|a| {
            a.kind() == TWIG_ACCESSOR && crate::accessor_member_name_node(a).as_ref() == Some(node)
        }) else {
            return Vec::new();
        };
        let Some(receiver) = direct_child(&accessor, TWIG_OPERAND)
            .and_then(|op| direct_child(&op, TWIG_LITERAL_NAME))
        else {
            return Vec::new();
        };
        let Some(sets) = self.prepared_sets(root) else {
            return Vec::new();
        };
        let key = literal_name(node).0;
        let mut result = Vec::new();
        for binding in visible(&sets, &receiver, &literal_name(&receiver).0) {
            let Some(items) = binding
                .value
                .as_ref()
                .and_then(|v| direct_child(v, TWIG_LITERAL_HASH))
                .and_then(|hash| direct_child(&hash, TWIG_LITERAL_HASH_ITEMS))
            else {
                continue;
            };
            for entry in items
                .children()
                .filter_map(|pair| direct_child(&pair, TWIG_LITERAL_HASH_KEY))
            {
                if crate::inference::hash_key(&entry).as_ref() == Some(&key) {
                    result.push(entry.range_trimmed_trivia());
                }
            }
        }
        result.sort_by_key(|range| range.start());
        result
    }

    pub fn assignments_at(&self, root: &SyntaxNode, node: &SyntaxNode) -> Vec<LocalAssignment> {
        let name = literal_name(node).0;
        let sets = self.sets_for(root);
        visible(&sets, node, &name)
            .into_iter()
            .map(assignment)
            .collect()
    }

    /// An inherited input may be used in a tag as well as in a print.
    pub fn inherited_variable(
        &self,
        path: &str,
        root: &SyntaxNode,
        node: &SyntaxNode,
    ) -> Option<Type> {
        if !is_variable_use(node) || node.ancestors().any(|a| a.kind() == TWIG_MACRO) {
            return None;
        }
        let name = literal_name(node).0;
        if node.ancestors().skip(1).any(|scope| {
            scoped_hash_binding(&scope, node, &name).is_some()
                || (scope.kind() == TWIG_ARROW_FUNCTION
                    && arrow_parameter_names(&scope).contains(&name))
        }) {
            return None;
        }
        let value = self.inherited_name_type(path, root, &name);
        (!value.is_unknown()).then_some(value)
    }

    pub fn local_type(&self, path: &str, root: &SyntaxNode, node: &SyntaxNode) -> Type {
        if let Some(binding) = LoopBinding::at(node) {
            return binding.ty(self, path, root);
        }
        let name = literal_name(node).0;
        if let Some(sets) = self.prepared_sets(root)
            && let Some(binding) = sets
                .get(&name)
                .and_then(|v| v.iter().find(|b| b.target == *node))
        {
            return self.binding_type(path, root, &name, binding);
        }
        self.expression_type(path, root, Some(node))
    }
}

/// An occurrence and whether it writes the local.
pub struct LocalOccurrence {
    pub range: TextRange,
    pub declaration: bool,
    pub shorthand: bool,
}

fn is_parameter_binding(node: &SyntaxNode) -> bool {
    node.ancestors().skip(1).any(|ancestor| {
        ancestor.kind() == TWIG_ARGUMENTS
            && ancestor.parent().is_some_and(|parent| {
                matches!(
                    parent.kind(),
                    TWIG_MACRO_STARTING_BLOCK | TWIG_ARROW_FUNCTION
                )
            })
    })
}

/// Group reads and writes by their common declaration, never by spelling
/// alone. A branch join connects the assignments in the two branches.
pub fn local_occurrences(
    root: &SyntaxNode,
    node: &SyntaxNode,
    replacement: Option<&str>,
) -> Option<Vec<LocalOccurrence>> {
    let name = literal_name(node).0;
    let sets = set_index(root);
    let binding = LoopBinding::at(node);
    let target = binding.as_ref().map(|b| b.declaration);
    let mut connected: Vec<_> = visible(&sets, node, &name)
        .iter()
        .map(|b| b.target.range_trimmed_trivia())
        .collect();
    if connected.is_empty() && target.is_none() {
        return None;
    }
    if let Some(replacement) = replacement
        && let Some(enclosing_macro) = node.ancestors().find(|a| a.kind() == TWIG_MACRO)
        && crate::inference::macro_parameter_names(&enclosing_macro)
            .iter()
            .any(|param| param == replacement)
    {
        return None;
    }
    let mut occurrences = Vec::new();
    let mut pending = Vec::new();
    for other in twigquery::iterate_nodes(root, &[TWIG_LITERAL_NAME]) {
        let (other_name, _) = literal_name(&other);
        if replacement == Some(other_name.as_str())
            && (is_variable_reference(&other)
                || other
                    .parent()
                    .is_some_and(|p| matches!(p.kind(), TWIG_ASSIGNMENT | TWIG_FOR_BLOCK))
                || is_parameter_binding(&other))
        {
            return None;
        }
        if name != other_name {
            continue;
        }
        let range = other.range_trimmed_trivia();
        if let Some(target) = target {
            if LoopBinding::at(&other).is_some_and(|b| b.declaration == target) {
                occurrences.push(LocalOccurrence {
                    range,
                    declaration: range == target,
                    shorthand: false,
                });
            }
        } else {
            let mut targets: Vec<_> = visible(&sets, &other, &name)
                .iter()
                .map(|b| b.target.range_trimmed_trivia())
                .collect();
            if targets.contains(&range) {
                // A reassignment in the same context copy updates the previous
                // binding; isolated or copied scopes (`with`, `embed`, `block`,
                // `macro`) own their own bindings.
                let scope = copy_scope(&other);
                if let Some(all) = sets.get(&name) {
                    targets.extend(
                        visible_sets(all, &other, &name)
                            .0
                            .into_iter()
                            .filter(|b| copy_scope(&b.set) == scope)
                            .map(|b| b.target.range_trimmed_trivia()),
                    );
                }
            }
            if !targets.is_empty() {
                pending.push((range, targets));
            }
        }
    }
    loop {
        let before = connected.len();
        pending.retain(|(range, targets)| {
            if !targets.iter().any(|r| connected.contains(r)) {
                return true;
            }
            for r in targets {
                if !connected.contains(r) {
                    connected.push(*r);
                }
            }
            occurrences.push(LocalOccurrence {
                range: *range,
                declaration: targets.contains(range),
                shorthand: false,
            });
            false
        });
        if connected.len() == before {
            break;
        }
    }
    // Renaming the value in {color} must leave its exported key intact.
    for pair in twigquery::iterate_nodes(root, &[TWIG_LITERAL_HASH_PAIR]) {
        if crate::macros::direct_child(&pair, TWIG_EXPRESSION).is_some() {
            continue;
        }
        let Some(key) = crate::macros::direct_child(&pair, TWIG_LITERAL_HASH_KEY) else {
            continue;
        };
        let key_text = key.text_string();
        let key_name = key_text.trim();
        if replacement == Some(key_name) {
            return None;
        }
        if key_name != name {
            continue;
        }
        let loop_target = LoopBinding::enclosing(&key, &name).map(|b| b.declaration);
        let bound = if let Some(target) = target {
            loop_target == Some(target)
        } else {
            loop_target.is_none()
                && sets.get(&name).is_some_and(|all| {
                    visible_sets(all, &key, &name)
                        .0
                        .iter()
                        .any(|b| connected.contains(&b.target.range_trimmed_trivia()))
                })
        };
        if bound {
            occurrences.push(LocalOccurrence {
                range: key.range_trimmed_trivia(),
                declaration: false,
                shorthand: true,
            });
        }
    }
    occurrences.sort_by_key(|o| o.range.start());
    Some(occurrences)
}
