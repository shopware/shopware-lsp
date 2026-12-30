//! The values of local variables: what is written to them, and what code adds
//! to an object or a list afterwards.

use crate::*;

/// How many variables are followed (`const media = product.media`).
const MAX_LOCAL_VARIABLES: usize = 5;
/// Expressions with replaced variables stay below this size.
const MAX_VALUE_LENGTH: usize = 4096;

/// An object or array literal, split into its parts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JavaScriptLiteral {
    /// Names with their values. The name is empty for a spread, whose value
    /// is what it spreads.
    Object(Vec<(String, String)>),
    /// The items, `...items` for a spread.
    Array(Vec<String>),
}

/// The parts of `expression` when it is nothing but a literal.
pub fn javascript_literal(expression: &str) -> Option<JavaScriptLiteral> {
    let expression = expression.trim();
    let close = match expression.as_bytes().first()? {
        b'{' => b'}',
        b'[' => b']',
        _ => return None,
    };
    if !expression.as_bytes().ends_with(&[close]) {
        return None;
    }
    let source = format!("({expression})");
    let parsed = swlsp_parser_js::parse(&source);
    if !parsed.errors.is_empty() {
        return None;
    }
    let literal = parsed
        .root()
        .descendants()
        .find(|node| matches!(node.kind(), jssyntax::JS_OBJECT | jssyntax::JS_ARRAY))?;
    let range = literal.range_trimmed_trivia();
    if usize::from(range.start()) != 1 || usize::from(range.end()) != source.len() - 1 {
        return None;
    }
    let text = |start: TextSize, end: TextSize| {
        source[usize::from(start)..usize::from(end)]
            .trim()
            .to_owned()
    };
    if literal.kind() == jssyntax::JS_ARRAY {
        let mut items = Vec::new();
        let mut start = None;
        for element in literal.children_with_tokens() {
            if element.kind().is_trivia() || element.kind() == jssyntax::TK_OPEN_BRACKET {
                continue;
            }
            if !matches!(
                element.kind(),
                jssyntax::TK_COMMA | jssyntax::TK_CLOSE_BRACKET
            ) {
                start.get_or_insert_with(|| trimmed_start(&element));
            } else if let Some(start) = start.take() {
                items.push(text(start, element.text_range().start()));
            }
        }
        return Some(JavaScriptLiteral::Array(items));
    }
    let mut entries = Vec::new();
    for property in literal.children() {
        let end = property.text_range().end();
        if property.kind() == jssyntax::JS_METHOD {
            let name = jsquery::property_name(&property)?;
            entries.push((name, "() => {}".to_owned()));
            continue;
        }
        let mut parts = property
            .children_with_tokens()
            .filter(|element| !element.kind().is_trivia());
        let first = parts.next()?;
        let second = parts.next();
        if first.kind() == jssyntax::TK_OPERATOR {
            entries.push((String::new(), text(trimmed_start(&second?), end)));
            continue;
        }
        if !matches!(first.kind(), jssyntax::JS_IDENTIFIER | jssyntax::JS_STRING) {
            continue;
        }
        let name = jsquery::property_name(&property)?;
        let value = match second {
            None => name.clone(),
            Some(_) => match parts.next() {
                Some(value) => text(trimmed_start(&value), end),
                None => continue,
            },
        };
        entries.push((name, value));
    }
    Some(JavaScriptLiteral::Object(entries))
}

fn trimmed_start(element: &SyntaxElement) -> TextSize {
    element.as_node().map_or_else(
        || element.text_range().start(),
        |node| node.range_trimmed_trivia().start(),
    )
}

impl JavaScriptLiteral {
    fn source(&self) -> String {
        match self {
            Self::Array(items) => format!("[{}]", items.join(", ")),
            Self::Object(entries) => {
                let entries: Vec<String> = entries
                    .iter()
                    .map(|(name, value)| {
                        if name.is_empty() {
                            format!("...{value}")
                        } else if is_static_vue_identifier(name) {
                            format!("{name}: {value}")
                        } else {
                            format!("'{}': {value}", name.replace('\'', "\\'"))
                        }
                    })
                    .collect();
                format!("{{ {} }}", entries.join(", "))
            }
        }
    }
}

/// A value with the place it is written at.
pub type JavaScriptVariableWrite = (String, SyntaxNode);

/// The values the variable can have at `use_node`: its initializer and the
/// assignments before, without those a later one replaces for certain. A
/// callback can run at any time, so all assignments count there.
pub fn javascript_variable_writes(
    use_node: &SyntaxNode,
    binding: &JavaScriptVariableBinding,
    declaration: &SyntaxNode,
) -> Vec<JavaScriptVariableWrite> {
    let mut writes = Vec::new();
    if !matches!(binding.initializer.as_str(), "" | "null" | "undefined") {
        writes.push((binding.initializer.clone(), declaration.clone()));
    }
    if binding.constant {
        return writes;
    }
    let same_function = closest_javascript_function_scope(use_node)
        == closest_javascript_function_scope(declaration);
    let use_start = use_node.range_trimmed_trivia().start();
    for statement in variable_statements(declaration, &binding.local_name) {
        if javascript_node_within(use_node, &statement)
            || same_function && statement.range_trimmed_trivia().start() >= use_start
        {
            continue;
        }
        let text = javascript_trimmed_node_text(&statement);
        let Some((_, value)) = direct_assignment_after(&text, 0) else {
            continue;
        };
        let replaces = same_function
            && statement
                .parent()
                .is_some_and(|parent| javascript_node_within(use_node, &parent))
            && closest_javascript_function_scope(&statement)
                == closest_javascript_function_scope(use_node);
        if replaces {
            writes.clear();
        }
        if !matches!(value.as_str(), "null" | "undefined") {
            writes.push((value, statement));
        }
    }
    writes
}

/// The statements after `declaration` that start with its variable.
fn variable_statements(declaration: &SyntaxNode, name: &str) -> Vec<SyntaxNode> {
    let Some(scope) = declaration.parent() else {
        return Vec::new();
    };
    let start = declaration.text_range().end();
    scope
        .descendants()
        .filter(|node| {
            node.kind() == jssyntax::JS_EXPRESSION_STATEMENT
                && node.text_range().start() >= start
                && leading_javascript_identifier(&javascript_trimmed_node_text(node)) == name
                && visible_javascript_variable(node, name, &javascript_root(node), None)
                    .is_some_and(|(_, visible)| visible == *declaration)
        })
        .collect()
}

/// What code adds to the object or list in a variable: `(name, value)` for
/// `item.name = value`, and an empty name for `items.push(value)`.
pub fn javascript_variable_additions(
    declaration: &SyntaxNode,
    name: &str,
) -> Vec<(String, JavaScriptVariableWrite)> {
    let mut additions = Vec::new();
    for statement in variable_statements(declaration, name) {
        let text = javascript_trimmed_node_text(&statement);
        if let Some((member, value)) = direct_named_member_assignment(&text, name) {
            additions.push((member, (value, statement)));
            continue;
        }
        let Some(arguments) = text[name.len()..].strip_prefix(".push(").and_then(|_| {
            let open = name.len() + ".push".len();
            Some(&text[open + 1..matching_slot_delimiter(&text, open, b'(', b')')?])
        }) else {
            continue;
        };
        for argument in split_slot_top_level(arguments, b',') {
            let argument = argument.trim();
            if !argument.is_empty() {
                additions.push((String::new(), (argument.to_owned(), statement.clone())));
            }
        }
    }
    additions
}

/// `expression` at `use_node` with local variables replaced by their values,
/// so it stays readable where they are out of scope: `state.product` becomes
/// `Store.get('swOrder').product`. One result for each value.
pub fn with_local_values(use_node: &SyntaxNode, expression: &str) -> Vec<String> {
    let mut result = local_values(use_node, expression, MAX_LOCAL_VARIABLES);
    let mut seen = HashSet::new();
    result.retain(|value| seen.insert(value.clone()));
    result
}

fn local_values(use_node: &SyntaxNode, expression: &str, variables: usize) -> Vec<String> {
    let values = replaced_values(use_node, expression, variables).unwrap_or_default();
    if values.is_empty() || values.iter().any(|value| value.len() > MAX_VALUE_LENGTH) {
        return vec![expression.to_owned()];
    }
    values
}

fn replaced_values(
    use_node: &SyntaxNode,
    expression: &str,
    variables: usize,
) -> Option<Vec<String>> {
    let variables = variables.checked_sub(1)?;
    if let Some(mut literal) = javascript_literal(expression) {
        replace_literal_values(use_node, &mut literal, variables);
        return Some(vec![literal.source()]);
    }
    let name = leading_javascript_identifier(expression);
    let rest = &expression[name.len()..];
    if name.is_empty()
        || matches!(name.as_str(), "this" | "Shopware" | "await" | "new")
        || rest.trim_start().starts_with("=>")
    {
        return None;
    }
    let function = use_node
        .ancestors()
        .filter(|node| {
            matches!(
                node.kind(),
                jssyntax::JS_METHOD | jssyntax::JS_FUNCTION | jssyntax::JS_ARROW_FUNCTION
            )
        })
        .last()?;
    let (binding, declaration) = visible_javascript_variable(use_node, &name, &function, None)?;
    let mut result = Vec::new();
    for (value, node) in javascript_variable_writes(use_node, &binding, &declaration) {
        let value = with_additions(&declaration, &binding, value, variables);
        for value in local_values(&node, &value, variables) {
            result.push(member_of_value(&binding, value, rest));
        }
    }
    Some(result)
}

fn replace_literal_values(
    use_node: &SyntaxNode,
    literal: &mut JavaScriptLiteral,
    variables: usize,
) {
    let replace = |value: &mut String| {
        // A field that can have several values stays as it is.
        if let [single] = local_values(use_node, value, variables).as_slice() {
            *value = single.clone();
        }
    };
    match literal {
        JavaScriptLiteral::Object(entries) => {
            entries.iter_mut().for_each(|(_, value)| replace(value));
        }
        JavaScriptLiteral::Array(items) => {
            for item in items {
                if let Some(spread) = item.strip_prefix("...") {
                    let mut spread = spread.to_owned();
                    replace(&mut spread);
                    *item = format!("...{spread}");
                } else {
                    replace(item);
                }
            }
        }
    }
}

/// How often the scope of `declaration` names its variable afterwards.
fn variable_uses(declaration: &SyntaxNode, name: &str) -> usize {
    let Some(scope) = declaration.parent() else {
        return 0;
    };
    let start = declaration.text_range().end();
    scope
        .descendants()
        .filter(|node| {
            node.kind() == jssyntax::JS_IDENTIFIER
                && node.text_range().start() >= start
                && jsquery::identifier_text(node).as_deref() == Some(name)
        })
        .count()
}

/// The literal `value` with what code adds to the variable that holds it.
fn with_additions(
    declaration: &SyntaxNode,
    binding: &JavaScriptVariableBinding,
    value: String,
    variables: usize,
) -> String {
    if !binding.source_name.is_empty() || !binding.declared_type.is_empty() {
        return value;
    }
    let Some(mut literal) = javascript_literal(&value) else {
        return value;
    };
    let additions = javascript_variable_additions(declaration, &binding.local_name);
    // The variable itself is unknown elsewhere: its spread says that other
    // code, such as `item[key] = value`, can add more fields.
    let other_uses = variable_uses(declaration, &binding.local_name) > additions.len() + 1;
    if let JavaScriptLiteral::Object(entries) = &mut literal
        && other_uses
        && !entries.is_empty()
    {
        entries.push((String::new(), binding.local_name.clone()));
    } else if additions.is_empty() {
        return value;
    }
    for (name, (mut added, node)) in additions {
        if let [single] = local_values(&node, &added, variables).as_slice() {
            added.clone_from(single);
        }
        match &mut literal {
            JavaScriptLiteral::Object(entries) if !name.is_empty() => {
                if entries.iter().all(|(known, _)| *known != name) {
                    entries.push((name, added));
                }
            }
            JavaScriptLiteral::Array(items) if name.is_empty() => items.push(added),
            _ => {}
        }
    }
    literal.source()
}

/// What `rest` reads from the value of a variable.
fn member_of_value(binding: &JavaScriptVariableBinding, value: String, rest: &str) -> String {
    let mut value = value;
    if !binding.declared_type.is_empty() {
        value = format!("{value} as {}", binding.declared_type);
    }
    let source = &binding.source_name;
    if source.is_empty() && rest.is_empty() {
        return value;
    }
    let root = leading_javascript_identifier(&value);
    let is_chain = !root.is_empty()
        && (root == value
            || vue_static_expression_segments(&value, root.len())
                .is_some_and(|(_, end)| value[end..].trim().is_empty()));
    if !is_chain {
        value = format!("({value})");
    }
    if source.starts_with(|first: char| first.is_ascii_digit()) {
        value = format!("{value}[{source}]");
    } else if !source.is_empty() {
        value = format!("{value}.{source}");
    }
    value + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn returned(body: &str) -> Vec<String> {
        let source = format!("export default {{ methods: {{ run() {{ {body} }} }} }};");
        let parsed = swlsp_parser_js::parse(&source);
        let method = parsed
            .root()
            .descendants()
            .find(|node| node.kind() == jssyntax::JS_METHOD)
            .unwrap();
        vue_method_return_expressions(&method)
    }

    #[test]
    fn returned_variables_are_replaced_by_their_values() {
        for (body, expected) in [
            ("const a = this.b; return a.c;", vec!["this.b.c"]),
            ("let a = this.b; a = this.c; return a;", vec!["this.c"]),
            (
                "let a = this.b; if (x) { a = this.c; } return a;",
                vec!["this.b", "this.c"],
            ),
            ("let a; a = a.b; return a;", vec!["a.b"]),
            ("const a = { b: 1 }; return a;", vec!["{ b: 1 }"]),
            (
                "const a = { b: 1 }; a.c = this.c; return a;",
                vec!["{ b: 1, c: this.c }"],
            ),
            // Other fields are possible.
            (
                "const a = { b: 1 }; a[key] = 2; return a;",
                vec!["{ b: 1, ...a }"],
            ),
            (
                "const a = []; const b = this.b; a.push({ b, ...b, 'c-d': [b] }); return a;",
                vec!["[{ b: this.b, ...this.b, 'c-d': [this.b] }]"],
            ),
            (
                "const b = this.b; return { b, ...b, 'c-d': [b], e() {} };",
                vec!["{ b: this.b, ...this.b, 'c-d': [this.b], e: () => {} }"],
            ),
        ] {
            assert_eq!(returned(body), expected, "{body}");
        }
    }

    #[test]
    fn literals_are_split_into_their_parts() {
        let entry = |name: &str, value: &str| (name.to_owned(), value.to_owned());
        assert_eq!(
            javascript_literal("{ a, /* x, y */ b: c ? 1 : 2, ...d, [e]: f, 'g': `1, 2` }"),
            Some(JavaScriptLiteral::Object(vec![
                entry("a", "a"),
                entry("b", "c ? 1 : 2"),
                entry("", "d"),
                entry("g", "`1, 2`"),
            ]))
        );
        assert_eq!(
            javascript_literal("[a + b, ...c, { d: 1 },]"),
            Some(JavaScriptLiteral::Array(vec![
                "a + b".to_owned(),
                "...c".to_owned(),
                "{ d: 1 }".to_owned(),
            ]))
        );
        for other in ["{ a: 1 }.b", "[a].map(b)", "a", "[a].concat([b])", ""] {
            assert_eq!(javascript_literal(other), None, "{other}");
        }
    }
}
