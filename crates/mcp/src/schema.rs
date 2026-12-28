//! Tool definitions and input validation.
//!
//! `tools.json` holds the advertised `tools` array: names, descriptions and
//! input and output schemas. Clients put all of it into the context of a
//! model, so it stays small: of the entity spec it holds only the common
//! part, and `entity-spec.schema.json` is what arguments are validated
//! against. The validator implements the keywords those
//! schemas use (`type`, `properties`, `required`, `additionalProperties`,
//! `items`).

use std::sync::OnceLock;

use rmcp::model::Tool;
use serde_json::Value;

const TOOLS_JSON: &str = include_str!("tools.json");
const ENTITY_SPEC_JSON: &str = include_str!("entity-spec.schema.json");
/// The tools that take an entity spec as `spec`.
const ENTITY_SPEC_TOOLS: [&str; 2] = [
    "shopware_entity_schema_preview",
    "shopware_entity_schema_apply",
];

/// The tool that takes several as `entities`.
const ENTITY_CREATE_TOOL: &str = "shopware_entity_schema_create";

pub struct ToolDefinition {
    pub name: String,
    pub tool: Tool,
    /// What arguments are validated against.
    pub input_schema: Value,
}

/// The complete schema of an entity spec.
fn entity_spec_schema() -> Value {
    let mut schema: Value =
        serde_json::from_str(ENTITY_SPEC_JSON).expect("embedded entity spec schema is valid JSON");
    let definitions = schema["$defs"].take();
    resolve_references(&mut schema, &definitions);
    schema
}

/// Replaces every `$ref` to one of `definitions` by the definition.
fn resolve_references(schema: &mut Value, definitions: &Value) {
    let target = schema["$ref"]
        .as_str()
        .and_then(|reference| reference.strip_prefix("#/$defs/"))
        .map(|name| definitions[name].clone());
    if let Some(target) = target {
        *schema = target;
    }
    match schema {
        Value::Object(members) => {
            for member in members.values_mut() {
                resolve_references(member, definitions);
            }
        }
        Value::Array(items) => {
            for item in items {
                resolve_references(item, definitions);
            }
        }
        _ => {}
    }
}

pub fn tool_definitions() -> &'static [ToolDefinition] {
    static TOOLS: OnceLock<Vec<ToolDefinition>> = OnceLock::new();
    TOOLS.get_or_init(|| {
        let tools: Vec<Value> =
            serde_json::from_str(TOOLS_JSON).expect("embedded MCP tools are valid JSON");
        tools
            .into_iter()
            .map(|value| {
                let name = value["name"].as_str().unwrap_or_default().to_owned();
                let mut input_schema = value["inputSchema"].clone();
                if ENTITY_SPEC_TOOLS.contains(&name.as_str()) {
                    input_schema["properties"]["spec"] = entity_spec_schema();
                }
                if name == ENTITY_CREATE_TOOL {
                    let mut item = entity_spec_schema();
                    item["required"] =
                        input_schema["properties"]["entities"]["items"]["required"].take();
                    input_schema["properties"]["entities"]["items"] = item;
                }
                ToolDefinition {
                    name,
                    input_schema,
                    tool: serde_json::from_value(value).expect("embedded MCP tool is valid"),
                }
            })
            .collect()
    })
}

/// Why tool arguments do not match their input schema. `path` is the JSON
/// pointer of the offending value (`/` for the arguments object itself).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SchemaError {
    /// `value` is the offending value as compact JSON.
    #[error("{path}: expected {expected}, found {value}")]
    Type {
        path: String,
        expected: String,
        value: String,
    },
    #[error("{path}: unexpected properties: {}; known are: {}", .names.join(", "), .known.join(", "))]
    UnexpectedProperties {
        path: String,
        names: Vec<String>,
        known: Vec<String>,
    },
    #[error("{path}: missing required properties: {}", .names.join(", "))]
    MissingProperties { path: String, names: Vec<String> },
}

/// Validates `instance` against `schema`.
pub fn validate(instance: &Value, schema: &Value) -> Result<(), SchemaError> {
    validate_at(Some(instance), schema, "")
}

fn json_type(instance: Option<&Value>) -> &'static str {
    match instance {
        None | Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "boolean",
        Some(Value::String(_)) => "string",
        Some(Value::Array(_)) => "array",
        Some(Value::Object(_)) => "object",
        Some(Value::Number(number)) => {
            if number.is_i64() || number.is_u64() {
                "integer"
            } else {
                let value = number.as_f64().unwrap_or(0.0);
                if value.fract() == 0.0 && value.is_finite() {
                    "integer"
                } else {
                    "number"
                }
            }
        }
    }
}

/// The offending value in a type error, as compact JSON.
fn display_value(instance: Option<&Value>) -> String {
    instance.map_or_else(|| "null".into(), Value::to_string)
}

/// The pointer shown for `path`: the arguments object itself is `/`.
fn display_path(path: &str) -> String {
    if path.is_empty() {
        "/".into()
    } else {
        path.to_owned()
    }
}

fn validate_at(instance: Option<&Value>, schema: &Value, path: &str) -> Result<(), SchemaError> {
    let found = json_type(instance);
    let type_error = |expected: String| SchemaError::Type {
        path: display_path(path),
        expected,
        value: display_value(instance),
    };
    match &schema["type"] {
        Value::String(want) => {
            if !(found == want || (found == "integer" && want == "number")) {
                return Err(type_error(want.clone()));
            }
        }
        Value::Array(types) => {
            let types: Vec<&str> = types.iter().filter_map(Value::as_str).collect();
            if !(types.contains(&found) || (found == "integer" && types.contains(&"number"))) {
                return Err(type_error(format!("one of {}", types.join(", "))));
            }
        }
        _ => {}
    }
    match instance {
        Some(Value::Array(items)) => {
            if let Some(item_schema) = schema.get("items") {
                for (index, item) in items.iter().enumerate() {
                    validate_at(Some(item), item_schema, &format!("{path}/{index}"))?;
                }
            }
        }
        Some(Value::Object(map)) => {
            let mut evaluated = std::collections::BTreeSet::new();
            if let Some(Value::Object(properties)) = schema.get("properties") {
                for (name, property_schema) in properties {
                    let Some(value) = map.get(name) else { continue };
                    validate_at(Some(value), property_schema, &format!("{path}/{name}"))?;
                    evaluated.insert(name.as_str());
                }
            }
            match schema.get("additionalProperties") {
                Some(Value::Bool(false)) => {
                    let names: Vec<String> = map
                        .keys()
                        .filter(|name| !evaluated.contains(name.as_str()))
                        .cloned()
                        .collect();
                    if !names.is_empty() {
                        return Err(SchemaError::UnexpectedProperties {
                            path: display_path(path),
                            names,
                            known: schema["properties"]
                                .as_object()
                                .map(|properties| properties.keys().cloned().collect())
                                .unwrap_or_default(),
                        });
                    }
                }
                Some(additional @ Value::Object(_)) => {
                    for (name, value) in map {
                        if !evaluated.contains(name.as_str()) {
                            validate_at(Some(value), additional, &format!("{path}/{name}"))?;
                        }
                    }
                }
                _ => {}
            }
            if let Some(Value::Array(required)) = schema.get("required") {
                let names: Vec<String> = required
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|name| !map.contains_key(*name))
                    .map(str::to_owned)
                    .collect();
                if !names.is_empty() {
                    return Err(SchemaError::MissingProperties {
                        path: display_path(path),
                        names,
                    });
                }
            }
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn hover_schema() -> Value {
        tool_definitions()
            .iter()
            .find(|tool| tool.name == "shopware_hover")
            .unwrap()
            .input_schema
            .clone()
    }

    #[test]
    fn reports_validation_errors() {
        let schema = hover_schema();
        assert_eq!(
            validate(&json!({}), &schema).unwrap_err().to_string(),
            "/: missing required properties: path, line"
        );
        assert_eq!(
            validate(&json!({"path": "a", "line": "x"}), &schema)
                .unwrap_err()
                .to_string(),
            "/line: expected integer, found \"x\""
        );
        assert_eq!(
            validate(&json!({"path": "a", "line": 1.5}), &schema)
                .unwrap_err()
                .to_string(),
            "/line: expected integer, found 1.5"
        );
        assert_eq!(
            validate(&json!({"path": "a", "line": 1, "zzz": 1}), &schema)
                .unwrap_err()
                .to_string(),
            "/: unexpected properties: zzz; known are: column, line, path"
        );
        assert_eq!(
            validate(&json!({"path": null, "line": 1}), &schema)
                .unwrap_err()
                .to_string(),
            "/path: expected string, found null"
        );
        assert!(validate(&json!({"path": "a", "line": 1.0}), &schema).is_ok());
    }

    #[test]
    fn advertised_tools_stay_small() {
        let bytes: usize = tool_definitions()
            .iter()
            .map(|tool| serde_json::to_string(&tool.tool).unwrap().len())
            .sum();
        assert!(bytes < 70_000, "the tool list is {bytes} bytes");
    }

    fn property_names(schema: &Value) -> Vec<&String> {
        schema["properties"].as_object().unwrap().keys().collect()
    }

    #[test]
    fn the_advertised_spec_is_a_part_of_the_validated_one() {
        for (name, spec) in [
            ("shopware_entity_schema_preview", "/properties/spec"),
            (ENTITY_CREATE_TOOL, "/properties/entities/items"),
        ] {
            let tool = tool_definitions()
                .iter()
                .find(|tool| tool.name == name)
                .unwrap();
            let advertised = serde_json::to_value(&tool.tool).unwrap();
            let advertised = advertised["inputSchema"].pointer(spec).unwrap();
            let validated = tool.input_schema.pointer(spec).unwrap();
            for path in [
                "",
                "/properties/fields/items",
                "/properties/fields/items/properties/metadata",
                "/properties/indexes/items",
            ] {
                let advertised = advertised.pointer(path).unwrap();
                let validated = validated.pointer(path).unwrap();
                for property in property_names(advertised) {
                    assert_eq!(
                        advertised["properties"][property]["type"],
                        validated["properties"][property]["type"],
                        "{path} {property}"
                    );
                }
                assert_eq!(advertised["required"], validated["required"], "{path}");
                // What it leaves out is still accepted.
                assert!(advertised.get("additionalProperties").is_none(), "{path}");
            }
            assert!(!validated.to_string().contains("$ref"));
        }
    }

    /// Every key the server writes into a spec is one it reads back.
    #[test]
    fn the_validated_spec_knows_every_kind_of_definition() {
        let schema = entity_spec_schema().to_string();
        for key in [
            "inheritanceAware",
            "associationInherited",
            "associationAutoload",
            "writeProtected",
            "writeProtectedScopes",
            "associationWriteProtected",
            "translationWriteProtected",
            "translationInherited",
            "reverseInheritedProperty",
            "jsonPropertyMappingExpression",
            "apiAwareSources",
            "conditionalAssociation",
            "minimumAdditionalArguments",
            "bulkExtensions",
            "definitionBehavior",
            "definitionMetadata",
            "parentDefinitionClass",
            "overrideDefaultFields",
            "overrideBaseFields",
            "hydratorClass",
        ] {
            assert!(schema.contains(&format!("\"{key}\"")), "{key}");
        }
    }

    #[test]
    fn a_short_spec_is_valid_and_a_wrong_key_names_the_right_ones() {
        let spec = |field: Value| json!({"pluginRootUri": "p", "className": "Post", "entityName": "acme_post", "fields": [field]});
        let schema = entity_spec_schema();
        validate(
            &spec(json!({"kind": "string", "propertyName": "name"})),
            &schema,
        )
        .unwrap();
        let error = validate(
            &spec(json!({"kind": "many-to-one", "onDelete": "cascade"})),
            &schema,
        )
        .unwrap_err()
        .to_string();
        assert!(error.starts_with("/fields/0: unexpected properties: onDelete"));
        assert!(error.contains("deleteBehavior"), "{error}");
    }
}
