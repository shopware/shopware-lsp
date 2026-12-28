//! Fills what a short entity spec leaves out from the plugin and the
//! workspace index, so that a caller names a field by its kind and property
//! and a relation by its target entity.
//!
//! Only new things are completed: a field imported from a definition (it has
//! `raw`) and every value the caller set stay as they are.

use swlsp_shopware_entityschema::{self as es, EntitySpec, FieldSpec, RelationTarget};
use swlsp_uriutil::file_uri;

use crate::scaffold::entity_schema::{Lookup, is_test_definition};
use crate::scaffold::paths;
use crate::scaffold::snake_case;

/// The directory of a new definition below the PSR-4 source root.
const CONTENT_DIRECTORY: &str = "Content";

/// The directory `spec` belongs to when it names none: the one of its
/// namespace, else the one its class name suggests.
pub(crate) fn default_directory(plugin: &es::PluginContext, spec: &EntitySpec) -> String {
    let namespace = spec.namespace.trim_matches('\\');
    if let Some(relative) = namespace.strip_prefix(plugin.base_namespace.as_str())
        && (relative.is_empty() || relative.starts_with('\\'))
        && !namespace.is_empty()
    {
        let relative = relative.trim_start_matches('\\').replace('\\', "/");
        return paths::join(&[&plugin.source_root, &relative]);
    }
    paths::join(&[&plugin.source_root, CONTENT_DIRECTORY, &spec.class_name])
}

/// Completes the identity of a spec whose directory is known.
pub(crate) fn complete_identity(spec: &mut EntitySpec, plugin: &es::PluginContext) {
    if spec.mode.is_empty() {
        spec.mode = "new".to_owned();
    }
    if spec.definition_kind.is_empty() {
        spec.definition_kind = es::DEFINITION_ENTITY.to_owned();
    }
    if spec.namespace.is_empty() {
        spec.namespace = plugin.namespace.clone();
    }
    if spec.service_uri.is_empty()
        && let Some(service) = plugin.service_uris.first()
    {
        spec.service_uri = file_uri(service);
    }
    if spec.mode == "new"
        && spec.definition_kind == es::DEFINITION_ENTITY
        && !spec.fields.iter().any(|field| field.kind == es::FIELD_ID)
    {
        // Customers who may read a record need to refer to it.
        let api_aware = spec.fields.iter().any(|field| field.api_aware);
        spec.fields.insert(
            0,
            FieldSpec {
                id: "id".to_owned(),
                kind: es::FIELD_ID.to_owned(),
                api_aware,
                editable: true,
                ..FieldSpec::default()
            },
        );
    }
}

/// Completes the new fields of a spec: names, relation targets and the
/// version field a relation to a versioned entity needs.
pub(crate) fn complete_fields(spec: &mut EntitySpec, lookup: &Lookup) {
    // Only for the class names it derives.
    let owner = es::complete_spec(spec.clone());
    for field in &mut spec.fields {
        complete_field(field, &owner, lookup);
    }
    let mapping = spec.definition_kind == es::DEFINITION_MAPPING;
    add_reference_versions(&mut spec.fields, mapping, &owner.definition_class, lookup);
    for target in &mut spec.bulk_extensions {
        let owner = EntitySpec {
            entity_name: target.entity_name.clone(),
            ..owner.clone()
        };
        for field in &mut target.fields {
            complete_field(field, &owner, lookup);
        }
        add_reference_versions(
            &mut target.fields,
            false,
            &target.extended_definition_class,
            lookup,
        );
    }
}

fn is_new(field: &FieldSpec) -> bool {
    field.raw.is_empty()
}

fn is_to_one(kind: &str) -> bool {
    kind == es::FIELD_MANY_TO_ONE || kind == es::FIELD_ONE_TO_ONE
}

fn is_relation(kind: &str) -> bool {
    is_to_one(kind)
        || matches!(
            kind,
            es::FIELD_FOREIGN_KEY
                | es::FIELD_REFERENCE_VERSION
                | es::FIELD_ONE_TO_MANY
                | es::FIELD_MANY_TO_MANY
        )
}

fn fill(value: &mut String, derived: impl FnOnce() -> String) {
    if value.is_empty() {
        *value = derived();
    }
}

fn complete_field(field: &mut FieldSpec, owner: &EntitySpec, lookup: &Lookup) {
    if !is_new(field) || field.kind == es::FIELD_LOCKED {
        return;
    }
    field.editable = true;
    fill(&mut field.id, || {
        if field.property_name.is_empty() {
            field.kind.clone()
        } else {
            field.property_name.clone()
        }
    });
    if is_relation(&field.kind) {
        complete_target(field, owner, lookup);
    }
    match field.kind.as_str() {
        kind if is_to_one(kind) => {
            if !field.property_name.is_empty() {
                fill(&mut field.storage_name, || {
                    format!("{}_id", snake_case(&field.property_name))
                });
            }
        }
        es::FIELD_ONE_TO_MANY => {
            let target = lookup.get(&field.target_definition_class);
            fill(&mut field.reference_storage_name, || {
                back_reference(&owner.entity_name, target.as_ref())
            });
        }
        es::FIELD_MANY_TO_MANY => {
            fill(&mut field.mapping_local_column, || {
                format!("{}_id", owner.entity_name)
            });
            if !field.target_entity_name.is_empty() {
                fill(&mut field.mapping_reference_column, || {
                    format!("{}_id", field.target_entity_name)
                });
            }
            if !field.target_definition_class.is_empty() {
                fill(&mut field.mapping_definition_class, || {
                    let target = es::short_class(&field.target_definition_class);
                    let name = format!(
                        "{}{}",
                        owner.class_name,
                        target.strip_suffix("Definition").unwrap_or(target)
                    );
                    format!(
                        "{}\\Aggregate\\{name}\\{name}Definition",
                        owner.namespace.trim_matches('\\')
                    )
                });
            }
        }
        // These get their fixed names from `complete_spec`.
        es::FIELD_ID
        | es::FIELD_AUTO_INCREMENT
        | es::FIELD_VERSION
        | es::FIELD_REFERENCE_VERSION
        | es::FIELD_CREATED_AT
        | es::FIELD_UPDATED_AT
        | es::FIELD_HIERARCHY => {}
        _ if field.implementation.is_some() => {}
        _ => {
            let property = &field.property_name;
            fill(&mut field.storage_name, || snake_case(property));
        }
    }
}

/// Why `spec` cannot be new: its technical name is taken.
pub(crate) fn already_defined(spec: &EntitySpec, lookup: &Lookup) -> Option<String> {
    if spec.mode != "new" || spec.definition_kind != es::DEFINITION_ENTITY {
        return None;
    }
    let existing = lookup.entity(&spec.entity_name)?;
    (!is_test_definition(&existing.definition_class)).then(|| {
        format!(
            "{} is already defined by {}; load that definition to edit it, or choose another name",
            spec.entity_name, existing.definition_class
        )
    })
}

/// Says which entity a relation names in vain, and which one is meant.
pub(crate) fn name_unknown_targets(
    issues: &mut [es::ValidationIssue],
    spec: &EntitySpec,
    lookup: &Lookup,
) {
    let fields = || {
        spec.fields.iter().chain(
            spec.bulk_extensions
                .iter()
                .flat_map(|target| &target.fields),
        )
    };
    for issue in issues
        .iter_mut()
        .filter(|issue| issue.code == "entity.relation.target.missing")
    {
        let Some(field) = fields().find(|field| field.id == issue.field_id) else {
            continue;
        };
        let name = field.target_entity_name.as_str();
        if name.is_empty() || lookup.entity(name).is_some() {
            continue;
        }
        issue.message = format!("The entity {name} does not exist");
        if let Some(meant) = swlsp_suggestion::unique_closest_by(
            name,
            lookup.entity_names(),
            swlsp_suggestion::Case::Sensitive,
            2,
            |candidate| candidate,
        ) {
            issue.message.push_str(&format!("; did you mean {meant}?"));
        }
    }
}

/// The column of `target` that refers to `entity`: for `acme_blog_post` the
/// first of `acme_blog_post_id`, `blog_post_id` and `post_id` it has.
fn back_reference(entity: &str, target: Option<&RelationTarget>) -> String {
    let columns = target.map_or(&[][..], |target| target.fields.as_slice());
    let mut name = entity;
    loop {
        let column = format!("{name}_id");
        if columns.iter().any(|field| field.storage_name == column) {
            return column;
        }
        match name.split_once('_') {
            Some((_, rest)) => name = rest,
            None => return format!("{entity}_id"),
        }
    }
}

/// Resolves the target of a relation from its entity name or definition
/// class. A definition that does not exist yet is left to the caller.
fn complete_target(field: &mut FieldSpec, owner: &EntitySpec, lookup: &Lookup) {
    let own = field.target_definition_class.is_empty()
        && field.target_entity_name == owner.entity_name
        && !owner.entity_name.is_empty();
    let target = if own {
        Some(RelationTarget {
            definition_class: owner.definition_class.clone(),
            entity_class: owner.entity_class.clone(),
            collection_class: owner.collection_class.clone(),
            entity_name: owner.entity_name.clone(),
            ..RelationTarget::default()
        })
    } else if field.target_definition_class.is_empty() {
        lookup.entity(&field.target_entity_name)
    } else {
        lookup.get(field.target_definition_class.trim_start_matches('\\'))
    };
    let Some(target) = target else {
        return;
    };
    fill(&mut field.target_definition_class, || {
        target.definition_class
    });
    fill(&mut field.target_entity_class, || target.entity_class);
    fill(&mut field.target_collection_class, || {
        target.collection_class
    });
    fill(&mut field.target_entity_name, || target.entity_name);
}

/// Adds the `ReferenceVersionField` of every new foreign key to a versioned
/// entity such as `product`. Without it the foreign key names only a part of
/// the primary key, which MySQL 8.4 refuses.
fn add_reference_versions(
    fields: &mut Vec<FieldSpec>,
    mapping: bool,
    own_definition: &str,
    lookup: &Lookup,
) {
    let mut index = 0;
    while index < fields.len() {
        let field = &fields[index];
        index += 1;
        let physical = field
            .behavior
            .as_ref()
            .is_none_or(|behavior| !behavior.no_constraint && !behavior.runtime);
        if !is_new(field)
            || !physical
            || field.uses_existing_column
            || !(is_to_one(&field.kind) || field.kind == es::FIELD_FOREIGN_KEY)
            || field.target_definition_class == own_definition
            || !lookup
                .get(&field.target_definition_class)
                .is_some_and(|target| target.version_aware)
        {
            continue;
        }
        let target = field.target_definition_class.clone();
        if fields.iter().any(|other| {
            other.kind == es::FIELD_REFERENCE_VERSION && other.target_definition_class == target
        }) {
            continue;
        }
        let version = FieldSpec {
            id: format!("{}-version", field.target_entity_name),
            kind: es::FIELD_REFERENCE_VERSION.to_owned(),
            target_definition_class: target,
            target_entity_name: field.target_entity_name.clone(),
            required: field.required,
            primary: mapping && field.primary,
            editable: true,
            ..FieldSpec::default()
        };
        fields.insert(index, version);
        index += 1;
    }
}

/// The specs to preview next: the mapping definitions the many-to-many
/// fields of `spec` name and nobody has defined yet.
pub(crate) fn missing_mappings(spec: &EntitySpec, lookup: &Lookup) -> Vec<EntitySpec> {
    let mut result: Vec<EntitySpec> = Vec::new();
    for field in &spec.fields {
        let class = field.mapping_definition_class.trim_matches('\\');
        if field.kind != es::FIELD_MANY_TO_MANY
            || class.is_empty()
            || field.target_entity_name.is_empty()
            || lookup.get(class).is_some()
            || result.iter().any(|known| known.definition_class == class)
        {
            continue;
        }
        let Some((namespace, short)) = class.rsplit_once('\\') else {
            continue;
        };
        let class_name = short.strip_suffix("Definition").unwrap_or(short);
        let side = |entity: &str, definition: &str, column: &str| FieldSpec {
            kind: es::FIELD_MANY_TO_ONE.to_owned(),
            property_name: swlsp_textutil::case::snake_to_camel(
                column.strip_suffix("_id").unwrap_or(column),
            ),
            storage_name: column.to_owned(),
            target_entity_name: entity.to_owned(),
            target_definition_class: definition.to_owned(),
            required: true,
            primary: true,
            delete_behavior: es::DELETE_CASCADE.to_owned(),
            editable: true,
            ..FieldSpec::default()
        };
        result.push(EntitySpec {
            mode: "new".to_owned(),
            definition_kind: es::DEFINITION_MAPPING.to_owned(),
            plugin_root_uri: spec.plugin_root_uri.clone(),
            class_name: class_name.to_owned(),
            definition_class: class.to_owned(),
            namespace: namespace.to_owned(),
            entity_name: format!("{}_{}", spec.entity_name, field.target_entity_name),
            create_migration: true,
            fields: vec![
                side(
                    &spec.entity_name,
                    &spec.definition_class,
                    &field.mapping_local_column,
                ),
                side(
                    &field.target_entity_name,
                    &field.target_definition_class,
                    &field.mapping_reference_column,
                ),
            ],
            ..EntitySpec::default()
        });
    }
    result
}
