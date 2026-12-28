//! What decides the order of tagged services: the priority of a tag, and the
//! arguments that hand all services with a tag to one service.

use swlsp_parser_php::query as phpquery;
use swlsp_parser_php::syntax::PHP_ARRAY;
use swlsp_parser_xml::query as xmlquery;
use swlsp_parser_yaml::query as yamlquery;
use swlsp_php::NameResolver;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};
use swlsp_textutil::eq_ignore_case;

use crate::model::{IteratedTag, TagMap};
use crate::php_array_services::php_array_option_value;
use crate::php_services::static_php_value;
use crate::tag_name::{php_tag_name, yaml_constant};
use crate::util::xml_attr;

const ITERATOR_ARGUMENT: &str =
    "Symfony\\Component\\DependencyInjection\\Argument\\TaggedIteratorArgument";

/// Remembers the priority of the first use of `tag`; Symfony ignores others.
pub(crate) fn add_priority(priorities: &mut TagMap, tag: &str, priority: String) {
    if !priority.is_empty() {
        priorities.entry(tag.to_owned()).or_insert(priority);
    }
}

/// A priority as a number, or as `Class::CONSTANT` with the full class name.
pub(crate) fn php_priority(
    node: Option<&SyntaxNode>,
    resolver: &NameResolver,
    path: &str,
) -> String {
    let Some(node) = node else {
        return String::new();
    };
    let text = node.text_string();
    let text = text.trim();
    if let Some(value) = static_php_value(text, resolver, path) {
        return if value == "null" {
            String::new()
        } else {
            value
        };
    }
    match text.split_once("::") {
        Some((class, constant)) => format!(
            "{}::{constant}",
            resolver.resolve(class).trim_start_matches('\\')
        ),
        None => text.to_owned(),
    }
}

/// The `priority` of an attribute array: `['priority' => 10]`.
pub(crate) fn php_array_priority(
    attributes: Option<&SyntaxNode>,
    resolver: &NameResolver,
    path: &str,
) -> String {
    let attributes = attributes.filter(|node| node.kind() == PHP_ARRAY);
    let value = php_array_option_value(attributes, "priority", resolver, path);
    php_priority(value.as_ref(), resolver, path)
}

/// The tags in a list of PHP arguments: `[tagged_iterator('tag')]`.
pub(crate) fn php_arguments(
    arguments: &SyntaxNode,
    resolver: &NameResolver,
    path: &str,
) -> Vec<IteratedTag> {
    phpquery::array_items(arguments)
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let argument = phpquery::array_item_key(item)
                .and_then(|key| static_php_value(&key.text_string(), resolver, path))
                .unwrap_or_else(|| index.to_string());
            php_argument(
                argument,
                phpquery::array_item_value(item).as_ref(),
                resolver,
                path,
            )
        })
        .collect()
}

pub(crate) fn php_argument(
    argument: String,
    value: Option<&SyntaxNode>,
    resolver: &NameResolver,
    path: &str,
) -> Option<IteratedTag> {
    let value = value?;
    let tag = phpquery::calls(value, &[])
        .iter()
        .find(|call| phpquery::call_method_name(call) == "tagged_iterator")
        .map(|call| phpquery::argument_value_text(call, 0))
        .or_else(|| {
            phpquery::object_creations(value, &[])
                .iter()
                .find(|object| {
                    let class = resolver.resolve(&phpquery::object_class_name(object));
                    eq_ignore_case(class.trim_start_matches('\\'), ITERATOR_ARGUMENT)
                })
                .map(|object| phpquery::argument_value_text(object, 0))
        })?;
    let tag = php_tag_name(&tag, resolver, path)?;
    Some(IteratedTag { tag, argument })
}

pub(crate) fn xml_arguments(service: &SyntaxNode) -> Vec<IteratedTag> {
    let mut position = 0;
    let mut result = Vec::new();
    for argument in xmlquery::child_elements(service, &["argument"]) {
        let mut key = xml_attr(&argument, "key");
        if key.is_empty() {
            key = xml_attr(&argument, "index");
        }
        if key.is_empty() {
            key = position.to_string();
            position += 1;
        }
        let tag = xml_attr(&argument, "tag");
        if !tag.is_empty()
            && matches!(
                xml_attr(&argument, "type").as_str(),
                "tagged" | "tagged_iterator"
            )
        {
            result.push(IteratedTag { tag, argument: key });
        }
    }
    result
}

pub(crate) fn yaml_arguments(arguments: &SyntaxNode) -> Vec<IteratedTag> {
    if yamlquery::is_sequence(arguments) {
        return yamlquery::items(arguments)
            .enumerate()
            .filter_map(|(index, item)| {
                yaml_argument(index.to_string(), &item, &yamlquery::item_value(&item)?)
            })
            .collect();
    }
    yamlquery::pairs(arguments)
        .filter_map(|pair| {
            let key = yamlquery::scalar_value(&yamlquery::pair_key(&pair)?);
            yaml_argument(key, &pair, &yamlquery::pair_value(&pair)?)
        })
        .collect()
}

/// The tag of `!tagged_iterator x` or `!tagged_iterator { tag: x }`, where
/// `parent` is the pair or sequence item that holds `value`.
fn yaml_argument(argument: String, parent: &SyntaxNode, value: &SyntaxNode) -> Option<IteratedTag> {
    let tag = if yamlquery::is_mapping(value) {
        let kind = yamlquery::collection_tag(parent)?;
        if !matches!(kind.as_str(), "!tagged_iterator" | "!tagged") {
            return None;
        }
        yaml_constant(yamlquery::scalar_value(&yamlquery::property(value, "tag")?))
    } else {
        let value = yamlquery::scalar_value(value);
        value
            .strip_prefix("!tagged_iterator ")
            .or_else(|| value.strip_prefix("!tagged "))?
            .trim()
            .trim_matches(['\'', '"'])
            .to_owned()
    };
    (!tag.is_empty()).then_some(IteratedTag { tag, argument })
}
