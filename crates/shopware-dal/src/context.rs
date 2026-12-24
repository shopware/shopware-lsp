//! Static DAL reference contexts in JavaScript, Twig and PHP.

use crate::FieldPath;
use swlsp_parser_js::query as jsquery;
use swlsp_parser_php::query as phpquery;
use swlsp_parser_twig::{query as twigquery, syntax as twig};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextSize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum JsFieldReferenceKind {
    #[default]
    None,
    Field,
    Association,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum JsEntityReferenceKind {
    #[default]
    None,
    Repository,
    DefinitionGet,
    DefinitionHas,
    AppScript,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct JsEntityReference {
    pub name: String,
    pub kind: JsEntityReferenceKind,
}

pub fn is_js_entity_reference(node: &SyntaxNode) -> bool {
    js_entity_reference_at(node).is_some()
}

/// Recognizes static Shopware DAL entity-name arguments in Administration
/// repository and EntityDefinition APIs, plus App Script repository calls.
/// The kind lets diagnostics distinguish a strict lookup from an intentional
/// `has()` existence guard.
pub fn js_entity_reference_at(node: &SyntaxNode) -> Option<JsEntityReference> {
    if jsquery::string_at(node).is_none() || jsquery::string_argument_index(node) != Some(0) {
        return None;
    }
    let name = jsquery::call_name(node).unwrap_or_default();
    if name.ends_with(".create") && name.to_lowercase().contains("repositoryfactory") {
        return js_entity_reference(node, JsEntityReferenceKind::Repository);
    }
    let kind = match name.as_str() {
        "EntityDefinition.get" | "Shopware.EntityDefinition.get" | "this.EntityDefinition.get" => {
            JsEntityReferenceKind::DefinitionGet
        }
        "EntityDefinition.has" | "Shopware.EntityDefinition.has" | "this.EntityDefinition.has" => {
            JsEntityReferenceKind::DefinitionHas
        }
        "services.repository.search"
        | "services.repository.aggregate"
        | "services.repository.searchIds" => JsEntityReferenceKind::AppScript,
        _ => return None,
    };
    js_entity_reference(node, kind)
}

fn js_entity_reference(
    node: &SyntaxNode,
    kind: JsEntityReferenceKind,
) -> Option<JsEntityReference> {
    let name = jsquery::string_value(node);
    if name.is_empty() {
        return None;
    }
    Some(JsEntityReference { name, kind })
}

/// Recognizes Shopware Criteria field and association path arguments.
/// Aggregation helpers use their first argument as the aggregation name and
/// their second argument as the field path.
pub fn js_field_reference_at(node: &SyntaxNode) -> JsFieldReferenceKind {
    if jsquery::string_at(node).is_none() {
        return JsFieldReferenceKind::None;
    }
    let Some(argument_index) = jsquery::string_argument_index(node) else {
        return JsFieldReferenceKind::None;
    };
    let call_name = jsquery::call_name(node).unwrap_or_default();
    let method_name = jsquery::call_method_name(node).unwrap_or_default();
    match method_name.as_str() {
        "addAssociation" | "getAssociation" | "hasAssociation" if argument_index == 0 => {
            return JsFieldReferenceKind::Association;
        }
        "addFields" => return JsFieldReferenceKind::Field,
        "addGroupField" if argument_index == 0 => return JsFieldReferenceKind::Field,
        _ => {}
    }
    if argument_index == 0 {
        match call_name.as_str() {
            "Criteria.equals"
            | "Criteria.equalsAny"
            | "Criteria.contains"
            | "Criteria.prefix"
            | "Criteria.suffix"
            | "Criteria.range"
            | "Criteria.sort"
            | "Criteria.naturalSorting" => return JsFieldReferenceKind::Field,
            "Criteria.hasAssociation" => return JsFieldReferenceKind::Association,
            _ => {}
        }
    }
    if argument_index == 1
        && matches!(
            call_name.as_str(),
            "Criteria.terms"
                | "Criteria.count"
                | "Criteria.avg"
                | "Criteria.sum"
                | "Criteria.max"
                | "Criteria.min"
                | "Criteria.stats"
        )
    {
        return JsFieldReferenceKind::Field;
    }
    JsFieldReferenceKind::None
}

/// Preserve source coordinates, including in an unfinished string. Escaped
/// and interpolated text cannot safely be split at literal byte offsets.
fn quoted_path(text: &str, start: TextSize) -> Option<FieldPath<'_>> {
    let quote = text.chars().next()?;
    if !matches!(quote, '\'' | '"' | '\x60') {
        return None;
    }
    let content = text.strip_prefix(quote)?;
    let value = content.strip_suffix(quote).unwrap_or(content);
    if value.contains(['\\', '$', quote, '\r', '\n']) {
        return None;
    }
    Some(FieldPath {
        value,
        start: start + TextSize::from(1),
    })
}

fn literal_path<'s>(source: &'s str, node: &SyntaxNode) -> Option<FieldPath<'s>> {
    let raw = FieldPath::in_source(source, node.range_trimmed_trivia())?;
    quoted_path(raw.value, raw.start)
}

/// Only accept a literal argument or an element of an addFields array.
pub fn js_field_path<'s>(
    source: &'s str,
    node: &SyntaxNode,
) -> Option<(FieldPath<'s>, JsFieldReferenceKind)> {
    use swlsp_parser_js::syntax::JS_ARGUMENT;
    let literal = jsquery::string_at(node)?;
    let kind = js_field_reference_at(&literal);
    if kind == JsFieldReferenceKind::None {
        return None;
    }
    let expression = if jsquery::is_direct_array_item(&literal)
        && jsquery::call_method_name(&literal).as_deref() == Some("addFields")
    {
        literal.parent()?
    } else {
        literal.clone()
    };
    let argument = expression.parent()?;
    if argument.kind() != JS_ARGUMENT
        || argument.range_trimmed_trivia() != expression.range_trimmed_trivia()
    {
        return None;
    }
    Some((literal_path(source, &literal)?, kind))
}

pub fn php_field_path<'s>(source: &'s str, node: &SyntaxNode) -> Option<FieldPath<'s>> {
    php_field_path_for(source, node, is_php_filter_name)
}

/// Let callers that resolved imports restrict the constructor to a DAL filter.
pub fn php_field_path_for<'s>(
    source: &'s str,
    node: &SyntaxNode,
    accepts: impl FnOnce(&str) -> bool,
) -> Option<FieldPath<'s>> {
    let (literal, creation) = php_field_argument(node)?;
    accepts(&phpquery::object_class_name(&creation)).then_some(())?;
    literal_path(source, &literal)
}

/// The complete path segments before the one under the cursor.
pub fn js_field_reference_prefix(node: &SyntaxNode, offset: u32) -> Vec<String> {
    let Some(string) = jsquery::string_at(node) else {
        return vec![];
    };
    let raw = string.text_string();
    let Some(path) = quoted_path(raw.trim(), string.range_trimmed_trivia().start()) else {
        return vec![];
    };
    path.segments()
        .take_while(|s| s.has_suffix && s.range.end() < offset.into())
        .map(|s| s.name.to_owned())
        .collect()
}

/// The path segment under the cursor and whether an association follows.
pub fn js_field_reference_segment(node: &SyntaxNode, offset: u32) -> (String, bool) {
    if js_field_reference_at(node) == JsFieldReferenceKind::None {
        return Default::default();
    }
    let Some(string) = jsquery::string_at(node) else {
        return Default::default();
    };
    let raw = string.text_string();
    quoted_path(raw.trim(), string.range_trimmed_trivia().start())
        .and_then(|path| path.segment_at(offset))
        .map(|s| (s.name.to_owned(), s.has_suffix))
        .unwrap_or_default()
}

/// Whether `node` is the static entity name of an App Script repository call.
pub fn is_twig_entity_reference(node: &SyntaxNode) -> bool {
    let (Some(literal), Some(call)) = (
        twigquery::literal_string_at(node),
        twigquery::function_call_at(node),
    ) else {
        return false;
    };
    if literal.parent() != twigquery::call_argument(&call, 0, "entityName")
        || !twigquery::string_is_static(&literal)
    {
        return false;
    }
    let Some(operand) = call
        .children()
        .find(|node| node.kind() == twig::TWIG_OPERAND)
    else {
        return false;
    };
    let text: String = operand.text().to_string().split_whitespace().collect();
    matches!(
        text.rsplit_once('.'),
        Some((
            "services.repository" | "services.store",
            "search" | "ids" | "aggregate" | "searchIds"
        ))
    )
}

/// Whether `node` is the field-name argument of a DAL `*Filter` constructor.
pub fn is_php_field_reference(node: &SyntaxNode) -> bool {
    php_field_argument(node)
        .is_some_and(|(_, creation)| is_php_filter_name(&phpquery::object_class_name(&creation)))
}

fn php_field_argument(node: &SyntaxNode) -> Option<(SyntaxNode, SyntaxNode)> {
    let string_node = phpquery::string_at(node)?;
    let creation = phpquery::object_creation_at(node)?;
    let index = phpquery::argument_index(&creation, &string_node)?;
    let argument = phpquery::argument_name(&string_node);
    if !(argument == "field" || (argument.is_empty() && index == 0))
        || phpquery::argument_expression(&creation, index).as_ref() != Some(&string_node)
    {
        return None;
    }
    Some((string_node, creation))
}

/// Conventional filter name for completion in custom DAL filters.
pub fn is_php_filter_name(class_name: &str) -> bool {
    let class_name = class_name.rsplit('\\').next().unwrap_or_default();
    class_name.ends_with("Filter") && class_name != "Filter"
}
