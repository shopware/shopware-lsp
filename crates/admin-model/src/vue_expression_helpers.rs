//! Late type inference for effective components.

use std::sync::LazyLock;

use regex::Regex;

use crate::*;

static VUE_REPOSITORY_CREATE_EXPRESSION_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^(?:this\s*\.\s*repositoryFactory",
        r#"|(?:Shopware\s*\.\s*)?Service\(\s*['"]repositoryFactory['"]\s*\))"#,
        r"\s*\.\s*create\s*(?:\?\.\s*)?\(",
    ))
    .expect("valid regex")
});

/// One static member, call or index operation of a JavaScript chain.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VueStaticExpressionSegment {
    pub name: String,
    pub called: bool,
    pub optional: bool,
    pub indexed: bool,
    pub arguments: String,
    pub index_expression: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResolvedVueExpressionType {
    pub type_: String,
    pub context_path: String,
    pub open_runtime_shape: bool,
}
pub fn skip_javascript_spaces_from(bytes: &[u8], mut cursor: usize) -> usize {
    while cursor < bytes.len() && is_javascript_space(bytes[cursor]) {
        cursor += 1;
    }
    cursor
}

pub fn unwrap_vue_expression_parentheses(value: &str) -> String {
    let mut value = value.trim();
    while value.len() >= 2
        && value.as_bytes()[0] == b'('
        && matching_slot_delimiter(value, 0, b'(', b')') == Some(value.len() - 1)
    {
        value = value[1..value.len() - 1].trim();
    }
    value.to_owned()
}

pub fn vue_static_literal_type(expression: &str) -> String {
    let expression = unwrap_vue_expression_parentheses(expression);
    let Some(&first) = expression.as_bytes().first() else {
        return String::new();
    };
    if !b"[{\"'`-0123456789".contains(&first) {
        return String::new();
    }
    let parsed = swlsp_parser_js::parse(&format!("__shopwareLSPType({expression});"));
    if !parsed.errors.is_empty() {
        return String::new();
    }
    let calls = jsquery::calls(&parsed.root(), &["__shopwareLSPType"]);
    if calls.len() != 1 {
        return String::new();
    }
    jsquery::argument_expression(&calls[0], 0)
        .map(|argument| vue_expression_type(&argument, None))
        .unwrap_or_default()
}

pub fn index_vue_top_level_operator(value: &str, operator: &str) -> Option<usize> {
    let bytes = value.as_bytes();
    let operator = operator.as_bytes();
    let mut state = SlotScanState::default();
    let mut index = 0;
    while index + operator.len() <= bytes.len() {
        if state.top_level() && bytes[index..].starts_with(operator) {
            return Some(index);
        }
        state.consume(bytes[index]);
        index += 1;
    }
    None
}

/// Splits `value` at the first top-level `operator`; `None` unless both sides
/// are non-empty.
pub fn split_vue_top_level_operator(value: &str, operator: &str) -> Option<(String, String)> {
    let index = index_vue_top_level_operator(value, operator)?;
    let left = value[..index].trim();
    let right = value[index + operator.len()..].trim();
    (!left.is_empty() && !right.is_empty()).then(|| (left.to_owned(), right.to_owned()))
}

pub fn without_vue_nullish_type(value: &str) -> String {
    let mut result = String::new();
    for branch in split_admin_type_top_level(value, b'|') {
        let branch = branch.trim();
        if branch.is_empty() || branch == "null" || branch == "undefined" {
            continue;
        }
        result = merge_vue_types(&[&result, branch]);
    }
    result
}

pub fn is_weak_type_entry(entry: &str) -> bool {
    matches!(
        entry,
        "" | "any"
            | "unknown"
            | "null"
            | "undefined"
            | "Array"
            | "Object"
            | "Array<any>"
            | "Array<unknown>"
            | "ReadonlyArray<any>"
            | "ReadonlyArray<unknown>"
    )
}

pub fn is_weak_vue_flow_seed(value: &str) -> bool {
    let value = value.trim();
    if value.is_empty() {
        return true;
    }
    split_admin_type_top_level(value, b'|')
        .iter()
        .all(|entry| is_weak_type_entry(entry.trim()))
}

pub fn merge_vue_nullish_types(left: &str, right: &str) -> String {
    let left = without_vue_nullish_type(left);
    if left.is_empty() {
        return right.to_owned();
    }
    if right.is_empty() || is_weak_vue_flow_seed(right) && !is_weak_vue_flow_seed(&left) {
        return left;
    }
    merge_vue_types(&[&left, right])
}

/// Joins the distinct top-level union branches of all values.
pub fn merge_vue_types(values: &[&str]) -> String {
    let mut result: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    for value in values {
        for branch in split_admin_type_top_level(value, b'|') {
            let branch = branch.trim();
            if branch.is_empty() || !seen.insert(branch.to_owned()) {
                continue;
            }
            result.push(branch.to_owned());
        }
    }
    result.join(" | ")
}

/// The entity argument of `this.repositoryFactory.create(…)` or
/// `Shopware.Service('repositoryFactory').create(…)`, when the expression is
/// nothing but that call.
pub fn vue_repository_entity_argument(expression: &str) -> Option<&str> {
    let expression = expression.trim();
    let open = VUE_REPOSITORY_CREATE_EXPRESSION_PATTERN
        .find(expression)?
        .end()
        - 1;
    if matching_slot_delimiter(expression, open, b'(', b')')? != expression.len() - 1 {
        return None;
    }
    let arguments = &expression[open + 1..expression.len() - 1];
    let argument = split_slot_top_level(arguments, b',').first()?.trim();
    (!argument.is_empty()).then_some(argument)
}

pub fn vue_static_this_expression(expression: &str) -> Option<Vec<VueStaticExpressionSegment>> {
    let expression = expression.trim();
    if !expression.starts_with("this")
        || expression.len() > "this".len()
            && is_vue_identifier_part(expression.as_bytes()["this".len()])
    {
        return None;
    }
    let (segments, end) = vue_static_expression_segments(expression, "this".len())?;
    expression[end..].trim().is_empty().then_some(segments)
}

/// A static `Shopware.Store.get('name')` access followed by member segments:
/// `(store_name, segments)`.
pub fn vue_static_store_expression(
    expression: &str,
) -> Option<(String, Vec<VueStaticExpressionSegment>)> {
    vue_static_registry_expression(expression, &["Shopware.Store.get", "Store.get"])
}

/// `Shopware.Service('name')` or `Application.getContainer('service').name`
/// and the segments behind it.
pub fn vue_static_service_expression(
    expression: &str,
) -> Option<(String, Vec<VueStaticExpressionSegment>)> {
    if let Some(service) =
        vue_static_registry_expression(expression, &["Shopware.Service", "Service"])
    {
        return Some(service);
    }
    let (container, mut segments) = vue_static_registry_expression(
        expression,
        &[
            "Shopware.Application.getContainer",
            "Application.getContainer",
        ],
    )?;
    if container != "service" || segments.is_empty() || segments[0].called || segments[0].indexed {
        return None;
    }
    Some((segments.remove(0).name, segments))
}

fn vue_static_registry_expression(
    expression: &str,
    prefixes: &[&str],
) -> Option<(String, Vec<VueStaticExpressionSegment>)> {
    let expression = expression.trim();
    let bytes = expression.as_bytes();
    let prefix = prefixes
        .iter()
        .find(|prefix| expression.starts_with(**prefix))?;
    let start = skip_javascript_spaces_from(bytes, prefix.len());
    if start >= bytes.len() || bytes[start] != b'(' {
        return None;
    }
    let close = matching_slot_delimiter(expression, start, b'(', b')')?;
    let argument = expression[start + 1..close].trim();
    let store_name = admin_type_string_literal(argument);
    if store_name.is_empty() {
        return None;
    }
    let (segments, end) = vue_static_expression_segments(expression, close + 1)?;
    if !expression[end..].trim().is_empty() {
        return None;
    }
    Some((store_name, segments))
}

/// Static member segments starting at `cursor`: `(segments, end)`.
pub fn vue_static_expression_segments(
    value: &str,
    cursor: usize,
) -> Option<(Vec<VueStaticExpressionSegment>, usize)> {
    let bytes = value.as_bytes();
    let mut cursor = cursor;
    let mut result = Vec::new();
    loop {
        cursor = skip_javascript_spaces_from(bytes, cursor);
        if cursor >= bytes.len() {
            return Some((result, cursor));
        }
        let mut optional = false;
        if bytes[cursor..].starts_with(b"?.[") {
            optional = true;
            cursor += 2;
        }
        if cursor < bytes.len() && bytes[cursor] == b'[' {
            let close = matching_slot_delimiter(value, cursor, b'[', b']')?;
            result.push(VueStaticExpressionSegment {
                optional,
                indexed: true,
                index_expression: value[cursor + 1..close].trim().to_owned(),
                ..Default::default()
            });
            cursor = close + 1;
            continue;
        }
        if bytes[cursor..].starts_with(b"?.") {
            optional = true;
            cursor += 2;
        } else if bytes[cursor] == b'.' {
            cursor += 1;
        } else {
            let ok = !result.is_empty() || cursor == bytes.len();
            return ok.then_some((result, cursor));
        }
        cursor = skip_javascript_spaces_from(bytes, cursor);
        let start = cursor;
        if start >= bytes.len() || !is_vue_identifier_start(bytes[start]) {
            return None;
        }
        cursor += 1;
        while cursor < bytes.len() && is_vue_identifier_part(bytes[cursor]) {
            cursor += 1;
        }
        let mut segment = VueStaticExpressionSegment {
            name: value[start..cursor].to_owned(),
            optional,
            ..Default::default()
        };
        cursor = skip_javascript_spaces_from(bytes, cursor);
        if cursor < bytes.len() && bytes[cursor] == b'!' {
            cursor += 1;
        }
        cursor = skip_javascript_spaces_from(bytes, cursor);
        let mut call_open = None;
        if bytes[cursor..].starts_with(b"?.(") {
            segment.optional = true;
            call_open = Some(cursor + 2);
        } else if cursor < bytes.len() && bytes[cursor] == b'(' {
            call_open = Some(cursor);
        }
        if let Some(call_open) = call_open {
            let close = matching_slot_delimiter(value, call_open, b'(', b')')?;
            segment.called = true;
            segment.arguments = value[call_open + 1..close].to_owned();
            cursor = close + 1;
        }
        result.push(segment);
    }
}

pub fn is_vue_identifier_start(value: u8) -> bool {
    value == b'_' || value == b'$' || value.is_ascii_alphabetic()
}

pub fn is_vue_identifier_part(value: u8) -> bool {
    is_vue_identifier_start(value) || value.is_ascii_digit()
}

pub fn vue_awaited_type(value: &str) -> String {
    let value = value.trim();
    let (name, arguments) = parse_admin_named_type(value);
    if (name == "Promise" || name == "PromiseLike") && arguments.len() == 1 {
        return arguments[0].trim().to_owned();
    }
    value.to_owned()
}
