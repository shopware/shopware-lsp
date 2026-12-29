//! Static DAL reference contexts in JavaScript, Twig and PHP.

use crate::FieldPath;
use swlsp_parser_js::query as jsquery;
use swlsp_parser_php::{query as phpquery, syntax as php};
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

/// Whether `node` is an entity-name argument, also while it is still empty.
pub fn is_js_entity_reference(node: &SyntaxNode) -> bool {
    js_entity_reference_kind_at(node).is_some()
}

/// Recognizes static Shopware DAL entity-name arguments in Administration
/// repository and EntityDefinition APIs, plus App Script repository calls.
/// The kind lets diagnostics distinguish a strict lookup from an intentional
/// `has()` existence guard.
pub fn js_entity_reference_at(node: &SyntaxNode) -> Option<JsEntityReference> {
    let kind = js_entity_reference_kind_at(node)?;
    let name = jsquery::string_value(node);
    if name.is_empty() {
        return None;
    }
    Some(JsEntityReference { name, kind })
}

fn js_entity_reference_kind_at(node: &SyntaxNode) -> Option<JsEntityReferenceKind> {
    if jsquery::string_at(node).is_none() || jsquery::string_argument_index(node) != Some(0) {
        return None;
    }
    let name = jsquery::call_name(node).unwrap_or_default();
    if name.ends_with(".create") && name.to_lowercase().contains("repositoryfactory") {
        return Some(JsEntityReferenceKind::Repository);
    }
    match name.as_str() {
        "EntityDefinition.get" | "Shopware.EntityDefinition.get" | "this.EntityDefinition.get" => {
            Some(JsEntityReferenceKind::DefinitionGet)
        }
        "EntityDefinition.has" | "Shopware.EntityDefinition.has" | "this.EntityDefinition.has" => {
            Some(JsEntityReferenceKind::DefinitionHas)
        }
        "services.repository.search"
        | "services.repository.aggregate"
        | "services.repository.searchIds" => Some(JsEntityReferenceKind::AppScript),
        _ => None,
    }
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
    let method_name = jsquery::call_method_name(node).unwrap_or_default();
    match method_name.as_str() {
        "addAssociation" | "getAssociation" | "getAssociationCriteria" | "hasAssociation"
            if argument_index == 0 =>
        {
            return JsFieldReferenceKind::Association;
        }
        "addFields" => return JsFieldReferenceKind::Field,
        "addGroupField" if argument_index == 0 => return JsFieldReferenceKind::Field,
        _ => {}
    }
    let call_name = jsquery::call_name(node).unwrap_or_default();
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

/// PHP filters may start with an entity prefix. Criteria methods take
/// paths relative to their receiver, including a nested getAssociation().
#[derive(Debug, PartialEq, Eq)]
pub enum PhpFieldReference {
    Filter(String),
    Association,
    Field,
}

impl PhpFieldReference {
    pub fn accepts_filter(&self, accepts: impl FnOnce(&str) -> bool) -> bool {
        match self {
            Self::Filter(class) => accepts(class),
            Self::Association | Self::Field => true,
        }
    }
}

/// Recognize literal syntax before doing PHP name or receiver resolution.
pub fn php_field_reference<'s>(
    source: &'s str,
    node: &SyntaxNode,
) -> Option<(FieldPath<'s>, PhpFieldReference)> {
    let (literal, reference) = php_field_argument(node)?;
    Some((literal_path(source, &literal)?, reference))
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
    let (path, reference) = php_field_reference(source, node)?;
    reference.accepts_filter(accepts).then_some(path)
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
        )) | Some(("services.writer", "upsert" | "delete"))
    )
}

/// Whether `node` occupies a filter or Criteria field argument.
pub fn is_php_field_reference(node: &SyntaxNode) -> bool {
    php_field_argument(node)
        .is_some_and(|(_, reference)| reference.accepts_filter(is_php_filter_name))
}

fn php_field_argument(node: &SyntaxNode) -> Option<(SyntaxNode, PhpFieldReference)> {
    let literal = phpquery::string_at(node)?;
    let parent = literal.parent()?;
    // Only a direct array value names a path. Keys, nested arrays, spreads
    // and strings inside expressions must never receive replacement edits.
    let list = parent.kind() == php::PHP_ARRAY_ITEM;
    let expression = if list {
        if parent.child_token_of_kind(php::TK_ELLIPSIS).is_some()
            || phpquery::array_item_value(&parent).as_ref() != Some(&literal)
            || phpquery::array_item_key(&parent).as_ref() == Some(&literal)
        {
            return None;
        }
        parent
            .parent()
            .filter(|node| node.kind() == php::PHP_ARRAY)?
    } else {
        literal.clone()
    };
    let argument = expression.parent()?;
    if !matches!(argument.kind(), php::PHP_ARGUMENT | php::PHP_NAMED_ARGUMENT)
        || argument.child_token_of_kind(php::TK_ELLIPSIS).is_some()
    {
        return None;
    }
    let call = argument.parent()?.parent()?;
    let (parameter, reference) = match call.kind() {
        php::PHP_OBJECT_CREATION if !list => (
            "field",
            PhpFieldReference::Filter(phpquery::object_class_name(&call)),
        ),
        php::PHP_MEMBER_CALL => match (phpquery::call_method_name(&call).as_str(), list) {
            ("addAssociation" | "getAssociation", false) => {
                ("path", PhpFieldReference::Association)
            }
            ("addAssociations", true) => ("paths", PhpFieldReference::Association),
            ("addFields", true) => ("fields", PhpFieldReference::Field),
            _ => return None,
        },
        _ => return None,
    };
    let name = phpquery::argument_name(&argument);
    (name == parameter
        || (name.is_empty() && phpquery::argument(&call, 0).as_ref() == Some(&argument)))
    .then_some((literal, reference))
}

/// Conventional filter name for completion in custom DAL filters.
pub fn is_php_filter_name(class_name: &str) -> bool {
    let class_name = class_name.rsplit('\\').next().unwrap_or_default();
    class_name.ends_with("Filter") && class_name != "Filter"
}
