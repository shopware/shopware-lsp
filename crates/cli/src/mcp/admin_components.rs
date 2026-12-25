//! The Administration component catalog for agents: two tools, and the same
//! data as Markdown resources for clients that attach context themselves.
//! Both call the language server's `shopware/admin/components/*` commands.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use rmcp::model::{Resource, ResourceTemplate};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use swlsp_projectconfig::Effective;

use super::tools::bounded_limit;
use super::{McpRuntime, ToolCall};
use crate::CliError;

pub(super) const LIST_TOOL: &str = "shopware_admin_components";
pub(super) const GET_TOOL: &str = "shopware_admin_component";
pub(super) const TOOLS: [&str; 2] = [LIST_TOOL, GET_TOOL];

const OVERVIEW_URI: &str = "shopware-admin://components";
const COMPONENT_URI_PREFIX: &str = "shopware-admin://component/";

const DEFAULT_LIMIT: i64 = 50;
const MAXIMUM_LIMIT: i64 = 200;

const SECTIONS: [&str; 9] = [
    "props", "events", "models", "slots", "blocks", "methods", "computed", "data", "inject",
];
/// What a consumer of the component needs; the rest matters to extensions.
const DEFAULT_SECTIONS: &[&str] = &["props", "events", "models", "slots", "blocks"];

/// Whether the language server registers the component commands.
pub(super) fn available(configuration: &Effective) -> bool {
    configuration.domain_enabled("administration") && configuration.feature_enabled("commands")
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct ListInput {
    search: String,
    max_results: i64,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct GetInput {
    name: String,
    sections: Vec<String>,
}

pub(super) fn list(runtime: &ToolCall<'_>, input: ListInput) -> Result<Value, CliError> {
    let limit = bounded_limit(
        input.max_results,
        DEFAULT_LIMIT,
        MAXIMUM_LIMIT,
        "maxResults",
    )?;
    let listed = call_list(
        runtime,
        json!({"search": input.search.as_str(), "limit": limit}),
    )?;
    let total = listed["total"].as_u64().unwrap_or(0);
    Ok(json!({
        "search": input.search,
        "total": total,
        "truncated": total > entries(&listed["components"]).len() as u64,
        "components": listed["components"],
    }))
}

pub(super) fn get(runtime: &ToolCall<'_>, input: GetInput) -> Result<Value, CliError> {
    for section in &input.sections {
        if !SECTIONS.contains(&section.as_str()) {
            return Err(CliError::fail(format!(
                "unknown section {section:?}; expected one of {}",
                SECTIONS.join(", ")
            )));
        }
    }
    let mut component = component(runtime, &input.name)?.map_err(CliError::fail)?;
    component.retain(|key, _| {
        !SECTIONS.contains(&key.as_str())
            || if input.sections.is_empty() {
                DEFAULT_SECTIONS.contains(&key.as_str())
            } else {
                input.sections.contains(key)
            }
    });
    Ok(json!({"component": component}))
}

fn call_list(runtime: &ToolCall<'_>, params: Value) -> Result<Value, CliError> {
    let listed: Value =
        runtime.with_session(|session| session.call("shopware/admin/components/list", params))?;
    Ok(with_paths(runtime, listed))
}

/// The component, or a message naming similar ones when it is unknown.
fn component(
    runtime: &ToolCall<'_>,
    name: &str,
) -> Result<Result<Map<String, Value>, String>, CliError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(CliError::fail("name must not be empty"));
    }
    let mut found: Value = runtime.with_session(|session| {
        session.call("shopware/admin/components/get", json!({"name": name}))
    })?;
    if let Value::Object(component) = with_paths(runtime, found["component"].take()) {
        return Ok(Ok(component));
    }
    let mut message = format!("unknown Administration component {name:?}");
    let similar: Vec<&str> = entries(&found["similar"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    if !similar.is_empty() {
        let _ = write!(message, "; similar components: {}", similar.join(", "));
    }
    Ok(Err(message))
}

/// Replaces the file URIs of a command result with workspace paths:
/// `fileUri` becomes `path` and `definitionUri` becomes `definitionPath`.
fn with_paths(runtime: &McpRuntime, value: Value) -> Value {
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

fn entries(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

// ---------------------------------------------------------------------------
// Resources

pub(super) fn overview_resource(runtime: &McpRuntime) -> Option<Resource> {
    runtime.tool_enabled(LIST_TOOL).then(|| {
        Resource::new(OVERVIEW_URI, "shopware-admin-components")
            .with_title("Shopware Administration components")
            .with_description(
                "The names of all registered Administration components of this workspace, \
                 grouped by prefix. Reading it indexes the workspace.",
            )
            .with_mime_type("text/markdown")
    })
}

pub(super) fn resource_template(runtime: &McpRuntime) -> Option<ResourceTemplate> {
    runtime.tool_enabled(GET_TOOL).then(|| {
        ResourceTemplate::new(
            format!("{COMPONENT_URI_PREFIX}{{name}}"),
            "shopware-admin-component",
        )
        .with_title("Shopware Administration component")
        .with_description(
            "Props, events, slots, blocks and members of one registered Administration \
             component, such as sw-entity-single-select.",
        )
        .with_mime_type("text/markdown")
    })
}

pub(super) enum ResourceTarget {
    Overview,
    Component(String),
}

impl ResourceTarget {
    /// The component resource `uri` names, unless its tool is disabled.
    pub fn parse(runtime: &McpRuntime, uri: &str) -> Option<Self> {
        if uri == OVERVIEW_URI {
            return runtime.tool_enabled(LIST_TOOL).then_some(Self::Overview);
        }
        let name = uri.strip_prefix(COMPONENT_URI_PREFIX)?;
        (!name.is_empty() && runtime.tool_enabled(GET_TOOL))
            .then(|| Self::Component(name.to_owned()))
    }

    /// The Markdown of the resource, or why there is no such resource.
    pub fn read(&self, runtime: &ToolCall<'_>) -> Result<Result<String, String>, CliError> {
        match self {
            Self::Overview => {
                let listed = call_list(runtime, json!({"namesOnly": true}))?;
                Ok(Ok(overview_markdown(&listed)))
            }
            Self::Component(name) => Ok(component(runtime, name)?
                .map(|component| component_markdown(&Value::Object(component)))),
        }
    }
}

fn overview_markdown(listed: &Value) -> String {
    let names: Vec<&str> = entries(&listed["components"])
        .iter()
        .map(|component| text(component, "name"))
        .collect();
    let mut groups: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for name in &names {
        // `sw-product` of `sw-product-detail`.
        let end = name.match_indices('-').nth(1).map_or(name.len(), |m| m.0);
        groups.entry(&name[..end]).or_default().push(name);
    }
    let mut result = format!(
        "# Administration components\n\n{} registered components. Read `{COMPONENT_URI_PREFIX}<name>` for the contract of one.\n",
        names.len()
    );
    let mut single = Vec::new();
    for (prefix, members) in groups {
        if members.len() == 1 {
            single.extend(members);
            continue;
        }
        let _ = write!(result, "\n## {prefix}\n\n{}\n", members.join(", "));
    }
    if !single.is_empty() {
        let _ = write!(result, "\n## Other\n\n{}\n", single.join(", "));
    }
    result
}

fn component_markdown(component: &Value) -> String {
    let mut result = format!("# {}\n\n", text(component, "name"));
    let deprecated = text(component, "deprecated");
    if !deprecated.is_empty() {
        let _ = writeln!(result, "- Deprecated: {}", inline(deprecated));
    }
    for (label, key) in [("Extends", "extends"), ("Mixins", "mixins")] {
        let names: Vec<&str> = entries(&component[key])
            .iter()
            .filter_map(Value::as_str)
            .collect();
        if !names.is_empty() {
            let _ = writeln!(result, "- {label}: {}", names.join(", "));
        }
    }
    for (label, key) in [
        ("Definition", "definitionPath"),
        ("Template", "templatePath"),
    ] {
        let path = text(component, key);
        if !path.is_empty() {
            let _ = writeln!(result, "- {label}: {path}");
        }
    }
    for registration in entries(&component["registrations"]) {
        let _ = writeln!(
            result,
            "- Registration ({}): {}:{}",
            text(registration, "kind"),
            text(registration, "path"),
            registration["line"]
        );
    }
    if component["openRuntimeMembers"] == json!(true) {
        result.push_str("- Further members may exist at runtime.\n");
    }
    for (title, key) in [
        ("Props", "props"),
        ("Events", "events"),
        ("Model bindings", "models"),
        ("Slots", "slots"),
        ("Blocks", "blocks"),
        ("Methods", "methods"),
        ("Computed", "computed"),
        ("Data", "data"),
        ("Inject", "inject"),
    ] {
        let items = entries(&component[key]);
        if items.is_empty() {
            continue;
        }
        let _ = write!(result, "\n## {title}\n\n");
        for item in items {
            if key == "models" {
                let _ = writeln!(
                    result,
                    "- {}: prop {}, event {}",
                    code(text(item, "directive")),
                    code(text(item, "prop")),
                    code(text(item, "event"))
                );
            } else {
                item_markdown(&mut result, item);
            }
        }
    }
    result
}

fn item_markdown(result: &mut String, item: &Value) {
    let _ = write!(result, "- {}", code(text(item, "name")));
    let mut details = Vec::new();
    let ty = text(item, "type");
    if !ty.is_empty() {
        details.push(code(ty));
    }
    if item["required"] == json!(true) {
        details.push("required".to_owned());
    }
    let default = text(item, "default");
    if !default.is_empty() {
        details.push(format!("default {}", code(default)));
    }
    let joined = |key: &str, member: fn(&Value) -> &str| {
        let values: Vec<String> = entries(&item[key])
            .iter()
            .map(|value| code(member(value)))
            .collect();
        values.join(", ")
    };
    let allowed = joined("allowedValues", |value| value.as_str().unwrap_or_default());
    if !allowed.is_empty() {
        let label = if item["allowedValuesComplete"] == json!(true) {
            "one of"
        } else {
            "for example"
        };
        details.push(format!("{label} {allowed}"));
    }
    let scope = joined("scope", |value| text(value, "name"));
    if !scope.is_empty() {
        details.push(format!("scope {scope}"));
    }
    let deprecated = text(item, "deprecated");
    if !deprecated.is_empty() {
        details.push(format!("deprecated: {}", inline(deprecated)));
    }
    let path = text(item, "path");
    if !path.is_empty() {
        details.push(format!("from {path}"));
    }
    if !details.is_empty() {
        let _ = write!(result, ": {}", details.join("; "));
    }
    let description = text(item, "description");
    if !description.is_empty() {
        let _ = write!(result, " — {}", inline(description));
    }
    result.push('\n');
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

/// `value` on one line.
fn inline(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `value` as a code span on one line.
fn code(value: &str) -> String {
    let value = inline(value);
    if value.contains('`') {
        format!("`` {value} ``")
    } else {
        format!("`{value}`")
    }
}
