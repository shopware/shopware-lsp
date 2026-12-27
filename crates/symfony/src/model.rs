//! Persisted and shared Symfony records.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use swlsp_syntax::TextRange;

/// Tag name → value, ordered for deterministic iteration.
pub type TagMap = BTreeMap<String, String>;

/// A Symfony service definition.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Service {
    pub id: String,
    pub class: String,
    pub alias_target: String,
    pub decorates: String,
    /// A number or `Class::CONSTANT`; empty when none is configured.
    pub decoration_priority: String,
    pub parent: String,
    pub autowire: bool,
    pub autowire_set: bool,
    pub autoconfigure: bool,
    pub deprecated: bool,
    pub deprecation: String,
    pub tags: TagMap,
    /// The tags with a priority: a number or `Class::CONSTANT`.
    pub tag_priorities: TagMap,
    pub instanceof_tags: TagMap,
    pub iterates: Vec<IteratedTag>,
    pub path: String,
    pub line: u32,
    pub range: TextRange,
    pub id_range: TextRange,
    pub class_range: TextRange,
    pub decorates_range: TextRange,
    pub parent_range: TextRange,
    pub deprecated_range: TextRange,
}

/// A constructor argument that receives every service with a tag, in the
/// order of their priorities.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IteratedTag {
    pub tag: String,
    /// The position of the argument, or its name with the `$`.
    pub argument: String,
}

/// A Symfony container parameter.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Parameter {
    pub name: String,
    pub value: String,
    pub path: String,
    pub line: u32,
}

/// A PSR-4 service registration declared with `load()` / `<prototype>` /
/// `resource:`. Resource and exclude paths are normalized relative to the
/// config file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServicePrototype {
    pub namespace: String,
    pub resource: String,
    pub excludes: Vec<String>,
    pub autowire: bool,
    pub autowire_set: bool,
    pub autoconfigure: bool,
    pub tags: TagMap,
    /// The tags with a priority: a number or `Class::CONSTANT`.
    pub tag_priorities: TagMap,
    pub instanceof_tags: TagMap,
    pub path: String,
    pub line: u32,
    pub range: TextRange,
    pub namespace_range: TextRange,
    pub resource_range: TextRange,
}

/// A source location of a service definition.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Location {
    pub path: String,
    pub line: u32,
}

/// A global registered directly on the compiled Twig environment service.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContainerTwigGlobal {
    pub name: String,
    pub value: String,
    pub service_id: String,
    pub path: String,
    pub range: TextRange,
}

/// The final runtime metadata emitted for a Symfony UX Twig Component by the
/// compiled dependency-injection container.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContainerTwigComponent {
    pub name: String,
    pub class: String,
    pub template: String,
    pub template_from_method: String,
    pub path: String,
    pub name_range: TextRange,
    pub class_range: TextRange,
    pub template_range: TextRange,
}

/// A static service reference supplied to a configured service constructor
/// or method call.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct ServiceArgumentReference {
    pub owner_service_id: String,
    pub owner_class: String,
    pub service_id: String,
    pub method_name: String,
    pub parameter_name: String,
    pub parameter_index: i32,
    pub range: TextRange,
    pub format: String,
    pub replacement: String,
}

/// A statically configured call, tag callback, or factory method on a
/// service definition.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct ServiceMethodReference {
    pub owner_service_id: String,
    pub owner_class: String,
    pub receiver_service: String,
    pub receiver_class: String,
    pub method_name: String,
    pub range: TextRange,
    pub format: String,
    pub factory: bool,
}

impl ServiceMethodReference {
    /// The service/class on which the configured method is invoked.
    /// Ordinary post-construction calls use the owning service; factories
    /// carry their explicit receiver.
    pub fn receiver(&self) -> (&str, &str) {
        if !self.receiver_service.is_empty() || !self.receiver_class.is_empty() {
            return (&self.receiver_service, &self.receiver_class);
        }
        (&self.owner_service_id, &self.owner_class)
    }
}

/// The statically knowable result of one PHP service configuration file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PhpServiceConfig {
    pub services: Vec<Service>,
    pub parameters: Vec<Parameter>,
    pub prototypes: Vec<ServicePrototype>,
    pub references: Vec<ServiceArgumentReference>,
    pub method_references: Vec<ServiceMethodReference>,
}

/// Only default keys can affect whether a path parameter must be supplied.
/// An expression with unknown keys makes that decision unsafe.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteDefaults {
    pub keys: Vec<String>,
    pub dynamic: bool,
}

impl RouteDefaults {
    pub(crate) fn extend(&mut self, other: &Self) {
        self.dynamic |= other.dynamic;
        self.keys.extend_from_slice(&other.keys);
    }

    pub(crate) fn retain_path_keys(&mut self, path: &str) {
        if !path.contains('{') {
            *self = Self::default();
            return;
        }
        self.keys.retain(|key| path.contains(key));
        self.keys.sort_unstable();
        self.keys.dedup();
    }
}

/// A Symfony route from YAML, XML, PHP, or the compiled generator.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Route {
    pub name: String,
    /// A `Fully\Qualified\Class::CONSTANT` reference when the route name is
    /// a class constant rather than a literal; resolved at query time.
    pub name_constant: String,
    pub path: String,
    pub defaults: RouteDefaults,
    pub controller: String,
    pub methods: Vec<String>,
    pub file_path: String,
    pub line: u32,
}

impl Route {
    /// Path placeholders in source order. Symfony's inline requirement and
    /// default forms such as `{!id<\d+>?1}` are normalized to `id`.
    pub fn parameters(&self) -> Vec<String> {
        self.path_parameters(false)
    }

    /// Path keys that must be supplied by the caller. Symfony's request
    /// context can also supply special parameters like _locale.
    pub fn required_parameters(&self) -> Vec<String> {
        if self.defaults.dynamic {
            return Vec::new();
        }
        self.path_parameters(true)
    }

    fn path_parameters(&self, required_only: bool) -> Vec<String> {
        let path = self.path.as_bytes();
        let mut parameters: Vec<String> = Vec::new();
        let mut offset = 0;
        while offset < path.len() {
            let Some(start) = path[offset..].iter().position(|&b| b == b'{') else {
                break;
            };
            let mut start = start + offset + 1;
            if start < path.len() && path[start] == b'!' {
                start += 1;
            }
            let mut end = start;
            while end < path.len() && is_route_parameter_character(path[end], end == start) {
                end += 1;
            }
            // A requirement can itself contain braces, e.g. {id<\d{2}>?42}.
            let mut suffix = end;
            if path.get(suffix) == Some(&b'<') {
                let Some(close) = path[suffix..].iter().position(|&b| b == b'>') else {
                    break;
                };
                suffix += close + 1;
            }
            let Some(close) = path[suffix..].iter().position(|&b| b == b'}') else {
                break;
            };
            offset = suffix + close + 1;
            let name = &self.path[start..end];
            if name.is_empty()
                || (required_only
                    && (path[suffix] != b'}'
                        || matches!(name, "_locale" | "_format")
                        || self.defaults.keys.iter().any(|key| key == name)))
                || parameters.iter().any(|existing| existing == name)
            {
                continue;
            }
            parameters.push(name.to_owned());
        }
        parameters
    }
}

pub(crate) fn is_route_parameter_character(value: u8, first: bool) -> bool {
    if value == b'_' || value.is_ascii_lowercase() || value.is_ascii_uppercase() {
        return true;
    }
    !first && value.is_ascii_digit()
}
