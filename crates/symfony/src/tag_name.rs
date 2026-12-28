//! Tag names written as class constants. A configuration file cannot tell the
//! value of a constant, so the index keeps `Class::CONSTANT` with the full
//! class name and the queries look the value up.

use swlsp_php::{NameResolver, PhpIndex};

use crate::model::{Service, TagMap};
use crate::php_services::{is_php_identifier, is_php_name, static_php_value};
use crate::route_constant_names::resolve_constant_route_name;

/// A tag in PHP: its name, or `Class::CONSTANT`.
pub(crate) fn php_tag_name(
    expression: &str,
    resolver: &NameResolver,
    path: &str,
) -> Option<String> {
    let name = static_php_value(expression, resolver, path).or_else(|| {
        let (class, constant) = expression.trim().split_once("::")?;
        let relative = ["self", "static", "parent"]
            .iter()
            .any(|name| class.eq_ignore_ascii_case(name));
        (!relative && is_php_name(class) && is_php_identifier(constant)).then(|| {
            let class = resolver.resolve(class);
            format!("{}::{constant}", class.trim_start_matches('\\'))
        })
    })?;
    (!name.is_empty()).then_some(name)
}

/// A YAML value, where `!php/const Class::CONSTANT` names a constant.
pub(crate) fn yaml_constant(value: String) -> String {
    match value.strip_prefix("!php/const ") {
        Some(constant) => constant.trim().trim_start_matches('\\').to_owned(),
        None => value,
    }
}

fn is_constant(tag: &str) -> bool {
    tag.contains("::")
}

/// The name behind an indexed tag; `None` for a constant without a known
/// string value.
pub fn resolve_tag_name(tag: &str, php: Option<&PhpIndex>) -> Option<String> {
    if !is_constant(tag) {
        return Some(tag.to_owned());
    }
    let name = resolve_constant_route_name(tag, php.map(|php| php as _));
    (!name.is_empty()).then_some(name)
}

/// Replaces the constants among the tags of `service` by their values.
/// Constants without a known value stay as they are.
pub(crate) fn resolve_service_tags(service: &mut Service, php: Option<&PhpIndex>) {
    for tags in [
        &mut service.tags,
        &mut service.tag_priorities,
        &mut service.instanceof_tags,
    ] {
        if tags.keys().any(|tag| is_constant(tag)) {
            let mut resolved = TagMap::new();
            for (tag, value) in std::mem::take(tags) {
                let tag = resolve_tag_name(&tag, php).unwrap_or(tag);
                resolved.entry(tag).or_insert(value);
            }
            *tags = resolved;
        }
    }
    for iterated in &mut service.iterates {
        if is_constant(&iterated.tag)
            && let Some(tag) = resolve_tag_name(&iterated.tag, php)
        {
            iterated.tag = tag;
        }
    }
}
