//! Resolve a Twig loop variable to its declaration and the expression it iterates.

use swlsp_parser_twig::syntax::*;
use swlsp_php_types::Type;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt as _, TextRange};

use crate::PhpAccessResolver;
use crate::inference::{arrow_parameter_names, scoped_hash_binding};
use crate::macros::{direct_child, literal_name};
use crate::template_variable::{is_descendant_node, is_variable_reference};

pub struct LoopBinding {
    pub declaration: TextRange,
    pub(crate) collection: SyntaxNode,
    pub(crate) is_key: bool,
}

impl LoopBinding {
    /// The binding at a loop target or a read of that target in its body.
    pub fn at(node: &SyntaxNode) -> Option<Self> {
        if node.kind() != TWIG_LITERAL_NAME {
            return None;
        }
        let (name, _) = literal_name(node);
        if let Some(header) = node
            .parent()
            .filter(|parent| parent.kind() == TWIG_FOR_BLOCK)
        {
            return Self::from_header_target(&header, node);
        }
        let binding = Self::enclosing(node, &name)?;
        (is_variable_reference(node) && crate::undefined::is_variable_read(node)).then_some(binding)
    }

    pub(crate) fn enclosing(node: &SyntaxNode, name: &str) -> Option<Self> {
        for ancestor in node.ancestors().skip(1) {
            if ancestor.kind() == TWIG_MACRO || scoped_hash_binding(&ancestor, node, name).is_some()
            {
                break;
            }
            if ancestor.kind() == TWIG_ARROW_FUNCTION
                && arrow_parameter_names(&ancestor)
                    .iter()
                    .any(|param| param == name)
            {
                break;
            }
            // Only the first body owns the targets. The iterable and the
            // else branch can still read a variable from an outer loop.
            if ancestor.kind() == TWIG_FOR
                && let Some(body) = direct_child(&ancestor, BODY)
                && is_descendant_node(node, &body)
                && let Some(header) = direct_child(&ancestor, TWIG_FOR_BLOCK)
                && let Some(binding) = Self::from_header(&header, name)
            {
                return Some(binding);
            }
        }
        None
    }

    fn from_header_target(header: &SyntaxNode, node: &SyntaxNode) -> Option<Self> {
        let mut targets = swlsp_parser_twig::query::loop_targets(header);
        let first = targets.next()?;
        let second = targets.next();
        let is_key = if second.as_ref() == Some(node) {
            false
        } else if first == *node {
            second.is_some()
        } else {
            return None;
        };
        Some(Self {
            declaration: node.range_trimmed_trivia(),
            collection: direct_child(header, TWIG_EXPRESSION)?,
            is_key,
        })
    }

    fn from_header(header: &SyntaxNode, name: &str) -> Option<Self> {
        let mut targets = swlsp_parser_twig::query::loop_targets(header);
        let first = targets.next()?;
        let second = targets.next();
        let (target, is_key) =
            if let Some(value) = second.as_ref().filter(|node| literal_name(node).0 == name) {
                (value.clone(), false)
            } else if literal_name(&first).0 == name {
                (first, second.is_some())
            } else {
                return None;
            };
        Some(Self {
            declaration: target.range_trimmed_trivia(),
            collection: direct_child(header, TWIG_EXPRESSION)?,
            is_key,
        })
    }

    pub fn ty(
        &self,
        resolver: &PhpAccessResolver<'_>,
        template_path: &str,
        root: &SyntaxNode,
    ) -> Type {
        let collection = resolver.expression_type(template_path, root, Some(&self.collection));
        let (key, value) = resolver.iterable_types(&collection);
        if self.is_key { key } else { value }
    }
}

impl PhpAccessResolver<'_> {
    pub(crate) fn loop_variable_type(
        &self,
        template_path: &str,
        root: &SyntaxNode,
        anchor: &SyntaxNode,
        name: &str,
    ) -> Option<Type> {
        let binding = LoopBinding::enclosing(anchor, name)?;
        Some(
            self.cached_binding_type(root, binding.declaration.start(), name, || {
                binding.ty(self, template_path, root)
            }),
        )
    }
}
