//! `Shopware.Utils` member intelligence.

use crate::*;

/// A statically named member rooted at `Shopware.Utils`: the receiver path
/// between `Utils` and the member, and the member name (empty after a
/// trailing dot).
pub fn javascript_shopware_utils_member(node: &SyntaxNode) -> Option<(Vec<String>, String)> {
    javascript_shopware_utils_member_impl(node, None)
}

pub fn javascript_shopware_utils_member_impl(
    node: &SyntaxNode,
    analysis: Option<&JavaScriptDocumentAnalysis>,
) -> Option<(Vec<String>, String)> {
    if let Some(result) = javascript_static_member(node, "Shopware.Utils") {
        return Some(result);
    }
    if let Some(member) = jsquery::member_expression_at(node) {
        return javascript_shopware_utils_alias_member(node, &member, analysis);
    }
    if node.kind() != jssyntax::JS_IDENTIFIER {
        return None;
    }
    let identifier = jsquery::identifier_text(node).unwrap_or_default();
    let mut path = visible_javascript_shopware_utils_binding(
        node,
        &identifier,
        &javascript_root(node),
        analysis,
    )?;
    let name = path.pop()?;
    Some((path, name))
}

pub fn javascript_shopware_utils_member_name_node(node: &SyntaxNode) -> Option<SyntaxNode> {
    javascript_shopware_utils_member_name_node_impl(node, None)
}

pub fn javascript_shopware_utils_member_name_node_impl(
    node: &SyntaxNode,
    analysis: Option<&JavaScriptDocumentAnalysis>,
) -> Option<SyntaxNode> {
    let (_, name) = javascript_shopware_utils_member_impl(node, analysis)?;
    if name.is_empty() {
        return None;
    }
    let Some(member) = jsquery::member_expression_at(node) else {
        return (node.kind() == jssyntax::JS_IDENTIFIER).then(|| node.clone());
    };
    let mut children = member.children();
    children.next()?;
    children
        .filter(|child| {
            child.kind() == jssyntax::JS_IDENTIFIER
                && javascript_trimmed_node_text(child).trim() == name
        })
        .last()
}

/// The `(operation, event name)` of the event-name argument of a public
/// EventBus `on`/`off`/`emit` call.
pub fn javascript_shopware_event_bus_event_at(node: &SyntaxNode) -> Option<(String, String)> {
    javascript_shopware_event_bus_event_at_impl(node, None)
}

pub fn javascript_shopware_event_bus_event_at_impl(
    node: &SyntaxNode,
    analysis: Option<&JavaScriptDocumentAnalysis>,
) -> Option<(String, String)> {
    let literal = jsquery::string_at(node)?;
    if jsquery::string_argument_index(&literal) != Some(0) {
        return None;
    }
    let argument = jsquery::argument(&literal, 0)?;
    let mut expression = single_javascript_expression(&argument)?;
    while expression.kind() == jssyntax::JS_PARENTHESIZED {
        expression = single_javascript_expression(&expression)?;
    }
    if expression != literal {
        return None;
    }
    let callee = jsquery::call_callee(&literal)?;
    let (receiver, member_name) = javascript_shopware_utils_member_impl(&callee, analysis)?;
    if receiver.len() != 1 || receiver[0] != "EventBus" {
        return None;
    }
    match member_name.as_str() {
        "on" | "off" | "emit" => {
            let event_name = jsquery::string_value(&literal);
            if event_name.contains("${") {
                return None;
            }
            Some((member_name, event_name))
        }
        _ => None,
    }
}

/// The only child node of `node`, if it has exactly one.
pub fn single_javascript_expression(node: &SyntaxNode) -> Option<SyntaxNode> {
    let mut children = node.children();
    let expression = children.next()?;
    children.next().is_none().then_some(expression)
}

pub fn javascript_shopware_utils_alias_member(
    node: &SyntaxNode,
    member: &SyntaxNode,
    analysis: Option<&JavaScriptDocumentAnalysis>,
) -> Option<(Vec<String>, String)> {
    let direct_receiver = member.children().next()?;
    if node != member && javascript_node_within(node, &direct_receiver) {
        return None;
    }
    let member_text = javascript_trimmed_node_text(member);
    let alias = leading_javascript_identifier(&member_text);
    if alias.is_empty() {
        return None;
    }
    let base_path = visible_javascript_shopware_utils_binding(
        member,
        &alias,
        &javascript_root(member),
        analysis,
    )?;
    let (segments, incomplete) = javascript_static_expression(&member_text, &alias)?;
    if segments.is_empty() && !incomplete {
        return None;
    }
    let names = static_expression_segment_names(&segments);
    if names.len() != segments.len() {
        return None;
    }
    let mut path = base_path;
    path.extend(names);
    if incomplete {
        return Some((path, String::new()));
    }
    let name = path.pop()?;
    Some((path, name))
}

/// One name bound by a `const`/`let`/`var` declaration.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JavaScriptVariableBinding {
    pub local_name: String,
    pub source_name: String,
    pub initializer: String,
    pub constant: bool,
}

pub fn visible_javascript_shopware_utils_binding(
    use_node: &SyntaxNode,
    identifier: &str,
    root: &SyntaxNode,
    analysis: Option<&JavaScriptDocumentAnalysis>,
) -> Option<Vec<String>> {
    if !is_static_vue_identifier(identifier) {
        return None;
    }
    let use_start = use_node.range_trimmed_trivia().start();
    let mut best: Option<(JavaScriptVariableBinding, usize, TextSize)> = None;
    let declarations = match analysis {
        Some(analysis) => analysis.nodes(&[jssyntax::JS_VARIABLE_DECLARATION]),
        None => jsquery::nodes(root, &[jssyntax::JS_VARIABLE_DECLARATION]),
    };
    for declaration in declarations {
        let start = declaration.range_trimmed_trivia().start();
        if javascript_node_within(use_node, &declaration) || start >= use_start {
            continue;
        }
        let binding = match analysis {
            Some(analysis) => analysis.variable_binding(&declaration, identifier).cloned(),
            None => javascript_variable_binding_named(&declaration.text_string(), identifier),
        };
        let Some(binding) = binding else {
            continue;
        };
        let Some(distance) = javascript_binding_distance(use_node, &declaration) else {
            continue;
        };
        let better = match &best {
            None => true,
            Some((_, best_distance, best_start)) => {
                distance < *best_distance || (distance == *best_distance && start > *best_start)
            }
        };
        if better {
            best = Some((binding, distance, start));
        }
    }
    let (best, best_distance, _) = best?;
    if !best.constant || javascript_parameter_shadows_binding(use_node, identifier, best_distance) {
        return None;
    }
    let (segments, incomplete) = javascript_static_expression(&best.initializer, "Shopware.Utils")?;
    if incomplete {
        return None;
    }
    let mut path = static_expression_segment_names(&segments);
    if path.len() != segments.len() {
        return None;
    }
    if !best.source_name.is_empty() {
        path.push(best.source_name);
    }
    Some(path)
}

pub fn javascript_variable_binding_named(
    value: &str,
    identifier: &str,
) -> Option<JavaScriptVariableBinding> {
    javascript_variable_bindings(value)
        .into_iter()
        .find(|binding| binding.local_name == identifier)
}

pub fn javascript_variable_bindings(value: &str) -> Vec<JavaScriptVariableBinding> {
    let mut value = value.trim();
    let mut keyword = "";
    for candidate in ["const", "let", "var"] {
        if value.starts_with(candidate)
            && value.len() > candidate.len()
            && is_javascript_space(value.as_bytes()[candidate.len()])
        {
            keyword = candidate;
            value = value[candidate.len()..].trim();
            break;
        }
    }
    if keyword.is_empty() {
        return Vec::new();
    }
    let Some(equals) = index_slot_top_level(value, b'=') else {
        return Vec::new();
    };
    let left = value[..equals].trim();
    let right = trim_vue_source_expression(&value[equals + 1..]);
    if right.is_empty() || index_slot_top_level(&right, b',').is_some() {
        return Vec::new();
    }
    let constant = keyword == "const";
    if is_static_vue_identifier(left) {
        return vec![JavaScriptVariableBinding {
            local_name: left.to_owned(),
            initializer: right,
            constant,
            ..Default::default()
        }];
    }
    if left.len() < 2
        || !left.starts_with('{')
        || matching_slot_delimiter(left, 0, b'{', b'}') != Some(left.len() - 1)
    {
        return Vec::new();
    }
    let mut bindings = Vec::new();
    for raw in split_slot_top_level(&left[1..left.len() - 1], b',') {
        let entry = raw.trim();
        if entry.is_empty() || entry.starts_with("...") {
            continue;
        }
        let mut source_name = entry;
        let mut local_name = entry;
        if let Some(colon) = index_slot_top_level(entry, b':') {
            source_name = entry[..colon].trim();
            local_name = entry[colon + 1..].trim();
        }
        if let Some(default_at) = index_slot_top_level(local_name, b'=') {
            local_name = local_name[..default_at].trim();
        }
        if !is_static_vue_identifier(source_name) || !is_static_vue_identifier(local_name) {
            continue;
        }
        bindings.push(JavaScriptVariableBinding {
            local_name: local_name.to_owned(),
            source_name: source_name.to_owned(),
            initializer: right.clone(),
            constant,
        });
    }
    bindings
}

/// The number of parent steps from `use_node` to the scope owning
/// `declaration`; `None` when the declaration is not visible.
pub fn javascript_binding_distance(
    use_node: &SyntaxNode,
    declaration: &SyntaxNode,
) -> Option<usize> {
    let declaration_function = closest_javascript_function_scope(declaration);
    if let Some(function) = &declaration_function
        && !javascript_node_within(use_node, function)
    {
        return None;
    }
    let declaration_block =
        closest_javascript_block_scope(declaration, declaration_function.as_ref());
    if let Some(block) = &declaration_block
        && !javascript_node_within(use_node, block)
    {
        return None;
    }
    let scope = declaration_block
        .or(declaration_function)
        .unwrap_or_else(|| javascript_root(declaration));
    use_node.ancestors().position(|current| current == scope)
}

pub fn javascript_parameter_shadows_binding(
    use_node: &SyntaxNode,
    identifier: &str,
    binding_distance: usize,
) -> bool {
    use_node.ancestors().take(binding_distance).any(|current| {
        matches!(
            current.kind(),
            jssyntax::JS_METHOD | jssyntax::JS_FUNCTION | jssyntax::JS_ARROW_FUNCTION
        ) && javascript_function_binds_parameter(&current, identifier)
    })
}

pub fn javascript_function_binds_parameter(function: &SyntaxNode, identifier: &str) -> bool {
    if !is_static_vue_identifier(identifier) {
        return false;
    }
    let full = function.text_string();
    let text = full.trim();
    let parameters: String;
    if function.kind() == jssyntax::JS_ARROW_FUNCTION {
        let Some(arrow) = text.find("=>") else {
            return false;
        };
        let mut value = text[..arrow].trim();
        value = value.strip_prefix("async ").unwrap_or(value).trim();
        if value.starts_with('(')
            && matching_slot_delimiter(value, 0, b'(', b')') == Some(value.len() - 1)
        {
            value = &value[1..value.len() - 1];
        }
        parameters = value.to_owned();
    } else if let Some((parsed, _)) = vue_method_header(text) {
        parameters = parsed;
    } else {
        return false;
    }
    for parameter in split_slot_top_level(&parameters, b',') {
        let parameter = parameter.trim();
        let parameter = parameter.strip_prefix("...").unwrap_or(parameter).trim();
        if is_static_vue_identifier(parameter) && parameter == identifier {
            return true;
        }
        if parameter.len() >= 2
            && parameter.starts_with('{')
            && let Some(close) =
                matching_slot_delimiter(parameter, 0, b'{', b'}').filter(|close| *close > 0)
        {
            for entry in split_slot_top_level(&parameter[1..close], b',') {
                let mut entry = entry.trim();
                if let Some(colon) = index_slot_top_level(entry, b':') {
                    entry = entry[colon + 1..].trim();
                }
                if let Some(default_at) = index_slot_top_level(entry, b'=') {
                    entry = entry[..default_at].trim();
                }
                if entry == identifier {
                    return true;
                }
            }
        }
    }
    false
}

pub fn leading_javascript_identifier(value: &str) -> String {
    let bytes = value.trim().as_bytes();
    if bytes.is_empty() || !is_vue_identifier_start(bytes[0]) {
        return String::new();
    }
    let mut cursor = 1;
    while cursor < bytes.len() && is_vue_identifier_part(bytes[cursor]) {
        cursor += 1;
    }
    String::from_utf8_lossy(&bytes[..cursor]).into_owned()
}

/// The root of the tree containing `node`.
pub fn javascript_root(node: &SyntaxNode) -> SyntaxNode {
    node.ancestors().last().unwrap_or_else(|| node.clone())
}
