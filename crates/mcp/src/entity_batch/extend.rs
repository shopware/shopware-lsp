//! Fields the plugin adds to an entity it does not define.

use serde_json::Value;
use swlsp_cli_core::CliError;
use swlsp_entityschema_model::{self as es, BulkExtensionTargetSpec, EntitySpec};
use swlsp_scaffold_protocol::{
    self as scaffold, EntitySchemaBootstrapResponse, EntitySchemaRelationTarget,
    EntitySchemaSearchRequest,
};

use super::super::scaffold::call_command;
use super::reverse::{extension_spec, plugin_name};
use super::{Batch, Patch, change, class_base, from_json, text, to_json};

/// An extension class, and which of its entities is meant when it is a bulk
/// extension.
type Place = (EntitySpec, Option<usize>);

impl Batch<'_> {
    /// The definition of an entity outside of the plugin.
    pub(super) fn outside_definition(&self, entity_name: &str) -> Result<String, CliError> {
        let search = |query: &str, limit| {
            call_command::<_, Vec<EntitySchemaRelationTarget>>(
                self.session,
                scaffold::ENTITY_SCHEMA_SEARCH_COMMAND,
                &EntitySchemaSearchRequest {
                    query: query.to_owned(),
                    limit,
                },
            )
        };
        // The entity asked for by name comes first.
        let found = search(entity_name, 1)?
            .into_iter()
            .find(|target| target.entity_name == entity_name);
        if let Some(target) = found {
            if target.definition_kind == "translation" {
                return Err(CliError::fail(format!(
                    "{entity_name} holds the translations of another entity; change that one and set translated on its fields"
                )));
            }
            return Ok(target.definition_class);
        }
        let mut message = format!("{entity_name} does not exist");
        let known = search("", 0)?;
        let names = known
            .iter()
            .map(|target| target.entity_name.as_str())
            .chain(
                self.plugin
                    .editable
                    .iter()
                    .map(|target| target.entity_name.as_str()),
            )
            .collect::<std::collections::BTreeSet<_>>();
        if let Some(meant) = swlsp_suggestion::unique_closest_by(
            entity_name,
            names,
            swlsp_suggestion::Case::Sensitive,
            2,
            |name| name,
        ) {
            message.push_str(&format!("; did you mean {meant}"));
        }
        message.push_str(". A new entity needs its className.");
        Err(CliError::fail(message))
    }

    /// Changes what the plugin adds to an entity of another one.
    pub(super) fn extend(
        &mut self,
        definition_class: String,
        patch: &Patch,
    ) -> Result<(), CliError> {
        let name = text(patch, "entityName").to_owned();
        let refuse =
            |error: CliError| CliError::fail(format!("extension of {name}: {}", error.message));
        let plugin = self.plugin.clone();
        let (spec, bulk) = self.place(&plugin, &name, &definition_class, patch)?;
        let mut object = to_json(&spec);
        let before = spec;
        let change = match bulk {
            Some(index) => {
                let mut entities = change::take_objects(&mut object, "bulkExtensions");
                let change =
                    change::change(&mut entities[index], patch, |_| false).map_err(refuse)?;
                change::drop_empty(&mut entities);
                change::put(&mut object, "bulkExtensions", entities);
                change
            }
            None => change::change(&mut object, patch, |_| false).map_err(refuse)?,
        };
        let spec: EntitySpec = from_json(Value::Object(object)).map_err(refuse)?;
        if spec == before && self.input.drift_decision.is_empty() {
            return Ok(());
        }
        self.write_extension(spec, name, &change)
    }

    /// The extension that has a field `patch` names, else the one new fields
    /// of the entity go to.
    fn place(
        &self,
        plugin: &EntitySchemaBootstrapResponse,
        entity_name: &str,
        definition_class: &str,
        patch: &Patch,
    ) -> Result<Place, CliError> {
        let mut named = change::names(patch, "removeFields");
        named.extend(
            change::objects(patch, "fields").map(|field| text(field, "propertyName").to_owned()),
        );
        let mut places = self.extensions_of(plugin, entity_name)?;
        let index = places
            .iter()
            .position(|(spec, bulk)| {
                let fields = bulk.map_or(&spec.fields, |index| &spec.bulk_extensions[index].fields);
                fields
                    .iter()
                    .any(|field| named.contains(&field.property_name))
            })
            .unwrap_or(0);
        if index < places.len() {
            return Ok(places.swap_remove(index));
        }
        let kind = es::DEFINITION_BULK_EXTENSION;
        if plugin.definition_kinds.iter().any(|known| known == kind) {
            let mut spec = match self.open_bulk_extension(plugin)? {
                Some(spec) => spec,
                None => extension_spec(kind, plugin, &plugin_name(&plugin.plugin)),
            };
            spec.bulk_extensions.push(BulkExtensionTargetSpec {
                id: entity_name.to_owned(),
                entity_name: entity_name.to_owned(),
                extended_definition_class: definition_class.to_owned(),
                ..BulkExtensionTargetSpec::default()
            });
            let index = spec.bulk_extensions.len() - 1;
            return Ok((spec, Some(index)));
        }
        let spec = EntitySpec {
            entity_name: entity_name.to_owned(),
            extended_definition_class: definition_class.to_owned(),
            ..extension_spec(
                es::DEFINITION_EXTENSION,
                plugin,
                class_base(definition_class),
            )
        };
        Ok((spec, None))
    }

    /// Every extension of the plugin that adds to `entity_name`.
    pub(super) fn extensions_of(
        &self,
        plugin: &EntitySchemaBootstrapResponse,
        entity_name: &str,
    ) -> Result<Vec<Place>, CliError> {
        let mut result = Vec::new();
        for target in &plugin.editable {
            let bulk = target.definition_kind == es::DEFINITION_BULK_EXTENSION;
            if !bulk
                && !(target.definition_kind == es::DEFINITION_EXTENSION
                    && target.entity_name == entity_name)
            {
                continue;
            }
            let spec = self.load_uri(&target.file_uri)?;
            if !bulk {
                result.push((spec, None));
            } else if let Some(index) = spec
                .bulk_extensions
                .iter()
                .position(|known| known.entity_name == entity_name)
            {
                result.push((spec, Some(index)));
            }
        }
        Ok(result)
    }
}
