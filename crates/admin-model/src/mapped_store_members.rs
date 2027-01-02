//! Component members taken from a store with `mapState` and `mapActions`.

use crate::*;

/// The members of `...mapState(() => Store.get('x'), ['a'])` spreads and of
/// the object form `{ local: 'a' }` in a `computed` or `methods` object.
pub fn mapped_store_members(
    object: &SyntaxNode,
    line_index: &LineIndex,
) -> Vec<VueComponentMember> {
    let mut members = Vec::new();
    for spread in jsquery::properties(object) {
        if !spread.text_string().trim_start().starts_with("...") {
            continue;
        }
        let Some(call) = spread
            .children()
            .find(|child| child.kind() == jssyntax::JS_CALL_EXPRESSION)
        else {
            continue;
        };
        let name = jsquery::call_name(&call).unwrap_or_default();
        let kind = match name.rsplit('.').next() {
            Some("mapState") => VueComponentMemberKind::Computed,
            Some("mapActions") => VueComponentMemberKind::Method,
            _ => continue,
        };
        let Some(store) =
            jsquery::argument_expression(&call, 0).and_then(|argument| mapped_store(&argument))
        else {
            continue;
        };
        let Some(names) = jsquery::argument_expression(&call, 1) else {
            continue;
        };
        let mut add = |name: String, source: Option<String>, node: &SyntaxNode, range| {
            if !name.is_empty() {
                members.push(VueComponentMember {
                    name,
                    kind,
                    line: definition_node_line(line_index, node),
                    name_range: range,
                    source_expression: source
                        .map(|source| format!("{store}.{source}"))
                        .unwrap_or_default(),
                    skips_super: true,
                    ..Default::default()
                });
            }
        };
        if names.kind() == jssyntax::JS_ARRAY {
            // The string names the store member too, so it has no name range:
            // renaming only the component member would break the mapping.
            for literal in names
                .children()
                .filter(|child| child.kind() == jssyntax::JS_STRING)
            {
                let name = jsquery::string_value(&literal);
                add(
                    name.clone(),
                    Some(name),
                    &literal,
                    AdminSourceRange::default(),
                );
            }
            continue;
        }
        for property in jsquery::properties(&names) {
            let source = jsquery::property_value(&property)
                .filter(|value| value.kind() == jssyntax::JS_STRING)
                .map(|value| jsquery::string_value(&value));
            let range = component_member_name_range(
                jsquery::property_name_node(&property).as_ref(),
                line_index,
            );
            add(
                jsquery::property_name(&property).unwrap_or_default(),
                source,
                &property,
                range,
            );
        }
    }
    members
}

/// The store lookup in `() => Store.get('x')`, or in a constant holding such
/// a function.
fn mapped_store(argument: &SyntaxNode) -> Option<String> {
    let expression = if argument.kind() == jssyntax::JS_IDENTIFIER {
        let name = jsquery::identifier_text(argument)?;
        let root = javascript_root(argument);
        let (_, declaration) = visible_javascript_constant(argument, &name, &root, None)?;
        let function = declaration
            .children()
            .find(|child| child.kind() == jssyntax::JS_ARROW_FUNCTION)?;
        vue_method_return_expression(&function)
    } else {
        vue_method_return_expression(argument)
    };
    let expression = with_local_store_name(argument, &expression);
    store_lookup_argument(&expression)
        .is_some()
        .then_some(expression)
}

/// The argument of a leading `Store.get(…)` with its position.
pub fn store_lookup_argument(expression: &str) -> Option<(usize, &str)> {
    let prefix = ["Shopware.Store.get(", "Store.get("]
        .into_iter()
        .find(|prefix| expression.starts_with(prefix))?;
    let close = matching_slot_delimiter(expression, prefix.len() - 1, b'(', b')')?;
    Some((prefix.len(), &expression[prefix.len()..close]))
}

/// `Store.get(NAME)` with the text of `NAME` when this file declares it.
pub fn with_local_store_name(use_node: &SyntaxNode, expression: &str) -> String {
    if let Some((start, argument)) = store_lookup_argument(expression)
        && is_static_vue_identifier(argument.trim())
        && let Some((binding, _)) =
            visible_javascript_constant(use_node, argument.trim(), &javascript_root(use_node), None)
    {
        let name = admin_type_string_literal(&binding.initializer);
        if !name.is_empty() {
            return format!(
                "{}'{name}'{}",
                &expression[..start],
                &expression[start + argument.len()..]
            );
        }
    }
    expression.to_owned()
}
