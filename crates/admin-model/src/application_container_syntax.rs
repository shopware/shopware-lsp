//! `Shopware.Application.getContainer(...)` members.

use crate::*;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ApplicationContainer {
    pub name: String,
    pub interface_name: String,
    pub description: String,
}

const APPLICATION_CONTAINERS: &[(&str, &str, &str)] = &[
    ("factory", "FactoryContainer", "Administration factories"),
    ("service", "ServiceContainer", "Administration services"),
    ("init", "InitContainer", "Administration initializers"),
    (
        "init-pre",
        "InitPreContainer",
        "pre-initialization services",
    ),
    (
        "init-post",
        "InitPostContainer",
        "post-initialization services",
    ),
];

fn application_container(entry: &(&str, &str, &str)) -> ApplicationContainer {
    ApplicationContainer {
        name: entry.0.to_owned(),
        interface_name: entry.1.to_owned(),
        description: entry.2.to_owned(),
    }
}

/// The statically supported `getContainer` names.
pub fn application_containers() -> Vec<ApplicationContainer> {
    APPLICATION_CONTAINERS
        .iter()
        .map(application_container)
        .collect()
}

pub fn application_container_named(name: &str) -> Option<ApplicationContainer> {
    APPLICATION_CONTAINERS
        .iter()
        .find(|entry| entry.0 == name)
        .map(application_container)
}

/// Whether the cursor is in the static name argument of
/// `Application.getContainer(...)`.
pub fn is_application_container_name_reference(node: &SyntaxNode) -> bool {
    if jsquery::string_at(node).is_none() || jsquery::string_argument_index(node) != Some(0) {
        return false;
    }
    is_application_container_call_name(&jsquery::call_name(node).unwrap_or_default())
}

/// A direct member accessed from `Application.getContainer(...)`; returns
/// the container and member names.
pub fn javascript_application_container_member(node: &SyntaxNode) -> Option<(String, String)> {
    javascript_application_container_member_impl(node, None)
}

pub fn javascript_application_container_member_impl(
    node: &SyntaxNode,
    analysis: Option<&JavaScriptDocumentAnalysis>,
) -> Option<(String, String)> {
    let member = jsquery::member_expression_at(node)?;
    let mut children = member.children();
    let receiver = children.next()?;
    if *node != member && javascript_node_within(node, &receiver) {
        return None;
    }
    let container_name = application_container_receiver_name(&receiver, analysis)?;
    let mut member_name = String::new();
    for child in children {
        if child.kind() == jssyntax::JS_IDENTIFIER {
            member_name = child.text_string().trim().to_owned();
        }
    }
    Some((container_name, member_name))
}

/// The identifier owned by a recognized direct container-member access.
pub fn javascript_application_container_member_name_node(node: &SyntaxNode) -> Option<SyntaxNode> {
    javascript_application_container_member_name_node_impl(node, None)
}

pub fn javascript_application_container_member_name_node_impl(
    node: &SyntaxNode,
    analysis: Option<&JavaScriptDocumentAnalysis>,
) -> Option<SyntaxNode> {
    let (_, name) = javascript_application_container_member_impl(node, analysis)?;
    if name.is_empty() {
        return None;
    }
    let member = jsquery::member_expression_at(node)?;
    let mut result = None;
    for child in member.children().skip(1) {
        if child.kind() == jssyntax::JS_IDENTIFIER && child.text_string().trim() == name {
            result = Some(child);
        }
    }
    result
}

pub fn javascript_node_within(node: &SyntaxNode, ancestor: &SyntaxNode) -> bool {
    node.ancestors().any(|current| current == *ancestor)
}

fn application_container_receiver_name(
    receiver: &SyntaxNode,
    analysis: Option<&JavaScriptDocumentAnalysis>,
) -> Option<String> {
    if receiver.kind() == jssyntax::JS_CALL_EXPRESSION {
        return application_container_call_value(receiver);
    }
    if receiver.kind() != jssyntax::JS_IDENTIFIER {
        return None;
    }
    let identifier = jsquery::identifier_text(receiver).unwrap_or_default();
    if identifier.is_empty() {
        return None;
    }
    let root = receiver
        .ancestors()
        .last()
        .unwrap_or_else(|| receiver.clone());
    let initializer =
        visible_javascript_const_initializer_indexed(receiver, &identifier, &root, analysis)?;
    let parsed = swlsp_parser_js::parse(&initializer).root();
    jsquery::iter_calls(&parsed, &[]).find_map(|call| application_container_call_value(&call))
}

pub fn application_container_const_alias_names(
    root: &SyntaxNode,
    analysis: Option<&JavaScriptDocumentAnalysis>,
) -> HashSet<String> {
    let mut result = HashSet::new();
    let owned;
    let declarations: &[SyntaxNode] = match analysis {
        Some(analysis) => analysis.nodes_of_kind(jssyntax::JS_VARIABLE_DECLARATION),
        None => {
            owned = jsquery::nodes(root, &[jssyntax::JS_VARIABLE_DECLARATION]);
            &owned
        }
    };
    for declaration in declarations {
        let initializer = match analysis {
            Some(analysis) => analysis.const_initializer(declaration),
            None => direct_component_const_initializer(&declaration.text_string()),
        };
        let Some((name, initializer)) = initializer else {
            continue;
        };
        if !initializer.contains("getContainer") {
            continue;
        }
        let parsed = swlsp_parser_js::parse(&initializer).root();
        if jsquery::iter_calls(&parsed, &[])
            .any(|call| application_container_call_value(&call).is_some())
        {
            result.insert(name);
        }
    }
    result
}

pub fn potential_application_container_member(
    member: &SyntaxNode,
    aliases: &HashSet<String>,
) -> bool {
    if member.kind() != jssyntax::JS_MEMBER_EXPRESSION {
        return false;
    }
    let Some(receiver) = member.children().next() else {
        return false;
    };
    if receiver.kind() == jssyntax::JS_CALL_EXPRESSION {
        return is_application_container_call_name(
            &jsquery::call_name(&receiver).unwrap_or_default(),
        );
    }
    !aliases.is_empty()
        && receiver.kind() == jssyntax::JS_IDENTIFIER
        && aliases.contains(&jsquery::identifier_text(&receiver).unwrap_or_default())
}

pub fn application_container_call_value(call: &SyntaxNode) -> Option<String> {
    if !is_application_container_call_name(&jsquery::call_name(call).unwrap_or_default()) {
        return None;
    }
    let name = jsquery::string_argument(call, 0)
        .map(|literal| jsquery::string_value(&literal))
        .unwrap_or_default();
    application_container_named(&name)?;
    Some(name)
}

pub fn is_application_container_call_name(name: &str) -> bool {
    matches!(
        name,
        "Application.getContainer"
            | "Shopware.Application.getContainer"
            | "this.Application.getContainer"
            | "this.getContainer"
    )
}
