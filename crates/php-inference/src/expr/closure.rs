//! Closures and arrow functions.

use swlsp_parser_php::query;
use swlsp_parser_php::syntax::*;
use swlsp_php_semantic::{Symbol, TypeSource};
use swlsp_php_types::{CallableParameter, Kind, Type};
use swlsp_syntax::SyntaxNode;
use swlsp_textutil::eq_ignore_case;

use crate::analyzer::Fs;
use crate::env::Env;
use crate::syntax::{
    contains_direct_yield, has_direct_token, has_direct_token_text, last_node, start,
};
use crate::types_util::join_types;

impl Fs<'_, '_, '_> {
    pub(crate) fn infer_arrow_function(
        &mut self,
        node: &SyntaxNode,
        env: &Env,
        parameter_types: &[Type],
    ) -> Type {
        let closure_env = env.fork();
        if let Some(bound) = self.bound_this(node, env) {
            closure_env.set("$this", bound);
        }
        let parameters = self.callable_parameters(node, &closure_env, parameter_types);
        let mut result = self.infer_opt(last_node(node).as_ref(), &closure_env);
        let declared = query::method_return_type(node);
        if !declared.is_empty() {
            result = self.parse_native_type(&declared, start(node));
        }
        Type::callable(parameters, result)
    }

    pub(crate) fn infer_closure(
        &mut self,
        node: &SyntaxNode,
        env: &Env,
        parameter_types: &[Type],
    ) -> Type {
        let closure_env = Env::new(0);
        if !has_direct_token_text(node, "static")
            && let Some(value) = self.bound_this(node, env).or_else(|| env.get("$this"))
        {
            closure_env.set("$this", value);
        }
        // Direct variable children are the `use` list; `&` before one makes
        // it a reference the body writes through.
        let mut by_reference = Vec::new();
        let mut pending_reference = false;
        for element in node.children_with_tokens() {
            match element {
                swlsp_syntax::rowan::NodeOrToken::Token(token) => {
                    pending_reference = token.kind() == TK_AMPERSAND;
                }
                swlsp_syntax::rowan::NodeOrToken::Node(captured) => {
                    if captured.kind() == PHP_VARIABLE {
                        let name = query::variable_key(&captured);
                        if pending_reference {
                            by_reference.push(name.clone());
                        }
                        if let Some(value) = env.get(&name) {
                            closure_env.set(&name, value);
                        }
                    }
                    pending_reference = false;
                }
            }
        }
        let parameters = self.callable_parameters(node, &closure_env, parameter_types);
        let mut declared = Type::UNKNOWN;
        let source = query::method_return_type(node);
        if !source.is_empty() {
            declared = self.parse_native_type(&source, start(node));
        }
        let symbol = Symbol {
            return_type: declared.clone(),
            ..Symbol::default()
        };
        let relations = self.relations;
        let returns = {
            let mut nested = self.nested(symbol);
            if let Some(body) = query::direct_child(node, PHP_BLOCK) {
                nested.generator = contains_direct_yield(&body);
                let flow = nested.analyze_block(&body, &closure_env);
                // Whatever the body assigns to a reference is what the
                // variable may hold once the closure has run.
                for name in &by_reference {
                    if let Some(inner) = flow.env.get(name) {
                        let value = match env.get(name) {
                            Some(outer) => relations.join(&outer, &inner),
                            None => inner,
                        };
                        env.set(name, value);
                    }
                }
            }
            std::mem::take(&mut nested.returns)
        };
        let mut result = join_types(relations, &returns);
        if !declared.is_unknown() {
            result = declared;
        }
        Type::callable(parameters, result)
    }

    /// The type of `$this` in a closure that is bound where it is written:
    /// `Closure::bind(function () {}, $object)`, `(function () {})->bindTo($object)`
    /// and `(function () {})->call($object)`. `None` when it is not bound
    /// there, unknown when it is bound to something that is no object.
    fn bound_this(&mut self, node: &SyntaxNode, env: &Env) -> Option<Type> {
        let mut closure = node.clone();
        let mut parent = closure.parent()?;
        while parent.kind() == PHP_PARENTHESIZED {
            closure = parent;
            parent = closure.parent()?;
        }
        let position = if parent.kind() == PHP_MEMBER_CALL {
            let method = query::call_method_name(&parent);
            if query::call_receiver(&parent).as_ref() != Some(&closure)
                || !(eq_ignore_case(&method, "bindTo") || eq_ignore_case(&method, "call"))
            {
                return None;
            }
            0
        } else {
            if !matches!(parent.kind(), PHP_ARGUMENT | PHP_NAMED_ARGUMENT) {
                return None;
            }
            let call = query::call_at(&parent)?;
            if call.kind() != PHP_SCOPED_CALL
                || !eq_ignore_case(&query::call_method_name(&call), "bind")
            {
                return None;
            }
            let is_closure = match query::argument_name(&parent).as_str() {
                "" => query::argument_index(&call, &closure) == Some(0),
                name => name == "closure",
            };
            let class = query::call_receiver(&call).filter(|class| class.kind() == PHP_NAME)?;
            let class = self
                .name_context_at(start(&class))
                .resolve_class(&query::name_value(&class));
            if !is_closure || !eq_ignore_case(class.trim_start_matches('\\'), "Closure") {
                return None;
            }
            parent = call;
            1
        };
        let arguments: Vec<SyntaxNode> = query::arguments(&parent).collect();
        let object = arguments
            .iter()
            .position(|argument| query::argument_name(argument) == "newThis")
            .or_else(|| {
                arguments
                    .get(position)
                    .filter(|argument| query::argument_name(argument).is_empty())
                    .map(|_| position)
            })
            .and_then(|index| query::argument_expression(&parent, index));
        let bound = self.infer_opt(object.as_ref(), env);
        Some(if bound.kind() == Kind::Null {
            Type::UNKNOWN
        } else {
            bound
        })
    }

    fn callable_parameters(
        &mut self,
        node: &SyntaxNode,
        env: &Env,
        parameter_types: &[Type],
    ) -> Vec<CallableParameter> {
        let mut result = Vec::new();
        for parameter in query::parameters(node) {
            let name = query::parameter_name(&parameter);
            let mut value =
                self.parse_native_type(&query::parameter_type(&parameter), start(&parameter));
            let variadic = has_direct_token(&parameter, TK_ELLIPSIS);
            // The context (the array a callback iterates) refines the
            // parameter only where it fits the declared type; a declared type
            // the context contradicts wins.
            let contextual = if variadic {
                let remaining = parameter_types.get(result.len()..).unwrap_or(&[]);
                if remaining.is_empty() || remaining.iter().any(Type::is_unknown) {
                    None
                } else if remaining.len() == 1 {
                    Some(remaining[0].clone())
                } else {
                    Some(Type::union(remaining.iter().cloned()))
                }
            } else {
                parameter_types.get(result.len()).cloned()
            };
            if let Some(contextual) = contextual
                && !contextual.is_unknown()
                && (value.is_unknown() || self.relations.is_subtype(&contextual, &value))
            {
                value = contextual;
            }
            // Keep the contextual type available at the declaration even
            // if the callback never reads this parameter.
            if !parameter_types.is_empty() && !value.is_unknown() {
                self.record(&parameter, &value, TypeSource::Signature, "");
            }
            env.set(&name, value.clone());
            result.push(CallableParameter {
                name: name.as_str().into(),
                ty: value,
                optional: query::parameter_optional(&parameter),
                variadic,
                by_reference: false,
            });
        }
        result
    }
}
