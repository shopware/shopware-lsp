//! `shopware_entity_schema_write`: DAL entities as they should be.
//!
//! An entity the plugin does not have is created, one it has is changed by
//! what the call names, and one of another extension or of Shopware gets the
//! fields through an extension class. Every write goes through the preview
//! and apply commands the editors use. This adds what a caller otherwise does
//! by hand: the order the foreign keys ask for, the associations whose target
//! does not exist yet, the mapping definitions, whatever refers to a renamed
//! column, and taking everything back when one entity is refused.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use swlsp_cli_core::CliError;
use swlsp_cli_core::session::CliSession;
use swlsp_entityschema_model::{self as es, Decision, EntitySpec, FieldSpec, SchemaDiff};
use swlsp_scaffold_protocol::{
    self as scaffold, EntitySchemaApplyRequest, EntitySchemaApplyResponse,
    EntitySchemaBootstrapRequest, EntitySchemaBootstrapResponse, EntitySchemaEditableTarget,
    EntitySchemaFieldType, EntitySchemaLoadRequest, EntitySchemaPreviewResponse,
};

use super::scaffold::{call_command, write_edit};
use super::{McpRuntime, ToolCall};
use change::{Change, text};
use plan::{check_circles, plan};
use undo::Undo;

mod change;
mod extend;
mod loss;
mod plan;
mod reverse;
mod undo;

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Input {
    directory: String,
    entities: Vec<Map<String, Value>>,
    drift_decision: String,
    renamed: Option<Vec<Renamed>>,
    allow_destructive: bool,
}

/// A column of `entity`, or a table, that was renamed in PHP before the call.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Renamed {
    entity: String,
    from: String,
    to: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Output {
    applied: bool,
    entities: Vec<WrittenEntity>,
    files: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    diff: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    notes: Vec<String>,
    next_action: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WrittenEntity {
    entity_name: String,
    definition_kind: String,
    definition: String,
    action: Action,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Created,
    Updated,
    Unchanged,
}

pub(crate) fn write(runtime: &ToolCall<'_>, mut input: Input) -> Result<Output, CliError> {
    let directory_uri = swlsp_uriutil::file_uri(&runtime.resolve_path(&input.directory)?);
    if input.entities.is_empty() {
        return Err(CliError::fail("entities is required"));
    }
    if !matches!(input.drift_decision.as_str(), "" | "adopt" | "migrate") {
        return Err(CliError::fail("driftDecision is adopt or migrate"));
    }
    runtime.with_session(|session| {
        let plugin: EntitySchemaBootstrapResponse = call_command(
            session,
            scaffold::ENTITY_SCHEMA_BOOTSTRAP_COMMAND,
            &EntitySchemaBootstrapRequest {
                directory_uri: directory_uri.clone(),
            },
        )?;
        for patch in &mut input.entities {
            expand_kinds(patch, &plugin.field_types)?;
            expose_relations(patch);
        }
        let mut batch = Batch {
            runtime,
            session,
            input: &input,
            plugin,
            undo: Undo::default(),
            files: BTreeSet::new(),
            diff: String::new(),
            written: Vec::new(),
            added: BTreeMap::new(),
            notes: Vec::new(),
        };
        if let Err(error) = batch
            .steps()
            .and_then(|steps| batch.run(steps))
            .and_then(|()| batch.reverse(directory_uri))
        {
            return Err(batch.take_back(error));
        }
        let next_action = if batch.files.is_empty() {
            "The entities already are as described; nothing was written."
        } else if batch.written.iter().any(|entity| entity.action == Action::Created) {
            "Everything is written, migrations included. Call shopware_admin_module for list and detail pages in the Administration, or shopware_scaffold with kind=storefront-page to show an entity to customers. To change an entity later call this tool with only what differs."
        } else {
            "Everything is written, migrations included. If the entity has an Administration module, call shopware_admin_module again to bring it up to date."
        };
        Ok(Output {
            applied: !batch.files.is_empty(),
            entities: batch.written,
            files: batch.files.into_iter().collect(),
            diff: batch.diff,
            notes: batch.notes,
            next_action: next_action.into(),
        })
    })
}

type Patch = Map<String, Value>;

/// Replaces the ids of specialized field types (`specialized:EmailField`) by
/// what their template says, below what the field itself says.
fn expand_kinds(patch: &mut Patch, types: &[EntitySchemaFieldType]) -> Result<(), CliError> {
    let entity = text(patch, "entityName").to_owned();
    let Some(fields) = patch.get_mut("fields").and_then(Value::as_array_mut) else {
        return Ok(());
    };
    for field in fields.iter_mut().filter_map(Value::as_object_mut) {
        let kind = text(field, "kind").to_owned();
        if !kind.contains(':') {
            continue;
        }
        let template = types
            .iter()
            .find(|known| known.id.eq_ignore_ascii_case(&kind))
            .and_then(|known| known.template.as_ref())
            .ok_or_else(|| {
                CliError::fail(format!(
                    "{entity}: field type {kind:?} is unavailable; shopware_entity_schema_field_types lists the ids"
                ))
            })?;
        let mut expanded = match super::output(template) {
            Ok(Value::Object(template)) => template,
            _ => Map::new(),
        };
        // The column follows the property, unless the field class fixes both.
        let fixed = template
            .implementation
            .as_ref()
            .is_some_and(|field| !field.fixed_property_name.is_empty());
        if !fixed && field.contains_key("propertyName") {
            expanded.remove("propertyName");
            expanded.remove("storageName");
        }
        for key in ["id", "raw", "editable"] {
            expanded.remove(key);
        }
        field.remove("kind");
        expanded.append(field);
        *field = expanded;
    }
    Ok(())
}

/// `apiAware` of a relation means its association too, not only the foreign
/// key, unless the call says otherwise.
fn expose_relations(patch: &mut Patch) {
    let fields = patch.get_mut("fields").and_then(Value::as_array_mut);
    for field in fields
        .into_iter()
        .flatten()
        .filter_map(Value::as_object_mut)
    {
        let is_relation = field.contains_key("targetEntityName");
        if let (true, Some(api_aware)) = (is_relation, field.get("apiAware").cloned()) {
            field.entry("associationApiAware").or_insert(api_aware);
        }
    }
}

/// A new entity: a spec that does not say so creates its migration.
fn new_entity(directory: &str, mut patch: Patch) -> Result<EntitySpec, CliError> {
    let name = text(&patch, "entityName").to_owned();
    let refuse = |reason: &str| Err(CliError::fail(format!("{name}: {reason}")));
    if !matches!(
        text(&patch, "definitionKind"),
        "" | es::DEFINITION_ENTITY | es::DEFINITION_MAPPING
    ) {
        return refuse(
            "an extension is written by naming the entity to extend, for example product, and its new fields; leave out className and definitionKind",
        );
    }
    if patch.contains_key("removeFields")
        || patch.contains_key("removeIndexes")
        || change::objects(&patch, "fields").any(|field| field.contains_key("renameTo"))
    {
        return refuse("the entity is new, so there is nothing to remove or rename");
    }
    if change::objects(&patch, "fields").any(|field| text(field, "kind").is_empty()) {
        return refuse("every field of a new entity needs a kind");
    }
    patch.remove("mode");
    patch.insert("pluginRootUri".into(), directory.into());
    patch.entry("createMigration").or_insert(Value::Bool(true));
    from_json(Value::Object(patch))
}

fn from_json<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, CliError> {
    serde_json::from_value(value).map_err(|error| CliError::fail(format!("decode spec: {error}")))
}

/// A spec as the object a change applies to.
fn to_json(spec: &EntitySpec) -> Patch {
    match super::output(spec) {
        Ok(Value::Object(object)) => object,
        _ => Map::new(),
    }
}

/// What to write, in order.
#[derive(Debug)]
enum Step {
    Create(Box<EntitySpec>),
    /// Change an entity of the plugin.
    Change {
        definition: EntitySchemaEditableTarget,
        patch: Patch,
    },
    /// Add to or change what the plugin adds to an entity of another one.
    Extend {
        definition_class: String,
        patch: Patch,
    },
    /// Associations whose target did not exist before.
    Associate {
        entity_name: String,
        fields: Vec<FieldSpec>,
    },
}

struct Batch<'a> {
    runtime: &'a McpRuntime,
    session: &'a CliSession,
    input: &'a Input,
    /// The plugin as the call found it.
    plugin: EntitySchemaBootstrapResponse,
    undo: Undo,
    files: BTreeSet<String>,
    diff: String,
    written: Vec<WrittenEntity>,
    /// The new properties of the changed entities.
    added: BTreeMap<String, BTreeSet<String>>,
    notes: Vec<String>,
}

impl Batch<'_> {
    /// Decides what each entity of the call asks for.
    fn steps(&self) -> Result<Vec<Step>, CliError> {
        let mut new = Vec::new();
        let mut changes = Vec::new();
        let mut extensions = Vec::new();
        let mut names = BTreeSet::new();
        let mut changed = BTreeSet::new();
        for patch in &self.input.entities {
            let name = text(patch, "entityName");
            if !names.insert(name) {
                return Err(CliError::fail(format!("{name} is given twice")));
            }
            let own = self.plugin.editable.iter().find(|target| {
                target.entity_name == name
                    && matches!(
                        target.definition_kind.as_str(),
                        es::DEFINITION_ENTITY | es::DEFINITION_MAPPING
                    )
            });
            let class_name = text(patch, "className");
            if let Some(definition) = own {
                let class = class_base(&definition.definition_class);
                if !class_name.is_empty() && class_name != class {
                    return Err(CliError::fail(format!(
                        "{name} is already defined by {}; choose another entityName for a new entity, or className={class:?} to change this one",
                        definition.definition_class
                    )));
                }
                changed.insert(name.to_owned());
                changes.push(Step::Change {
                    definition: definition.clone(),
                    patch: patch.clone(),
                });
            } else if !class_name.is_empty() {
                new.push(new_entity(&self.input.directory, patch.clone())?);
            } else {
                extensions.push(Step::Extend {
                    definition_class: self.outside_definition(name)?,
                    patch: patch.clone(),
                });
            }
        }
        let (mut steps, associations) = plan(new, &changed);
        check_circles(&associations)?;
        steps.extend(changes);
        steps.extend(extensions);
        steps.extend(associations);
        Ok(steps)
    }

    fn run(&mut self, steps: Vec<Step>) -> Result<(), CliError> {
        let called: BTreeSet<String> = self
            .input
            .entities
            .iter()
            .map(|patch| text(patch, "entityName").to_owned())
            .collect();
        let mut later = Vec::new();
        for step in steps {
            match step {
                Step::Create(spec) => self.create(*spec)?,
                Step::Change { definition, patch } => {
                    let fields = self.change(&definition, &patch, &called)?;
                    if !fields.is_empty() {
                        later.push((definition.entity_name, fields));
                    }
                }
                Step::Extend {
                    definition_class,
                    patch,
                } => self.extend(definition_class, &patch)?,
                Step::Associate {
                    entity_name,
                    fields,
                } => later.push((entity_name, fields)),
            }
        }
        for (entity_name, fields) in later {
            self.associate(&entity_name, fields)?;
        }
        Ok(())
    }

    /// Writes a new definition and the mapping definitions it asks for.
    fn create(&mut self, spec: EntitySpec) -> Result<(), CliError> {
        let mut open = vec![spec];
        while let Some(spec) = open.pop() {
            let entity_name = spec.entity_name.clone();
            let definition_kind = if spec.definition_kind.is_empty() {
                es::DEFINITION_ENTITY.to_owned()
            } else {
                spec.definition_kind.clone()
            };
            let (definition, mappings) = self.write(spec, &Change::default(), false)?;
            self.record(entity_name, definition_kind, definition, Action::Created);
            open.extend(mappings);
        }
        Ok(())
    }

    /// Changes an entity of the plugin. Returns the associations to add once
    /// the other entities of the call are written.
    fn change(
        &mut self,
        definition: &EntitySchemaEditableTarget,
        patch: &Patch,
        called: &BTreeSet<String>,
    ) -> Result<Vec<FieldSpec>, CliError> {
        let name = &definition.entity_name;
        let refuse = |error: CliError| CliError::fail(format!("{name}: {}", error.message));
        let before = self.load_target(definition)?;
        let mut object = to_json(&before);
        let change = change::change(&mut object, patch, |field| {
            let target = text(field, "targetEntityName");
            let foreign_key = matches!(
                text(field, "kind"),
                es::FIELD_MANY_TO_ONE | es::FIELD_ONE_TO_ONE | es::FIELD_FOREIGN_KEY
            );
            !foreign_key && target != name && called.contains(target)
        })
        .map_err(refuse)?;
        let later = change
            .later
            .iter()
            .cloned()
            .map(from_json)
            .collect::<Result<Vec<FieldSpec>, _>>()
            .map_err(refuse)?;
        let spec: EntitySpec = from_json(Value::Object(object)).map_err(refuse)?;
        self.added.insert(name.clone(), change.added.clone());
        let kind = spec.definition_kind.clone();
        if spec == before && self.input.drift_decision.is_empty() {
            let path = self.runtime.output_uri(&definition.file_uri);
            self.record(name.clone(), kind, path, Action::Unchanged);
            return Ok(later);
        }
        let mapping_kept = before
            .fields
            .iter()
            .filter(|field| field.kind == es::FIELD_MANY_TO_MANY)
            .filter(|field| {
                !spec
                    .fields
                    .iter()
                    .any(|other| other.mapping_definition_class == field.mapping_definition_class)
            });
        for field in mapping_kept {
            self.notes.push(format!(
                "{name}.{} is removed; {}, its table and the other side of the association stay. Remove them too unless something uses them.",
                field.property_name, field.mapping_definition_class
            ));
        }
        let (path, mappings) = self.write(spec, &change, true)?;
        self.record(name.clone(), kind, path, Action::Updated);
        for mapping in mappings {
            self.create(mapping)?;
        }
        self.follow(&definition.definition_class, &change)?;
        Ok(later)
    }

    /// Changes the associations of other classes that point to a column that
    /// has another name or is gone.
    fn follow(&mut self, definition_class: &str, change: &Change) -> Result<(), CliError> {
        if change.renamed.is_empty() && change.removed.is_empty() {
            return Ok(());
        }
        let short = definition_class
            .rsplit('\\')
            .next()
            .unwrap_or(definition_class);
        for target in self.plugin.editable.clone() {
            if target.definition_class == definition_class
                || !std::fs::read_to_string(
                    swlsp_uriutil::path(&target.file_uri).unwrap_or_default(),
                )
                .is_ok_and(|source| source.contains(short))
            {
                continue;
            }
            let mut object = to_json(&self.load_target(&target)?);
            let mut changed = Vec::new();
            if follow_fields(&mut object, definition_class, change) {
                changed.push(target.entity_name.clone());
            }
            let mut extended = change::take_objects(&mut object, "bulkExtensions");
            for entity in &mut extended {
                if follow_fields(entity, definition_class, change) {
                    changed.push(text(entity, "entityName").to_owned());
                }
            }
            change::drop_empty(&mut extended);
            if !extended.is_empty() {
                change::put(&mut object, "bulkExtensions", extended);
            }
            if !changed.is_empty() {
                let spec = from_json(Value::Object(object))?;
                let (path, _) = self.write(spec, &Change::default(), true)?;
                self.record(
                    changed.join(", "),
                    target.definition_kind,
                    path,
                    Action::Updated,
                );
            }
        }
        Ok(())
    }

    fn record(
        &mut self,
        entity_name: String,
        definition_kind: String,
        definition: String,
        action: Action,
    ) {
        if let Some(known) = self
            .written
            .iter_mut()
            .find(|entity| entity.definition == definition)
        {
            if known.action == Action::Unchanged {
                known.action = action;
            }
            // A bulk extension is written once for each part of the call.
            for name in entity_name.split(", ") {
                if !known.entity_name.split(", ").any(|known| known == name) {
                    known.entity_name.push_str(&format!(", {name}"));
                }
            }
            return;
        }
        self.written.push(WrittenEntity {
            entity_name,
            definition_kind,
            definition,
            action,
        });
    }

    fn associate(&mut self, entity_name: &str, fields: Vec<FieldSpec>) -> Result<(), CliError> {
        let mut spec = self.load(entity_name)?;
        spec.fields.extend(fields);
        let changed = self
            .written
            .iter()
            .find(|entity| entity.entity_name == entity_name)
            .is_some_and(|entity| entity.action != Action::Created);
        let kind = spec.definition_kind.clone();
        let (path, mappings) = self.write(spec, &Change::default(), changed)?;
        self.record(entity_name.to_owned(), kind, path, Action::Updated);
        for mapping in mappings {
            self.create(mapping)?;
        }
        Ok(())
    }

    /// Both sides of a many-to-many association use one mapping definition: a
    /// new field takes the one its target already has for the way back.
    fn share_mappings(&self, spec: &mut EntitySpec) -> Result<(), CliError> {
        for index in 0..spec.fields.len() {
            let field = &spec.fields[index];
            if field.kind != es::FIELD_MANY_TO_MANY
                || !field.mapping_definition_class.is_empty()
                || field.target_entity_name == spec.entity_name
            {
                continue;
            }
            let Some(target) = self.find(&field.target_entity_name)? else {
                continue;
            };
            let reverse = target.fields.into_iter().find(|other| {
                other.kind == es::FIELD_MANY_TO_MANY
                    && other.target_entity_name == spec.entity_name
                    && !other.mapping_definition_class.is_empty()
                    && !spec.fields.iter().any(|known| {
                        known.mapping_definition_class == other.mapping_definition_class
                    })
            });
            if let Some(reverse) = reverse {
                let field = &mut spec.fields[index];
                field.mapping_definition_class = reverse.mapping_definition_class;
                field.mapping_local_column = reverse.mapping_reference_column;
                field.mapping_reference_column = reverse.mapping_local_column;
            }
        }
        Ok(())
    }

    /// Loads an entity of the plugin, written by this call or before.
    fn find(&self, entity_name: &str) -> Result<Option<EntitySpec>, CliError> {
        if self
            .written
            .iter()
            .any(|entity| entity.entity_name == entity_name)
        {
            return self.load(entity_name).map(Some);
        }
        self.plugin
            .editable
            .iter()
            .find(|target| {
                target.entity_name == entity_name && target.definition_kind == es::DEFINITION_ENTITY
            })
            .map(|target| self.load_target(target))
            .transpose()
    }

    /// Loads an entity this call has written.
    fn load(&self, entity_name: &str) -> Result<EntitySpec, CliError> {
        let path = self
            .written
            .iter()
            .find(|entity| entity.entity_name == entity_name)
            .map(|entity| self.runtime.resolve_path(&entity.definition))
            .transpose()?
            .ok_or_else(|| CliError::fail(format!("{entity_name} was not written")))?;
        self.load_uri(&swlsp_uriutil::file_uri(&path))
    }

    fn load_uri(&self, uri: &str) -> Result<EntitySpec, CliError> {
        self.load_request(&EntitySchemaLoadRequest {
            file_uri: uri.to_owned(),
            ..EntitySchemaLoadRequest::default()
        })
    }

    /// The class and its kind find a definition with a base class of its own.
    fn load_target(&self, target: &EntitySchemaEditableTarget) -> Result<EntitySpec, CliError> {
        self.load_request(&EntitySchemaLoadRequest {
            file_uri: target.file_uri.clone(),
            definition_class: target.definition_class.clone(),
            definition_kind: target.definition_kind.clone(),
            ..EntitySchemaLoadRequest::default()
        })
    }

    fn load_request(&self, request: &EntitySchemaLoadRequest) -> Result<EntitySpec, CliError> {
        let mut spec: EntitySpec =
            call_command(self.session, scaffold::ENTITY_SCHEMA_LOAD_COMMAND, request)?;
        spec.create_migration = true;
        Ok(spec)
    }

    /// Previews and applies `spec`. Returns the path of its definition and
    /// the mapping definitions it lacks. `shown` adds it to the diff.
    fn write(
        &mut self,
        mut spec: EntitySpec,
        change: &Change,
        shown: bool,
    ) -> Result<(String, Vec<EntitySpec>), CliError> {
        self.share_mappings(&mut spec)?;
        let name = spec.entity_name.clone();
        let refuse = |error: CliError| {
            let separator = if name.is_empty() { "" } else { ": " };
            CliError::fail(format!("{name}{separator}{}", error.message))
        };
        let mut request = self
            .runtime
            .preview_request(spec, self.input.drift_decision.clone())
            .map_err(refuse)?;
        let mut preview = self.preview(&request).map_err(refuse)?;
        let settled = !preview.drift || !self.input.drift_decision.is_empty();
        if settled
            && !(preview.diff.rename_questions.is_empty()
                && preview.diff.entity_rename_questions.is_empty())
        {
            request.decisions = self.decisions(&preview.diff, change).map_err(refuse)?;
            preview = self.preview(&request).map_err(refuse)?;
        }
        self.refusal(&request, &preview)
            .map_or(Ok(()), |reason| Err(refuse(CliError::fail(reason))))?;
        let response: EntitySchemaApplyResponse = call_command(
            self.session,
            scaffold::ENTITY_SCHEMA_APPLY_COMMAND,
            &EntitySchemaApplyRequest {
                preview: request,
                revision: preview.revision,
                // `refusal` has asked about every change that loses data.
                allow_destructive: true,
            },
        )
        .map_err(refuse)?;
        let Some(edit) = &response.edit else {
            return Err(refuse(CliError::fail("command returned no workspace edit")));
        };
        self.runtime.validate_workspace_edit(edit).map_err(refuse)?;
        self.undo.remember(edit).map_err(refuse)?;
        // Snapshots are for the server; their JSON tells a caller nothing.
        let (files, diff) = write_edit(self.runtime, self.session, edit, true, |uri| {
            shown && !uri.ends_with(".json")
        })
        .map_err(refuse)?;
        self.files.extend(files);
        self.diff.push_str(&diff);
        Ok((
            self.runtime.output_uri(&response.primary_file_uri),
            preview.next_specs,
        ))
    }

    fn preview(
        &self,
        request: &scaffold::EntitySchemaPreviewRequest,
    ) -> Result<EntitySchemaPreviewResponse, CliError> {
        call_command(
            self.session,
            scaffold::ENTITY_SCHEMA_PREVIEW_COMMAND,
            request,
        )
    }

    /// Whether a new column is a renamed one is known from the call, unless
    /// the definition was changed by hand before.
    fn decisions(&self, diff: &SchemaDiff, change: &Change) -> Result<Vec<Decision>, CliError> {
        let ask = self.input.drift_decision == "migrate" && self.input.renamed.is_none();
        let renamed = |entity: &str, from: &str, to: &str| {
            self.input
                .renamed
                .iter()
                .flatten()
                .any(|known| known.entity == entity && known.from == from && known.to == to)
        };
        let mut decisions = Vec::new();
        for question in &diff.rename_questions {
            let (entity, added) = (&question.entity, &question.added);
            let mut candidates = question.candidates.iter().map(|candidate| &candidate.from);
            let from = candidates.clone().find(|from| {
                change.renamed.get(*from) == Some(added) || renamed(entity, from, added)
            });
            if ask
                && from.is_none()
                && let Some(from) = candidates.find(|from| !change.removed.contains(*from))
            {
                return Err(CliError::fail(format!(
                    "is the column {entity}.{added} the renamed {entity}.{from}? Repeat the call with renamed=[{}], or [] when it is a new one",
                    json!({"entity": entity, "from": from, "to": added})
                )));
            }
            decisions.push(decision("column", entity, from, added));
        }
        for question in &diff.entity_rename_questions {
            let added = &question.added;
            let mut candidates = question.candidates.iter().map(|candidate| &candidate.from);
            let from = candidates.clone().find(|from| renamed("", from, added));
            if ask
                && from.is_none()
                && let Some(from) = candidates.next()
            {
                return Err(CliError::fail(format!(
                    "is the table {added} the renamed {from}? Repeat the call with renamed=[{}], or [] when it is a new one",
                    json!({"from": from, "to": added})
                )));
            }
            decisions.push(decision("entity", added, from, added));
        }
        Ok(decisions)
    }

    /// Why a preview cannot be applied without asking.
    fn refusal(
        &self,
        request: &scaffold::EntitySchemaPreviewRequest,
        preview: &EntitySchemaPreviewResponse,
    ) -> Option<String> {
        if preview.drift && self.input.drift_decision.is_empty() {
            return Some(format!(
                "the PHP definitions differ from the last schema snapshot ({}). Repeat the call with driftDecision=\"migrate\" to put this into the migration too, or driftDecision=\"adopt\" when the database already has it",
                loss::describe(&preview.diff).join(", ")
            ));
        }
        if !preview.issues.is_empty() {
            let issues: Vec<String> = preview
                .issues
                .iter()
                .map(|issue| explain(&request.spec, issue))
                .collect();
            return Some(issues.join("; "));
        }
        let losses = loss::losses(&preview.diff, &request.decisions);
        if !losses.is_empty() && !self.input.allow_destructive {
            return Some(format!(
                "the migration would lose data: {}. Ask the user, then repeat the call with allowDestructive=true",
                losses.join(", ")
            ));
        }
        preview
            .revision
            .is_empty()
            .then(|| "the preview has no revision".into())
    }

    /// Restores every file, so that the corrected call starts from the state
    /// this one found.
    fn take_back(&self, error: CliError) -> CliError {
        if self.undo.is_empty() {
            return CliError::fail(format!("{}\nNothing was written.", error.message));
        }
        let left = self.undo.restore();
        if let Err(index_error) = self
            .session
            .call::<Value>("shopware/index/files", json!({"uris": self.undo.uris()}))
        {
            // A cancelled call: the file watcher reports the files later.
            log::warn!("index files taken back: {}", index_error.message);
        }
        let outcome = if left.is_empty() {
            "Nothing was written and every file is as before. Correct this and repeat the call with all entities.".to_owned()
        } else {
            format!("These files could not be restored: {}.", left.join(", "))
        };
        CliError::fail(format!("{}\n{outcome}", error.message))
    }
}

/// That `to` is the renamed `from`, or that it is new.
fn decision(kind: &str, entity: &str, from: Option<&String>, to: &str) -> Decision {
    let answer = if from.is_some() { "Rename" } else { "Create" };
    Decision {
        kind: format!("{kind}{answer}"),
        entity: entity.to_owned(),
        from: from.cloned().unwrap_or_default(),
        to: to.to_owned(),
        ..Decision::default()
    }
}

fn follow_fields(entity: &mut Patch, definition_class: &str, change: &Change) -> bool {
    let mut fields = change::take_objects(entity, "fields");
    let changed = change::follow(&mut fields, definition_class, change);
    change::put(entity, "fields", fields);
    changed
}

/// An issue with the field as the caller knows it.
fn explain(spec: &EntitySpec, issue: &es::ValidationIssue) -> String {
    let mut message = issue.message.clone();
    if issue.code == "entity.migration.backfill.required" {
        message.push_str(
            "; give the field a migrationDefault, for example '0', \"''\" or another column",
        );
    }
    if issue.field_id.is_empty() {
        return message;
    }
    let fields = spec.fields.iter().chain(
        spec.bulk_extensions
            .iter()
            .flat_map(|target| &target.fields),
    );
    let name = fields
        .into_iter()
        .find(|field| field.id == issue.field_id && !field.property_name.is_empty())
        .map_or(&issue.field_id, |field| &field.property_name);
    format!("field {name}: {message}")
}

/// `Product` of `…\ProductDefinition`.
fn class_base(class: &str) -> &str {
    let short = class.rsplit('\\').next().unwrap_or(class);
    short.strip_suffix("Definition").unwrap_or(short)
}
