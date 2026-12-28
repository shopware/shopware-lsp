//! `shopware_entity_schema_create`: several new entities in one call.
//!
//! Every entity goes through the same preview and apply commands as a single
//! one. This adds what a caller otherwise does by hand: the order the foreign
//! keys ask for, the associations whose target does not exist yet, the mapping
//! definitions, and taking everything back when one entity is refused.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use swlsp_cli_core::CliError;
use swlsp_cli_core::session::CliSession;
use swlsp_entityschema_model::{self as es, EntitySpec, FieldSpec};
use swlsp_lsp_protocol::WorkspaceEdit;
use swlsp_scaffold_protocol::{
    self as scaffold, EntitySchemaApplyRequest, EntitySchemaApplyResponse, EntitySchemaLoadRequest,
    EntitySchemaPreviewResponse,
};

use super::scaffold::{call_command, edit_uris, write_edit};
use super::{McpRuntime, ToolCall};

mod reverse;

#[derive(Deserialize, Default)]
#[serde(default)]
pub(crate) struct Input {
    directory: String,
    entities: Vec<EntitySpec>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Output {
    applied: bool,
    entities: Vec<CreatedEntity>,
    files: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    notes: Vec<String>,
    next_action: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CreatedEntity {
    entity_name: String,
    definition_kind: String,
    definition: String,
}

/// An entity that does not say so creates its migration.
pub(crate) fn with_migrations(mut arguments: Value) -> Value {
    for entity in arguments
        .get_mut("entities")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object_mut)
    {
        entity.entry("createMigration").or_insert(Value::Bool(true));
    }
    arguments
}

pub(crate) fn create(runtime: &ToolCall<'_>, input: Input) -> Result<Output, CliError> {
    let directory_uri = swlsp_uriutil::file_uri(&runtime.resolve_path(&input.directory)?);
    check(&input.entities)?;
    let mut specs = input.entities;
    for spec in &mut specs {
        spec.plugin_root_uri = input.directory.clone();
    }
    let steps = plan(specs);
    check_circles(&steps)?;
    runtime.with_session(|session| {
        let mut batch = Batch {
            runtime,
            session,
            undo: Undo::default(),
            files: BTreeSet::new(),
            created: Vec::new(),
            notes: Vec::new(),
        };
        if let Err(error) = batch
            .run(steps)
            .and_then(|()| batch.reverse(directory_uri))
        {
            return Err(batch.take_back(error));
        }
        Ok(Output {
            applied: true,
            entities: batch.created,
            files: batch.files.into_iter().collect(),
            notes: batch.notes,
            next_action: "The entities, their migrations and mapping definitions are written; do not preview or apply them again. Call shopware_admin_module for list and detail pages in the Administration, or shopware_scaffold with kind=storefront-page to show an entity to customers. To change an entity later use shopware_entity_schema_load, _preview and _apply.".into(),
        })
    })
}

fn check(specs: &[EntitySpec]) -> Result<(), CliError> {
    if specs.is_empty() {
        return Err(CliError::fail("entities is required"));
    }
    let mut names = BTreeSet::new();
    for spec in specs {
        let name = spec.entity_name.as_str();
        if !(spec.mode.is_empty() || spec.mode == "new")
            || !(spec.definition_kind.is_empty() || spec.definition_kind == es::DEFINITION_ENTITY)
        {
            return Err(CliError::fail(format!(
                "{name}: only new entities are created here; edit an entity, or write an extension, with shopware_entity_schema_preview and shopware_entity_schema_apply"
            )));
        }
        if !names.insert(name) {
            return Err(CliError::fail(format!("{name} is given twice")));
        }
    }
    Ok(())
}

/// An entity to create, or associations to add to one created before.
#[derive(Debug)]
enum Step {
    Create(Box<EntitySpec>),
    Associate {
        entity_name: String,
        fields: Vec<FieldSpec>,
    },
}

fn holds_foreign_key(field: &FieldSpec) -> bool {
    matches!(
        field.kind.as_str(),
        es::FIELD_MANY_TO_ONE | es::FIELD_ONE_TO_ONE | es::FIELD_FOREIGN_KEY
    )
}

fn targets(field: &FieldSpec, spec: &EntitySpec) -> bool {
    if field.target_entity_name.is_empty() {
        !spec.class_name.is_empty()
            && field.target_definition_class.rsplit('\\').next()
                == Some(format!("{}Definition", spec.class_name).as_str())
    } else {
        field.target_entity_name == spec.entity_name
    }
}

/// Orders the entities so that a foreign key follows the table it points to.
/// Fields whose target is created later are added afterwards.
fn plan(mut waiting: Vec<EntitySpec>) -> Vec<Step> {
    let mut steps = Vec::new();
    let mut associations = Vec::new();
    while !waiting.is_empty() {
        let blocks = |index: usize, field: &FieldSpec| {
            holds_foreign_key(field)
                && waiting
                    .iter()
                    .enumerate()
                    .any(|(other, spec)| other != index && targets(field, spec))
        };
        // Foreign keys that form a circle: start where the key is optional.
        let next = (0..waiting.len())
            .min_by_key(|&index| {
                waiting[index]
                    .fields
                    .iter()
                    .filter(|field| blocks(index, field))
                    .map(|field| if field.required { 2 } else { 1 })
                    .max()
                    .unwrap_or(0)
            })
            .unwrap_or(0);
        let mut spec = waiting.remove(next);
        let (later, now) = std::mem::take(&mut spec.fields)
            .into_iter()
            .partition::<Vec<_>, _>(|field| waiting.iter().any(|other| targets(field, other)));
        spec.fields = now;
        if !later.is_empty() {
            associations.push(Step::Associate {
                entity_name: spec.entity_name.clone(),
                fields: later,
            });
        }
        steps.push(Step::Create(Box::new(spec)));
    }
    steps.extend(associations);
    steps
}

/// A foreign key added to an existing table cannot be required.
fn check_circles(steps: &[Step]) -> Result<(), CliError> {
    for step in steps {
        if let Step::Associate {
            entity_name,
            fields,
        } = step
            && let Some(field) = fields
                .iter()
                .find(|field| field.required && holds_foreign_key(field))
        {
            return Err(CliError::fail(format!(
                "{entity_name} and {} require each other, so neither can be written first; make {entity_name}.{} or the field that leads back optional",
                field.target_entity_name, field.property_name
            )));
        }
    }
    Ok(())
}

struct Batch<'a> {
    runtime: &'a McpRuntime,
    session: &'a CliSession,
    undo: Undo,
    files: BTreeSet<String>,
    created: Vec<CreatedEntity>,
    notes: Vec<String>,
}

impl Batch<'_> {
    fn run(&mut self, steps: Vec<Step>) -> Result<(), CliError> {
        for step in steps {
            match step {
                Step::Create(spec) => self.create(*spec)?,
                Step::Associate {
                    entity_name,
                    fields,
                } => self.associate(&entity_name, fields)?,
            }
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
            let (definition, mappings) = self.write(spec)?;
            self.created.push(CreatedEntity {
                entity_name,
                definition_kind,
                definition,
            });
            open.extend(mappings);
        }
        Ok(())
    }

    fn associate(&mut self, entity_name: &str, fields: Vec<FieldSpec>) -> Result<(), CliError> {
        let mut spec = self.load(entity_name)?;
        for mut field in fields {
            if field.kind == es::FIELD_MANY_TO_MANY && field.mapping_definition_class.is_empty() {
                self.share_mapping(&mut field, entity_name)?;
            }
            spec.fields.push(field);
        }
        spec.create_migration = true;
        let (_, mappings) = self.write(spec)?;
        for mapping in mappings {
            self.create(mapping)?;
        }
        Ok(())
    }

    /// Both sides of a many-to-many association use one mapping definition.
    fn share_mapping(&self, field: &mut FieldSpec, owner: &str) -> Result<(), CliError> {
        let Some(target) = self
            .created
            .iter()
            .find(|entity| entity.entity_name == field.target_entity_name)
        else {
            return Ok(());
        };
        let target = self.load(&target.entity_name)?;
        let reverse = target.fields.into_iter().find(|other| {
            other.kind == es::FIELD_MANY_TO_MANY
                && other.target_entity_name == owner
                && !other.mapping_definition_class.is_empty()
        });
        if let Some(reverse) = reverse {
            field.mapping_definition_class = reverse.mapping_definition_class;
            field.mapping_local_column = reverse.mapping_reference_column;
            field.mapping_reference_column = reverse.mapping_local_column;
        }
        Ok(())
    }

    fn load(&self, entity_name: &str) -> Result<EntitySpec, CliError> {
        let path = self
            .created
            .iter()
            .find(|entity| entity.entity_name == entity_name)
            .map(|entity| self.runtime.resolve_path(&entity.definition))
            .transpose()?
            .ok_or_else(|| CliError::fail(format!("{entity_name} was not created")))?;
        self.load_uri(&swlsp_uriutil::file_uri(&path))
    }

    fn load_uri(&self, uri: &str) -> Result<EntitySpec, CliError> {
        call_command(
            self.session,
            scaffold::ENTITY_SCHEMA_LOAD_COMMAND,
            &EntitySchemaLoadRequest {
                file_uri: uri.to_owned(),
                ..EntitySchemaLoadRequest::default()
            },
        )
    }

    /// Previews and applies `spec`. Returns the path of its definition and
    /// the mapping definitions it lacks.
    fn write(&mut self, spec: EntitySpec) -> Result<(String, Vec<EntitySpec>), CliError> {
        let name = spec.entity_name.clone();
        let refuse = |reason: String| CliError::fail(format!("{name}: {reason}"));
        let request = self
            .runtime
            .preview_request(spec, Vec::new(), String::new())
            .map_err(|error| refuse(error.message))?;
        let preview: EntitySchemaPreviewResponse = call_command(
            self.session,
            scaffold::ENTITY_SCHEMA_PREVIEW_COMMAND,
            &request,
        )
        .map_err(|error| refuse(error.message))?;
        if let Some(reason) = refusal(&preview) {
            return Err(refuse(reason));
        }
        let response: EntitySchemaApplyResponse = call_command(
            self.session,
            scaffold::ENTITY_SCHEMA_APPLY_COMMAND,
            &EntitySchemaApplyRequest {
                preview: request,
                revision: preview.revision,
                allow_destructive: false,
            },
        )
        .map_err(|error| refuse(error.message))?;
        let Some(edit) = &response.edit else {
            return Err(refuse("command returned no workspace edit".into()));
        };
        self.runtime
            .validate_workspace_edit(edit)
            .map_err(|error| refuse(error.message))?;
        self.undo
            .remember(edit)
            .map_err(|error| refuse(error.message))?;
        let (files, _) = write_edit(self.runtime, self.session, edit, true, |_| false)
            .map_err(|error| refuse(error.message))?;
        self.files.extend(files);
        Ok((
            self.runtime.output_uri(&response.primary_file_uri),
            preview.next_specs,
        ))
    }

    /// Restores every file, so that the corrected call starts from the state
    /// this one found.
    fn take_back(&self, error: CliError) -> CliError {
        let left = self.undo.restore();
        if let Err(index_error) = self
            .session
            .call::<Value>("shopware/index/files", json!({"uris": self.undo.uris()}))
        {
            // A cancelled call: the file watcher reports the files later.
            log::warn!("index files taken back: {}", index_error.message);
        }
        let outcome = if left.is_empty() {
            "No entity was created and every file is as before. Correct this and call shopware_entity_schema_create again with all entities.".to_owned()
        } else {
            format!("These files could not be restored: {}.", left.join(", "))
        };
        CliError::fail(format!("{}\n{outcome}", error.message))
    }
}

/// Why a preview cannot be applied without asking.
fn refusal(preview: &EntitySchemaPreviewResponse) -> Option<String> {
    if !preview.issues.is_empty() {
        let issues: Vec<String> = preview
            .issues
            .iter()
            .map(|issue| {
                if issue.field_id.is_empty() {
                    issue.message.clone()
                } else {
                    format!("field {}: {}", issue.field_id, issue.message)
                }
            })
            .collect();
        return Some(issues.join("; "));
    }
    if preview.drift {
        return Some(format!(
            "{} Settle this with shopware_entity_schema_preview first.",
            preview.drift_message
        ));
    }
    if preview.destructive {
        return Some("the migration would remove data; use shopware_entity_schema_preview".into());
    }
    preview
        .revision
        .is_empty()
        .then(|| "the preview has no revision".into())
}

/// What the touched files held before the first write.
#[derive(Default)]
struct Undo {
    /// The content by path; `None` for a file that did not exist.
    files: BTreeMap<PathBuf, Option<Vec<u8>>>,
    directories: BTreeSet<PathBuf>,
}

impl Undo {
    fn remember(&mut self, edit: &WorkspaceEdit) -> Result<(), CliError> {
        for uri in edit_uris(edit) {
            let path = swlsp_uriutil::path(uri)
                .map_err(|error| CliError::fail(format!("resolve {uri:?}: {error}")))?;
            let path = PathBuf::from(path);
            if self.files.contains_key(&path) {
                continue;
            }
            let content = match std::fs::read(&path) {
                Ok(content) => Some(content),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => {
                    return Err(CliError::fail(format!("read {}: {error}", path.display())));
                }
            };
            self.directories.extend(
                path.ancestors()
                    .skip(1)
                    .take_while(|directory| !directory.exists())
                    .map(Path::to_path_buf),
            );
            self.files.insert(path, content);
        }
        Ok(())
    }

    /// Returns the files that could not be restored.
    fn restore(&self) -> Vec<String> {
        let mut left = Vec::new();
        for (path, content) in &self.files {
            let restored = match content {
                Some(content) => std::fs::write(path, content),
                None => match std::fs::remove_file(path) {
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    result => result,
                },
            };
            if let Err(error) = restored {
                left.push(format!("{} ({error})", path.display()));
            }
        }
        // Children sort after their parents. A directory that holds something
        // else by now stays.
        for directory in self.directories.iter().rev() {
            let _ = std::fs::remove_dir(directory);
        }
        left
    }

    fn uris(&self) -> Vec<String> {
        self.files
            .keys()
            .map(|path| swlsp_uriutil::file_uri(&path.to_string_lossy()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entity(name: &str, fields: &[(&str, &str, bool)]) -> EntitySpec {
        EntitySpec {
            entity_name: name.into(),
            fields: fields
                .iter()
                .map(|(kind, target, required)| FieldSpec {
                    kind: (*kind).into(),
                    target_entity_name: (*target).into(),
                    required: *required,
                    ..FieldSpec::default()
                })
                .collect(),
            ..EntitySpec::default()
        }
    }

    /// The steps as `entity(kind target, …)`; `+` adds to an entity.
    fn describe(entities: Vec<EntitySpec>) -> Vec<String> {
        let list = |fields: &[FieldSpec]| {
            fields
                .iter()
                .map(|field| format!("{} {}", field.kind, field.target_entity_name))
                .collect::<Vec<_>>()
                .join(", ")
        };
        plan(entities)
            .iter()
            .map(|step| match step {
                Step::Create(spec) => format!("{}({})", spec.entity_name, list(&spec.fields)),
                Step::Associate {
                    entity_name,
                    fields,
                } => format!("+{entity_name}({})", list(fields)),
            })
            .collect()
    }

    #[test]
    fn tables_precede_the_foreign_keys_to_them() {
        assert_eq!(
            describe(vec![
                entity("comment", &[("many-to-one", "post", true)]),
                entity(
                    "post",
                    &[
                        ("one-to-many", "comment", false),
                        ("many-to-one", "author", true),
                        ("many-to-many", "product", false),
                    ],
                ),
                entity("author", &[("many-to-one", "media", false)]),
            ]),
            [
                "author(many-to-one media)",
                "post(many-to-one author, many-to-many product)",
                "comment(many-to-one post)",
                "+post(one-to-many comment)",
            ]
        );
    }

    #[test]
    fn a_circle_of_foreign_keys_opens_at_the_optional_one() {
        assert_eq!(
            describe(vec![
                entity("post", &[("many-to-one", "revision", true)]),
                entity(
                    "revision",
                    &[
                        ("many-to-one", "post", false),
                        ("many-to-one", "revision", false)
                    ],
                ),
            ]),
            [
                "revision(many-to-one revision)",
                "post(many-to-one revision)",
                "+revision(many-to-one post)",
            ]
        );
    }

    #[test]
    fn a_circle_of_required_foreign_keys_is_refused() {
        let steps = plan(vec![
            entity("post", &[("many-to-one", "revision", true)]),
            entity("revision", &[("many-to-one", "post", true)]),
        ]);
        let error = check_circles(&steps).unwrap_err().message;
        assert!(
            error.contains("post and revision require each other"),
            "{error}"
        );
        assert!(
            check_circles(&plan(vec![entity(
                "post",
                &[("many-to-one", "post", true)]
            )]))
            .is_ok()
        );
    }

    #[test]
    fn restores_files_and_directories() {
        let root = tempfile::tempdir().unwrap();
        let changed = root.path().join("services.yaml");
        let created = root.path().join("src/Content/Post/Post.php");
        std::fs::write(&changed, "before").unwrap();
        let uri = |path: &Path| swlsp_uriutil::file_uri(&path.to_string_lossy());
        let edit = WorkspaceEdit {
            changes: [(uri(&changed), Vec::new()), (uri(&created), Vec::new())].into(),
            ..WorkspaceEdit::default()
        };
        let mut undo = Undo::default();
        undo.remember(&edit).unwrap();
        std::fs::create_dir_all(created.parent().unwrap()).unwrap();
        std::fs::write(&created, "new").unwrap();
        std::fs::write(&changed, "after").unwrap();
        // The first content counts, not the one of a later write.
        undo.remember(&edit).unwrap();
        assert!(undo.restore().is_empty());
        assert_eq!(std::fs::read_to_string(&changed).unwrap(), "before");
        assert!(!root.path().join("src").exists());
    }
}
