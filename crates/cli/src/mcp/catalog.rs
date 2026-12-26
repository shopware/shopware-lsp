//! What the tools over the language server's catalog commands share.

use serde_json::{Map, Value};
use swlsp_projectconfig::Effective;

use super::{McpRuntime, admin_components, dal_entities, extension_points, run_order};

/// Whether the language server registers the command behind `tool`. True for
/// tools that do not depend on a catalog command.
pub(super) fn available(configuration: &Effective, tool: &str) -> bool {
    let domain = match tool {
        admin_components::LIST_TOOL | admin_components::GET_TOOL => "administration",
        dal_entities::TOOL => "shopware.dal",
        extension_points::TOOL | run_order::TOOL => "symfony.services",
        _ => return true,
    };
    configuration.domain_enabled(domain) && configuration.feature_enabled("commands")
}

/// Replaces the file URIs of a command result with workspace paths:
/// `fileUri` becomes `path` and `definitionUri` becomes `definitionPath`.
pub(super) fn with_paths(runtime: &McpRuntime, value: Value) -> Value {
    match value {
        Value::Array(items) => items
            .into_iter()
            .map(|item| with_paths(runtime, item))
            .collect(),
        Value::Object(members) => members
            .into_iter()
            .map(|(key, value)| match (key.strip_suffix("Uri"), &value) {
                (Some(stem), Value::String(uri)) => {
                    let key = if stem == "file" {
                        "path".to_owned()
                    } else {
                        format!("{stem}Path")
                    };
                    (key, Value::String(runtime.output_uri(uri)))
                }
                _ => (key, with_paths(runtime, value)),
            })
            .collect::<Map<_, _>>()
            .into(),
        other => other,
    }
}

pub(super) fn entries(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// `message`, followed by the names in `similar` when there are any.
pub(super) fn with_similar(message: String, kind: &str, similar: &Value) -> String {
    let similar: Vec<&str> = entries(similar).iter().filter_map(Value::as_str).collect();
    if similar.is_empty() {
        return message;
    }
    format!("{message}; similar {kind}: {}", similar.join(", "))
}
