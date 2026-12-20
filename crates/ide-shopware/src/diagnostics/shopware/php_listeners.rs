//! Route guards in Symfony kernel listeners. Resolve imports from the live
//! PHP document even when a standalone plugin has no Symfony installation.
use swlsp_parser_php::{query as phpquery, syntax::*};
use swlsp_php_semantic::NameKind;
use swlsp_shopware::ResolvedVersion;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};
use swlsp_textutil::{eq_ignore_case, lowercase};

use super::php_preflight::REPOSITORY_WRITERS;
use super::php_semantic::{ENTITY_REPOSITORY_CLASS, Run, SHOPWARE_PHP_ROUTE_LISTENER_CODE};
use super::util::equal_php_name;
use crate::diagnostics::common::{local_call_argument, unwrap_php_parentheses};

const EVENT_LISTENER: &str = r"Symfony\Component\EventDispatcher\Attribute\AsEventListener";
const KERNEL_EVENTS: &str = r"Symfony\Component\HttpKernel\KernelEvents";
const ARGUMENTS: &str = "kernel.controller_arguments";

// Event name, KernelEvents constant and Symfony event class.
const EVENTS: [(&str, &str, &str); 4] = [
    (
        "kernel.request",
        "REQUEST",
        r"Symfony\Component\HttpKernel\Event\RequestEvent",
    ),
    (
        "kernel.response",
        "RESPONSE",
        r"Symfony\Component\HttpKernel\Event\ResponseEvent",
    ),
    (
        "kernel.controller",
        "CONTROLLER",
        r"Symfony\Component\HttpKernel\Event\ControllerEvent",
    ),
    (
        ARGUMENTS,
        "CONTROLLER_ARGUMENTS",
        r"Symfony\Component\HttpKernel\Event\ControllerArgumentsEvent",
    ),
];

impl Run<'_> {
    /// Only listeners that do no work outside one named route qualify.
    pub(super) fn check_route_listeners(&mut self, class: &SyntaxNode, minimum: ResolvedVersion) {
        let methods = phpquery::methods(class);
        // (method, event) pairs, the method in lower case.
        let mut listeners: Vec<(String, &'static str)> = Vec::new();
        for attribute in class_attributes(class) {
            if let Some(listener) = self.class_listener(&attribute, &methods) {
                listeners.push(listener);
            }
        }
        for method in &methods {
            let name = phpquery::method_name(method);
            for attribute in phpquery::attributes(method) {
                if !self.is_event_listener_attribute(&attribute) {
                    continue;
                }
                let event = match local_call_argument(&attribute, "event", 0) {
                    Some(explicit) => self.route_event(Some(explicit)),
                    None => self.parameter_event(method),
                };
                if let Some(event) = event {
                    listeners.push((lowercase(&name), event));
                }
            }
            if eq_ignore_case(&name, "getSubscribedEvents") {
                self.subscribed_events(method, &mut listeners);
            }
        }
        if listeners.is_empty() {
            return;
        }
        for method in &methods {
            let name = lowercase(&phpquery::method_name(method));
            let Some((_, event)) = listeners.iter().find(|(listener, _)| *listener == name) else {
                continue;
            };
            let Some(route) = required_route(method) else {
                continue;
            };
            let Some(message) = self.route_advice(method, event, &route, minimum) else {
                continue;
            };
            let range = phpquery::direct_child(method, PHP_NAME).map_or_else(
                || method.range_trimmed_trivia(),
                |name| name.range_trimmed_trivia(),
            );
            self.add(SHOPWARE_PHP_ROUTE_LISTENER_CODE, range, message);
        }
    }

    /// Symfony infers a missing event from the named method or __invoke.
    /// For an explicit event it first looks for e.g. onKernelRequest.
    fn class_listener(
        &self,
        attribute: &SyntaxNode,
        methods: &[SyntaxNode],
    ) -> Option<(String, &'static str)> {
        if !self.is_event_listener_attribute(attribute) {
            return None;
        }
        let event = match local_call_argument(attribute, "event", 0) {
            Some(explicit) => Some(self.route_event(Some(explicit))?),
            None => None,
        };
        let name = match local_call_argument(attribute, "method", 1) {
            Some(method) => lowercase(&self.expression_strings(Some(&method)).into_iter().next()?),
            None => event
                .map(|event| format!("on{}", event.replace(['.', '_'], "")))
                .filter(|name| {
                    methods
                        .iter()
                        .any(|m| eq_ignore_case(&phpquery::method_name(m), name))
                })
                .unwrap_or_else(|| "__invoke".to_owned()),
        };
        let event = event.or_else(|| {
            let method = methods
                .iter()
                .find(|m| eq_ignore_case(&phpquery::method_name(m), &name))?;
            self.parameter_event(method)
        })?;
        Some((name, event))
    }

    fn route_advice(
        &self,
        method: &SyntaxNode,
        event: &str,
        route: &str,
        minimum: ResolvedVersion,
    ) -> Option<String> {
        // Shopware dispatches no per-route controller_arguments event.
        // Moving a write to kernel.controller would still precede validation.
        if event == ARGUMENTS {
            if !self.writes_in_listener(method) {
                return None;
            }
            let advice = if route == "frontend.account.profile.save" && minimum.at_least(6, 5, 0) {
                "For profile fields, use CustomerEvents::MAPPING_CUSTOMER_PROFILE_SAVE after validation"
            } else {
                "For changes that depend on a successful request, use a domain event after validation"
            };
            return Some(format!(
                "This listener writes to a repository before the controller handles {route}. {advice}"
            ));
        }
        if event == "kernel.controller" && !minimum.at_least(6, 6, 10) {
            return None;
        }
        let suffix = event.strip_prefix("kernel.")?;
        Some(format!(
            "Listen to {route}.{suffix} instead of {event}; the listener then only runs for that route"
        ))
    }

    fn writes_in_listener(&self, method: &SyntaxNode) -> bool {
        phpquery::nodes(method, &[PHP_MEMBER_CALL])
            .into_iter()
            .any(|call| {
                let name = lowercase(&phpquery::call_method_name(&call));
                (name == "create" || REPOSITORY_WRITERS.contains(&name.as_str()))
                    && phpquery::function_like_at(&call).as_ref() == Some(method)
                    && phpquery::call_receiver(&call).is_some_and(|receiver| {
                        self.is_instance(&receiver, ENTITY_REPOSITORY_CLASS)
                    })
            })
    }

    fn references_class(&self, name: &SyntaxNode, class: &str) -> bool {
        self.references_in(name.range_trimmed_trivia())
            .filter(|reference| reference.kind == NameKind::Class)
            .flat_map(|reference| reference.qualified_names())
            .any(|candidate| equal_php_name(candidate, class))
    }

    fn is_event_listener_attribute(&self, attribute: &SyntaxNode) -> bool {
        phpquery::direct_child(attribute, PHP_NAME)
            .is_some_and(|name| self.references_class(&name, EVENT_LISTENER))
    }

    fn event_class(&self, name: &SyntaxNode) -> Option<&'static str> {
        EVENTS
            .iter()
            .find(|(_, _, class)| self.references_class(name, class))
            .map(|(event, _, _)| *event)
    }

    fn route_event(&self, expression: Option<SyntaxNode>) -> Option<&'static str> {
        let expression = unwrap_php_parentheses(&expression?);
        if expression.kind() == PHP_MEMBER_ACCESS
            && expression
                .child_token_of_kind(TK_SCOPE_RESOLUTION)
                .is_some()
        {
            let class = expression.children().next()?;
            let member = phpquery::name_value(&expression.children().last()?);
            if eq_ignore_case(&member, "class") {
                return self.event_class(&class);
            }
            if self.references_class(&class, KERNEL_EVENTS) {
                return EVENTS
                    .iter()
                    .find(|(_, constant, _)| member == *constant)
                    .map(|(event, _, _)| *event);
            }
        }
        let names = self.expression_strings(Some(&expression));
        EVENTS
            .iter()
            .find(|(event, _, class)| {
                names
                    .iter()
                    .any(|name| name == event || equal_php_name(name, class))
            })
            .map(|(event, _, _)| *event)
    }

    fn parameter_event(&self, method: &SyntaxNode) -> Option<&'static str> {
        let parameter = phpquery::parameters(method).next()?;
        let ty = phpquery::direct_child(&parameter, PHP_TYPE)?;
        self.event_class(&phpquery::direct_child(&ty, PHP_NAME)?)
    }

    /// The listeners of the array `getSubscribedEvents()` returns.
    fn subscribed_events(&self, method: &SyntaxNode, listeners: &mut Vec<(String, &'static str)>) {
        let Some(array) = phpquery::nodes(method, &[PHP_RETURN_STATEMENT])
            .first()
            .and_then(|statement| statement.children().next())
            .map(|value| unwrap_php_parentheses(&value))
            .filter(|value| value.kind() == PHP_ARRAY)
        else {
            return;
        };
        for item in phpquery::array_items(&array) {
            let (Some(event), Some(value)) = (
                self.route_event(phpquery::array_item_key(&item)),
                phpquery::array_item_value(&item),
            ) else {
                continue;
            };
            // 'method', ['method', priority] or [['method', priority], ...].
            let value = unwrap_php_parentheses(&value);
            let candidates: Vec<_> = if value.kind() == PHP_ARRAY {
                let items: Vec<SyntaxNode> = phpquery::array_items(&value)
                    .iter()
                    .filter_map(phpquery::array_item_value)
                    .map(|value| unwrap_php_parentheses(&value))
                    .collect();
                if items.first().is_some_and(|first| first.kind() == PHP_ARRAY) {
                    items
                        .iter()
                        .filter_map(|listener| phpquery::array_items(listener).into_iter().next())
                        .filter_map(|first| phpquery::array_item_value(&first))
                        .collect()
                } else {
                    items.into_iter().take(1).collect()
                }
            } else {
                vec![value]
            };
            for candidate in candidates {
                listeners.extend(
                    self.expression_strings(Some(&candidate))
                        .into_iter()
                        .map(|method| (lowercase(&method), event)),
                );
            }
        }
    }
}

/// The attributes of the class itself, not of its members.
fn class_attributes(class: &SyntaxNode) -> Vec<SyntaxNode> {
    class
        .children()
        .filter(|child| child.kind() == PHP_ATTRIBUTE_GROUP)
        .flat_map(|group| phpquery::nodes(&group, &[PHP_ATTRIBUTE]))
        .collect()
}

/// Follow only the listener's event, an optional request local and an
/// optional route local. Anything else before the guard could be global work.
fn required_route(method: &SyntaxNode) -> Option<String> {
    let event = phpquery::parameter_name(&phpquery::parameters(method).next()?);
    let block = phpquery::direct_child(method, PHP_BLOCK)?;
    let mut request = None;
    let mut route = None;
    for statement in block.children() {
        if let Some((name, value)) = phpquery::simple_assignment(&statement) {
            let value = unwrap_php_parentheses(&value);
            if name == event || request.as_ref() == Some(&name) || route.is_some() {
                return None;
            }
            if request.is_none() && event_call(&value, &event, "getRequest") {
                request = Some(name);
            } else if is_route_getter(&value, &event, request.as_deref()) {
                route = Some(name);
            } else {
                return None;
            }
            continue;
        }
        let condition = return_guard(&statement)?;
        if condition.kind() == PHP_UNARY_EXPRESSION
            && phpquery::expression_operator(&condition) == "!"
            && event_call(&condition.children().next()?, &event, "isMainRequest")
        {
            continue;
        }
        if condition.kind() != PHP_BINARY_EXPRESSION
            || !matches!(
                phpquery::expression_operator(&condition).as_str(),
                "!==" | "!="
            )
        {
            return None;
        }
        let mut operands = condition.children();
        let left = unwrap_php_parentheses(&operands.next()?);
        let right = unwrap_php_parentheses(&operands.next()?);
        let (value, literal) = if left.kind() == PHP_STRING {
            (right, left)
        } else {
            (left, right)
        };
        if literal.kind() != PHP_STRING {
            return None;
        }
        let name = phpquery::string_value(&literal);
        if name.is_empty() || name.contains('$') || name.chars().any(char::is_whitespace) {
            return None;
        }
        let matched = match route {
            Some(local) => value.kind() == PHP_VARIABLE && phpquery::variable_key(&value) == local,
            None => is_route_getter(&value, &event, request.as_deref()),
        };
        return matched.then_some(name);
    }
    None
}

fn return_guard(statement: &SyntaxNode) -> Option<SyntaxNode> {
    if statement.kind() != PHP_IF_STATEMENT {
        return None;
    }
    let branches = phpquery::conditional_branches(statement);
    let [branch] = branches.as_slice() else {
        return None;
    };
    let mut body = branch.body.clone()?;
    if body.kind() == PHP_BLOCK {
        let mut children = body.children();
        body = children.next()?;
        if children.next().is_some() {
            return None;
        }
    }
    if body.kind() != PHP_RETURN_STATEMENT || body.children().next().is_some() {
        return None;
    }
    Some(unwrap_php_parentheses(branch.condition.as_ref()?))
}

fn event_call(call: &SyntaxNode, event: &str, name: &str) -> bool {
    call.kind() == PHP_MEMBER_CALL
        && eq_ignore_case(&phpquery::call_method_name(call), name)
        && phpquery::arguments(call).next().is_none()
        && phpquery::call_receiver(call).is_some_and(|receiver| {
            receiver.kind() == PHP_VARIABLE && phpquery::variable_key(&receiver) == event
        })
}

fn is_route_getter(expression: &SyntaxNode, event: &str, request: Option<&str>) -> bool {
    let mut call = expression.clone();
    if call.kind() == PHP_CAST_EXPRESSION
        && eq_ignore_case(&phpquery::expression_operator(&call), "(string)")
    {
        let Some(value) = call.children().next() else {
            return false;
        };
        call = unwrap_php_parentheses(&value);
    }
    if call.kind() != PHP_MEMBER_CALL
        || !eq_ignore_case(&phpquery::call_method_name(&call), "get")
        || phpquery::string_argument(&call, 0)
            .is_none_or(|key| phpquery::string_value(&key) != "_route")
    {
        return false;
    }
    // An arbitrary default could itself be the route in the comparison.
    let count = phpquery::arguments(&call).count();
    if count != 1
        && !(count == 2
            && phpquery::string_argument(&call, 1)
                .is_some_and(|arg| phpquery::string_value(&arg).is_empty()))
    {
        return false;
    }
    let Some(bag) = phpquery::call_receiver(&call) else {
        return false;
    };
    if bag.kind() != PHP_MEMBER_ACCESS
        || bag
            .children()
            .last()
            .is_none_or(|name| phpquery::name_value(&name) != "attributes")
    {
        return false;
    }
    bag.children().next().is_some_and(|source| {
        event_call(&source, event, "getRequest")
            || (source.kind() == PHP_VARIABLE
                && request == Some(phpquery::variable_key(&source).as_str()))
    })
}
