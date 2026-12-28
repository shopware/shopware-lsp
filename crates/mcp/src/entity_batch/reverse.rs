//! The way back: associations from the entities a batch refers to.
//!
//! Shopware expects both sides of an association (`dal:validate`). An entity
//! outside of the plugin gets its side from a `BulkEntityExtension`, or from
//! one `EntityExtension` each when the plugin supports a Shopware version
//! without it. An entity of the plugin has a definition of its own to edit,
//! and the association a name its author chooses, so that is only noted.

use std::collections::BTreeMap;

use swlsp_cli_core::CliError;
use swlsp_entityschema_model::{
    self as es, BulkExtensionTargetSpec, EntitySpec, FieldSpec, PluginContext,
};
use swlsp_scaffold_protocol::{
    self as scaffold, EntitySchemaBootstrapRequest, EntitySchemaBootstrapResponse,
    EntitySchemaEditableTarget, EntitySchemaRelationTarget, EntitySchemaSearchRequest,
};
use swlsp_textutil::case::{plural, snake_to_camel, uppercase_first};

use super::super::scaffold::call_command;
use super::change::Change;
use super::{Action, Batch, class_base};

const LANGUAGE: &str = "language";

/// An entity and the associations it lacks.
struct Target {
    definition_class: String,
    fields: Vec<FieldSpec>,
}

impl Batch<'_> {
    /// Adds the way back to every new association.
    pub(super) fn reverse(&mut self, directory_uri: String) -> Result<(), CliError> {
        let plugin: EntitySchemaBootstrapResponse = call_command(
            self.session,
            scaffold::ENTITY_SCHEMA_BOOTSTRAP_COMMAND,
            &EntitySchemaBootstrapRequest { directory_uri },
        )?;
        let entities: Vec<(String, bool)> = self
            .written
            .iter()
            .filter(|entity| entity.definition_kind == es::DEFINITION_ENTITY)
            .map(|entity| (entity.entity_name.clone(), entity.action == Action::Created))
            .collect();
        let mut outside: BTreeMap<String, Target> = BTreeMap::new();
        let mut translations = Vec::new();
        for (name, created) in entities {
            // Of a changed entity only what the call added asks for more.
            let added = self.added.get(&name).cloned().unwrap_or_default();
            if !created && added.is_empty() {
                continue;
            }
            let owner = self.load(&name)?;
            for association in associations(&owner) {
                if !created && !added.contains(&association.property_name) {
                    continue;
                }
                if in_plugin(&association.target_definition_class, &plugin.plugin) {
                    self.note_missing(&owner, association, &plugin.editable)?;
                } else {
                    add(
                        &mut outside,
                        association,
                        reverse_field(&owner, association),
                    );
                }
            }
            let is_new = |field: &FieldSpec| added.contains(&field.property_name);
            if created
                || owner
                    .fields
                    .iter()
                    .any(|field| field.translated && is_new(field))
            {
                translations.extend(translation_field(&owner));
            }
        }
        if !translations.is_empty()
            && let Some(definition_class) = self.definition_of(LANGUAGE)?
        {
            outside
                .entry(LANGUAGE.into())
                .or_insert_with(|| Target {
                    definition_class,
                    fields: Vec::new(),
                })
                .fields
                .extend(translations);
        }
        if outside.is_empty() {
            return Ok(());
        }
        let bulk = es::DEFINITION_BULK_EXTENSION;
        if plugin.definition_kinds.iter().any(|kind| kind == bulk) {
            return self.bulk_extension(&plugin, outside);
        }
        for (entity, target) in outside {
            self.extension(&plugin, entity, target)?;
        }
        Ok(())
    }

    fn definition_of(&self, entity_name: &str) -> Result<Option<String>, CliError> {
        // The entity asked for by name comes first.
        let found: Vec<EntitySchemaRelationTarget> = call_command(
            self.session,
            scaffold::ENTITY_SCHEMA_SEARCH_COMMAND,
            &EntitySchemaSearchRequest {
                query: entity_name.to_owned(),
                limit: 1,
            },
        )?;
        Ok(found
            .into_iter()
            .find(|target| target.entity_name == entity_name)
            .map(|target| target.definition_class))
    }

    /// One class for all entities: the one the plugin has, or a new one.
    fn bulk_extension(
        &mut self,
        plugin: &EntitySchemaBootstrapResponse,
        outside: BTreeMap<String, Target>,
    ) -> Result<(), CliError> {
        let kind = es::DEFINITION_BULK_EXTENSION;
        let mut spec = match self.open_bulk_extension(plugin)? {
            Some(spec) => spec,
            None => extension_spec(kind, plugin, &plugin_name(&plugin.plugin)),
        };
        let mut extended = Vec::new();
        for (entity_name, target) in outside {
            let fields = self.lacking(plugin, &entity_name, target.fields)?;
            if fields.is_empty() {
                continue;
            }
            extended.push(entity_name.clone());
            let index = spec
                .bulk_extensions
                .iter()
                .position(|known| known.entity_name == entity_name)
                .unwrap_or_else(|| {
                    spec.bulk_extensions.push(BulkExtensionTargetSpec {
                        id: entity_name.clone(),
                        entity_name,
                        extended_definition_class: target.definition_class,
                        ..BulkExtensionTargetSpec::default()
                    });
                    spec.bulk_extensions.len() - 1
                });
            spec.bulk_extensions[index].fields.extend(fields);
        }
        if extended.is_empty() {
            return Ok(());
        }
        self.write_extension(spec, extended.join(", "), &Change::default())
    }

    fn extension(
        &mut self,
        plugin: &EntitySchemaBootstrapResponse,
        entity_name: String,
        target: Target,
    ) -> Result<(), CliError> {
        let fields = self.lacking(plugin, &entity_name, target.fields)?;
        if fields.is_empty() {
            return Ok(());
        }
        let kind = es::DEFINITION_EXTENSION;
        let known = plugin
            .editable
            .iter()
            .find(|known| known.definition_kind == kind && known.entity_name == entity_name);
        let mut spec = match known {
            Some(known) => self.load_uri(&known.file_uri)?,
            None => EntitySpec {
                entity_name: entity_name.clone(),
                extended_definition_class: target.definition_class.clone(),
                ..extension_spec(kind, plugin, class_base(&target.definition_class))
            },
        };
        spec.fields.extend(fields);
        self.write_extension(spec, entity_name, &Change::default())
    }

    /// The bulk extension of the plugin that can take more entities.
    pub(super) fn open_bulk_extension(
        &self,
        plugin: &EntitySchemaBootstrapResponse,
    ) -> Result<Option<EntitySpec>, CliError> {
        for target in &plugin.editable {
            if target.definition_kind != es::DEFINITION_BULK_EXTENSION {
                continue;
            }
            let loaded = self.load_uri(&target.file_uri)?;
            // A `collect()` that is more than a list cannot be extended.
            if loaded.collect_method_raw.trim().is_empty() {
                return Ok(Some(loaded));
            }
        }
        Ok(None)
    }

    /// Those of `fields` no extension of the plugin adds to the entity yet.
    fn lacking(
        &self,
        plugin: &EntitySchemaBootstrapResponse,
        entity_name: &str,
        mut fields: Vec<FieldSpec>,
    ) -> Result<Vec<FieldSpec>, CliError> {
        for (spec, bulk) in self.extensions_of(plugin, entity_name)? {
            let known = bulk.map_or(&spec.fields, |index| &spec.bulk_extensions[index].fields);
            fields.retain(|field| !known.iter().any(|known| same_side(known, field)));
        }
        Ok(fields)
    }

    /// Writes an extension class.
    pub(super) fn write_extension(
        &mut self,
        spec: EntitySpec,
        entities: String,
        change: &Change,
    ) -> Result<(), CliError> {
        let definition_kind = spec.definition_kind.clone();
        let action = if spec.mode == "new" {
            Action::Created
        } else {
            Action::Updated
        };
        let (definition, _) = self
            .write(spec, change, action == Action::Updated)
            .map_err(|error| {
                CliError::fail(format!("extension of {entities}: {}", error.message))
            })?;
        self.record(entities, definition_kind, definition, action);
        Ok(())
    }

    fn note_missing(
        &mut self,
        owner: &EntitySpec,
        association: &FieldSpec,
        editable: &[EntitySchemaEditableTarget],
    ) -> Result<(), CliError> {
        let Some(target) = editable
            .iter()
            .find(|target| target.definition_class == association.target_definition_class)
        else {
            return Ok(());
        };
        let target = self.load_uri(&target.file_uri)?;
        let expected = reverse_field(owner, association);
        if !target
            .fields
            .iter()
            .any(|field| same_side(field, &expected))
        {
            let mut field = serde_json::json!({
                "kind": expected.kind,
                "propertyName": expected.property_name,
                "targetEntityName": owner.entity_name,
            });
            if expected.kind == es::FIELD_ONE_TO_MANY {
                field["referenceStorageName"] = expected.reference_storage_name.into();
            }
            self.notes.push(format!(
                "{0} has no {1} back to {2}.{3}, which dal:validate reports. To add it, call this tool with entityName={0} and a field like {field}.",
                target.entity_name, expected.kind, owner.entity_name, association.property_name
            ));
        }
        Ok(())
    }
}

fn associations(owner: &EntitySpec) -> impl Iterator<Item = &FieldSpec> {
    owner.fields.iter().filter(|field| {
        matches!(
            field.kind.as_str(),
            es::FIELD_MANY_TO_ONE | es::FIELD_ONE_TO_ONE | es::FIELD_MANY_TO_MANY
        ) && !field.target_definition_class.is_empty()
            && !field.target_entity_name.is_empty()
    })
}

fn in_plugin(class: &str, plugin: &PluginContext) -> bool {
    class
        .trim_start_matches('\\')
        .strip_prefix(plugin.base_namespace.trim_matches('\\'))
        .is_some_and(|rest| rest.starts_with('\\'))
}

/// Adds `field` to its entity. Two associations of one entity with the same
/// target, such as `cover` and `video`, are told apart by their name.
fn add(outside: &mut BTreeMap<String, Target>, association: &FieldSpec, mut field: FieldSpec) {
    let target = outside
        .entry(association.target_entity_name.clone())
        .or_insert_with(|| Target {
            definition_class: association.target_definition_class.clone(),
            fields: Vec::new(),
        });
    if target
        .fields
        .iter()
        .any(|known| known.property_name == field.property_name)
    {
        field.property_name = format!(
            "{}As{}",
            field.property_name,
            uppercase_first(&association.property_name)
        );
    }
    target.fields.push(field);
}

/// `association` of `owner` as its target sees it. The property carries the
/// technical name with its vendor prefix, since extensions share a namespace.
fn reverse_field(owner: &EntitySpec, association: &FieldSpec) -> FieldSpec {
    let name = snake_to_camel(&owner.entity_name);
    let field = FieldSpec {
        target_entity_name: owner.entity_name.clone(),
        target_definition_class: owner.definition_class.clone(),
        ..FieldSpec::default()
    };
    match association.kind.as_str() {
        es::FIELD_MANY_TO_MANY => FieldSpec {
            kind: es::FIELD_MANY_TO_MANY.into(),
            property_name: plural(&name),
            mapping_definition_class: association.mapping_definition_class.clone(),
            mapping_local_column: association.mapping_reference_column.clone(),
            mapping_reference_column: association.mapping_local_column.clone(),
            ..field
        },
        es::FIELD_ONE_TO_ONE => FieldSpec {
            kind: es::FIELD_ONE_TO_ONE.into(),
            property_name: name,
            storage_name: "id".into(),
            uses_existing_column: true,
            reference_field: association.storage_name.clone(),
            reference_storage_name: association.storage_name.clone(),
            ..field
        },
        _ => FieldSpec {
            kind: es::FIELD_ONE_TO_MANY.into(),
            property_name: plural(&name),
            reference_storage_name: association.storage_name.clone(),
            ..field
        },
    }
}

/// The translations of `owner` in a language.
fn translation_field(owner: &EntitySpec) -> Option<FieldSpec> {
    let translation = owner
        .translation
        .as_ref()
        .filter(|translation| translation.enabled && !translation.definition_class.is_empty())?;
    Some(FieldSpec {
        kind: es::FIELD_ONE_TO_MANY.into(),
        property_name: plural(&snake_to_camel(&translation.entity_name)),
        target_entity_name: translation.entity_name.clone(),
        target_definition_class: translation.definition_class.clone(),
        target_collection_class: translation.collection_class.clone(),
        target_entity_class: translation.entity_class.clone(),
        reference_storage_name: "language_id".into(),
        ..FieldSpec::default()
    })
}

/// Whether `field` is the side of the association that `expected` describes.
pub(super) fn same_side(field: &FieldSpec, expected: &FieldSpec) -> bool {
    field.kind == expected.kind
        && field.target_definition_class == expected.target_definition_class
        && match expected.kind.as_str() {
            es::FIELD_MANY_TO_MANY => {
                field.mapping_definition_class == expected.mapping_definition_class
            }
            es::FIELD_ONE_TO_ONE => field.reference_field == expected.reference_field,
            _ => field.reference_storage_name == expected.reference_storage_name,
        }
}

pub(super) fn extension_spec(
    kind: &str,
    plugin: &EntitySchemaBootstrapResponse,
    class_name: &str,
) -> EntitySpec {
    let base = plugin.plugin.base_namespace.trim_matches('\\');
    EntitySpec {
        mode: "new".into(),
        create_migration: true,
        definition_kind: kind.into(),
        plugin_root_uri: plugin.plugin.root_uri.clone(),
        class_name: class_name.into(),
        namespace: format!("{base}\\Extension"),
        ..EntitySpec::default()
    }
}

pub(super) fn plugin_name(plugin: &PluginContext) -> String {
    let class = plugin.plugin_class.trim_matches('\\');
    class.rsplit('\\').next().unwrap_or(class).to_owned()
}
