//! Repositories fetched from the container, as plugin lifecycle code and
//! tests do: `$container->get('product.repository')`. The service ID names
//! the entity, also through a variable or property assigned exactly once.
use swlsp_parser_php::{query as php, syntax::*};
use swlsp_php_resolver::NameContext;
use swlsp_shopware_dal::Definition;
use swlsp_syntax::SyntaxNode;

use super::this_property;
use crate::diagnostics::common::{local_call_argument, unwrap_php_parentheses};

/// The service ID a receiver was fetched by, if it is a repository's.
pub(super) fn repository_id(
    receiver: &SyntaxNode,
    definitions: &[Definition],
    names: &NameContext,
) -> Option<String> {
    let receiver = unwrap_php_parentheses(receiver);
    let call = if receiver.kind() == PHP_MEMBER_CALL {
        receiver
    } else {
        unwrap_php_parentheses(&only_value(&receiver)?)
    };
    if call.kind() != PHP_MEMBER_CALL || php::call_method_name(&call) != "get" {
        return None;
    }
    let id = service_id(&local_call_argument(&call, "id", 0)?, definitions, names)?;
    id.ends_with(".repository").then_some(id)
}

/// The value of a local variable or own property written in one place.
fn only_value(target: &SyntaxNode) -> Option<SyntaxNode> {
    let mut values = match target.kind() {
        PHP_VARIABLE => {
            let function = php::function_like_at(target)?;
            let name = php::variable_key(target);
            if php::parameters(&function).any(|p| php::parameter_name(&p) == name) {
                return None;
            }
            php::nodes(&function, &[PHP_VARIABLE])
                .into_iter()
                .filter(|node| {
                    php::variable_key(node) == name
                        && php::variable_is_write(node)
                        && php::function_like_at(node).as_ref() == Some(&function)
                })
                .map(|node| assigned(&node))
                .collect::<Vec<_>>()
        }
        PHP_MEMBER_ACCESS => {
            let property = this_property(target)?;
            php::nodes(&php::class_at(target)?, &[PHP_ASSIGNMENT_EXPRESSION])
                .into_iter()
                .filter_map(|write| write.first_child())
                .filter(|node| this_property(node).as_ref() == Some(&property))
                .map(|node| assigned(&node))
                .collect()
        }
        _ => return None,
    };
    let value = values.pop()?;
    values.is_empty().then_some(value)?
}

fn assigned(target: &SyntaxNode) -> Option<SyntaxNode> {
    let write = target.parent()?;
    if write.kind() != PHP_ASSIGNMENT_EXPRESSION {
        return None;
    }
    php::assignment_value(&write)
}

/// `'tax.repository'` or `TaxDefinition::ENTITY_NAME . '.repository'`.
fn service_id(
    value: &SyntaxNode,
    definitions: &[Definition],
    names: &NameContext,
) -> Option<String> {
    if value.kind() == PHP_STRING {
        return Some(php::string_value(value));
    }
    if value.kind() != PHP_BINARY_EXPRESSION {
        return None;
    }
    let mut parts = value.children();
    let (constant, suffix) = (parts.next()?, parts.next()?);
    if parts.next().is_some()
        || suffix.kind() != PHP_STRING
        || !matches!(constant.kind(), PHP_MEMBER_ACCESS | PHP_SCOPED_ACCESS)
    {
        return None;
    }
    let class = php::scoped_access_class(&constant, "ENTITY_NAME");
    if class.is_empty() {
        return None;
    }
    let class = names.resolve_class(&class);
    let definition = definitions.iter().find(|definition| {
        definition
            .fully_qualified_class
            .trim_start_matches('\\')
            .eq_ignore_ascii_case(class.trim_start_matches('\\'))
    })?;
    Some(format!("{}{}", definition.name, php::string_value(&suffix)))
}
