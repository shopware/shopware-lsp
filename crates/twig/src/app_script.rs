//! Shopware renders a script with a hook argument and a hook-specific
//! services global. Function hooks can differ between blocks in one file.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use swlsp_parser_twig::{query, syntax::*};
use swlsp_php_semantic::Symbol;
use swlsp_php_types::{Kind, ShapeField, Type};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};

use crate::macros::direct_child;
use crate::{
    HashArgument, PhpAccessResolver, hash_arguments, inference::SetIndex, is_variable_use,
    macros::literal_name,
};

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
        if !self.is_app_script(path) {
            return None;
        }
        let key = (path.to_owned(), script_blocks(node));
        if let Some(context) = self.scripts.borrow().get(&key) {
            return context.clone();
        }
        let scripts = self.twig?.app_scripts()?;
        let context = scripts
            .hook_for_script(path)
            .ok()
            .flatten()
            .and_then(|name| self.resolve_script(&name, &key.1))
            .map(Rc::new);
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

    pub(crate) fn script_debug_type(&self, path: &str) -> Option<Type> {
        // ScriptExecutor registers this global independently of the hook.
        const DEBUG: &str = r"Shopware\Core\Framework\Script\Debugging\Debug";
        if !self.is_app_script(path) || self.snapshot().classes(DEBUG).is_empty() {
            return None;
        }
        Some(Type::named(DEBUG, vec![]))
    }

    pub(crate) fn script_variable_type(
        &self,
        path: &str,
        root: &SyntaxNode,
        anchor: &SyntaxNode,
        name: &str,
    ) -> Option<Type> {
        if name == "debug" {
            return self
                .script_debug_type(path)
                .filter(|_| !self.declarations_for(root).contains_key(name));
        }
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

mod response;
mod writer;
pub use response::UnusedResponse;
pub use writer::{
    InvalidWriterInput, WriterInput, WriterPayloads, WriterRow, WriterTarget,
    script_writer_payloads,
};

pub struct ScriptServiceAccess {
    pub member: SyntaxNode,
    pub unused_response: Option<UnusedResponse>,
    pub call: Option<ScriptServiceCall>,
}

/// Only direct calls on the corresponding unshadowed service. Computed
/// arguments stay opaque, including calls nested in unrelated arguments.
pub enum ScriptServiceCall {
    ConfigKey(SyntaxNode),
    ConfigRead(SyntaxNode),
    Entity {
        literal: SyntaxNode,
        criteria: Option<SyntaxNode>,
        write: Option<String>,
    },
    Sync(Vec<SyntaxNode>),
}

fn method(call: &SyntaxNode) -> Option<(SyntaxNode, SyntaxNode)> {
    let method = direct_child(call, TWIG_OPERAND)?.first_child()?;
    let name = crate::accessor_member_name_node(&method)?;
    let receiver = direct_child(&method, TWIG_OPERAND)?.first_child()?;
    Some((receiver, name))
}

fn service_call(
    sets: &SetIndex,
    member: &SyntaxNode,
    accessor: &SyntaxNode,
) -> Option<ScriptServiceCall> {
    let call = query::function_call_at(member)?;
    let (receiver, name) = method(&call)?;
    if receiver != *accessor {
        return None;
    }
    let service = literal_name(member).0;
    let method = literal_name(&name).0;
    let complete =
        || direct_child(&call, TWIG_ARGUMENTS)?.child_token_of_kind(TK_CLOSE_PARENTHESIS);
    match (service.as_str(), method.as_str()) {
        ("config", "app") => Some(ScriptServiceCall::ConfigKey(config_argument(&call)?)),
        ("config", "get") => {
            complete()?;
            query::call_argument(&call, 0, "key")?;
            Some(ScriptServiceCall::ConfigRead(name))
        }
        ("writer", "sync") => {
            complete()?;
            let payload = query::call_argument(&call, 0, "payload")?;
            Some(ScriptServiceCall::Sync(collection_hashes(sets, payload)?))
        }
        ("repository" | "store" | "writer", _) => {
            let literal = crate::script_repository::entity_argument(&call)?;
            let mut criteria = None;
            let mut write = None;
            if service == "repository" {
                criteria = query::call_argument(&call, 1, "criteria").and_then(|value| {
                    crate::script_repository::criteria_hash_expression(sets, value)
                });
            } else if service == "writer"
                && complete().is_some()
                && let Some(payload) = query::call_argument(&call, 1, "payload")
                && !crate::literal_value::assigned_value(sets, payload).is_some_and(|(_, node)| {
                    crate::literal_value::collection_empty(&node) == Some(true)
                })
            {
                write = Some(method);
            }
            Some(ScriptServiceCall::Entity {
                literal,
                criteria,
                write,
            })
        }
        _ => None,
    }
}

/// Sync operations and writer rows can be supplied as a list or a keyed map.
/// Only take the direct values of the collection.
fn collection_hashes(sets: &SetIndex, expression: SyntaxNode) -> Option<Vec<SyntaxNode>> {
    use crate::literal_value::{assigned_value, literal_properties};
    let (_, collection) = assigned_value(sets, expression)?;
    let values: Vec<_> = match collection.kind() {
        TWIG_LITERAL_ARRAY => {
            query::list_items(&direct_child(&collection, TWIG_LITERAL_ARRAY_INNER)?)
                .filter(|node| node.kind() == TWIG_EXPRESSION)
                .collect()
        }
        TWIG_LITERAL_HASH => literal_properties(&collection)?
            .into_values()
            .filter_map(|property| property.value)
            .collect(),
        _ => return None,
    };
    Some(
        values
            .into_iter()
            .filter_map(|value| {
                let (_, node) = assigned_value(sets, value)?;
                (node.kind() == TWIG_LITERAL_HASH).then_some(node)
            })
            .collect(),
    )
}

/// Direct reads of services.<name>, excluding lookalikes in text, string
/// literals and scopes that bind their own services variable.
pub fn script_service_accesses(
    root: &SyntaxNode,
) -> impl Iterator<Item = ScriptServiceAccess> + '_ {
    let sets = crate::inference::set_index(root);
    query::iterate_nodes(root, &[TWIG_ACCESSOR]).filter_map(move |accessor| {
        let member = service_member(&accessor, &sets)?;
        let unused_response = response::unused(root, &member, &sets);
        let call = service_call(&sets, &member, &accessor);
        Some(ScriptServiceAccess {
            call,
            member,
            unused_response,
        })
    })
}

fn service_member(accessor: &SyntaxNode, sets: &SetIndex) -> Option<SyntaxNode> {
    let receiver = crate::macros::direct_child(accessor, TWIG_OPERAND)?.first_child()?;
    if receiver.kind() != TWIG_LITERAL_NAME
        || literal_name(&receiver).0 != "services"
        || receiver
            .ancestors()
            .any(|a| matches!(a.kind(), TWIG_VERBATIM | HTML_COMMENT))
        || shadowed(sets, &receiver, "services")
    {
        return None;
    }
    crate::accessor_member_name_node(accessor)
}

fn config_argument(call: &SyntaxNode) -> Option<SyntaxNode> {
    let argument = query::call_argument(call, 0, "key")?;
    let literal = crate::macros::direct_child(&argument, TWIG_LITERAL_STRING)?;
    query::string_is_static(&literal).then_some(literal)
}

/// Only the key of services.config.app(), never the sales channel argument
/// or a locally bound service object.
pub fn script_config_key_at(node: &SyntaxNode) -> Option<SyntaxNode> {
    let literal = query::literal_string_at(node)?;
    let call = query::function_call_at(&literal)?;
    let (receiver, method) = method(&call)?;
    if literal_name(&method).0 != "app" || config_argument(&call)? != literal {
        return None;
    }
    let root = call.ancestors().last()?;
    let member = service_member(&receiver, &crate::inference::set_index(&root))?;
    (literal_name(&member).0 == "config").then_some(literal)
}

/// A response redirect passes a Symfony route name, even before the hook's
/// service factory has been resolved. Local bindings take precedence.
pub fn script_route_parameter(path: &str, call: &SyntaxNode) -> Option<&'static str> {
    if !path.contains("scripts") || !is_script_path(path) {
        return None;
    }
    response_call(call, "redirect", &OnceCell::new()).then_some("route")
}

fn response_call(call: &SyntaxNode, expected: &str, bindings: &OnceCell<SetIndex>) -> bool {
    let Some(receiver) = method_receiver(call, expected) else {
        return false;
    };
    let Some(root) = call.ancestors().last() else {
        return false;
    };
    let sets = bindings.get_or_init(|| crate::inference::set_index(&root));
    is_response_service(&receiver, sets)
}

fn method_receiver(call: &SyntaxNode, expected: &str) -> Option<SyntaxNode> {
    let (receiver, name) = method(call)?;
    (literal_name(&name).0 == expected).then_some(receiver)
}

fn is_response_service(receiver: &SyntaxNode, sets: &SetIndex) -> bool {
    service_member(receiver, sets).is_some_and(|node| literal_name(&node).0 == "response")
}

/// The inputs a response passes to its view, following a uniquely assigned
/// map. `None` means that the map is opaque or `call` renders no response.
/// The view never sees the variables of the script itself.
pub(crate) fn render_arguments(call: &SyntaxNode, sets: &SetIndex) -> Option<Vec<HashArgument>> {
    let receiver = method_receiver(call, "render")?;
    if !is_response_service(&receiver, sets) {
        return None;
    }
    let Some(parameters) = query::call_argument(call, 1, "parameters") else {
        // Only a lone view argument proves that the call passes no inputs.
        let arguments = direct_child(call, TWIG_ARGUMENTS)?;
        arguments.child_token_of_kind(TK_CLOSE_PARENTHESIS)?;
        return (query::list_items(&arguments).count() == 1).then(Vec::new);
    };
    let (_, map) = crate::literal_value::assigned_value(sets, parameters)?;
    if map.kind() != TWIG_LITERAL_HASH {
        return None;
    }
    hash_arguments(&map)
}

/// Render takes a Storefront view, unlike the private paths in script imports.
pub(crate) fn render_view(call: &SyntaxNode, bindings: &OnceCell<SetIndex>) -> Option<SyntaxNode> {
    if !response_call(call, "render", bindings) {
        return None;
    }
    let argument = query::call_argument(call, 0, "view")?;
    let literal = direct_child(&argument, TWIG_LITERAL_STRING)?;
    query::string_is_static(&literal).then_some(literal)
}

impl crate::TwigIndexer {
    pub fn script_render_view_at(&self, path: &str, node: &SyntaxNode) -> Option<SyntaxNode> {
        if !self.is_app_script(path) {
            return None;
        }
        let literal = query::literal_string_at(node)?;
        let call = query::function_call_at(&literal)?;
        (render_view(&call, &OnceCell::new())? == literal).then_some(literal)
    }
}
