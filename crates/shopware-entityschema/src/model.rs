//! Normalized DAL entity model.
//!
//! The same model drives previews, migrations, committed snapshots and drift
//! detection. Enumerations are kept as strings so unknown client values survive
//! until validation reports them.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use sha2::{Digest, Sha256};

use crate::render::complete_spec;

pub use swlsp_entityschema_model::*;

/// An entity schema error. Cloneable, because import results (errors
/// included) are memoized per scan.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    /// The workspace index has not finished; the catalog cannot be read yet.
    #[error("entity schema index is not ready; wait for workspace indexing to finish")]
    IndexNotReady,
    /// A schema, specification or plugin layout problem.
    #[error("{0}")]
    Message(String),
    #[error(transparent)]
    Index(Arc<swlsp_store::Error>),
    #[error(transparent)]
    PhpRewrite(Arc<swlsp_php_rewrite::Error>),
    #[error(transparent)]
    Rewrite(Arc<swlsp_rewrite::RewriteError>),
    #[error(transparent)]
    Io(Arc<std::io::Error>),
    #[error(transparent)]
    Json(Arc<serde_json::Error>),
}

macro_rules! from_source {
    ($($source:ty => $variant:ident),* $(,)?) => {$(
        impl From<$source> for Error {
            fn from(error: $source) -> Self {
                Error::$variant(Arc::new(error))
            }
        }
    )*};
}

from_source! {
    swlsp_store::Error => Index,
    swlsp_php_rewrite::Error => PhpRewrite,
    swlsp_rewrite::RewriteError => Rewrite,
    std::io::Error => Io,
    serde_json::Error => Json,
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

macro_rules! errorf {
    ($($arg:tt)*) => { $crate::model::Error::Message(format!($($arg)*)) };
}
pub(crate) use errorf;

pub fn empty_schema() -> Schema {
    Schema::default()
}

pub fn schema_from_spec(spec: &EntitySpec) -> Result<Entity> {
    let spec = complete_spec(spec.clone());
    schema_from_completed_spec(&spec)
}

fn schema_from_completed_spec(spec: &EntitySpec) -> Result<Entity> {
    if spec.definition_kind == DEFINITION_BULK_EXTENSION {
        return Err(errorf!(
            "BulkEntityExtension owns multiple partial entities; use SchemaEntitiesFromSpec"
        ));
    }
    let columns = if spec.definition_kind == DEFINITION_ENTITY
        && !spec
            .definition_behavior
            .as_ref()
            .is_some_and(|behavior| behavior.override_default_fields)
    {
        default_timestamp_columns()
    } else {
        BTreeMap::new()
    };
    let mut entity = Entity {
        name: spec.entity_name.clone(),
        external: spec.definition_kind == DEFINITION_EXTENSION,
        columns,
        ..Entity::default()
    };
    let fields = schema_definition_fields(spec);
    let mut reference_versions: HashMap<&str, &FieldSpec> = HashMap::new();
    for field in fields.iter() {
        if field.kind == FIELD_REFERENCE_VERSION && !field.target_definition_class.is_empty() {
            reference_versions.insert(&field.target_definition_class, field);
        }
    }
    for field in fields.iter() {
        if is_implicit_timestamp_field(spec, &field.kind) {
            continue;
        }
        if !field.editable && field.kind == FIELD_LOCKED {
            continue;
        }
        if field
            .behavior
            .as_ref()
            .is_some_and(|behavior| behavior.runtime)
        {
            continue;
        }
        if field.translated
            || field.kind == FIELD_ONE_TO_MANY
            || field.kind == FIELD_MANY_TO_MANY
            || ((field.kind == FIELD_ONE_TO_ONE || field.kind == FIELD_MANY_TO_ONE)
                && field.uses_existing_column)
        {
            continue;
        }
        if field.storage_name.is_empty() {
            return Err(errorf!(
                "field {:?} has no storage name",
                field.property_name
            ));
        }
        let sql_type = sql_type(field)?;
        let mut column = Column {
            name: field.storage_name.clone(),
            sql_type,
            not_null: field.required,
            backfill_sql: field.migration_default.trim().to_owned(),
            ..Column::default()
        };
        if field.primary || field.kind == FIELD_ID || field.kind == FIELD_VERSION {
            column.primary_key = true;
            column.not_null = true;
        }
        if field.kind == FIELD_AUTO_INCREMENT {
            column.auto_increment = true;
            column.not_null = true;
        }
        entity.columns.insert(column.name.clone(), column);
        if is_foreign_key_kind(&field.kind)
            && !field
                .behavior
                .as_ref()
                .is_some_and(|behavior| behavior.no_constraint)
        {
            let reference_column = if field.reference_storage_name.is_empty() {
                "id".to_owned()
            } else {
                field.reference_storage_name.clone()
            };
            let mut on_delete = field.delete_behavior.clone();
            if on_delete.is_empty() {
                on_delete = default_delete_rule(field.required).to_owned();
            }
            let fk_name =
                generated_database_object_name("fk", &spec.entity_name, &field.storage_name);
            let mut columns = vec![field.storage_name.clone()];
            let mut reference_columns = vec![reference_column.clone()];
            let mut stored_columns = Vec::new();
            let mut stored_reference_columns = Vec::new();
            if field.kind == FIELD_HIERARCHY && field.hierarchy_version_aware {
                entity.columns.insert(
                    "parent_version_id".to_owned(),
                    Column {
                        name: "parent_version_id".to_owned(),
                        sql_type: "BINARY(16)".to_owned(),
                        ..Column::default()
                    },
                );
                columns.push("parent_version_id".to_owned());
                reference_columns.push("version_id".to_owned());
                stored_columns = columns.clone();
                stored_reference_columns = reference_columns.clone();
            } else if let Some(version_field) =
                reference_versions.get(field.target_definition_class.as_str())
            {
                columns.push(version_field.storage_name.clone());
                reference_columns.push("version_id".to_owned());
                stored_columns = columns.clone();
                stored_reference_columns = reference_columns.clone();
            }
            entity.foreign_keys.insert(
                fk_name.clone(),
                ForeignKey {
                    name: fk_name,
                    column: field.storage_name.clone(),
                    reference_entity: field.target_entity_name.clone(),
                    reference_column,
                    columns: stored_columns,
                    reference_columns: stored_reference_columns,
                    on_delete,
                    on_update: "cascade".to_owned(),
                },
            );
            let index_name =
                generated_database_object_name("idx", &spec.entity_name, &field.storage_name);
            entity.indexes.insert(
                index_name.clone(),
                Index {
                    name: index_name,
                    unique: false,
                    columns,
                },
            );
        }
    }
    for index in &spec.indexes {
        if index.translation {
            continue;
        }
        entity.indexes.insert(
            index.name.clone(),
            Index {
                name: index.name.clone(),
                unique: index.kind == INDEX_UNIQUE,
                columns: index.columns.clone(),
            },
        );
    }
    Ok(entity)
}

/// Fields contributing to the definition's schema: overridden default
/// fields, the defineFields fields, then overridden base fields.
pub(crate) fn schema_definition_fields(spec: &EntitySpec) -> std::borrow::Cow<'_, [FieldSpec]> {
    let Some(behavior) = &spec.definition_behavior else {
        return std::borrow::Cow::Borrowed(&spec.fields);
    };
    let mut extra = 0;
    if behavior.override_default_fields {
        extra += behavior.default_fields.len();
    }
    if behavior.override_base_fields {
        extra += behavior.base_fields.len();
    }
    if extra == 0 {
        return std::borrow::Cow::Borrowed(&spec.fields);
    }
    let mut fields = Vec::with_capacity(spec.fields.len() + extra);
    if behavior.override_default_fields {
        fields.extend(behavior.default_fields.iter().cloned());
    }
    fields.extend(spec.fields.iter().cloned());
    if behavior.override_base_fields {
        fields.extend(behavior.base_fields.iter().cloned());
    }
    std::borrow::Cow::Owned(fields)
}

fn default_timestamp_columns() -> BTreeMap<String, Column> {
    BTreeMap::from([
        (
            "created_at".to_owned(),
            Column {
                name: "created_at".to_owned(),
                sql_type: "DATETIME(3)".to_owned(),
                not_null: true,
                backfill_sql: "CURRENT_TIMESTAMP(3)".to_owned(),
                ..Column::default()
            },
        ),
        (
            "updated_at".to_owned(),
            Column {
                name: "updated_at".to_owned(),
                sql_type: "DATETIME(3)".to_owned(),
                ..Column::default()
            },
        ),
    ])
}

/// The parent table and, when enabled, its translation table, so the two DAL
/// definitions cannot drift apart.
pub fn schema_entities_from_spec(spec: &EntitySpec) -> Result<Vec<Entity>> {
    let spec = complete_spec(spec.clone());
    if spec.definition_kind == DEFINITION_BULK_EXTENSION {
        let mut result = Vec::with_capacity(spec.bulk_extensions.len());
        for target in &spec.bulk_extensions {
            result.push(schema_from_spec(&bulk_target_entity_spec(&spec, target))?);
        }
        return Ok(result);
    }
    if spec.definition_kind != DEFINITION_ENTITY
        && spec
            .translation
            .as_ref()
            .is_some_and(|translation| translation.enabled)
    {
        return Err(errorf!(
            "{} definitions cannot own translation bundles",
            spec.definition_kind
        ));
    }
    let parent = schema_from_completed_spec(&spec)?;
    let mut result = vec![parent];
    if !spec
        .translation
        .as_ref()
        .is_some_and(|translation| translation.enabled)
    {
        return Ok(result);
    }
    result.push(translation_schema_from_spec(&spec)?);
    Ok(result)
}

pub(crate) fn bulk_target_entity_spec(
    owner: &EntitySpec,
    target: &BulkExtensionTargetSpec,
) -> EntitySpec {
    complete_spec(EntitySpec {
        mode: "edit".to_owned(),
        definition_kind: DEFINITION_EXTENSION.to_owned(),
        namespace: owner.namespace.clone(),
        class_name: owner.class_name.clone(),
        definition_class: owner.definition_class.clone(),
        shopware_version: owner.shopware_version.clone(),
        entity_name: target.entity_name.clone(),
        extended_definition_class: target.extended_definition_class.clone(),
        extended_fields: target.extended_fields.clone(),
        fields: target.fields.clone(),
        indexes: target.indexes.clone(),
        create_migration: owner.create_migration,
        ..EntitySpec::default()
    })
}

/// Adds the database objects owned by `spec`. Multiple EntityExtension
/// classes may contribute disjoint columns to the same external table.
pub fn merge_spec_schema(schema: &mut Schema, spec: &EntitySpec) -> Result<()> {
    for entity in schema_entities_from_spec(spec)? {
        merge_schema_entity(schema, entity)?;
    }
    Ok(())
}

/// Swaps one class's owned database contribution without removing fields
/// contributed by another EntityExtension for the same table.
pub fn replace_spec_schema(
    schema: &mut Schema,
    previous: Option<&EntitySpec>,
    next: &EntitySpec,
) -> Result<()> {
    if let Some(previous) = previous {
        for entity in schema_entities_from_spec(previous)? {
            remove_schema_entity_contribution(schema, &entity);
        }
    }
    merge_spec_schema(schema, next)
}

fn merge_schema_entity(schema: &mut Schema, incoming: Entity) -> Result<()> {
    let Some(existing) = schema.entities.get(&incoming.name) else {
        schema.entities.insert(incoming.name.clone(), incoming);
        return Ok(());
    };
    if !existing.external && !incoming.external {
        if same_schema_entity(existing, &incoming) {
            return Ok(());
        }
        return Err(errorf!(
            "entity {} is defined more than once",
            incoming.name
        ));
    }
    let name = incoming.name.clone();
    let (mut existing, incoming) = if existing.external && !incoming.external {
        (incoming, existing.clone())
    } else {
        (existing.clone(), incoming)
    };
    existing.external = existing.external && incoming.external;
    for (column_name, column) in incoming.columns {
        if let Some(current) = existing.columns.get(&column_name)
            && *current != column
        {
            return Err(errorf!(
                "entity {} column {} is extended with conflicting definitions",
                incoming.name,
                column_name
            ));
        }
        existing.columns.insert(column_name, column);
    }
    for (index_name, index) in incoming.indexes {
        if let Some(current) = existing.indexes.get(&index_name)
            && !same_index(current, &index)
        {
            return Err(errorf!(
                "entity {} index {} is extended with conflicting definitions",
                incoming.name,
                index_name
            ));
        }
        existing.indexes.insert(index_name, index);
    }
    for (key_name, foreign_key) in incoming.foreign_keys {
        if let Some(current) = existing.foreign_keys.get(&key_name)
            && !same_foreign_key(current, &foreign_key)
        {
            return Err(errorf!(
                "entity {} foreign key {} is extended with conflicting definitions",
                incoming.name,
                key_name
            ));
        }
        existing.foreign_keys.insert(key_name, foreign_key);
    }
    schema.entities.insert(name, existing);
    Ok(())
}

fn same_schema_entity(left: &Entity, right: &Entity) -> bool {
    if left.name != right.name
        || left.columns.len() != right.columns.len()
        || left.indexes.len() != right.indexes.len()
        || left.foreign_keys.len() != right.foreign_keys.len()
    {
        return false;
    }
    left.columns.iter().all(|(name, column)| {
        right
            .columns
            .get(name)
            .is_some_and(|other| same_database_column(column, other))
    }) && left.indexes.iter().all(|(name, index)| {
        right
            .indexes
            .get(name)
            .is_some_and(|other| same_index(index, other))
    }) && left.foreign_keys.iter().all(|(name, foreign_key)| {
        right
            .foreign_keys
            .get(name)
            .is_some_and(|other| same_foreign_key(foreign_key, other))
    })
}

fn remove_schema_entity_contribution(schema: &mut Schema, contribution: &Entity) {
    let Some(existing) = schema.entities.get_mut(&contribution.name) else {
        return;
    };
    if !contribution.external {
        schema.entities.remove(&contribution.name);
        return;
    }
    for name in contribution.columns.keys() {
        existing.columns.remove(name);
    }
    for name in contribution.indexes.keys() {
        existing.indexes.remove(name);
    }
    for name in contribution.foreign_keys.keys() {
        existing.foreign_keys.remove(name);
    }
    if existing.columns.is_empty()
        && existing.indexes.is_empty()
        && existing.foreign_keys.is_empty()
    {
        schema.entities.remove(&contribution.name);
    }
}

fn translation_schema_from_spec(spec: &EntitySpec) -> Result<Entity> {
    let Some(translation) = &spec.translation else {
        return Err(errorf!("translation metadata is missing"));
    };
    let behavior = translation.definition_behavior.as_ref();
    let columns = if behavior.is_some_and(|behavior| behavior.override_default_fields) {
        BTreeMap::new()
    } else {
        default_timestamp_columns()
    };
    let mut entity = Entity {
        name: translation.entity_name.clone(),
        columns,
        ..Entity::default()
    };
    let mut behavior_fields = Vec::new();
    if let Some(behavior) = behavior {
        if behavior.override_default_fields {
            behavior_fields.extend(behavior.default_fields.iter().cloned());
        }
        if behavior.override_base_fields {
            behavior_fields.extend(behavior.base_fields.iter().cloned());
        }
    }
    if !behavior_fields.is_empty() {
        let contribution = schema_from_spec(&EntitySpec {
            definition_kind: DEFINITION_MAPPING.to_owned(),
            entity_name: translation.entity_name.clone(),
            fields: behavior_fields,
            ..EntitySpec::default()
        })
        .map_err(|error| errorf!("translation behavior fields: {error}"))?;
        entity.columns.extend(contribution.columns);
        entity.indexes.extend(contribution.indexes);
        entity.foreign_keys.extend(contribution.foreign_keys);
    }
    let parent_column = translation.parent_storage_name.clone();
    let mut version_column = String::new();
    let overrides_base_fields = behavior.is_some_and(|behavior| behavior.override_base_fields);
    if !overrides_base_fields {
        if schema_definition_fields(spec)
            .iter()
            .any(|field| field.kind == FIELD_VERSION)
        {
            version_column = format!(
                "{}_version_id",
                parent_column.strip_suffix("_id").unwrap_or(&parent_column)
            );
        }
        entity
            .columns
            .insert(parent_column.clone(), binary_primary_column(&parent_column));
        if !version_column.is_empty() {
            entity.columns.insert(
                version_column.clone(),
                binary_primary_column(&version_column),
            );
        }
        entity.columns.insert(
            "language_id".to_owned(),
            binary_primary_column("language_id"),
        );
    }
    for field in &spec.fields {
        if !field.translated || field.kind == FIELD_LOCKED {
            continue;
        }
        if field
            .behavior
            .as_ref()
            .is_some_and(|behavior| behavior.runtime)
        {
            continue;
        }
        if field.storage_name.is_empty() {
            return Err(errorf!(
                "translated field {:?} has no storage name",
                field.property_name
            ));
        }
        let sql_type = sql_type(field)?;
        entity.columns.insert(
            field.storage_name.clone(),
            Column {
                name: field.storage_name.clone(),
                sql_type,
                // `Required` holds for the system language only: a row of
                // another language may leave the value out and inherit it.
                not_null: false,
                backfill_sql: field.migration_default.trim().to_owned(),
                ..Column::default()
            },
        );
    }
    for index in &spec.indexes {
        if !index.translation {
            continue;
        }
        entity.indexes.insert(
            index.name.clone(),
            Index {
                name: index.name.clone(),
                unique: index.kind == INDEX_UNIQUE,
                columns: index.columns.clone(),
            },
        );
    }
    if !overrides_base_fields {
        let parent_fk_name = generated_database_object_name("fk", &entity.name, &parent_column);
        let mut stored_columns = Vec::new();
        let mut stored_reference_columns = Vec::new();
        if !version_column.is_empty() {
            stored_columns = vec![parent_column.clone(), version_column.clone()];
            stored_reference_columns = vec!["id".to_owned(), "version_id".to_owned()];
        }
        entity.foreign_keys.insert(
            parent_fk_name.clone(),
            ForeignKey {
                name: parent_fk_name,
                column: parent_column.clone(),
                reference_entity: spec.entity_name.clone(),
                reference_column: "id".to_owned(),
                columns: stored_columns,
                reference_columns: stored_reference_columns,
                on_delete: DELETE_CASCADE.to_owned(),
                on_update: "cascade".to_owned(),
            },
        );
        let language_fk_name = generated_database_object_name("fk", &entity.name, "language_id");
        entity.foreign_keys.insert(
            language_fk_name.clone(),
            ForeignKey {
                name: language_fk_name,
                column: "language_id".to_owned(),
                reference_entity: "language".to_owned(),
                reference_column: "id".to_owned(),
                on_delete: DELETE_CASCADE.to_owned(),
                on_update: "cascade".to_owned(),
                ..ForeignKey::default()
            },
        );
    }
    Ok(entity)
}

fn binary_primary_column(name: &str) -> Column {
    Column {
        name: name.to_owned(),
        sql_type: "BINARY(16)".to_owned(),
        not_null: true,
        primary_key: true,
        ..Column::default()
    }
}

/// Restores only designer-owned indexes. Relation indexes are structural
/// and regenerated from their logical relation rows.
pub fn index_specs_from_entity(spec: &EntitySpec, entity: &Entity) -> Vec<IndexSpec> {
    let fields = schema_definition_fields(spec);
    let mut reference_versions: HashMap<&str, &str> = HashMap::new();
    for field in fields.iter() {
        if field.kind == FIELD_REFERENCE_VERSION && !field.target_definition_class.is_empty() {
            reference_versions.insert(&field.target_definition_class, &field.storage_name);
        }
    }
    let mut automatic: HashMap<String, Index> = HashMap::new();
    for field in fields.iter() {
        if !is_foreign_key_kind(&field.kind)
            || field.storage_name.is_empty()
            || field.uses_existing_column
        {
            continue;
        }
        let name = generated_database_object_name("idx", &spec.entity_name, &field.storage_name);
        let mut columns = vec![field.storage_name.clone()];
        if field.kind == FIELD_HIERARCHY && field.hierarchy_version_aware {
            columns.push("parent_version_id".to_owned());
        } else if let Some(version_column) = reference_versions
            .get(field.target_definition_class.as_str())
            .filter(|column| !column.is_empty())
        {
            columns.push((*version_column).to_owned());
        }
        automatic.insert(
            name.clone(),
            Index {
                name,
                unique: false,
                columns,
            },
        );
    }
    let mut result = Vec::new();
    for (name, index) in &entity.indexes {
        if automatic
            .get(name)
            .is_some_and(|generated| same_index(generated, index))
        {
            continue;
        }
        result.push(IndexSpec {
            name: name.clone(),
            kind: if index.unique {
                INDEX_UNIQUE
            } else {
                INDEX_NORMAL
            }
            .to_owned(),
            columns: index.columns.clone(),
            translation: false,
        });
    }
    result.sort_by(|left, right| left.name.cmp(&right.name));
    result
}

/// Restores parent- and translation-table indexes from a committed snapshot
/// without conflating their independently scoped database names.
pub fn index_specs_from_entities(spec: &EntitySpec, schema: &Schema) -> Vec<IndexSpec> {
    let mut result = Vec::new();
    if let Some(parent) = schema.entities.get(&spec.entity_name) {
        let mut parent_indexes = index_specs_from_entity(spec, parent);
        if spec.definition_kind == DEFINITION_EXTENSION {
            let owned = extension_owned_columns(spec);
            parent_indexes.retain(|index| {
                index
                    .columns
                    .iter()
                    .any(|column| owned.contains(column.as_str()))
            });
        }
        result.extend(parent_indexes);
    }
    if let Some(translation) = spec
        .translation
        .as_ref()
        .filter(|translation| translation.enabled)
        && let Some(table) = schema.entities.get(&translation.entity_name)
    {
        for (name, index) in &table.indexes {
            if relation_index(table, index) {
                continue;
            }
            result.push(IndexSpec {
                name: name.clone(),
                kind: if index.unique {
                    INDEX_UNIQUE
                } else {
                    INDEX_NORMAL
                }
                .to_owned(),
                columns: index.columns.clone(),
                translation: true,
            });
        }
    }
    result.sort_by(|left, right| {
        left.translation
            .cmp(&right.translation)
            .then_with(|| left.name.cmp(&right.name))
    });
    result
}

/// Restores snapshot-only indexes for a single definition/extension or for
/// every target of a BulkEntityExtension.
pub fn restore_spec_indexes_from_entities(spec: &mut EntitySpec, schema: &Schema) {
    if spec.definition_kind != DEFINITION_BULK_EXTENSION {
        spec.indexes = index_specs_from_entities(spec, schema);
        return;
    }
    for index in 0..spec.bulk_extensions.len() {
        let target_spec = bulk_target_entity_spec(spec, &spec.bulk_extensions[index]);
        spec.bulk_extensions[index].indexes = index_specs_from_entities(&target_spec, schema);
    }
}

fn extension_owned_columns(spec: &EntitySpec) -> HashSet<&str> {
    let mut owned = HashSet::new();
    for field in &spec.fields {
        if field.kind == FIELD_LOCKED
            || field.translated
            || field.storage_name.is_empty()
            || field
                .behavior
                .as_ref()
                .is_some_and(|behavior| behavior.runtime)
            || field.kind == FIELD_ONE_TO_MANY
            || field.kind == FIELD_MANY_TO_MANY
            || (field.kind == FIELD_ONE_TO_ONE || field.kind == FIELD_MANY_TO_ONE)
                && field.uses_existing_column
        {
            continue;
        }
        owned.insert(field.storage_name.as_str());
    }
    owned
}

/// Reads back the cascade of many-to-one foreign keys. The definition does
/// not declare it (see `render_delete_flag`), only the table has it.
pub fn restore_spec_cascades_from_entities(spec: &mut EntitySpec, schema: &Schema) {
    let Some(entity) = schema.entities.get(&spec.entity_name) else {
        return;
    };
    for field in &mut spec.fields {
        if field.kind == FIELD_MANY_TO_ONE
            && field.delete_behavior.is_empty()
            && entity.foreign_keys.values().any(|foreign_key| {
                foreign_key.column == field.storage_name && foreign_key.on_delete == DELETE_CASCADE
            })
        {
            field.delete_behavior = DELETE_CASCADE.to_owned();
        }
    }
}

/// The delete rule of a foreign key whose definition names none.
fn default_delete_rule(required: bool) -> &'static str {
    if required {
        DELETE_RESTRICT
    } else {
        DELETE_SET_NULL
    }
}

/// Overlays indexes and foreign-key cascades a DAL EntityDefinition cannot represent. Foreign-key
/// indexes stay derived from the current PHP relation fields.
pub fn restore_snapshot_only_indexes(scanned: &Schema, snapshot: &Schema) -> Schema {
    let mut scanned = scanned.clone();
    for (entity_name, current) in scanned.entities.iter_mut() {
        let Some(committed) = snapshot.entities.get(entity_name) else {
            continue;
        };
        for (name, index) in &committed.indexes {
            if relation_index(committed, index) {
                continue;
            }
            current.indexes.insert(name.clone(), index.clone());
        }
        for (name, foreign_key) in &mut current.foreign_keys {
            let required = current
                .columns
                .get(&foreign_key.column)
                .is_some_and(|column| column.not_null);
            if foreign_key.on_delete == default_delete_rule(required)
                && committed.foreign_keys.get(name).is_some_and(|before| {
                    before.on_delete == DELETE_CASCADE
                        && before.column == foreign_key.column
                        && before.reference_entity == foreign_key.reference_entity
                })
            {
                foreign_key.on_delete = DELETE_CASCADE.to_owned();
            }
        }
    }
    scanned
}

pub(crate) fn relation_index(entity: &Entity, index: &Index) -> bool {
    entity.foreign_keys.values().any(|foreign_key| {
        index.name == generated_database_object_name("idx", &entity.name, &foreign_key.column)
            && !index.unique
            && index.columns.as_slice() == foreign_key_columns(foreign_key)
    })
}

pub fn sql_type(field: &FieldSpec) -> Result<String> {
    Ok(match field.kind.as_str() {
        FIELD_ID
        | FIELD_BINARY_ID
        | FIELD_VERSION
        | FIELD_REFERENCE_VERSION
        | FIELD_FOREIGN_KEY
        | FIELD_MANY_TO_ONE
        | FIELD_ONE_TO_ONE
        | FIELD_HIERARCHY => "BINARY(16)".to_owned(),
        FIELD_STRING => {
            let length = if field.max_length <= 0 {
                255
            } else {
                field.max_length
            };
            format!("VARCHAR({length})")
        }
        FIELD_ENUM => match field.enum_backing_type.as_str() {
            "int" => "INT".to_owned(),
            "string" => "VARCHAR(255)".to_owned(),
            _ => {
                return Err(errorf!(
                    "enum field {:?} has no backing type",
                    field.property_name
                ));
            }
        },
        FIELD_LONG_TEXT => "LONGTEXT".to_owned(),
        FIELD_INT => "INT".to_owned(),
        FIELD_FLOAT => "DOUBLE".to_owned(),
        FIELD_BOOL => "TINYINT(1)".to_owned(),
        FIELD_DATE => "DATE".to_owned(),
        FIELD_DATE_TIME | FIELD_CREATED_AT | FIELD_UPDATED_AT => "DATETIME(3)".to_owned(),
        FIELD_JSON | FIELD_LIST | FIELD_OBJECT => "JSON".to_owned(),
        FIELD_BLOB => "LONGBLOB".to_owned(),
        FIELD_AUTO_INCREMENT => "BIGINT UNSIGNED".to_owned(),
        _ => {
            return Err(errorf!("unsupported stored field kind {:?}", field.kind));
        }
    })
}

pub(crate) fn is_foreign_key_kind(kind: &str) -> bool {
    matches!(
        kind,
        FIELD_FOREIGN_KEY | FIELD_MANY_TO_ONE | FIELD_ONE_TO_ONE | FIELD_HIERARCHY
    )
}

pub(crate) fn generated_database_object_name(prefix: &str, entity: &str, column: &str) -> String {
    let name = format!("{prefix}.{entity}.{column}");
    if name.len() <= 64 {
        return name;
    }
    let digest = Sha256::digest(name.as_bytes());
    let suffix = hex(&digest[..6]);
    // The name is cut at a byte length; a split multi-byte character
    // becomes U+FFFD so the result stays stable for existing schemas.
    let cut = 64 - suffix.len() - 1;
    let head = String::from_utf8_lossy(&name.as_bytes()[..cut]).into_owned();
    format!("{head}.{suffix}")
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut result = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        result.push(DIGITS[(byte >> 4) as usize] as char);
        result.push(DIGITS[(byte & 15) as usize] as char);
    }
    result
}

pub fn short_class(class: &str) -> &str {
    let class = class.trim_matches('\\');
    match class.rfind('\\') {
        Some(index) => &class[index + 1..],
        None => class,
    }
}

pub(crate) fn is_implicit_timestamp_field(spec: &EntitySpec, kind: &str) -> bool {
    let overridden = spec
        .definition_behavior
        .as_ref()
        .is_some_and(|behavior| behavior.override_default_fields);
    spec.definition_kind == DEFINITION_ENTITY
        && !overridden
        && (kind == FIELD_CREATED_AT || kind == FIELD_UPDATED_AT)
}

pub(crate) fn same_index(left: &Index, right: &Index) -> bool {
    left.name == right.name && left.unique == right.unique && left.columns == right.columns
}

pub(crate) fn same_database_column(left: &Column, right: &Column) -> bool {
    left.name == right.name
        && left.sql_type == right.sql_type
        && left.not_null == right.not_null
        && left.auto_increment == right.auto_increment
}

pub(crate) fn same_foreign_key(left: &ForeignKey, right: &ForeignKey) -> bool {
    left.name == right.name
        && left.column == right.column
        && left.reference_entity == right.reference_entity
        && left.reference_column == right.reference_column
        && left.on_delete == right.on_delete
        && left.on_update == right.on_update
        && foreign_key_columns(left) == foreign_key_columns(right)
        && foreign_key_reference_columns(left) == foreign_key_reference_columns(right)
}

pub(crate) fn foreign_key_columns(foreign_key: &ForeignKey) -> Vec<String> {
    if !foreign_key.columns.is_empty() {
        return foreign_key.columns.clone();
    }
    if !foreign_key.column.is_empty() {
        return vec![foreign_key.column.clone()];
    }
    Vec::new()
}

pub(crate) fn foreign_key_reference_columns(foreign_key: &ForeignKey) -> Vec<String> {
    if !foreign_key.reference_columns.is_empty() {
        return foreign_key.reference_columns.clone();
    }
    if !foreign_key.reference_column.is_empty() {
        return vec![foreign_key.reference_column.clone()];
    }
    Vec::new()
}
