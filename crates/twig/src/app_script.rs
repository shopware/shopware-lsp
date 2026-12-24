//! Shopware renders a script with a hook argument and a hook-specific
//! services global. Function hooks can differ between blocks in one file.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use swlsp_appscript::script_hook_name;
use swlsp_parser_twig::{query, syntax::*};
use swlsp_php_semantic::Symbol;
use swlsp_php_types::{Kind, ShapeField, Type};
use swlsp_syntax::SyntaxNode;

use crate::{PhpAccessResolver, inference::SetIndex, is_variable_use, macros::literal_name};

pub struct ScriptContext {
    pub hook: Type,
    pub services: Type,
}

pub(crate) type ScriptContexts =
    Rc<RefCell<HashMap<(String, Vec<String>), Option<Rc<ScriptContext>>>>>;

/// A function hook can render custom blocks nested inside its entry block.
pub fn script_blocks(node: &SyntaxNode) -> Vec<String> {
    node.ancestors()
        .filter(|block| block.kind() == TWIG_BLOCK)
        .filter_map(|block| query::block_name(&block))
        .collect()
}

pub fn is_script_path(path: &str) -> bool {
    swlsp_appscript::script_path(&crate::path::to_slash(path)).is_some()
}

impl crate::TwigIndexer {
    pub fn is_app_script(&self, path: &str) -> bool {
        is_script_path(path) && self.has_app_scripts()
    }
}

impl PhpAccessResolver<'_> {
    pub fn is_app_script(&self, path: &str) -> bool {
        self.twig.is_some_and(|twig| twig.is_app_script(path))
    }

    pub fn script_context(&self, path: &str, node: &SyntaxNode) -> Option<Rc<ScriptContext>> {
        if let Some(invocation) = &self.invocation {
            return invocation.script.clone();
        }
        let name = script_hook_name(path)?;
        let key = (name, script_blocks(node));
        if let Some(context) = self.scripts.borrow().get(&key) {
            return context.clone();
        }
        let context = self.resolve_script(&key.0, &key.1).map(Rc::new);
        self.scripts.borrow_mut().insert(key, context.clone());
        context
    }

    fn resolve_script(&self, name: &str, blocks: &[String]) -> Option<ScriptContext> {
        let available = self
            .twig?
            .app_scripts()?
            .services_for_blocks(name, blocks)
            .ok()?;
        if !available.found {
            return None;
        }
        let hook = available
            .hook
            .map_or_else(Type::unknown, |hook| Type::named(&hook.class, vec![]));
        let mut fields = Vec::with_capacity(available.services.len());
        for (key, factory) in available.services {
            let ty = if !factory.implementation.is_empty() {
                Type::named(&factory.implementation, vec![])
            } else {
                self.cached_php_member_type(&Type::named(&factory.class, vec![]), "factory")
            };
            fields.push(ShapeField::new(&key, ty));
        }
        Some(ScriptContext {
            hook,
            services: Type::object_shape(fields, false),
        })
    }

    pub(crate) fn script_variable_type(
        &self,
        path: &str,
        root: &SyntaxNode,
        anchor: &SyntaxNode,
        name: &str,
    ) -> Option<Type> {
        if !matches!(name, "hook" | "services") {
            return None;
        }
        let context = self.script_context(path, anchor)?;
        // Shopware's generated ServiceStubs describes every possible facade.
        // Specialize that hint, but keep deliberate user type overrides.
        if let Some(declared) = self.declarations_for(root).get(name)
            && !(name == "services"
                && declared.ty.name() == r"Shopware\Core\Framework\Script\ServiceStubs")
        {
            return None;
        }
        match name {
            "hook"
                if !anchor.ancestors().any(|a| {
                    a.kind() == TWIG_MACRO
                        || matches!(
                            crate::inference::scoped_hash_binding(&a, anchor, name),
                            Some(crate::inference::ScopedBinding::Global)
                        )
                }) =>
            {
                Some(context.hook.clone())
            }
            "services" => Some(context.services.clone()),
            _ => None,
        }
    }

    /// A root reference, excluding member names and shadowing Twig bindings.
    pub fn script_variable_at(
        &self,
        path: &str,
        root: &SyntaxNode,
        node: &SyntaxNode,
    ) -> Option<Type> {
        if !path.contains("scripts") || !is_variable_use(node) {
            return None;
        }
        self.visible_script_variable(path, root, node, &literal_name(node).0)
            .filter(|ty| !ty.is_unknown())
    }

    pub fn visible_script_variable(
        &self,
        path: &str,
        root: &SyntaxNode,
        anchor: &SyntaxNode,
        name: &str,
    ) -> Option<Type> {
        let ty = self.script_variable_type(path, root, anchor, name)?;
        if shadowed(&self.sets_for(root), anchor, name)
            || (name == "hook"
                && anchor.ancestors().any(|scope| {
                    crate::inference::scoped_hash_binding(&scope, anchor, name).is_some()
                }))
        {
            return None;
        }
        Some(ty)
    }

    pub fn script_facade(
        &self,
        path: &str,
        node: &SyntaxNode,
        receiver: &Type,
        name: &str,
    ) -> Option<Type> {
        if receiver.kind() != Kind::ObjectShape
            || self.script_context(path, node)?.services != *receiver
        {
            return None;
        }
        receiver
            .fields()
            .iter()
            .find(|field| field.name.as_str() == name)
            .map(|field| field.ty.clone())
    }

    pub fn script_class(&self, ty: &Type) -> Option<Symbol> {
        if ty.kind() != Kind::Object || ty.name().is_empty() {
            return None;
        }
        self.php?.find_class(ty.name())
    }
}

fn shadowed(sets: &SetIndex, node: &SyntaxNode, name: &str) -> bool {
    crate::LoopBinding::enclosing(node, name).is_some()
        || crate::undefined::is_bound_around(node, name)
        || sets.get(name).is_some_and(|bindings| {
            !crate::locals::visible_sets(bindings, node, name)
                .0
                .is_empty()
        })
}

/// Direct reads of services.<name>, excluding lookalikes in text, string
/// literals and scopes that bind their own services variable.
pub fn script_service_accesses(root: &SyntaxNode) -> impl Iterator<Item = SyntaxNode> + '_ {
    let sets = crate::inference::set_index(root);
    query::iterate_nodes(root, &[TWIG_ACCESSOR]).filter_map(move |accessor| {
        let operand = crate::macros::direct_child(&accessor, TWIG_OPERAND)?;
        let receiver = crate::php_access::first_twig_child(&operand)?;
        if receiver.kind() != TWIG_LITERAL_NAME
            || literal_name(&receiver).0 != "services"
            || receiver
                .ancestors()
                .any(|a| matches!(a.kind(), TWIG_VERBATIM | HTML_COMMENT))
            || shadowed(&sets, &receiver, "services")
        {
            return None;
        }
        crate::accessor_member_name_node(&accessor)
    })
}
