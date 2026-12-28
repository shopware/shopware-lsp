//! Changing a loaded spec by the parts a caller names.
//!
//! A change is a spec that holds only what differs: a field is found by its
//! property, and a member that is not given keeps its value.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};
use swlsp_cli_core::CliError;
use swlsp_entityschema_model as es;
use swlsp_textutil::case::camel_to_snake;

type Object = Map<String, Value>;

/// Members that say which entity is meant or that are changed on their own.
const HANDLED: [&str; 8] = [
    "className",
    "entityName",
    "fields",
    "indexes",
    "mode",
    "pluginRootUri",
    "removeFields",
    "removeIndexes",
];

/// What a field keeps when its kind changes, because every kind has it.
const COMMON: [&str; 9] = [
    "apiAware",
    "apiAwareSources",
    "associationApiAware",
    "editable",
    "id",
    "propertyName",
    "required",
    "storageName",
    "translated",
];

/// What follows from the target of a relation.
const TARGET: [&str; 9] = [
    "mappingDefinitionClass",
    "mappingLocalColumn",
    "mappingReferenceColumn",
    "referenceField",
    "referenceStorageName",
    "targetCollectionClass",
    "targetDefinitionClass",
    "targetEntityClass",
    "targetEntityName",
];

/// What a change did to the entity, for whatever refers to it.
#[derive(Debug, Default)]
pub(super) struct Change {
    /// The new name of every renamed column.
    pub(super) renamed: BTreeMap<String, String>,
    pub(super) removed: BTreeSet<String>,
    /// The properties of the new fields.
    pub(super) added: BTreeSet<String>,
    /// New fields to add once the rest of the call is written.
    pub(super) later: Vec<Value>,
}

/// Applies `patch` to `target`, a spec or one entity of a bulk extension.
/// New fields that `is_later` selects are returned instead of added.
pub(super) fn change(
    target: &mut Object,
    patch: &Object,
    is_later: impl Fn(&Object) -> bool,
) -> Result<Change, CliError> {
    let mut change = Change::default();
    let mut fields = take_objects(target, "fields");
    for name in names(patch, "removeFields") {
        let index = find(&fields, &name).ok_or_else(|| unknown(&fields, &name, "remove"))?;
        let field = fields.remove(index);
        change.removed.extend(column(&field));
        remove_reference_version(&mut fields, &field, &mut change);
    }
    for given in objects(patch, "fields") {
        let name = property(given);
        let known = if name.is_empty() {
            // A hierarchy is the only one of its kind.
            fields
                .iter()
                .position(|field| field["kind"] == given["kind"])
        } else {
            find(&fields, name)
        };
        if let Some(index) = known {
            change_field(&mut fields[index], given, &mut change);
            continue;
        }
        if given.contains_key("renameTo") || text(given, "kind").is_empty() {
            return Err(unknown(&fields, name, "change"));
        }
        if is_later(given) {
            change.later.push(Value::Object(given.clone()));
        } else {
            fields.push(given.clone());
        }
        change.added.insert(name.to_owned());
    }
    // An association of the entity with itself, such as `children`.
    let own = text(target, "definitionClass").to_owned();
    if !own.is_empty() {
        follow(&mut fields, &own, &change);
    }
    put(target, "fields", fields);
    change_indexes(target, patch, &change)?;
    for (key, value) in patch {
        if !HANDLED.contains(&key.as_str()) {
            merge(target, key, value);
        }
    }
    Ok(change)
}

fn change_field(field: &mut Object, given: &Object, change: &mut Change) {
    let before = column(field);
    let differs = |key: &str| {
        given
            .get(key)
            .is_some_and(|value| Some(value) != field.get(key))
    };
    let new_kind = differs("kind");
    let new_target = differs("targetEntityName") || differs("targetDefinitionClass");
    if new_kind {
        field.retain(|key, _| COMMON.contains(&key.as_str()));
    }
    if new_target {
        field.retain(|key, _| !TARGET.contains(&key.as_str()));
    }
    if new_kind || new_target {
        // Without its source it is completed like a new field.
        field.remove("raw");
    }
    let old = property(field).to_owned();
    if let Some(new) = given.get("renameTo").and_then(Value::as_str) {
        // Names that do not follow the property were chosen, and stay.
        for (key, suffix) in [("storageName", ""), ("storageName", "_id")] {
            if text(field, key) == format!("{}{suffix}", camel_to_snake(&old)) {
                set(field, key, format!("{}{suffix}", camel_to_snake(new)));
                break;
            }
        }
        if text(field, "foreignKeyPropertyName") == format!("{old}Id") {
            set(field, "foreignKeyPropertyName", format!("{new}Id"));
        }
        set(field, "propertyName", new.to_owned());
    }
    for (key, value) in given {
        if key != "renameTo" && key != "propertyName" {
            merge(field, key, value);
        }
    }
    if let Some(before) = before {
        match column(field) {
            Some(after) if after != before => {
                change.renamed.insert(before, after);
            }
            None => {
                change.removed.insert(before);
            }
            _ => {}
        }
    }
}

/// Keeps the associations that point to `definition_class` in step with its
/// columns. Returns whether one of them changed.
pub(super) fn follow(fields: &mut Vec<Object>, definition_class: &str, change: &Change) -> bool {
    let mut changed = false;
    fields.retain_mut(|field| {
        if !matches!(
            text(field, "kind"),
            es::FIELD_ONE_TO_MANY | es::FIELD_ONE_TO_ONE
        ) || text(field, "targetDefinitionClass").trim_start_matches('\\')
            != definition_class.trim_start_matches('\\')
        {
            return true;
        }
        let refers = text(field, "referenceStorageName").to_owned();
        if change.removed.contains(&refers) {
            changed = true;
            return false;
        }
        if let Some(new) = change.renamed.get(&refers) {
            for key in ["referenceStorageName", "referenceField"] {
                if text(field, key) == refers {
                    set(field, key, new.clone());
                }
            }
            changed = true;
        }
        true
    });
    changed
}

/// Drops the entities a bulk extension adds nothing to any more. The last one
/// stays: the class needs one.
pub(super) fn drop_empty(entities: &mut Vec<Object>) {
    let is_empty = |entity: &Object| {
        objects(entity, "fields").next().is_none() && objects(entity, "indexes").next().is_none()
    };
    let last = entities
        .iter()
        .all(is_empty)
        .then(|| entities.pop())
        .flatten();
    entities.retain(|entity| !is_empty(entity));
    entities.extend(last);
}

fn change_indexes(target: &mut Object, patch: &Object, change: &Change) -> Result<(), CliError> {
    let mut indexes = take_objects(target, "indexes");
    for name in names(patch, "removeIndexes") {
        let before = indexes.len();
        indexes.retain(|index| text(index, "name") != name);
        if indexes.len() == before {
            return Err(CliError::fail(format!("there is no index {name}")));
        }
    }
    indexes.retain_mut(|index| {
        let Some(columns) = index.get_mut("columns").and_then(Value::as_array_mut) else {
            return true;
        };
        for column in columns.iter_mut() {
            let new = column.as_str().and_then(|name| change.renamed.get(name));
            if let Some(new) = new {
                *column = Value::String(new.clone());
            }
        }
        !columns
            .iter()
            .filter_map(Value::as_str)
            .any(|column| change.removed.contains(column))
    });
    for given in objects(patch, "indexes") {
        let name = text(given, "name");
        match indexes.iter_mut().find(|index| text(index, "name") == name) {
            Some(index) => *index = given.clone(),
            None => indexes.push(given.clone()),
        }
    }
    if !indexes.is_empty() || target.contains_key("indexes") {
        put(target, "indexes", indexes);
    }
    Ok(())
}

/// The version a foreign key to a versioned entity needs goes with the last
/// foreign key to that entity.
fn remove_reference_version(fields: &mut Vec<Object>, removed: &Object, change: &mut Change) {
    let target = text(removed, "targetDefinitionClass");
    if target.is_empty() || column(removed).is_none() {
        return;
    }
    let refers = |field: &Object| text(field, "targetDefinitionClass") == target;
    let is_version = |field: &Object| text(field, "kind") == es::FIELD_REFERENCE_VERSION;
    if fields
        .iter()
        .any(|field| refers(field) && !is_version(field) && column(field).is_some())
    {
        return;
    }
    fields.retain(|field| {
        let goes = refers(field) && is_version(field);
        if goes {
            change.removed.extend(column(field));
        }
        !goes
    });
}

/// The column `field` owns.
fn column(field: &Object) -> Option<String> {
    let owns = !matches!(
        text(field, "kind"),
        es::FIELD_ONE_TO_MANY | es::FIELD_MANY_TO_MANY
    ) && field.get("usesExistingColumn") != Some(&Value::Bool(true));
    let name = text(field, "storageName");
    (owns && !name.is_empty()).then(|| name.to_owned())
}

fn unknown(fields: &[Object], name: &str, verb: &str) -> CliError {
    if let Some(owner) = fields
        .iter()
        .find(|field| !name.is_empty() && text(field, "foreignKeyPropertyName") == name)
    {
        return CliError::fail(format!(
            "{name} is the foreign key of {0}; {verb} {0} instead",
            property(owner)
        ));
    }
    let mut message = format!("there is no field {name:?} to {verb}");
    if let Some(meant) = swlsp_suggestion::unique_closest_by(
        name,
        fields.iter().map(property),
        swlsp_suggestion::Case::Sensitive,
        2,
        |candidate| candidate,
    ) {
        message.push_str(&format!("; did you mean {meant}?"));
    } else if verb == "change" {
        message.push_str("; a new field needs its kind");
    }
    CliError::fail(message)
}

/// Sets `key`, member by member for an object; `null` removes it.
fn merge(target: &mut Object, key: &str, value: &Value) {
    match (target.get_mut(key), value) {
        (_, Value::Null) => {
            target.remove(key);
        }
        (Some(Value::Object(known)), Value::Object(given)) => {
            for (key, value) in given {
                merge(known, key, value);
            }
        }
        _ => {
            target.insert(key.to_owned(), value.clone());
        }
    }
}

fn find(fields: &[Object], name: &str) -> Option<usize> {
    fields.iter().position(|field| property(field) == name)
}

fn property(field: &Object) -> &str {
    text(field, "propertyName")
}

pub(super) fn text<'a>(object: &'a Object, key: &str) -> &'a str {
    object.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn set(object: &mut Object, key: &str, value: String) {
    object.insert(key.to_owned(), Value::String(value));
}

pub(super) fn objects<'a>(object: &'a Object, key: &str) -> impl Iterator<Item = &'a Object> {
    object
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
}

pub(super) fn names(object: &Object, key: &str) -> Vec<String> {
    object
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|name| name.as_str().map(str::to_owned))
        .collect()
}

pub(super) fn take_objects(object: &mut Object, key: &str) -> Vec<Object> {
    match object.remove(key) {
        Some(Value::Array(items)) => items
            .into_iter()
            .filter_map(|item| match item {
                Value::Object(item) => Some(item),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

pub(super) fn put(object: &mut Object, key: &str, items: Vec<Object>) {
    object.insert(
        key.to_owned(),
        Value::Array(items.into_iter().map(Value::Object).collect()),
    );
}
